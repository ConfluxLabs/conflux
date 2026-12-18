//! Provider-side processes have no project checkout. Prompts contain only
//! context selected by the broker. Native tool requests are never executed.
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use conflux_core::{Id, now, valid_name};
pub use conflux_inference::{Completion, Prompt};
use conflux_inference::{Worker, WorkerConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::Mutex,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

mod claude;
mod schema;
mod threads;
/// Closed, independently checked patterns for local structured output.
pub const SINGLE_LINE: &str = r"^[^\n\r]+$";
pub const UNNUMBERED_PROSE: &str = "^[^}0-9][^0-9]*$";
pub const UNNUMBERED_SENTENCE: &str = "^[^}.0-9][^0-9]*$";
mod discovery;
pub use discovery::{AvailableModel, Catalog};
mod codex;
mod cursor;
pub use codex::{CodexStatus, codex_login, codex_logout, codex_status};

/// A completed turn did not conform to its schema. This is distinct from
/// cancellation, authorization, protocol, resource and billing failures.
#[derive(Debug)]
pub struct InvalidOutput;
impl std::fmt::Display for InvalidOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("model returned invalid structured output")
    }
}
impl std::error::Error for InvalidOutput {}

fn structured(text: &str, schema: Option<&Value>) -> Result<Value> {
    let data: Value = serde_json::from_str(text).context(InvalidOutput)?;
    if let Some(shape) = schema {
        schema::validate(shape, &data).context(InvalidOutput)?;
    }
    Ok(data)
}

