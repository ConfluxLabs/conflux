//! Publisher designation belongs to the policy signer. The publisher's own
//! local, expiring enrollment and installation credential are separate grants.
use super::*;
use conflux_publisher::{Enrollment, GitHub};

impl Runtime {
    pub(crate) fn publication_info(
        &self,
        view: &View,
        policy: &Policy,
        settings: &Settings,
    ) -> Value {
        let node = self.db.identity().id();
        let here = policy.publisher == node;
        let assignment = settings.projects.get(&view.project);
        let enrolled = assignment.is_some_and(|a| a.covers(view));
        let local = assignment.and_then(|a| a.publication.as_ref());
        let valid = assignment
            .and_then(|a| a.publisher(view))
            .is_some_and(|e| enrolled && e.check(&node, view, policy).is_ok());
        let outstanding = view.publishing().map(|c| {
            json!({
                "id":c.id,"merged":c.staged.values().filter(|s|s.merge.is_some()).count(),
                "repositories":c.changes.len(),"staged":c.staged.len(),
                "stale":c.epoch!=view.epoch || !view.winner(&c.task).is_some_and(|w|w.id==c.id)
            })
        });
        // Distinguish an approved policy from a usable publication route.
        // Only the designated device can inspect its local enrollment. Never
        // infer that a remote peer has credentials or that live checks pass.
        let (mode, label, detail) = if outstanding
            .as_ref()
            .is_some_and(|entry| entry["stale"] == true)
        {
            (
                "reconcile",
                "Check publication",
                "Reconcile the staged changes and current branch tips before publishing more work.",
            )
        } else if !view.spec.publish {
            (
                "proposal",
                "Proposals only",
                "Commit approved patches through your normal workflow and verify the commits in Reviews. Automatic merges require an updated project specification, owner policy and publisher enrollment.",
            )
        } else if !policy.allow_publish {
            (
                "policy",
                "Owner approval needed",
                "The owner must authorize the designated publisher in the signed project policy before it can merge reviewed changes.",
            )
        } else if view.paused {
            (
                "paused",
                "Publication paused",
                "The project is paused. Review outstanding changes before resuming.",
            )
        } else if !here {
            (
                "delegated",
                "Peer publisher",
                "The designated peer checks its own GitHub App grant and repository protections. Confirm progress through signed publication receipts.",
            )
        } else if !enrolled {
            (
                "scope",
                "Review project access",
                "Review and enroll the current project specification on this publisher before inspecting a GitHub App grant.",
            )
        } else if !valid {
            (
                "grant",
                "Publisher setup needed",
                "Inspect the repository permissions, branch protections and GitHub App enrollment on this computer. A current local grant is required to merge.",
            )
        } else if !settings.contribution.enabled {
            (
                "paused",
                "Publication paused",
                "Contributions on the publisher are paused. Resume local work when ready.",
            )
        } else {
            (
                "enrolled",
                "Publisher enrolled",
                "Approved changes go to the local publisher. Each merge still needs up-to-date evidence, a matching branch and passing repository checks.",
            )
        };
        json!({"publisher":policy.publisher,"project":view.project,"owner":policy.owner,"node":node,
            "route":{"mode":mode,"label":label,"detail":detail},
            "spec":digest(&view.spec),"state":view.publisher_state(policy),"epoch":view.epoch,
            "project_enabled":view.spec.publish,"policy_enabled":policy.allow_publish,
            "paused":view.paused,"designated_here":here,"enrolled":enrolled,"local":local,
            "local_valid":valid,"dispatch_enabled":settings.contribution.enabled,
            "outstanding":outstanding,"branches":view.spec.repos.iter().map(|r|json!({
                "name":r.name,"remote":r.remote,"branch":r.branch,"revision":r.revision
            })).collect::<Vec<_>>()})
    }
    pub(crate) fn change_publisher(
        &self,
        project: &str,
        state: &str,
        publisher: Id,
        enabled: bool,
        previous_access_removed: bool,
    ) -> Result<Value> {
        let view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        ensure!(
            policy.owner == self.db.identity().id(),
            "the project owner must sign publisher changes"
        );
        ensure!(
            view.publisher_state(policy) == state,
            "inspect the current publisher policy and repository revisions again"
        );
        let moving = policy.publisher != publisher;
        ensure!(
            moving || policy.allow_publish != enabled,
            "publisher policy unchanged"
        );
        let active_term = charter
            .chain
            .iter()
            .rev()
            .take_while(|revision| revision.value.publisher == policy.publisher);
        ensure!(
            !moving
                || previous_access_removed
                || !active_term
                    .clone()
                    .any(|revision| revision.value.allow_publish),
            "remove the previous publisher's installation credentials before transferring publication"
        );
        if moving || enabled {
            ensure!(
                view.publishing().is_none() && self.db.pending(project)? == 0,
                "resolve pending records and outstanding publication before changing the designated publisher"
            );
        }
        if enabled {
            ensure!(
                view.spec.publish && !view.spec.repos.is_empty() && !view.spec.checks.is_empty(),
                "enable repository publication and mandatory checks in the approved project specification first"
            );
        }
        let signed = self
            .db
            .designate_publisher(project, state, publisher, enabled)?;
        self.interrupt_obsolete(project);
        self.bump(project);
        Ok(self.publication_info(&self.db.view(project)?, signed.current(), &self.settings()))
    }
    pub(crate) async fn inspect_publisher(
        &self,
        enrollment: Enrollment,
        approval: Option<&str>,
    ) -> Result<Value> {
        let project = &enrollment.project;
        let view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let node = self.db.identity().id();
        let p = charter.current();
        let (mut config, token) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let assignment = config
            .projects
            .get_mut(project)
            .context("enroll the approved project inputs first")?;
        ensure!(
            assignment.covers(&view) && self.db.pending(project)? == 0,
            "update local scope and wait for project synchronization"
        );
        enrollment.check_scope(&node, &view, p)?;
        let state = view.publisher_state(p);
        if approval.is_some() {
            enrollment.check(&node, &view, p)?;
        }
        let inspected = tokio::select! {
            biased;
            _=token.cancelled()=>bail!("local settings changed during inspection"),
            result=GitHub::inspect_setup(&enrollment,&view.spec,view.publishing())=>result?,
        };
        let expected = digest(&(
            "publisher enrollment/v2",
            &state,
            &enrollment,
            &assignment,
            &inspected,
        ));
        ensure!(
            approval.is_none_or(|s| s == expected),
            "inspect the publisher scope and current remote revisions again before enabling it"
        );
        let current = self.access(project)?;
        let charter = self.db.charter(project)?;
        ensure!(
            current.publisher_state(charter.current()) == state
                && self.db.pending(project)? == 0
                && !token.is_cancelled(),
            "project changed during inspection"
        );
        let eligible = enrollment.check(&node, &current, charter.current()).is_ok();
        if approval.is_some() {
            ensure!(eligible, "publisher grant expired or project paused");
            assignment.publication = Some(enrollment.clone());
            assignment.publication_epoch = Some(current.epoch);
            self.apply_settings(config, Some(&token))?;
        }
        Ok(
            json!({"verified":true,"read_only_inspection":true,"installed":approval.is_some(),
            "eligible":eligible,"approval":if eligible && approval.is_none(){Some(expected)}else{None},
            "scope":enrollment,"revisions":current.spec.revisions(),"remote_revisions":inspected}),
        )
    }

