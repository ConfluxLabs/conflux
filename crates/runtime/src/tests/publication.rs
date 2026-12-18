//! Test transport for the complete scheduler → merge → signed receipt path.
//! This module exists only in the unit test binary. No service endpoint,
//! credentials, checkout of proposed code or configurable destination.
use super::*;
use conflux_project::ChangeSet;
use conflux_publisher::{Enrollment, Forge, Protection, Status};
use std::{fs, sync::atomic::AtomicUsize};

pub(crate) struct Fixture {
    // Keeping the TempDir alive owns the only writable repository.
    dir: tempfile::TempDir,
    path: &'static str,
    origin: String,
    staged: AtomicUsize,
    merges: AtomicUsize,
    lose_reply: bool,
}

impl Fixture {
    fn new(source: &Path, origin: &str, path: &'static str, lose_reply: bool) -> Result<Self> {
        ensure!(
            matches!(path, "src/express.sh" | "boarding.py"),
            "fixture path"
        );
        let dir = tempfile::tempdir()?;
        git(
            dir.path(),
            &[
                "clone",
                "-q",
                "--bare",
                "--no-local",
                source.to_str().unwrap(),
                "result.git",
            ],
        )?;
        Ok(Self {
            dir,
            path,
            origin: origin.into(),
            staged: AtomicUsize::new(0),
            merges: AtomicUsize::new(0),
            lose_reply,
        })
    }

    fn command(&self, args: &[&str]) -> Result<String> {
        git(&self.dir.path().join("result.git"), args)
    }

    fn oid(&self, reference: &str) -> Result<Id> {
        self.command(&["rev-parse", "--verify", reference])
    }

    fn verify_result(&self, v: &View, c: &Candidate) -> Result<()> {
        ensure!(
            self.staged.load(Ordering::SeqCst) == 1 && self.merges.load(Ordering::SeqCst) == 1,
            "stage or merge repeated"
        );
        ensure!(
            c.published
                && c.receipts.len() == 1
                && c.adopted.is_empty()
                && c.reviews.len() == 2
                && c.reviews.keys().all(|r| !c.authors.contains(r)),
            "missing independent acceptance"
        );
        let published = &c.receipts[0];
        ensure!(
            v.spec.repos[0].revision == published.merge
                && self.oid("main")? == published.merge
                && self.oid("main^1")? == published.base
                && self.oid("main^2")? == published.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "receipt does not match the merge"
        );
        ensure!(
            self.command(&["diff", "--name-only", "main^1", "main"])? == self.path,
            "unreviewed files changed"
        );
        self.command(&["fsck", "--strict"])?;
        Ok(())
    }
}

#[async_trait]
impl Forge for Fixture {
    async fn verify_base(&self, repo: &Repository) -> Result<()> {
        ensure!(
            repo.name == "demo"
                && repo.remote == self.origin
                && repo.branch == "main"
                && self.oid("main")? == repo.revision,
            "unexpected fixture identity or revision"
        );
        Ok(())
    }

