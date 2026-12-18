//! Headless onboarding uses the same narrow intents and approval hashes as
//! the desktop. No credentials or invitation payloads are command arguments.
use super::*;
use anyhow::Context;
use conflux_core::{Device, Grant, Role, now, valid_hash};
use std::collections::{BTreeMap, BTreeSet};

#[derive(clap::Args)]
pub struct Invite {
    project: String,
    /// Independently confirmed signing ID of the recipient.
    #[arg(long)]
    recipient: String,
    /// Public device JSON, or '-' for stdin.
    #[arg(long, default_value = "-")]
    device: PathBuf,
    #[arg(long,default_value="contributor",value_parser=["contributor","executor","maintainer"])]
    role: String,
    /// Permit validation and independent reviews on this computer.
    #[arg(long)]
    trusted: bool,
    /// Days of membership from now. Set 0 explicitly for no expiry.
    #[arg(long)]
    days: u32,
    /// Invitation lifetime, independent of membership expiration.
    #[arg(long,default_value_t=24,value_parser=clap::value_parser!(u64).range(1..=168))]
    hours: u64,
}
impl Invite {
    pub fn request(self) -> Result<Value> {
        let device: Device = serde_json::from_value(read_json(&self.device)?)?;
        ensure!(
            device.id == self.recipient && valid_hash(&device.id),
            "recipient ID does not match the verified public identity"
        );
        let role = match self.role.as_str() {
            "executor" => Role::Executor,
            "maintainer" => Role::Maintainer,
            _ => Role::Contributor,
        };
        ensure!(
            role != Role::Contributor || !self.trusted,
            "contributor access cannot include a validation grant"
        );
        let expires = if self.days == 0 {
            0
        } else {
            now() + u64::from(self.days) * 86400
        };
        Ok(
            json!({"op":"invite","project":self.project,"grant":Grant{device,role,expires,trusted:self.trusted},"ttl":self.hours*3600}),
        )
    }
}

#[derive(clap::Args)]
pub struct Join {
    /// Independently confirmed project owner's full signing ID.
    #[arg(long)]
    owner: String,
    /// Private invitation JSON, or '-' for stdin.
    #[arg(long, default_value = "-")]
    invitation: PathBuf,
}
impl Join {
    pub fn request(self) -> Result<Value> {
        let mut envelope = read_json(&self.invitation)?;
        ensure!(
            valid_hash(&self.owner) && envelope["owner"] == self.owner,
            "owner ID does not match the independently verified owner"
        );
        ensure!(
            envelope["invite"].is_string()
                && (envelope["ticket"].is_null() || envelope["ticket"].is_string()),
            "expected a live project invitation"
        );
        envelope["op"] = json!("join");
        Ok(envelope)
    }
}

fn status(dir: &Path, project: &str) -> Result<Value> {
    let data = rpc(dir, &json!({"op":"status","project":project}))?;
    ensure!(
        data["view"]["project"] == project,
        "project not available on this device"
    );
    ensure!(
        data["view"]["spec"]["name"]
            .as_str()
            .is_some_and(|n| !n.is_empty()),
        "waiting for project metadata. Check peer connectivity"
    );
    Ok(data)
}

pub fn scope(dir: &Path, project: &str) -> Result<Value> {
    let d = status(dir, project)?;
    let device = d["device"]["id"].as_str().context("missing device ID")?;
    let bindings:Vec<_>=d["bindings"].as_array().context("missing local workers")?.iter()
        .filter(|b|b["projects"].as_array().is_some_and(|projects|projects.iter().any(|p|p==project)))
        .map(|b|json!({"id":b["id"],"model":b["model"],"roles":b["skills"],"disabled":b["disabled"]})).collect();
    Ok(
        json!({"project":project,"spec_hash":d["spec_hash"],"spec":d["view"]["spec"],
        "owner":d["policy"]["owner"],"membership":d["policy"]["grants"][device],
        "snapshot":d["view"]["snapshot"],"paused":d["view"]["paused"],"local_work_enabled":d["contribution"]["enabled"],
        "local_inference_blocked":d["blocked"],"enrolled":d["enrolled"],"validation":d["validation"],
        "idle_seconds":d["contribution"]["idle_seconds"],"headless":d["contribution"]["headless"],
        "slots":d["contribution"]["slots"],"provider_slots":d["contribution"]["provider_slots"],
        "automatic_guest_blocked":d["automatic_guest_blocked"],
        "architecture":d["health"]["arch"],"guest":d["resource_limits"]["guest"],"guest_tools":d["guest_tools"],
        "baseline_passed":d["baseline"]["passed"],"installed_models":d["installed"],"workers":bindings}),
    )
}

