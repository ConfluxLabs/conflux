use super::*;

/// Only operational counters are allowed to leave the adapter. Account ids,
/// emails, plan balances and auth material are discarded.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodexStatus {
    pub authenticated: bool,
    pub included: bool,
    pub primary: Option<u64>,
    pub secondary: Option<u64>,
    pub resets_at: Option<u64>,
    #[serde(default)]
    pub secondary_resets_at: Option<u64>,
    #[serde(default)]
    pub primary_minutes: Option<u64>,
    #[serde(default)]
    pub secondary_minutes: Option<u64>,
}
impl CodexStatus {
    pub fn allows(&self, policy: WindowPolicy, at: u64) -> bool {
        if !self.included || policy.reserve > 100 || policy.emergency > policy.reserve {
            return false;
        }
        let permits = |used: u64, reset: Option<u64>, minutes: Option<u64>| {
            let emergency = u64::from(policy.emergency);
            let initial = u64::from(policy.reserve);
            let fraction = if policy.urgent {
                emergency
            } else if let (Some(reset), Some(mins)) = (reset, minutes)
                && reset > at
                && (1..=525600).contains(&mins)
            {
                let quarter = mins * 15;
                emergency + ((initial - emergency) * (reset - at).min(quarter)).div_ceil(quarter)
            } else {
                initial
            };
            used < 100 - fraction
        };
        self.primary
            .is_some_and(|p| permits(p, self.resets_at, self.primary_minutes))
            && self
                .secondary
                .is_none_or(|s| permits(s, self.secondary_resets_at, self.secondary_minutes))
    }
    fn read(account: &Value, limits: &Value) -> Self {
        let m = &limits["rateLimits"];
        let authenticated = account["account"]["type"] == "chatgpt";
        let primary = m["primary"]["usedPercent"].as_u64();
        let secondary = m["secondary"]["usedPercent"].as_u64();
        let included = authenticated
            && limits["ordinaryUsageAllowed"] == true
            && m["spendControlReached"] != true
            && m["rateLimitReachedType"].is_null()
            && m["credits"]["hasCredits"] != true
            && m["credits"]["unlimited"] != true
            && primary.is_some_and(|v| v < 100)
            && secondary.is_none_or(|v| v < 100);
        Self {
            authenticated,
            included,
            primary,
            secondary,
            resets_at: m["primary"]["resetsAt"].as_u64(),
            secondary_resets_at: m["secondary"]["resetsAt"].as_u64(),
            primary_minutes: m["primary"]["windowDurationMins"].as_u64(),
            secondary_minutes: m["secondary"]["windowDurationMins"].as_u64(),
        }
    }
}