    async fn stage(&self, repo: &Repository, c: &Candidate, edits: &ChangeSet) -> Result<Stage> {
        self.verify_base(repo).await?;
        ensure!(
            edits.changes.len() == 1 && c.reviews.len() == 2 && c.checks.iter().all(|r| r.passed),
            "a failed or unverified proposal reached the publisher"
        );
        let edit = &edits.changes[0];
        ensure!(
            edit.repo == repo.name && edit.path == self.path && !edit.executable,
            "unexpected fixture edit"
        );
        let bytes = edit.bytes()?.context("missing bytes")?;
        let raw = self.dir.path().join("content");
        fs::write(&raw, &bytes)?;
        let blob = self.command(&["hash-object", "-w", "--no-filters", raw.to_str().unwrap()])?;
        ensure!(
            blob == conflux_project::blob_hash(&bytes),
            "published different bytes"
        );
        self.command(&["read-tree", &repo.revision])?;
        self.command(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "100644",
            &blob,
            self.path,
        ])?;
        let tree = self.command(&["write-tree"])?;
        let head = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &repo.revision,
            "-m",
            "Verified candidate",
        ])?;
        let target = format!("refs/heads/conflux/{}", c.id);
        self.command(&["update-ref", &target, &head, &"0".repeat(40)])?;
        self.staged.fetch_add(1, Ordering::SeqCst);
        println!("staged reviewed head {head}");
        Ok(Stage {
            repo: repo.name.clone(),
            base: repo.revision.clone(),
            head,
            pr: 1,
            merge: None,
        })
    }

    async fn verify_staged(&self, repo: &Repository, s: &Stage, edits: &ChangeSet) -> Result<()> {
        ensure!(
            edits.changes.len() == 1
                && self.command(&["diff", "--name-only", &repo.revision, &s.head])? == self.path
                && self.oid(&format!("{}:{}", s.head, self.path))?
                    == conflux_project::blob_hash(&edits.changes[0].bytes()?.unwrap()),
            "result does not match the reviewed change"
        );
        Ok(())
    }

    async fn inspect(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Status> {
        ensure!(
            repo.remote == self.origin
                && repo.name == s.repo
                && s.base == repo.revision
                && self.oid(&format!("refs/heads/conflux/{}", c.id))? == s.head
                && self.oid(&format!("{}^", s.head))? == s.base,
            "candidate branch moved"
        );
        let tip = self.oid("main")?;
        if tip == s.base {
            return Ok(Status::Ready);
        }
        ensure!(
            self.oid("main^1")? == s.base
                && self.oid("main^2")? == s.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "base moved independently"
        );
        Ok(Status::Merged(tip))
    }

    async fn merge(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Id> {
        ensure!(
            matches!(self.inspect(repo, c, s).await?, Status::Ready),
            "candidate is not current"
        );
        let tree = self.oid(&format!("{}^{{tree}}", s.head))?;
        let merge = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &s.base,
            "-p",
            &s.head,
            "-m",
            "Fixture merge",
        ])?;
        self.command(&["update-ref", "refs/heads/main", &merge, &s.base])?;
        self.merges.fetch_add(1, Ordering::SeqCst);
        println!("merged reviewed head once at {merge}");
        if self.lose_reply {
            bail!("fixture lost the merge response")
        }
        Ok(merge)
    }
}

pub(super) fn enroll(
    rt: &Runtime,
    project: &str,
    source: &Path,
    path: &'static str,
    lose_reply: bool,
) -> Result<()> {
    let v = rt.db.view(project)?;
    let r = &v.spec.repos[0];
    let repo = Fixture::new(source, &r.remote, path, lose_reply)?;
    ensure!(rt.test_publisher.set(repo).is_ok(), "already enrolled");
    let enrollment = Enrollment {
        app_id: 1,
        installation_id: 1,
        project: project.into(),
        node: rt.db.identity().id(),
        expires: now() + 3600,
        repositories: Map::from([(
            r.name.clone(),
            Protection {
                repository_id: 1,
                visibility: conflux_publisher::Visibility::Private,
                remote: r.remote.clone(),
                branch: r.branch.clone(),
                checks: Map::from([("private-vm".into(), 1)]),
            },
        )]),
    };
    let mut settings = rt.settings();
    let a = settings
        .projects
        .get_mut(project)
        .context("missing project")?;
    a.publication = Some(enrollment);
    a.publication_epoch = Some(v.epoch);
    rt.apply_settings(settings, None)
}