#[derive(clap::Args)]
pub struct Enroll {
    project: String,
    /// Exact spec_hash reviewed with 'scope'. A changed spec requires review again.
    #[arg(long)]
    spec: String,
    /// Repeat NAME=PATH for each approved repository on this computer.
    #[arg(long, value_name = "NAME=PATH", conflicts_with = "snapshot")]
    checkout: Vec<String>,
    /// Use the signed project snapshot in place of local Git inputs.
    #[arg(long)]
    snapshot: bool,
    /// Enable validation on a trusted node. Enables local contributions.
    #[arg(long)]
    validate: bool,
    /// Repeat MODEL=ROLE,ROLE to enroll specific local models and enable contributions.
    #[arg(long, value_name = "MODEL=ROLE,ROLE", conflicts_with = "team")]
    worker: Vec<String>,
    /// Use the routine local team. If installed and it fits, 4B plans document work.
    #[arg(long)]
    team: bool,
    /// One-time total transfer budget for selected missing weights, in MiB.
    #[arg(long, default_value_t = 0)]
    download_mib: u32,
    /// Allow local generation and automatic guest work during use across this node.
    #[arg(long)]
    while_active: bool,
    /// Require inactivity again across the node. Restores ten minutes if set to zero.
    #[arg(long, conflicts_with = "while_active")]
    wait_for_idle: bool,
    /// Use the installed accelerator backend with the selected models.
    #[arg(long)]
    gpu: bool,
}
impl Enroll {
    pub fn request(self, dir: &Path) -> Result<Value> {
        let state = status(dir, &self.project)?;
        ensure!(
            state["spec_hash"] == self.spec,
            "project changed or incorrect hash. Review scope again"
        );
        ensure!(
            !self.wait_for_idle || state["contribution"]["headless"] == false,
            "disable the device's headless override before requiring inactivity"
        );
        let spec: ProjectSpec = serde_json::from_value(state["view"]["spec"].clone())?;
        let docs = spec.repos.is_empty();
        let mut roots = BTreeMap::new();
        for item in self.checkout {
            let (name, path) = item.split_once('=').context("use --checkout NAME=PATH")?;
            ensure!(
                !path.is_empty() && spec.repos.iter().any(|r| r.name == name),
                "choose an approved repository and a local path"
            );
            let path = absolute(Path::new(path))?;
            ensure!(
                path.is_dir() && !path.is_symlink(),
                "checkout must be a directory"
            );
            ensure!(
                roots
                    .insert(name.to_owned(), path.canonicalize()?)
                    .is_none(),
                "duplicate checkout"
            );
        }
        ensure!(
            !self.snapshot || !docs,
            "a document project needs no snapshot"
        );
        if !self.snapshot {
            ensure!(
                roots.len() == spec.repos.len(),
                "supply all approved --checkout paths or select --snapshot"
            )
        }
        let mut request = json!({"op":"setup_environment","project":self.project,"approved_spec":self.spec,
            "roots":roots,"replicated":self.snapshot,"validation":self.validate});
        if !self.team && self.worker.is_empty() {
            ensure!(
                !self.gpu && self.download_mib == 0,
                "choose a worker or team before granting model permissions"
            );
            if self.while_active || self.wait_for_idle {
                ensure!(
                    self.validate,
                    "choose validation or a model before changing the node's idle policy"
                );
                request["while_active"] = json!(self.while_active);
            }
            return Ok(request);
        }
        let known: Vec<conflux_inference::Model> = if let Some(models) = state.get("catalog") {
            serde_json::from_value(models.clone()).context("Invalid local model catalog")?
        } else {
            catalog()?
        };
        let installed = state["installed"]
            .as_array()
            .context("cannot inspect installed models")?;
        let members = if self.team {
            let mut list = if docs {
                vec![
                    "qwen3-0.6b-q8=classify,draft",
                    "qwen2.5-coder-1.5b-q4=review",
                    "qwen3-1.7b-q8=review,assist",
                ]
            } else {
                vec![
                    "qwen3-0.6b-q8=classify",
                    "qwen2.5-coder-1.5b-q4=implement",
                    "qwen3-1.7b-q8=review,assist",
                    "qwen3-4b-q4=plan,review",
                ]
            };
            if docs
                && let Some(extra) = known.iter().find(|m| m.name == "qwen3-4b-q4")
                && installed.iter().any(|m| m == &extra.name)
                && let (Some(total), Some(guest), Some(reserve)) = (
                    state["health"]["total_mib"].as_u64(),
                    state["resource_limits"]["guest"]["memory_mib"].as_u64(),
                    state["contribution"]["min_free_mib"].as_u64(),
                )
                && total.saturating_sub(guest).saturating_sub(reserve) >= u64::from(extra.ram_mib)
            {
                list.push("qwen3-4b-q4=plan,review");
            }
            list.into_iter().map(str::to_owned).collect()
        } else {
            self.worker
        };
        let mut names = BTreeSet::new();
        let mut workers = vec![];
        let mut total = 0u64;
        for selection in members {
            let (name, roles) = selection
                .split_once('=')
                .context("use --worker MODEL=ROLE,ROLE")?;
            let model = known
                .iter()
                .find(|m| m.name == name)
                .context("model is absent from this node. Import the weights first.")?;
            ensure!(names.insert(name.to_owned()), "duplicate model selection");
            let roles: BTreeSet<_> = roles.split(',').collect();
            ensure!(
                roles.iter().all(|r| model.skills.iter().any(|s| s == r)),
                "unsupported role for {name}"
            );
            let quota = if installed.iter().any(|m| m == name) {
                0
            } else {
                ensure!(
                    !model.source.starts_with("ollama:"),
                    "Re-import {name} on this node before enrollment."
                );
                model.bytes.div_ceil(1048576)
            };
            total += quota;
            workers.push(json!({"model":name,"skills":roles,"gpu":self.gpu.then_some(true),"quota_mib":quota}));
        }
        ensure!(
            total <= u64::from(self.download_mib),
            "missing weights require a one-time allowance of {total} MiB. Review the catalog and --download-mib before enabling"
        );
        request["op"] = json!("setup_team");
        request["team"] = json!(workers);
        request["while_active"] = json!(self.while_active);
        Ok(request)
    }
}