struct Server {
    proc: Child,
    reader: BufReader<tokio::process::ChildStdout>,
    _dir: tempfile::TempDir,
    #[cfg(test)]
    interrupt_ack: Option<tokio::sync::oneshot::Sender<()>>,
}
impl Server {
    async fn spawn(exe: &Path, home: &Path) -> Result<Self> {
        Self::start(
            exe,
            home,
            #[cfg(test)]
            None,
        )
        .await
    }
    async fn start(exe: &Path, home: &Path, #[cfg(test)] fixture: Option<u16>) -> Result<Self> {
        ensure!(
            exe.is_absolute()
                && exe.is_file()
                && home.is_absolute()
                && home.is_dir()
                && !home.is_symlink(),
            "Codex requires a private, dedicated login directory"
        );
        // A dedicated credential-store namespace may contain server state but
        // must not inherit the operator's config, hooks, agents or MCP servers.
        for name in [
            "config.toml",
            "auth.json",
            "AGENTS.md",
            "AGENTS.override.md",
            "hooks.json",
            "plugins",
            "rules",
            "agents",
        ] {
            ensure!(
                !home.join(name).exists(),
                "remove customized Codex state from this dedicated keyring-only directory"
            );
        }
        // The App Server seeds skills/.system on its very first initialize,
        // even without authentication. Reject all user skill directories.
        let skills = home.join("skills");
        if skills.try_exists()? || skills.is_symlink() {
            ensure!(
                !skills.is_symlink() && skills.is_dir(),
                "invalid Codex skill directory"
            );
            for entry in skills.read_dir()? {
                let entry = entry?;
                ensure!(
                    entry.file_name() == ".system"
                        && entry.file_type()?.is_dir()
                        && entry.path().join(".codex-system-skills.marker").is_file(),
                    "custom Codex skills are disabled"
                );
            }
        }
        let dir = tempfile::tempdir()?;
        let mut cmd = Command::new(exe);
        stdio(&mut cmd, dir.path()).env("CODEX_HOME", home).args([
            "app-server",
            "--listen",
            "stdio://",
        ]);
        for flag in [
            "apps",
            "computer_use",
            "browser_use",
            "browser_use_external",
            "in_app_chat",
            "hooks",
            "plugins",
            "shell_tool",
            "shell_snapshot",
            "unified_exec",
            "multi_agent",
            "multi_agent_v2",
            "in_app_browser",
            "in_app_local_automation",
            "goals",
            "tool_suggest",
            "view_image",
            "image_generation",
            "remote_plugin",
            "skill_mcp_dependency_install",
            "sleep_tool",
            "daemon_auto_start",
            "mcp_connection_sharing",
        ] {
            cmd.args(["--disable", flag]);
        }
        for config in [
            r#"cli_auth_credentials_store="keyring""#,
            r#"approval_policy="never""#,
            r#"sandbox_mode="read-only""#,
            r#"web_search="disabled""#,
            "mcp_servers={}",
            "analytics.enabled=false",
            "features.skip_host_skill_discovery=true",
        ] {
            cmd.args(["-c", config]);
        }
        #[cfg(target_os = "linux")]
        for name in ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        #[cfg(test)]
        if let Some(port) = fixture {
            cmd.args(["-c","model_provider=\"conflux_fixture\"","-c",
                &format!(r#"model_providers.conflux_fixture={{name="Local offline fixture",base_url="http://127.0.0.1:{port}/v1",wire_api="responses",request_max_retries=0,stream_max_retries=0,requires_openai_auth=false}}"#)]);
        }
        let mut proc = cmd.spawn().context("Codex app server unavailable")?;
        let reader = BufReader::new(proc.stdout.take().unwrap());
        let mut server = Self {
            proc,
            reader,
            _dir: dir,
            #[cfg(test)]
            interrupt_ack: None,
        };
        server.call(1,"initialize",json!({"clientInfo":{"name":"conflux","title":"Conflux","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":false}})).await?;
        send(&mut server.proc, &json!({"method":"initialized"})).await?;
        Ok(server)
    }
    async fn next(&mut self) -> Result<Value> {
        let data = recv(&mut self.reader).await?;
        if data.get("method").is_some() && data.get("id").is_some() {
            send(&mut self.proc,&json!({"id":data["id"],"error":{"code":-32601,"message":"No native tools are authorized"}})).await?;
            bail!("Codex requested an unauthorized operation")
        }
        Ok(data)
    }
    async fn call(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        let mut request = json!({"id":id,"method":method});
        if !params.is_null() {
            request["params"] = params;
        }
        send(&mut self.proc, &request).await?;
        loop {
            let response = self.next().await?;
            if response["id"] == id {
                ensure!(response.get("error").is_none(), "Codex rejected {method}");
                return Ok(response["result"].clone());
            }
        }
    }
    async fn status(&mut self) -> Result<CodexStatus> {
        let account = self
            .call(2, "account/read", json!({"refreshToken":false}))
            .await?;
        if account["account"]["type"] != "chatgpt" {
            return Ok(CodexStatus::default());
        }
        let info = self.call(3, "account/rateLimits/read", Value::Null).await?;
        Ok(CodexStatus::read(&account, &info))
    }
}
pub async fn codex_status(exe: &Path, home: &Path) -> Result<CodexStatus> {
    timeout(Duration::from_secs(30), async {
        Server::spawn(exe, home).await?.status().await
    })
    .await?
}
fn advertised(page: &Value) -> Vec<AvailableModel> {
    page["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            if m["hidden"] == true {
                return None;
            }
            let modalities = m["inputModalities"].as_array()?;
            if !modalities.iter().any(|m| m == "text") {
                return None;
            }
            let name = m["model"].as_str()?;
            if matches!(name, "auto" | "default") {
                return None;
            }
            AvailableModel::new(
                name,
                modalities.iter().any(|m| m == "image"),
                m["contextWindow"].as_u64().unwrap_or(32768),
            )
        })
        .collect()
}
pub(super) async fn catalog(exe: &Path, home: &Path) -> Result<(Vec<AvailableModel>, CodexStatus)> {
    let mut server = Server::spawn(exe, home).await?;
    let status = server.status().await?;
    let mut models = vec![];
    if status.authenticated {
        let mut cursor = Value::Null;
        for id in 4..14 {
            let page = server
                .call(
                    id,
                    "model/list",
                    json!({"limit":100,"cursor":cursor,"includeHidden":false}),
                )
                .await?;
            models.extend(advertised(&page));
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
            ensure!(
                cursor.as_str().is_some_and(|s| s.len() <= 1024),
                "invalid model list cursor"
            );
        }
    }
    Ok((models, status))
}
fn login_url(value: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(value).context("invalid Codex sign-in address")?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && matches!(url.host_str(), Some("auth.openai.com" | "auth.chatgpt.com"))
            && url.path().starts_with("/oauth/")
            && url.fragment().is_none(),
        "unexpected Codex sign-in origin"
    );
    Ok(url)
}