/// The operator must establish the external financial boundary through the
/// provider. A client-side request/step limit is never a billing guarantee.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Payment {
    Free,
    Included {
        account: Id,
        overages_disabled: bool,
        expires: u64,
    },
    HardCap {
        account: Id,
        non_reloading: bool,
        ceiling_micros: u64,
        expires: u64,
    },
}
impl Payment {
    pub fn account(&self) -> Option<&str> {
        match self {
            Self::Free => None,
            Self::Included { account, .. } | Self::HardCap { account, .. } => Some(account),
        }
    }
    pub fn validate(&self, kind: &str, at: u64) -> Result<()> {
        if let Some(account) = self.account() {
            ensure!(valid_name(account), "invalid account alias");
        }
        match self {
            Self::Free => ensure!(kind == "local", "remote requests need an allowance"),
            Self::Included {
                overages_disabled,
                expires,
                ..
            } => ensure!(
                matches!(kind, "codex" | "cursor") && *overages_disabled && *expires > at,
                "included-only access unavailable"
            ),
            Self::HardCap {
                non_reloading,
                ceiling_micros,
                expires,
                ..
            } => ensure!(
                matches!(kind, "claude" | "cursor")
                    && *non_reloading
                    && *ceiling_micros > 0
                    && *expires > at,
                "provider-enforced spending boundary unavailable"
            ),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Endpoint {
    Local { worker: WorkerConfig },
    Codex { executable: PathBuf, home: PathBuf },
    Claude,
    Cursor { node: PathBuf, adapter: PathBuf },
}
impl Endpoint {
    fn request_timeout(&self) -> Duration {
        match self {
            // Leave room to verify and load weights before the worker starts
            // its separate first-response and streaming timers.
            Self::Local { .. } => {
                conflux_inference::MAX_LOCAL_GENERATION + Duration::from_secs(240)
            }
            _ => Duration::from_secs(660),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::Codex { .. } => "codex",
            Self::Claude => "claude",
            Self::Cursor { .. } => "cursor",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub id: Id,
    pub endpoint: Endpoint,
    pub payment: Payment,
    pub model: String,
    pub family: String,
    pub context: u32,
    pub skills: BTreeSet<String>,
    pub projects: BTreeSet<Id>,
    #[serde(default)]
    pub disabled: bool,
}
impl Binding {
    pub fn weight_license(&self) -> Result<Option<conflux_core::ModelLicense>> {
        match &self.endpoint {
            Endpoint::Local { worker } => Ok(Some(conflux_core::ModelLicense::parse(
                &worker.model_spec()?.license,
            )?)),
            _ => Ok(None),
        }
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            valid_name(&self.id)
                && self.model.len() <= 160
                && !self.model.is_empty()
                && !self.model.chars().any(char::is_control)
                && !self.family.is_empty()
                && self.family.len() <= 100
                && (1024..=2_000_000).contains(&self.context),
            "invalid model binding"
        );
        ensure!(
            self.skills.iter().all(|s| valid_name(s))
                && self.projects.iter().all(|s| valid_name(s)),
            "invalid capabilities"
        );
        self.payment.validate(self.endpoint.kind(), now())?;
        if let Endpoint::Local { worker } = &self.endpoint {
            let m = worker.model_spec()?;
            ensure!(
                m.name == self.model && self.family == m.family && self.context <= m.context,
                "model identity does not match signed catalog"
            );
        }
        Ok(())
    }
    pub fn alias(&self) -> String {
        format!(
            "provider/{}/{}",
            self.endpoint.kind(),
            self.payment.account().unwrap_or("local")
        )
    }
}
pub type Stream = Arc<dyn Fn(Update) + Send + Sync>;
/// A decoded and re-encoded capture from a completed visual check. No
/// provider is given a filesystem path supplied by a project or a peer.
pub struct Screenshot {
    pub check: Id,
    pub png: Vec<u8>,
}
pub fn check_images(binding: &Binding, images: &[Screenshot]) -> Result<()> {
    if images.is_empty() {
        return Ok(());
    }
    ensure!(
        matches!(binding.endpoint, Endpoint::Claude | Endpoint::Codex { .. })
            && binding.skills.contains("review")
            && binding.skills.contains("visual"),
        "visual input not authorized for this model"
    );
    ensure!(
        images.len() <= 8
            && images.iter().all(|img| valid_name(&img.check)
                && img.png.starts_with(b"\x89PNG\r\n\x1a\n")
                && img.png.len() <= 5_000_000)
            && images.iter().map(|img| img.png.len()).sum::<usize>() <= 16 * 1024 * 1024,
        "visual request exceeds review limits"
    );
    Ok(())
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Update {
    Dispatched,
    LocalWorker {
        process_id: u32,
        load_ms: u64,
    },
    Available {
        available: bool,
    },
    Text {
        delta: String,
    },
    /// Cumulative for this request. Replace the previous reading, even if the
    /// final receipt repeats the last streamed totals.
    Usage {
        input: u64,
        output: u64,
    },
    Limits {
        status: CodexStatus,
    },
    Tool {
        name: String,
        arguments: Value,
    },
}
/// A second admission check applies to the provider's own quota windows.
/// Account reservations remain mandatory even when percentages are known.
#[derive(Clone, Copy, Debug)]
pub struct WindowPolicy {
    pub reserve: u8,
    pub emergency: u8,
    pub urgent: bool,
}
impl Default for WindowPolicy {
    fn default() -> Self {
        Self {
            reserve: 20,
            emergency: 5,
            urgent: false,
        }
    }
}
pub fn discard() -> Stream {
    Arc::new(|_| {})
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn binding(&self) -> &Binding;
    async fn discover(&self) -> Result<Catalog> {
        let b = self.binding();
        b.endpoint
            .discover(b.payment.account().unwrap_or("local"))
            .await
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion>;
    async fn inspect(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: Stream,
        _policy: WindowPolicy,
    ) -> Result<Completion> {
        ensure!(
            images.is_empty(),
            "this provider cannot inspect rendered evidence"
        );
        self.generate(prompt, token, s).await
    }
    /// A per-job CPU share never increases the configured worker limit.
    async fn prepare_cpu(&self, _threads: u16) {}
    fn cpu_interrupted(&self) {}
    fn retry_threads(&self) -> Option<u16> {
        None
    }
    async fn unload(&self) {}
}

pub struct Adapter {
    binding: Binding,
    model: Mutex<Option<Worker>>,
    threads: std::sync::Mutex<threads::ThreadBudget>,
    cpu_share: AtomicU16,
}
impl Adapter {
    pub fn new(binding: Binding) -> Result<Self> {
        binding.check()?;
        Ok(Self {
            binding,
            model: Mutex::new(None),
            threads: Default::default(),
            cpu_share: AtomicU16::new(u16::MAX),
        })
    }
    fn launch_threads(&self, worker: &WorkerConfig) -> u16 {
        if worker.gpu {
            return worker.threads;
        }
        worker
            .threads
            .min(self.cpu_share.load(Ordering::Relaxed))
            .min(self.retry_threads().unwrap_or(worker.threads))
    }
    async fn request(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: &Stream,
        policy: WindowPolicy,
    ) -> Result<Completion> {
        let b = &self.binding;
        ensure!(!b.disabled, "provider disabled");
        b.check()?;
        check_images(b, images)?;
        ensure!(
            (1..=8192).contains(&prompt.max_tokens)
                && prompt.max_tokens < b.context
                && prompt.schema.is_some()
                && serde_json::to_vec(prompt)?.len() <= 1_040_000,
            "invalid generation bounds"
        );
        match &b.endpoint {
            Endpoint::Local { worker } => {
                let mut slot = self.model.lock().await;
                // If the future is cancelled in mid-frame, dropping the owned
                // worker prevents its reply leaking into a later request.
                let mut loaded = match slot.take() {
                    Some(w) => w,
                    None => {
                        let mut config = worker.clone();
                        config.threads = self.launch_threads(worker);
                        Worker::launch(&config, token).await?
                    }
                };
                s(Update::LocalWorker {
                    process_id: loaded.process_id().context("worker exited")?,
                    load_ms: loaded.load_ms,
                });
                let reply = loaded
                    .generate_stream(prompt, token, |part| {
                        s(Update::Text {
                            delta: part.to_owned(),
                        });
                    })
                    .await?;
                *slot = Some(loaded);
                Ok(reply)
            }
            Endpoint::Codex { executable, home } => {
                codex::generate(executable, home, &b.model, prompt, images, s, policy).await
            }
            Endpoint::Claude => claude::generate(b, prompt, images, s).await,
            Endpoint::Cursor { node, adapter } => {
                cursor::generate(node, adapter, b, prompt, s).await
            }
        }
    }
}
/// All providers share the cancellation boundary and validate the complete
/// response before reporting a tool request.
async fn complete_request(
    endpoint: &Endpoint,
    prompt: &Prompt,
    token: &CancellationToken,
    s: &Stream,
    request: impl std::future::Future<Output = Result<Completion>> + Send,
) -> Result<Completion> {
    let output = tokio::select! {
        biased;
        _=token.cancelled()=>bail!("provider request interrupted"),
        r=timeout(endpoint.request_timeout(),request)=>r.context("provider timed out")?,
    };
    s(Update::Available {
        available: output.is_ok(),
    });
    let reply = output?;
    // A malformed structured response still consumed provider resources.
    s(Update::Usage {
        input: reply.input,
        output: reply.output,
    });
    // One transport poll can deliver both the final delta and its receipt.
    // Account for that receipt, even if a cancellation arrived in the poll.
    ensure!(!token.is_cancelled(), "provider request interrupted");
    ensure!(reply.text.len() <= 1_048_576, "provider response too large");
    let data = structured(&reply.text, prompt.schema.as_ref())?;
    ensure!(!token.is_cancelled(), "provider request interrupted");
    if let Some(name) = data["tool"].as_str().filter(|name| !name.is_empty()) {
        s(Update::Tool {
            name: name.into(),
            arguments: data["arguments"].clone(),
        });
    }
    Ok(reply)
}

#[async_trait]
impl Provider for Adapter {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn prepare_cpu(&self, threads: u16) {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            let next = threads.max(1).min(worker.threads);
            let previous = self.cpu_share.swap(next, Ordering::Relaxed);
            // A warm worker cannot change its thread pool. Reuse a smaller
            // one, but retire an oversized one between jobs on this model.
            if next < previous.min(worker.threads) {
                self.unload().await;
            }
        }
    }
    fn cpu_interrupted(&self) {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            self.threads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .interrupt(
                    worker.threads.min(self.cpu_share.load(Ordering::Relaxed)),
                    Instant::now(),
                );
        }
    }
    fn retry_threads(&self) -> Option<u16> {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            let count = self
                .threads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .current(worker.threads, Instant::now());
            return (count < worker.threads).then_some(count);
        }
        None
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        s: Stream,
    ) -> Result<Completion> {
        self.inspect(prompt, &[], token, s, WindowPolicy::default())
            .await
    }
    async fn inspect(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: Stream,
        policy: WindowPolicy,
    ) -> Result<Completion> {
        complete_request(
            &self.binding.endpoint,
            prompt,
            token,
            &s,
            self.request(prompt, images, token, &s, policy),
        )
        .await
    }
    async fn unload(&self) {
        if let Some(mut m) = self.model.lock().await.take() {
            m.stop().await
        }
    }
}

async fn send(child: &mut Child, data: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(data)?;
    ensure!(line.len() <= 1_048_576, "oversized request");
    line.push(b'\n');
    child
        .stdin
        .as_mut()
        .context("provider closed")?
        .write_all(&line)
        .await?;
    use zeroize::Zeroize;
    line.zeroize();
    Ok(())
}
async fn recv(input: &mut BufReader<tokio::process::ChildStdout>) -> Result<Value> {
    let mut data = vec![];
    input.take(2_097_153).read_until(b'\n', &mut data).await?;
    ensure!(
        data.len() <= 2_097_152 && data.last() == Some(&b'\n'),
        "provider disconnected or exceeded frame limit"
    );
    serde_json::from_slice(&data).context("invalid provider protocol")
}
fn stdio<'a>(cmd: &'a mut Command, empty: &Path) -> &'a mut Command {
    cmd.env_clear()
        .env("HOME", empty)
        .env("TMPDIR", empty)
        .env("XDG_CONFIG_HOME", empty)
        .env("XDG_CACHE_HOME", empty)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(empty)
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_cpu_share_only_restricts_new_loads_and_respects_existing_backoff() -> Result<()> {
        let model = conflux_inference::catalog()?.remove(0);
        for gpu in [false, true] {
            let worker = WorkerConfig {
                model: model.name.clone(),
                threads: 4,
                gpu,
                imported: None,
                executable: "/worker".into(),
                weights: "/weights".into(),
            };
            let adapter = Adapter::new(Binding {
                id: "fixture".into(),
                endpoint: Endpoint::Local {
                    worker: worker.clone(),
                },
                payment: Payment::Free,
                model: model.name.clone(),
                family: model.family.clone(),
                context: model.context,
                skills: BTreeSet::new(),
                projects: BTreeSet::new(),
                disabled: false,
            })?;
            assert_eq!(adapter.launch_threads(&worker), 4);
            adapter.prepare_cpu(2).await;
            assert_eq!(adapter.launch_threads(&worker), if gpu { 4 } else { 2 });
            assert_eq!(adapter.retry_threads(), None);
            adapter.prepare_cpu(16).await;
            assert_eq!(adapter.launch_threads(&worker), 4);
            adapter.prepare_cpu(2).await;
            adapter.cpu_interrupted();
            adapter.prepare_cpu(16).await;
            assert_eq!(adapter.launch_threads(&worker), if gpu { 4 } else { 1 });
            assert_eq!(adapter.retry_threads(), if gpu { None } else { Some(1) });
        }
        Ok(())
    }

    #[test]
    fn extended_stream_window_applies_only_to_local_workers() {
        for hosted in [
            Endpoint::Claude,
            Endpoint::Codex {
                executable: "test".into(),
                home: "test".into(),
            },
            Endpoint::Cursor {
                node: "test".into(),
                adapter: "test".into(),
            },
        ] {
            assert_eq!(hosted.request_timeout(), Duration::from_secs(660));
        }
        let local = Endpoint::Local {
            worker: WorkerConfig {
                model: "test".into(),
                threads: 1,
                gpu: false,
                imported: None,
                executable: "test".into(),
                weights: "test".into(),
            },
        };
        assert_eq!(local.request_timeout(), Duration::from_secs(1140));
    }

    #[test]
    fn malformed_completions_can_be_distinguished_from_transport_failures() {
        let schema = json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false});
        for text in [r#"{"ok":"#, r#"{"ok":1}"#, r#"{}"#] {
            assert!(
                structured(text, Some(&schema))
                    .unwrap_err()
                    .is::<InvalidOutput>()
            );
        }
        assert!(structured(r#"{"ok":true}"#, Some(&schema)).is_ok());
        assert!(!anyhow::anyhow!("provider stopped").is::<InvalidOutput>());
    }
    #[test]
    fn unknown_accounts_and_overages_remain_disabled() {
        assert!(Payment::Free.validate("cursor", 0).is_err());
        let mode = Payment::Included {
            account: "a".into(),
            expires: 50,
            overages_disabled: true,
        };
        assert!(mode.validate("codex", 1).is_ok());
        assert!(mode.validate("claude", 1).is_err());
        assert!(mode.validate("codex", 50).is_err());
        let mode = Payment::HardCap {
            account: "a".into(),
            ceiling_micros: 200,
            non_reloading: false,
            expires: 9,
        };
        assert!(mode.validate("claude", 0).is_err());
    }
}
