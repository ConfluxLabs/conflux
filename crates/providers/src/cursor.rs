use super::*;
use zeroize::Zeroize;

#[cfg(target_os = "macos")]
fn command(node: &Path, root: &Path, dir: &Path) -> Result<Command> {
    let profile = r#"
        (version 1)
        (deny default)
        (import "dyld-support.sb")
        (allow network-outbound sysctl-read file-read-metadata)
        (allow file-map-executable file-read* (literal (param "NODE"))
            (subpath (param "SDK")) (subpath "/System/Library") (subpath "/usr/lib")
            (subpath "/private/etc/ssl") (literal "/private/etc/resolv.conf")
            (literal "/private/etc/hosts") (literal "/dev/urandom") (literal "/dev/null"))
        (allow file-read* file-write* (subpath (param "WORK")))
        (allow process-exec (literal (param "NODE")))
        (allow mach-lookup (global-name "com.apple.SystemConfiguration.configd")
                           (global-name "com.apple.system.opendirectoryd.libinfo")
                           (global-name "com.apple.system.notification_center"))
        (allow signal (target self))
    "#;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.arg("-D")
        .arg(format!("NODE={}", node.display()))
        .arg("-D")
        .arg(format!("SDK={}", root.display()))
        .arg("-D")
        .arg(format!("WORK={}", dir.display()))
        .arg("-p")
        .arg(profile)
        .arg(node)
        .arg(root.join("dist/main.js"));
    Ok(cmd)
}
#[cfg(target_os = "linux")]
fn command(node: &Path, root: &Path, _dir: &Path) -> Result<Command> {
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args([
        "--unshare-all",
        "--share-net",
        "--new-session",
        "--die-with-parent",
        "--cap-drop",
        "ALL",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);
    for lib in [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/ssl/certs",
        "/etc/nsswitch.conf",
        "/etc/hosts",
        "/etc/resolv.conf",
    ] {
        if Path::new(lib).exists() {
            cmd.args(["--ro-bind", lib, lib]);
        }
    }
    cmd.arg("--ro-bind")
        .arg(root)
        .arg("/adapter")
        .arg("--ro-bind")
        .arg(node)
        .arg("/node")
        .args([
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--chdir",
            "/tmp",
            "--",
            "/node",
            "/adapter/dist/main.js",
        ]);
    Ok(cmd)
}
fn start(node: &Path, root: &Path, dir: &Path) -> Result<Command> {
    let root = root.canonicalize()?;
    ensure!(
        node.is_absolute()
            && node.is_file()
            && root.join("node_modules/@cursor/sdk").is_dir()
            && root.join("dist/main.js").is_file(),
        "missing Cursor adapter"
    );
    let mut cmd = command(&node.canonicalize()?, &root, &dir.canonicalize()?)?;
    stdio(&mut cmd, dir);
    Ok(cmd)
}
pub(super) async fn catalog(node: &Path, root: &Path, alias: &str) -> Result<Vec<AvailableModel>> {
    let dir = tempfile::tempdir()?;
    let mut process = start(node, root, dir.path())?.spawn()?;
    let key = conflux_identity::vault_get(alias)?;
    let mut body = json!({"operation":"models","key":&*key,"version":1});
    let result = send(&mut process, &body).await;
    if let Value::String(secret) = &mut body["key"] {
        secret.zeroize();
    }
    result?;
    let mut reader = BufReader::new(process.stdout.take().unwrap());
    let frame = recv(&mut reader).await?;
    ensure!(frame["version"] == 1, "Cursor model catalog unavailable");
    Ok(frame["models"]
        .as_array()
        .context("missing Cursor model list")?
        .iter()
        .filter_map(|v| {
            let id = v.as_str()?;
            if matches!(id.to_ascii_lowercase().as_str(), "auto" | "default") {
                return None;
            }
            AvailableModel::new(id, false, 16384)
        })
        .collect())
}
// The SDK has an asynchronous cancel API. Signal it via EOF on the
// dedicated authorization pipe and allow a short grace period for cleanup.
// If the SDK stalls, kill_on_drop still reaps the local subprocess.
struct ActiveRun(Option<(Child, tempfile::TempDir)>);
impl Drop for ActiveRun {
    fn drop(&mut self) {
        if let Some((mut process, dir)) = self.0.take() {
            drop(process.stdin.take());
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    let _ = timeout(Duration::from_millis(1200), process.wait()).await;
                    drop(process);
                    drop(dir);
                });
            }
        }
    }
}
pub(super) async fn generate(
    node: &Path,
    root: &Path,
    b: &Binding,
    p: &Prompt,
    s: &Stream,
) -> Result<Completion> {
    let dir = tempfile::tempdir()?;
    let mut process = start(node, root, dir.path())?.spawn()?;
    let key = conflux_identity::vault_get(&b.alias())?;
    let mut body = json!({"model":b.model,"prompt":p,"key":&*key,"version":1});
    s(Update::Dispatched);
    let result = send(&mut process, &body).await;
    if let Value::String(secret) = &mut body["key"] {
        secret.zeroize();
    }
    result?;
    let mut reader = BufReader::new(process.stdout.take().unwrap());
    let _run = ActiveRun(Some((process, dir)));
    let mut total = 0;
    loop {
        let frame = recv(&mut reader).await?;
        if let Some(delta) = frame["delta"].as_str() {
            total += delta.len();
            ensure!(total <= 1_048_576, "oversized response");
            s(Update::Text {
                delta: delta.to_owned(),
            });
        } else {
            ensure!(frame.get("error").is_none(), "Cursor run failed");
            return Ok(serde_json::from_value(frame)?);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires installed Cursor sidecar and Node, no login"]
    async fn probe_sdk_in_sandbox() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let node = std::env::var("CONFLUX_NODE")?;
        let root = std::env::var("CONFLUX_CURSOR")?;
        let result = start(Path::new(&node), Path::new(&root), tmp.path())?
            .arg("--probe")
            .stderr(Stdio::piped())
            .output()
            .await?;
        ensure!(
            result.status.success(),
            "SDK unavailable: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&result.stdout)?["version"],
            1
        );
        Ok(())
    }
}