/// Start only on an explicit local sign-in gesture. Let App Server handle
/// OAuth and the OS credential store. Neither a credential nor a sign-in
/// link is exposed to the webview, journal, project or model.
pub async fn codex_logout(exe: &Path, home: &Path) -> Result<()> {
    timeout(Duration::from_secs(30), async {
        let mut server = Server::spawn(exe, home).await?;
        server.call(2, "account/logout", Value::Null).await?;
        let account = server
            .call(3, "account/read", json!({"refreshToken":false}))
            .await?;
        ensure!(
            account.get("account").is_some_and(Value::is_null),
            "Codex still reports an active account"
        );
        Ok(())
    })
    .await?
}
pub async fn codex_login(exe: &Path, home: &Path, token: &CancellationToken) -> Result<()> {
    let mut server = timeout(Duration::from_secs(20), Server::spawn(exe, home)).await??;
    let login = timeout(
        Duration::from_secs(25),
        server.call(2, "account/login/start", json!({"type":"chatgpt"})),
    )
    .await??;
    ensure!(
        login["type"] == "chatgpt" && login["loginId"].is_string(),
        "invalid App Server login"
    );
    let url = login_url(login["authUrl"].as_str().context("missing sign-in URL")?)?;
    let executable = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "/usr/bin/xdg-open"
    };
    let mut command = Command::new(executable);
    command
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    ensure!(
        timeout(Duration::from_secs(15), command.status())
            .await??
            .success(),
        "could not open the sign-in page"
    );
    let result = tokio::select! {
        _=token.cancelled()=>None,
        value=timeout(Duration::from_secs(240),async{
            loop{
                let event=server.next().await?;
                if event["method"]=="account/login/completed" && event["params"]["loginId"]==login["loginId"]{
                    return Ok::<_,anyhow::Error>(event["params"]["success"]==true)
                }
            }
        })=>value.ok(),
    };
    if let Some(done) = result {
        ensure!(done?, "Codex sign-in did not complete");
        return Ok(());
    }
    let _ = timeout(
        Duration::from_secs(2),
        server.call(
            3,
            "account/login/cancel",
            json!({"loginId":login["loginId"]}),
        ),
    )
    .await;
    bail!("Codex sign-in was cancelled or timed out")
}
fn turn_input(path: &Path, prompt: &str, images: &[Screenshot]) -> Result<Value> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut input = vec![json!({"type":"text","text":prompt,"text_elements":[]})];
    for (index, image) in images.iter().enumerate() {
        let filename = path.join(format!("capture-{index}.png"));
        let mut file = std::fs::OpenOptions::new()
            .mode(0o600)
            .create_new(true)
            .write(true)
            .open(&filename)?;
        file.write_all(&image.png)?;
        input.push(json!({"type":"text","text":format!("Rendered check {}",image.check),"text_elements":[]}));
        input.push(json!({"type":"localImage","path":filename}));
    }
    Ok(Value::Array(input))
}
pub(super) async fn generate(
    exe: &Path,
    home: &Path,
    model: &str,
    p: &Prompt,
    images: &[Screenshot],
    s: &Stream,
    policy: WindowPolicy,
) -> Result<Completion> {
    let mut server = Server::spawn(exe, home).await?;
    let status = server.status().await?;
    s(Update::Limits {
        status: status.clone(),
    });
    ensure!(
        status.allows(policy, now()),
        "Codex included usage unavailable or reserved"
    );
    turn(server, model, p, images, s).await
}