pub(super) async fn check_peers(peers: &[Arc<Runtime>], v: &View, c: &Candidate) -> Result<()> {
    let owner = &peers[0];
    let forge = owner.test_publisher.get().unwrap();
    forge.verify_result(v, c)?;
    ensure!(
        owner
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "expected the temporary transport failure"
    );
    ensure!(
        v.candidates.len() == 2
            && v.candidates.values().any(|other| other.id != c.id
                && other.checks.iter().any(|proof| !proof.passed)
                && other.staged.is_empty()),
        "failed change not preserved"
    );
    ensure!(
        forge.command(&["show", "main:src/express.sh"])? == "echo downtown",
        "wrong correction"
    );
    for receiver in &peers[1..] {
        receiver
            .sync_one(&owner.peer.as_ref().unwrap().address(&v.project))
            .await?;
        let replica = receiver.db.view(&v.project)?;
        ensure!(
            replica.spec == v.spec && replica.candidates[&c.id].receipts == c.receipts,
            "publisher receipt did not converge"
        );
        let replay = receiver.tree(&replica).await?;
        ensure!(
            replay.reader().read("demo/src/express.sh").await? == b"echo downtown\n",
            "snapshot replay diverged"
        );
    }
    println!("failed revision blocked, three peers verified the sole merge after a lost response");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses four signed CPU models, the native VM service and a temporary bare Git repository"]
async fn model_driven_publication() -> Result<()> {
    automatic_exercise(false).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "uses three loopback peers, four CPU models, native VMs and a disposable Git publisher"]
async fn model_driven_publication_on_three_devices_after_lost_reply() -> Result<()> {
    automatic_exercise(true).await
}

async fn automatic_exercise(distributed: bool) -> Result<()> {
    let base = PathBuf::from(std::env::var("CONFLUX_PUBLICATION_WEIGHTS")?);
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("original");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    for (name, bytes) in [
        (
            "boarding.py",
            include_bytes!("../../../../examples/boarding/boarding.py").as_slice(),
        ),
        (
            "check_boarding.py",
            include_bytes!("../../../../examples/boarding/check_boarding.py").as_slice(),
        ),
    ] {
        fs::write(repo.join(name), bytes)?;
    }
    git(&repo, &["add", "boarding.py", "check_boarding.py"])?;
    git(&repo, &["commit", "-qm", "Boarding exercise"])?;
    let original = git(&repo, &["rev-parse", "HEAD"])?;
    let (mut spec, _, _) = conflux_project::example()?;
    spec.repos[0].revision = original.clone();
    spec.repos[0].remote = "fixture/demo".into();
    spec.publish = true;
    let mut peers = Vec::new();
    for i in 0..(if distributed { 3 } else { 1 }) {
        let dir = tmp.path().join(format!("device-{i}"));
        fs::create_dir(&dir)?;
        let db = Store::open(dir.join("db"), Identity::generate())?;
        let peer = if distributed {
            Some(Peer::loopback(db.clone(), 0).await?)
        } else {
            None
        };
        peers.push(Runtime::new(db, dir, peer)?);
    }
    let rt = &peers[0];
    let project = rt.db.create(spec.clone())?;
    rt.db.change_policy(&project, |p| p.allow_publish = true)?;
    for receiver in &peers[1..] {
        let ticket = rt.db.invite(
            &project,
            Grant {
                device: receiver.db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            3600,
        )?;
        receiver.db.join(&rt.db.identity().id(), &ticket)?;
    }
    let catalog = conflux_inference::catalog()?;
    for (i, node) in peers.iter().enumerate() {
        if i > 0 {
            node.sync_one(&rt.peer.as_ref().unwrap().address(&project))
                .await?;
        }
        for other in &peers {
            if !Arc::ptr_eq(node, other) {
                node.peer
                    .as_ref()
                    .unwrap()
                    .pair(&other.peer.as_ref().unwrap().address(&project))?;
            }
        }
        let mut assignment = Assignment::new(spec.clone());
        assignment.validation = !distributed || i == 1;
        if i == 0 {
            assignment.roots.insert("demo".into(), repo.clone());
        } else {
            assignment.replicated_input = true;
        }
        let mut settings = Settings {
            vm: Some(environment(&node.home)?),
            contribution: Contribution {
                enabled: true,
                idle_seconds: 0,
                slots: 1,
                ..Default::default()
            },
            projects: Map::from([(project.clone(), assignment)]),
            ..Default::default()
        };
        for (name, role, device) in [
            ("qwen3-0.6b-q8", "classify", 0),
            ("qwen2.5-coder-1.5b-q4", "implement", 0),
            ("qwen3-1.7b-q8", "review", 1),
            ("qwen3-4b-q4", "review", 2),
        ] {
            if distributed && i != device {
                continue;
            }
            let model = catalog
                .iter()
                .find(|m| m.name == name)
                .context("missing model")?;
            let mut binding = local(&project, &[role]);
            binding.id = name.into();
            binding.model = name.into();
            binding.family = model.family.clone();
            binding.context = model.context;
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                unreachable!()
            };
            worker.model = name.into();
            worker.weights = base.join(&model.file);
            worker.gpu = false;
            model.verify(&worker.weights).await?;
            settings.bindings.insert(binding.id.clone(), binding);
        }
        node.configure(settings)?;
        if i == 0 {
            enroll(rt, &project, &repo, "boarding.py", distributed)?;
            if distributed {
                let preview = rt.preview_share(&project, None, "", 0).await?;
                ensure!(
                    preview["recipients"]
                        .as_array()
                        .is_some_and(|r| r.len() == 2),
                    "unexpected recipients"
                );
                rt.share(&project, preview["id"].as_str()).await?;
            }
        }
    }
    let start = std::time::Instant::now();
    let mut services = vec![tokio::spawn(rt.clone().run())];
    let outcome=tokio::time::timeout(Duration::from_secs(if distributed{3000}else{1800}),async{
        rt.control(Control::Objective {
            project: project.clone(),
            title: conflux_project::SAMPLE_TITLE.trim().to_owned(),
            priority: Priority::Directed,
            from_baseline: None,
            goal: Some(GoalInput {
                expected: digest(&rt.db.view(&project)?.spec),
                persistent: true,
                target: None,
            }),
        }).await?;
        let mut last=String::new();
        loop {
            let status=rt.control(Control::Status{project:Some(project.clone()),focus:None}).await?;
            let jobs=status["jobs"].as_array().unwrap().iter().map(|j|j["label"].as_str().unwrap_or("unknown")).collect::<Vec<_>>();
            let line=format!("{} agents {jobs:?} {} {} {}",status["view"]["agents"].as_object().unwrap().len(),status["states"],status["gates"],status["blocked"]);
            if line!=last {println!("{}s {line}",start.elapsed().as_secs());last=line;}
            let v=rt.db.view(&project)?;
            // Stagger when each reviewer contributes compute. On one machine
            // the isolated nodes cannot see each other's memory reservations.
            // Only availability changes. Each node chooses all of its own work.
            if distributed && ((services.len()==1 && !v.candidates.is_empty())||
                (services.len()==2 && v.candidates.values().any(|c|!c.reviews.is_empty()))) {
                let index=services.len();
                println!("{}s peer {index} became available",start.elapsed().as_secs());
                services.push(tokio::spawn(peers[index].clone().run()));
            }
            if let Some(c)=v.candidates.values().find(|c|c.published){
                let forge=rt.test_publisher.get().unwrap();
                forge.verify_result(&v,c)?;
                ensure!(v.state(&v.tasks[&c.task],now())==State::Completed &&
                    v.agents.len()==4 && v.tasks.len()==1,"unexpected workforce or task state");
                let mut proofs=std::collections::BTreeSet::new();
                for checks in std::iter::once(&c.checks).chain(c.reviews.values().map(|r|&r.reruns)) {
                    let result=checks.iter().find(|s|s.check=="boarding" && s.passed).context("missing independent test result")?;
                    ensure!(proofs.insert(&result.proof) && !rt.db.get(&project,&result.proof)?.is_empty(),"repeated or missing proof");
                }
                let decisions: Vec<_> = v.knowledge.iter().filter(|(_,n)| n.links.contains(&c.id)).collect();
                ensure!(decisions.len() == 1 && v.decision_limit(decisions[0].1).is_none()
                    && proofs.iter().all(|proof| decisions[0].1.evidence.contains(*proof))
                    && decisions[0].1.evidence.contains(&c.artifact), "missing integration decision or proof");
                let tree=rt.tree(&v).await?;
                let bytes=tree.reader().read("demo/boarding.py").await?;
                ensure!(forge.oid("main:boarding.py")?==conflux_project::blob_hash(&bytes),
                    "the signed post-publication snapshot differs from Git");
                ensure!(git(&repo,&["rev-parse","HEAD"])?==original && git(&repo,&["status","--porcelain"])?.is_empty(),
                    "the input checkout changed");
                ensure!(status["accounts"].as_object().is_some_and(|a|a.is_empty()),"unexpected account");
                if distributed { verify_consensus(&peers,&v,c,&proofs).await?; }
                println!("Published {} once with {} fresh checks and {} reviewers. Git and the replayed snapshot match.",
                    c.receipts[0].merge,proofs.len(),c.reviews.len());
                break;
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        Ok::<_,anyhow::Error>(())
    }).await;
    for node in &peers {
        node.stop.cancel();
    }
    for service in services {
        service.await??;
    }
    if !matches!(outcome, Ok(Ok(()))) {
        for node in &peers {
            eprintln!("{:?}", node.state.lock().feed);
        }
    }
    outcome??;
    Ok(())
}

async fn verify_consensus(
    peers: &[Arc<Runtime>],
    v: &View,
    c: &Candidate,
    proofs: &std::collections::BTreeSet<&Id>,
) -> Result<()> {
    let publisher = &peers[0];
    let reviewer_nodes: std::collections::BTreeSet<_> = c
        .reviews
        .keys()
        .map(|id| v.agents[id].node.clone())
        .collect();
    ensure!(
        reviewer_nodes == peers[1..].iter().map(|p| p.db.identity().id()).collect()
            && c.validator.as_ref() == Some(&peers[1].db.identity().id())
            && c.authors
                .iter()
                .all(|id| v.agents[id].node == publisher.db.identity().id()),
        "roles did not remain on independent devices"
    );
    ensure!(
        publisher
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "publisher did not observe the interrupted response"
    );
    let forge = publisher.test_publisher.get().unwrap();
    let expected = forge.oid("main:boarding.py")?;
    tokio::time::timeout(Duration::from_secs(120), async {
        for receiver in &peers[1..] {
            loop {
                let replica = receiver.db.view(&v.project)?;
                if replica.spec == v.spec
                    && digest(&replica.knowledge) == digest(&v.knowledge)
                    && replica.candidates.get(&c.id).is_some_and(|r| {
                        r.receipts == c.receipts
                            && digest(&r.reviews) == digest(&c.reviews)
                            && r.checks == c.checks
                            && r.published
                    })
                    && proofs.iter().all(|hash| {
                        receiver
                            .db
                            .get(&v.project, hash)
                            .is_ok_and(|b| !b.is_empty())
                    })
                    && workflow::Inputs::local(&receiver.db, &replica)?
                        .candidate(&replica, &replica.candidates[&c.id])
                {
                    ensure!(
                        replica.state(&replica.tasks[&c.task], now()) == State::Completed,
                        "reviewer did not complete the task"
                    );
                    let tree = receiver.tree(&replica).await?;
                    let bytes = tree.reader().read("demo/boarding.py").await?;
                    ensure!(
                        conflux_project::blob_hash(&bytes) == expected,
                        "reviewer replay differs from Git"
                    );
                    ensure!(
                        receiver.db.allowances()?.is_empty(),
                        "unexpected remote allowance"
                    );
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("reviewers did not receive the receipt and evidence automatically")??;
    forge.verify_result(v, c)?;
    println!(
        "All three peers agree on the validated Git revision, approvals, proof objects and unique merge after losing its response."
    );
    Ok(())
}
