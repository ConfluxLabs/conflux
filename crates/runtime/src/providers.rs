//! Owner-only account setup. The desktop can select a model or catalog and
//! narrow project roles. A metered budget is established separately through
//! the private CLI, and never inferred from a token estimate or provider label.
use super::*;
use conflux_providers::{Binding, Catalog, Endpoint, Payment};
use conflux_store::Allowance;

mod catalog;
pub(crate) mod usage;
use std::collections::BTreeSet;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub provider: String,
    pub account: Id,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ProviderSetup {
    pub source: Source,
    /// Exactly one of a single model or the reviewed catalog fingerprint.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub approved_catalog: Option<Id>,
    pub skills: BTreeSet<String>,
    #[serde(default)]
    pub included_limit: u64,
    #[serde(default)]
    pub overages_disabled: bool,
    pub approved_spec: Id,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Authorization {
    provider: String,
    pub payment: Payment,
}

fn executable(paths: &[&str]) -> Result<PathBuf> {
    paths
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .context("required provider software is not installed")
}
fn family(provider: &str, model: &str) -> String {
    let name = model.to_ascii_lowercase();
    if provider == "codex" || name.starts_with("gpt-") || name.starts_with("openai/") {
        "GPT".into()
    } else if provider == "claude" || name.starts_with("claude-") || name.starts_with("anthropic/")
    {
        "Claude".into()
    } else if name.starts_with("gemini-") {
        "Gemini".into()
    } else if name.starts_with("grok-") {
        "Grok".into()
    } else {
        "Cursor".into()
    }
}
impl Source {
    fn check(&self) -> Result<()> {
        ensure!(
            valid_name(&self.account)
                && matches!(self.provider.as_str(), "codex" | "claude" | "cursor"),
            "invalid provider or account alias"
        );
        ensure!(
            (self.provider == "codex") == (self.account == "codex-included"),
            "the codex-included account is dedicated to Codex on this device"
        );
        Ok(())
    }
    fn key(&self) -> String {
        format!("account-authorization/{}", self.account)
    }
}
struct LoginGuard<'a>(&'a Mutex<Option<CancellationToken>>);
impl Drop for LoginGuard<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.0.lock().take() {
            token.cancel();
        }
    }
}
impl Runtime {
    fn codex_endpoint(&self) -> Result<Endpoint> {
        let binary=executable(&["/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            "/Applications/Codex.app/Contents/Resources/codex","/opt/homebrew/bin/codex","/usr/local/bin/codex","/usr/bin/codex"])
            .context("install Codex CLI or ChatGPT with Codex support on this device")?;
        let home = self.home.join("codex-login");
        if !home.try_exists()? {
            std::fs::DirBuilder::new().mode(0o700).create(&home)?;
        }
        let info = home.symlink_metadata()?;
        ensure!(
            info.is_dir() && info.mode() & 0o077 == 0 && info.uid() == unsafe { libc::geteuid() },
            "Codex login directory must be private"
        );
        Ok(Endpoint::Codex {
            executable: binary,
            home,
        })
    }
    fn endpoint(&self, source: &Source) -> Result<Endpoint> {
        source.check()?;
        match source.provider.as_str() {
            "codex" => self.codex_endpoint(),
            "claude" => Ok(Endpoint::Claude),
            "cursor" => {
                let node = executable(&[
                    "/usr/bin/node",
                    "/opt/homebrew/bin/node",
                    "/usr/local/bin/node",
                    "/Applications/ChatGPT.app/Contents/Resources/node",
                ])?;
                let adapter = self.home.join("adapters/cursor");
                ensure!(
                    adapter.join("dist/main.js").is_file() && !adapter.is_symlink(),
                    "install the versioned Cursor adapter for this account first"
                );
                Ok(Endpoint::Cursor { node, adapter })
            }
            _ => bail!("unknown provider"),
        }
    }
    pub(crate) async fn change_login(&self, logout: bool) -> Result<()> {
        let Endpoint::Codex { executable, home } = self.codex_endpoint()? else {
            unreachable!()
        };
        let cancel = self.stop.child_token();
        {
            let mut active = self.sign_in.lock();
            ensure!(active.is_none(), "a Codex sign-in is already pending");
            let mut state = self.state.lock();
            ensure!(
                !state
                    .settings
                    .bindings
                    .values()
                    .any(|b| b.endpoint.kind() == "codex")
                    && !state
                        .jobs
                        .values()
                        .any(|j| j
                            .provider
                            .as_ref()
                            .is_some_and(|p| p.binding().endpoint.kind() == "codex")),
                "Detach Codex models from all projects on this device before changing the signed-in account"
            );
            state.configuration.cancel();
            state.configuration = CancellationToken::new();
            *active = Some(cancel.clone());
        }
        let _guard = LoginGuard(&self.sign_in);
        // A new login needs its own consent. Settled usage and unresolved holds stay put.
        self.db
            .remove_local("account-authorization/codex-included")?;
        self.db.remove_local("limits/account/codex-included")?;
        if logout {
            conflux_providers::codex_logout(&executable, &home).await
        } else {
            conflux_providers::codex_login(&executable, &home, &cancel).await
        }
    }
    pub(crate) fn cancel_login(&self) {
        if let Some(active) = self.sign_in.lock().as_ref() {
            active.cancel();
        }
    }
    fn previous(&self, s: &Source) -> Result<Option<Payment>> {
        s.check()?;
        if let Some(b) = self
            .settings()
            .bindings
            .values()
            .find(|b| b.payment.account() == Some(&s.account))
        {
            ensure!(
                b.endpoint.kind() == s.provider,
                "this account alias already belongs to another provider"
            );
            return Ok(Some(b.payment.clone()));
        }
        if let Some(entry) = self.db.local::<Authorization>(&s.key())? {
            ensure!(
                entry.provider == s.provider,
                "this account alias already belongs to another provider"
            );
            return Ok(Some(entry.payment));
        }
        Ok(None)
    }

    pub(crate) fn authorize(
        &self,
        s: Source,
        payment: Payment,
        allowance: Allowance,
    ) -> Result<()> {
        s.check()?;
        ensure!(
            payment.account() == Some(&s.account),
            "mismatched provider account"
        );
        payment.validate(&s.provider, now())?;
        ensure!(
            allowance.capacity > 0
                && allowance.start <= now()
                && allowance.reset.is_none_or(|r| r > now()),
            "provide an active allowance"
        );
        match payment {
            Payment::HardCap { ceiling_micros, .. } => ensure!(
                allowance.cap_micros >= ceiling_micros,
                "provider ceiling exceeds the owner's spending limit"
            ),
            Payment::Included { .. } => ensure!(
                allowance.cap_micros == 0,
                "included tasks may not carry a monetary budget"
            ),
            Payment::Free => bail!("remote accounts cannot be free"),
        }
        let (mut config, rev) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        self.previous(&s)?;
        for binding in config
            .bindings
            .values_mut()
            .filter(|b| b.payment.account() == Some(&s.account))
        {
            ensure!(
                binding.endpoint.kind() == s.provider,
                "account alias collision"
            );
            binding.payment = payment.clone();
        }
        let authorization = Authorization {
            provider: s.provider,
            payment,
        };
        self.apply_account(config, Some(&rev), Some((authorization, allowance)))
    }

    pub(crate) async fn provider_models(&self, s: &Source) -> Result<Value> {
        let endpoint = self.endpoint(s)?;
        let rev = self.state.lock().configuration.child_token();
        ensure!(
            s.provider != "codex" || self.sign_in.lock().is_none(),
            "finish changing your Codex account first"
        );
        let terms = self.previous(s)?;
        let catalog = tokio::select! {
            _=rev.cancelled()=>bail!("provider settings changed during discovery"),
            result=endpoint.discover(&s.account)=>result?,
        };
        // A slow response must not restore a session's private readings after
        // the owner changed logins, updated settings or withdrew the grant.
        let state = self.state.lock();
        ensure!(!rev.is_cancelled(), "refresh the provider list");
        let allowance = self.db.allowance(&s.account)?;
        let offer = catalog::Offer::new(&state.settings, s, &catalog)?;
        let introductions = offer.introductions(&self.db, s)?;
        if let Some(status) = &catalog.limits {
            self.observe_limits(&s.account, status)?;
        }
        Ok(
            json!({"catalog":catalog,"offer":offer,"introductions":introductions,"authorized":terms.as_ref().is_some_and(|p|p.validate(&s.provider,now()).is_ok()),
            "payment":terms,"allowance":allowance,"routine_calls":allowance.available(now(),false).units}),
        )
    }
    pub(crate) async fn setup_provider(&self, project: &str, opts: ProviderSetup) -> Result<()> {
        let source = &opts.source;
        let endpoint = self.endpoint(source)?;
        let view = self.db.view(project)?;
        let grant = self.db.charter(project)?;
        let owner = grant
            .current()
            .execution_grant(&self.db.identity().id(), now())?;
        ensure!(
            view.spec.allowed_providers.contains(&source.provider)
                && digest(&view.spec) == opts.approved_spec,
            "approve this provider in the current project specification first"
        );
        let (mut config, rev) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        ensure!(
            source.provider != "codex" || self.sign_in.lock().is_none(),
            "finish changing your Codex account first"
        );
        let catalog = tokio::select! {
            _=rev.cancelled()=>bail!("setup interrupted"),
            result=endpoint.discover(&source.account)=>result?,
        };
        let known = self.previous(source)?;
        let renewing = known
            .as_ref()
            .is_none_or(|p| p.validate(&source.provider, now()).is_err());
        let payment =
            if let Some(terms) = known.filter(|p| p.validate(&source.provider, now()).is_ok()) {
                terms
            } else {
                ensure!(
                    source.provider == "codex"
                        && opts.overages_disabled
                        && (1..=10_000).contains(&opts.included_limit),
                    "authorize an account and set an allowance on this device first"
                );
                Payment::Included {
                    account: source.account.clone(),
                    overages_disabled: true,
                    expires: now() + 86400,
                }
            };
        if renewing {
            // The account window is shared by all Codex models on this device.
            for binding in config
                .bindings
                .values_mut()
                .filter(|b| b.payment.account() == Some(&source.account))
            {
                binding.payment = payment.clone();
            }
        }
        if let Some(status) = &catalog.limits {
            let _state = self.state.lock();
            ensure!(
                !rev.is_cancelled(),
                "provider settings changed during setup"
            );
            self.observe_limits(&source.account, status)?;
        }
        if config.vm.is_none() {
            let vm = self.bundled_vm(&config.guest_defaults)?;
            std::fs::create_dir_all(&vm.scratch)?;
            config.vm = Some(vm);
        }
        let unassigned = !config.projects.contains_key(project);
        if unassigned && view.spec.repos.is_empty() {
            config
                .projects
                .insert(project.into(), Assignment::new(view.spec.clone()));
        }
        Self::grant_selection(
            &mut config,
            &view,
            owner.trusted,
            endpoint,
            &catalog,
            payment.clone(),
            &opts,
        )?;
        ensure!(
            !rev.is_cancelled() && digest(&self.db.view(project)?.spec) == opts.approved_spec,
            "project or local permissions changed"
        );
        let update = if source.provider == "codex" && renewing {
            let allowance = Allowance {
                capacity: opts.included_limit,
                start: now(),
                reset: Some(match payment {
                    Payment::Included { expires, .. } => expires,
                    _ => unreachable!(),
                }),
                ..Default::default()
            };
            Some((
                Authorization {
                    provider: source.provider.clone(),
                    payment,
                },
                allowance,
            ))
        } else {
            None
        };
        self.apply_account(config, Some(&rev), update)
    }
    fn grant_provider(
        config: &mut Settings,
        v: &View,
        trusted: bool,
        endpoint: Endpoint,
        catalog: &Catalog,
        payment: Payment,
        opts: &ProviderSetup,
    ) -> Result<()> {
        let p = &v.project;
        let source = &opts.source;
        source.check()?;
        payment.validate(&source.provider, now())?;
        ensure!(
            catalog.provider == source.provider
                && endpoint.kind() == source.provider
                && payment.account() == Some(&source.account)
                && v.spec.allowed_providers.contains(&source.provider),
            "provider mismatch"
        );
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == opts.model)
            .context("requested model is not in the provider catalog")?;
        ensure!(
            source.provider != "codex" || catalog.limits.as_ref().is_some_and(|s| s.included),
            "Codex included usage is currently unavailable"
        );
        ensure!(
            !opts.skills.is_empty()
                && opts.skills.iter().all(|s| matches!(
                    s.as_str(),
                    "classify" | "plan" | "implement" | "review" | "visual" | "assist"
                )),
            "select one or more supported roles"
        );
        ensure!(
            !opts.skills.contains("review") || trusted,
            "independent review requires a trusted peer"
        );
        ensure!(
            !opts.skills.contains("visual")
                || (model.images && source.provider != "cursor" && opts.skills.contains("review")),
            "model cannot perform visual review"
        );
        let a = config
            .projects
            .get(p)
            .context("enroll local checkouts or an approved snapshot first")?;
        ensure!(
            a.covers(v),
            "review changed project access before assigning a model"
        );
        if opts.skills.contains("implement") || opts.skills.contains("review") {
            ensure!(
                config.vm.as_ref().is_some_and(|vm| vm.compatible(&v.spec))
                    && (!a.replicated_input || v.spec.git_metadata.is_empty()),
                "project environment unavailable"
            );
        }
        let key = config
            .bindings
            .values()
            .find(|b| b.model == opts.model && b.endpoint.kind() == source.provider)
            .map(|b| b.id.clone())
            .unwrap_or_else(|| format!("{}-{}", source.provider, &digest(&opts.model)[..16]));
        let record = config
            .bindings
            .entry(key.clone())
            .or_insert_with(|| Binding {
                id: key.clone(),
                model: model.id.clone(),
                family: family(&source.provider, &model.id),
                context: model.context,
                endpoint,
                skills: BTreeSet::new(),
                projects: BTreeSet::new(),
                payment: payment.clone(),
                disabled: false,
            });
        ensure!(
            !record.disabled
                && record.endpoint.kind() == source.provider
                && record.model == opts.model
                && record.payment == payment,
            "existing model uses different credentials or is disabled"
        );
        record.context = record.context.min(model.context);
        for other in &record.projects {
            if let Some(a) = config.projects.get_mut(other) {
                a.grants
                    .entry(key.clone())
                    .or_insert_with(|| record.skills.clone());
            }
        }
        record.skills.extend(opts.skills.iter().cloned());
        record.projects.insert(p.clone());
        config
            .projects
            .get_mut(p)
            .unwrap()
            .grants
            .insert(key, opts.skills.clone());
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn account_status(&self, account: &str) -> Result<Value> {
        ensure!(valid_name(account), "invalid account alias");
        let state = self.state.lock();
        let authorization = self
            .db
            .local::<Authorization>(&format!("account-authorization/{account}"))?;
        let allowance = self.db.allowance(account)?;
        let usage = self.db.account_usage(account)?;
        let summary = self.account_summary(account, &allowance, usage.tokens)?;
        let active: Vec<_> = allowance
            .outstanding
            .keys()
            .filter(|id| state.inflight.contains(*id))
            .collect();
        let models:Vec<_>=state.settings.bindings.values().filter(|b|b.payment.account()==Some(account))
            .map(|b|json!({"id":b.id,"provider":b.endpoint.kind(),"model":b.model,"payment":b.payment})).collect();
        Ok(
            json!({"account":account,"authorization":authorization,"models":models,
            "remaining":allowance.available(now(),false),"urgent":allowance.available(now(),true),
            "allowance":allowance,"in_flight":active,"usage":summary,"model_usage":usage.models}),
        )
    }
    pub(crate) fn settle_account(
        &self,
        account: &str,
        reservation: &str,
        actual: &conflux_store::Exposure,
    ) -> Result<()> {
        let state = self.state.lock();
        ensure!(
            !state.inflight.contains(reservation),
            "cannot settle an active invocation"
        );
        self.db.settle(account, reservation, actual)?;
        drop(state);
        self.bump("");
        Ok(())
    }
    pub(crate) fn withdraw_account(&self, account: &str) -> Result<()> {
        ensure!(valid_name(account), "invalid account alias");
        let mut state = self.state.lock();
        let mut config = state.settings.clone();
        let mut removed = BTreeSet::new();
        let mut affected = vec![];
        let node = self.db.identity().id();
        config.bindings.retain(|key, b| {
            if b.payment.account() != Some(account) {
                return true;
            }
            removed.insert(key.clone());
            for project in &b.projects {
                affected.push((project.clone(), workflow::identity(&node, b)));
            }
            false
        });
        for assignment in config.projects.values_mut() {
            assignment.grants.retain(|id, _| !removed.contains(id));
        }
        self.db.withdraw_account(account, &config)?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        for job in state.jobs.values() {
            if job.binding_id().is_some_and(|id| removed.contains(id)) {
                job.token.cancel()
            }
        }
        for id in removed {
            state.adapters.remove(&id);
            state.available.remove(&id);
        }
        state.settings = config;
        drop(state);
        for (project, id) in affected {
            if let Ok(view) = self.db.view(&project)
                && let Some(mut agent) = view.agents.get(&id).cloned()
            {
                agent.capabilities.clear();
                let _ = self.event(&project, Action::Profile { agent });
            }
        }
        self.bump("");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conflux_identity::Identity;
    use conflux_providers::{AvailableModel, CodexStatus};
    fn capabilities() -> Catalog {
        Catalog {
            provider: "codex".into(),
            models: vec![AvailableModel {
                id: "model-v1".into(),
                images: false,
                context: 16384,
            }],
            limits: Some(CodexStatus {
                included: true,
                authenticated: true,
                ..Default::default()
            }),
        }
    }
    fn source() -> Source {
        Source {
            provider: "codex".into(),
            account: "codex-included".into(),
        }
    }
    fn payment() -> Payment {
        Payment::Included {
            account: "codex-included".into(),
            overages_disabled: true,
            expires: now() + 3600,
        }
    }
    fn endpoint() -> Endpoint {
        Endpoint::Codex {
            executable: "/usr/bin/example".into(),
            home: "/sample".into(),
        }
    }
    #[test]
    fn the_included_login_alias_cannot_be_reused_for_another_provider() -> Result<()> {
        let mut other = source();
        other.check()?;
        other.provider = "cursor".into();
        assert!(other.check().is_err());
        other.account = "cursor-team".into();
        other.check()?;
        other.provider = "codex".into();
        assert!(other.check().is_err());
        Ok(())
    }
    #[test]
    fn roles_are_limited_to_the_grant_and_model_capabilities() -> Result<()> {
        let mut v = View {
            project: "sample".into(),
            spec: ProjectSpec::observe("Pilot", "Check account boundaries"),
            ..Default::default()
        };
        let mut config = Settings::default();
        let mut options = ProviderSetup {
            source: source(),
            model: "model-v1".into(),
            approved_catalog: None,
            skills: ["assist".to_owned()].into(),
            included_limit: 0,
            overages_disabled: false,
            approved_spec: digest(&v.spec),
        };
        let apply = |s: &mut Settings, v: &View, opts: &ProviderSetup, models: &Catalog| {
            Runtime::grant_provider(s, v, false, endpoint(), models, payment(), opts)
        };
        assert!(apply(&mut config, &v, &options, &capabilities()).is_err());
        v.spec.allowed_providers.insert("codex".into());
        config
            .projects
            .insert(v.project.clone(), Assignment::new(v.spec.clone()));
        let mut absent = capabilities();
        absent.limits.as_mut().unwrap().included = false;
        assert!(apply(&mut config, &v, &options, &absent).is_err());
        options.skills = ["review".into()].into();
        assert!(apply(&mut config, &v, &options, &capabilities()).is_err());
        options.skills = ["review".into(), "visual".into()].into();
        assert!(
            Runtime::grant_provider(
                &mut config,
                &v,
                true,
                endpoint(),
                &capabilities(),
                payment(),
                &options
            )
            .is_err()
        );
        assert!(config.bindings.is_empty());
        options.skills = ["plan".into()].into();
        apply(&mut config, &v, &options, &capabilities())?;
        v.project = "other".into();
        config
            .projects
            .insert(v.project.clone(), Assignment::new(v.spec.clone()));
        options.skills = ["assist".into()].into();
        apply(&mut config, &v, &options, &capabilities())?;
        assert_eq!(config.bindings.len(), 1);
        let b = config.bindings.values().next().unwrap();
        assert_eq!(
            config.projects["sample"].scoped(b).skills,
            ["plan".into()].into()
        );
        assert_eq!(
            config.projects["other"].scoped(b).skills,
            ["assist".into()].into()
        );
        assert!(!config.contribution.enabled);
        Ok(())
    }
    #[tokio::test]
    async fn setup_denies_unbounded_and_project_inconsistent_routes() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("state.db"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), home.path().into(), None)?;
        let project = db.create(ProjectSpec::observe("Account", "Private contributions"))?;
        let source = Source {
            provider: "claude".into(),
            account: "studio".into(),
        };
        let settings = ProviderSetup {
            source: source.clone(),
            approved_catalog: None,
            model: "test".into(),
            skills: ["assist".into()].into(),
            included_limit: 0,
            overages_disabled: false,
            approved_spec: digest(&db.view(&project)?.spec),
        };
        let result = rt.setup_provider(&project, settings).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("project specification")
        );
        let budget = Allowance {
            capacity: 20,
            cap_micros: 100,
            ..Default::default()
        };
        let metered = |hard, cap| Payment::HardCap {
            account: "studio".into(),
            non_reloading: hard,
            ceiling_micros: cap,
            expires: now() + 3600,
        };
        assert!(
            rt.authorize(source.clone(), metered(false, 100), budget.clone())
                .is_err()
        );
        assert!(
            rt.authorize(source.clone(), metered(true, 101), budget.clone())
                .is_err()
        );
        assert!(
            rt.authorize(source.clone(), payment(), budget.clone())
                .is_err()
        );
        assert_eq!(db.allowance("studio")?, Allowance::default());
        rt.authorize(source.clone(), metered(true, 100), budget)?;
        assert_eq!(db.allowance("studio")?.cap_micros, 100);
        assert!(rt.previous(&source)?.is_some());
        assert!(rt.settings().bindings.is_empty());
        assert!(!rt.settings().contribution.enabled);
        Ok(())
    }
}