// A dropped task (including superseded assignments and emergency stops)
// should interrupt the remote turn as well as reap the local child.
struct ActiveTurn {
    server: Option<Server>,
    thread: String,
    id: Option<String>,
}
impl ActiveTurn {
    async fn interrupt(mut server: Server, thread: String, mut id: Option<String>) -> Result<()> {
        // A disconnect can precede the acknowledgement of turn/start.
        while id.is_none() {
            let event = server.next().await?;
            ensure!(event.get("error").is_none(), "Codex turn failed");
            id = turn_id(&event, &thread);
            if event["method"] == "turn/completed" {
                return Ok(());
            }
        }
        server
            .call(6, "turn/interrupt", json!({"threadId":thread,"turnId":id}))
            .await?;
        #[cfg(test)]
        if let Some(tx) = server.interrupt_ack.take() {
            let _ = tx.send(());
        }
        Ok(())
    }
}
fn turn_id(event: &Value, thread: &str) -> Option<String> {
    let turn = if event["id"] == 5 {
        &event["result"]["turn"]
    } else if event["method"] == "turn/started" && event["params"]["threadId"] == thread {
        &event["params"]["turn"]
    } else {
        return None;
    };
    turn["id"].as_str().map(str::to_owned)
}
impl Drop for ActiveTurn {
    fn drop(&mut self) {
        if let Some(server) = self.server.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let thread = std::mem::take(&mut self.thread);
            let id = self.id.take();
            runtime.spawn(async move {
                // Kill-on-drop still bounds a broken or unresponsive protocol.
                let _ = timeout(
                    Duration::from_millis(1200),
                    Self::interrupt(server, thread, id),
                )
                .await;
            });
        }
    }
}
async fn turn(
    mut server: Server,
    model: &str,
    p: &Prompt,
    images: &[Screenshot],
    s: &Stream,
) -> Result<Completion> {
    let settings = json!({"model":model,"cwd":server._dir.path(),"ephemeral":true,"approvalPolicy":"never","sandbox":"read-only",
        "developerInstructions":p.system,"config":{"web_search":"disabled","features.shell_tool":false,"features.apps":false,"mcp_servers":{}}});
    let session = server.call(4, "thread/start", settings).await?;
    ensure!(
        session["approvalPolicy"] == "never"
            && session["sandbox"]["type"] == "readOnly"
            && session["sandbox"]["networkAccess"] == false
            && session["model"] == model,
        "Codex execution restrictions did not take effect"
    );
    let thread = session["thread"]["id"]
        .as_str()
        .context("invalid Codex thread")?;
    let start = Instant::now();
    let params = json!({"threadId":thread,"input":turn_input(server._dir.path(),&p.prompt,images)?,
        "outputSchema":p.schema,"approvalPolicy":"never","sandboxPolicy":{"type":"readOnly","networkAccess":false}});
    s(Update::Dispatched);
    send(
        &mut server.proc,
        &json!({"id":5,"method":"turn/start","params":params}),
    )
    .await?;
    let mut active = ActiveTurn {
        server: Some(server),
        thread: thread.into(),
        id: None,
    };
    let mut complete = String::new();
    let mut interim = String::new();
    let (mut input, mut output) = (0, 0);
    loop {
        let frame = active.server.as_mut().unwrap().next().await?;
        if active.id.is_none() {
            active.id = turn_id(&frame, thread);
        }
        ensure!(frame.get("error").is_none(), "Codex turn rejected");
        let data = &frame["params"];
        if data["threadId"] != thread {
            continue;
        }
        match frame["method"].as_str().unwrap_or_default() {
            "item/agentMessage/delta" => {
                let delta = data["delta"].as_str().unwrap_or_default().to_owned();
                ensure!(
                    interim.len() + delta.len() <= 1_048_576,
                    "oversized response"
                );
                interim.push_str(&delta);
                s(Update::Text { delta });
            }
            "item/started" | "item/completed" => {
                let item = &data["item"];
                match item["type"].as_str().unwrap_or_default() {
                    "agentMessage" => {
                        if let Some(text) = item["text"].as_str() {
                            complete = text.into()
                        }
                    }
                    "userMessage" | "reasoning" | "plan" | "contextCompaction" => {}
                    _ => bail!("unexpected native Codex action"),
                }
            }
            "thread/tokenUsage/updated" => {
                let total = &data["tokenUsage"]["total"];
                input = total["inputTokens"].as_u64().unwrap_or(0);
                output = total["outputTokens"].as_u64().unwrap_or(0);
            }
            "turn/completed" => {
                ensure!(
                    data["turn"]["id"]
                        .as_str()
                        .is_some_and(|id| Some(id) == active.id.as_deref()),
                    "unexpected Codex turn completion"
                );
                drop(active.server.take());
                ensure!(
                    data["turn"]["status"] == "completed",
                    "Codex turn incomplete"
                );
                return Ok(Completion {
                    text: if complete.is_empty() {
                        interim
                    } else {
                        complete
                    },
                    input,
                    output,
                    millis: start.elapsed().as_millis() as u64,
                    peak_mib: 0,
                });
            }
            "error" => bail!("Codex reported an error"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod local_test;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_visual_inputs_stay_in_a_private_ephemeral_directory() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let images = [Screenshot {
            check: "render".into(),
            png: b"pixels".to_vec(),
        }];
        let input = turn_input(dir.path(), "inspect", &images)?;
        assert_eq!(input[2]["type"], "localImage");
        let path = PathBuf::from(input[2]["path"].as_str().unwrap());
        assert_eq!(path.parent(), Some(dir.path()));
        assert_eq!(std::fs::read(&path)?, b"pixels");
        assert_eq!(path.metadata()?.permissions().mode() & 0o077, 0);
        assert!(turn_input(dir.path(), "again", &images).is_err());
        drop(dir);
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    fn protect_both_quota_windows_and_gradually_release_reserves() {
        let mut s = CodexStatus {
            authenticated: true,
            included: true,
            primary: Some(81),
            secondary: Some(30),
            ..Default::default()
        };
        let normal = WindowPolicy::default();
        let urgent = WindowPolicy {
            urgent: true,
            ..normal
        };
        assert!(!s.allows(normal, 100) && s.allows(urgent, 100));
        s.primary_minutes = Some(60);
        s.resets_at = Some(160);
        assert!(s.allows(normal, 100));
        s.secondary = Some(92);
        assert!(!s.allows(normal, 100) && s.allows(urgent, 100));
        s.secondary = Some(95);
        assert!(!s.allows(urgent, 100));
        s.included = false;
        assert!(!s.allows(urgent, 1000));
    }
    #[test]
    fn login_urls_and_models_are_constrained() {
        assert!(login_url("https://auth.openai.com/oauth/authorize?client_id=example").is_ok());
        for s in [
            "http://auth.openai.com/oauth/start",
            "https://auth.openai.com.example.org/oauth/start",
            "https://other@auth.openai.com/oauth/start",
            "file:///oauth/start",
            "https://auth.openai.com/foo",
        ] {
            assert!(login_url(s).is_err());
        }
        let list = advertised(&json!({"data":[
            {"model":"tool","hidden":true,"inputModalities":["text"]},
            {"model":"test-model","inputModalities":["text","image"]},
            {"model":"audio","inputModalities":["audio"]}
        ]}));
        assert_eq!(list.len(), 1);
        assert!(list[0].images);
    }
    #[test]
    fn fail_closed_for_unknown_limits_and_credits() {
        let acct = json!({"account":{"type":"chatgpt"}});
        let mut limits = json!({"rateLimits":{"primary":{"usedPercent":20}}});
        assert!(!CodexStatus::read(&acct, &limits).included);
        limits["ordinaryUsageAllowed"] = json!(true);
        assert!(CodexStatus::read(&acct, &limits).included);
        limits["rateLimits"]["credits"] = json!({"hasCredits":true});
        assert!(!CodexStatus::read(&acct, &limits).included);
    }
    #[tokio::test]
    #[ignore = "requires a local Codex App Server binary, no login or completed turns"]
    async fn initialize_an_empty_account() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = std::env::var("CONFLUX_CODEX")?;
        let status = codex_status(Path::new(&exe), dir.path()).await?;
        assert!(!status.authenticated && !status.included);
        let (models, limits) = catalog(Path::new(&exe), dir.path()).await?;
        assert!(models.is_empty() && !limits.included);
        std::fs::create_dir_all(dir.path().join("skills/user"))?;
        assert!(Server::spawn(Path::new(&exe), dir.path()).await.is_err());
        Ok(())
    }
}
