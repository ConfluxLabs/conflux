//! Interrupt replies over actual loopback QUIC connections. The remote
//! endpoint serves the normal protocol on the replacement connection.
use super::*;
use conflux_core::{Action, Grant, Note, ProjectSpec, Role};
use conflux_identity::Identity;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::sleep;

const GAP: Duration = Duration::from_millis(250);

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Fault {
    Index,
    Page,
    Records,
    Wake,
    Deny,
    Revoke,
    Trickle,
    Twice,
    Blob,
}

#[derive(Debug, Clone)]
struct Interrupted {
    server: Server,
    connections: Arc<AtomicUsize>,
    fault: Fault,
    stalled: Arc<Notify>,
}

impl Interrupted {
    async fn respond(&self, conn: Connection) -> Result<()> {
        let db = &self.server.db;
        let p = db.projects()?.remove(0);
        let current = db.charter(&p)?;
        ensure!(member(&current, &conn.remote_id().to_string()));
        let state = Inventory::new(db, &p, current.head())?;
        while let Ok((mut tx, mut rx)) = conn.accept_bi().await {
            let req: Request = serde_json::from_slice(&rx.read_to_end(65536).await?)?;
            ensure!(req.project == p);
            let (step, answer) = match req.query {
                Query::Index { .. } if self.fault == Fault::Deny => (Fault::Index, Answer::Denied),
                Query::Index { .. } => (
                    Fault::Index,
                    Answer::Index {
                        policy: None,
                        contacts: vec![],
                        summary: state.summary(),
                        supports_wake: true,
                    },
                ),
                Query::Page { index, objects } => (Fault::Page, state.answer(index, objects)?),
                Query::Records { ids } => (Fault::Records, Answer::Records(db.records(&p, &ids)?)),
                Query::Wake => (Fault::Wake, Answer::Acknowledged),
                Query::Blob { .. } => (Fault::Blob, Answer::Deferred),
            };
            if step == self.fault || matches!(self.fault, Fault::Revoke | Fault::Twice) {
                tx.write_all(b"{").await?;
                self.stalled.notify_one();
                conn.closed().await;
                return Ok(());
            }
            let data = serde_json::to_vec(&answer)?;
            if self.fault == Fault::Trickle && step == Fault::Records {
                // More than one idle period in total, never idle for a full period.
                for chunk in data.chunks(data.len().div_ceil(6)) {
                    sleep(GAP / 3).await;
                    tx.write_all(chunk).await?;
                }
            } else {
                tx.write_all(&data).await?;
            }
            tx.finish()?;
        }
        Ok(())
    }
}

impl ProtocolHandler for Interrupted {
    async fn accept(&self, conn: Connection) -> std::result::Result<(), AcceptError> {
        let first = self.connections.fetch_add(1, Ordering::SeqCst) == 0;
        if first || self.fault == Fault::Twice {
            let _ = self.respond(conn).await;
            Ok(())
        } else {
            self.server.accept(conn).await
        }
    }
}

async fn exercise(fault: Fault) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("remote"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Transfer", "Reconnect safely"))?;
    let invite = a.invite(
        &project,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invite)?;
    b.ingest(&project, &a.records(&project, &a.record_ids(&project)?)?)?;
    let note = |title: &str, evidence| Action::Knowledge {
        note: Note {
            title: title.to_owned(),
            text: "A transfer".to_owned(),
            evidence,
            links: vec![],
            alternatives: vec![],
        },
    };
    let proof = b.put(&project, b"Result")?;
    b.append(&project, note("Remote", vec![proof.clone()]))?;
    a.append(&project, note("Local", vec![]))?;
    let client = Peer::loopback(a.clone(), 0).await?;
    let peer = Peer::loopback(b.clone(), 0).await?;
    let server = peer.server.clone();
    peer.close().await?;
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&b.identity().transport()))
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::LOCALHOST,
            0,
        ))?
        .bind()
        .await?;
    let address = Address {
        project: project.clone(),
        addr: EndpointAddr::new(endpoint.id()).with_ip_addr(endpoint.bound_sockets()[0]),
    };
    let connections = Arc::new(AtomicUsize::new(0));
    let stalled = Arc::new(Notify::new());
    let handler = Interrupted {
        server,
        fault,
        connections: connections.clone(),
        stalled: stalled.clone(),
    };
    let router = Router::builder(endpoint).accept(ALPN, handler).spawn();
    let run = client.pull_inner(&address, 4096, GAP);
    let count = || connections.load(Ordering::SeqCst);
    match fault {
        Fault::Deny => {
            let error = run.await.unwrap_err();
            assert!(error.to_string().contains("membership denied"));
            assert_eq!(count(), 1);
            assert_eq!(a.view(&project)?.knowledge.len(), 1);
        }
        Fault::Revoke => {
            let revoke = async {
                stalled.notified().await;
                a.revoke(&project, &b.identity().id())
            };
            let (result, changed) = tokio::join!(run, revoke);
            changed?;
            assert!(result.is_err());
            assert_eq!(count(), 1);
            assert!(a.get(&project, &proof).is_err());
        }
        Fault::Twice | Fault::Blob => {
            // Recovery gets the remainder of the outer deadline. An
            // interrupted artifact never causes a second request.
            assert!(timeout(GAP * 4, run).await.is_err());
            assert_eq!(count(), if fault == Fault::Blob { 1 } else { 2 });
            assert!(a.get(&project, &proof).is_err());
        }
        _ => {
            let progress = run.await?;
            let retry = fault != Fault::Trickle;
            assert_eq!(progress.reconnected, retry);
            assert_eq!(count(), if retry { 2 } else { 1 });
            assert_eq!(
                progress.events, 1,
                "a partially completed inventory must count once"
            );
            assert!(progress.changed);
            assert_eq!(a.view(&project)?.knowledge.len(), 2);
            if retry {
                assert_eq!(progress.objects, 1);
                assert_eq!(a.get(&project, &proof)?, b"Result");
            } else {
                assert_eq!(progress.deferred, 1);
            }
        }
    }
    client.close().await?;
    router.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn stalled_control_streams_recover_once_without_repeating_artifacts() -> Result<()> {
    for stage in [Fault::Page, Fault::Records, Fault::Wake, Fault::Index] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn denial_and_revocation_never_retry_a_stale_grant() -> Result<()> {
    for stage in [Fault::Deny, Fault::Revoke] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn progress_refreshes_idle_timer_and_artifacts_keep_the_original_deadline() -> Result<()> {
    for stage in [Fault::Trickle, Fault::Blob, Fault::Twice] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}