    /// Always allow local withdrawal, including after expiry or revocation.
    pub(crate) fn withdraw_publisher(&self, project: &str) -> Result<Value> {
        let mut state = self.state.lock();
        let mut config = state.settings.clone();
        let a = config
            .projects
            .get_mut(project)
            .context("no local project authorization")?;
        ensure!(
            a.publication.take().is_some(),
            "no local publisher authorization"
        );
        a.publication_epoch = None;
        self.db.set_local("settings", &config)?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        state.settings = config;
        for j in state
            .jobs
            .values()
            .filter(|j| j.project == project && matches!(j.op, Operation::Publish { .. }))
        {
            j.token.cancel();
        }
        drop(state);
        self.bump(project);
        Ok(json!({"project":project,"withdrawn":true,"credential_deleted":false}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_publisher_opt_in_never_survives_redesignation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let who = conflux_identity::Identity::generate();
        let db = Store::open(root.path().join("data"), who.clone())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = conflux_project::example()?.0;
        spec.publish = true;
        let p = db.create(spec.clone())?;
        let sign = |enabled| -> Result<()> {
            let state = db.view(&p)?.publisher_state(db.charter(&p)?.current());
            db.designate_publisher(&p, &state, who.id(), enabled)?;
            Ok(())
        };
        sign(true)?;
        let mut a = Assignment::new(spec);
        a.replicated_input = true;
        a.publication = Some(Enrollment {
            app_id: 2,
            installation_id: 3,
            project: p.clone(),
            node: who.id(),
            expires: now() + 600,
            repositories: Map::from([(
                "demo".into(),
                conflux_publisher::Protection {
                    remote: "local/demo".into(),
                    branch: "main".into(),
                    repository_id: 4,
                    visibility: conflux_publisher::Visibility::Private,
                    checks: Map::from([("test".into(), 5)]),
                },
            )]),
        });
        a.publication_epoch = Some(db.view(&p)?.epoch);
        let config = Settings {
            projects: Map::from([(p.clone(), a.clone())]),
            ..Default::default()
        };
        assert!(
            rt.configure(config.clone())
                .unwrap_err()
                .to_string()
                .contains("separately")
        );
        // Only the dedicated inspected enrollment route installs this grant.
        rt.apply_settings(config, None)?;
        let valid = || -> Result<bool> {
            Ok(
                rt.publication_info(&db.view(&p)?, db.charter(&p)?.current(), &rt.settings())["local_valid"]
                    == true,
            )
        };
        let route = |settings: Settings| -> Result<Value> {
            Ok(rt.publication_info(&db.view(&p)?, db.charter(&p)?.current(), &settings)["route"]["mode"].clone())
        };
        assert!(valid()?);
        let mut preview = rt.settings();
        preview.contribution.enabled = false;
        assert_eq!(route(preview.clone())?, "paused");
        preview.contribution.enabled = true;
        assert_eq!(route(preview.clone())?, "enrolled");
        preview.projects.get_mut(&p).unwrap().publication = None;
        assert_eq!(route(preview.clone())?, "grant");
        preview.projects.clear();
        assert_eq!(route(preview)?, "scope");
        sign(false)?;
        assert!(!valid()?);
        assert_eq!(route(rt.settings())?, "policy");
        sign(true)?;
        assert!(!valid()?);
        assert_eq!(route(rt.settings())?, "grant");
        let mut forged = rt.settings();
        forged.projects.get_mut(&p).unwrap().publication_epoch = Some(db.view(&p)?.epoch);
        assert!(rt.configure(forged).is_err());
        rt.withdraw_publisher(&p)?;
        let fresh = Runtime::new(db.clone(), root.path().into(), None)?;
        assert!(fresh.settings().projects[&p].publication.is_none());
        Ok(())
    }
}
