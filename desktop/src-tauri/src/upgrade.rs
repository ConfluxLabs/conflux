//! Opening a different bundle does not replace the daemon keeping the profile
//! open. Restart only on a deliberate request, with a second live status check.
use super::*;
use anyhow::{Context, Result, ensure};
use semver::Version;

const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn version(dir: &Path, snapshot: &Value) -> Result<String> {
    if let Some(v) = snapshot["release"].as_str() {
        return Ok(v.to_owned());
    }
    // The first preview reported its release only in the lightweight doctor.
    rpc(dir, &json!({"op":"doctor"}))?["version"]
        .as_str()
        .map(str::to_owned)
        .context("cannot identify the running Conflux release")
}

fn older(release: &str) -> bool {
    Version::parse(release).is_ok_and(|v| v < Version::parse(CURRENT).expect("package version"))
}

pub(super) fn annotate(dir: &Path, snapshot: &mut Value) -> Result<()> {
    let release = version(dir, snapshot)?;
    if release != CURRENT {
        snapshot["upgrade"] = json!({
            "running":release, "installed":CURRENT, "older":older(&release)
        });
    }
    Ok(())
}

fn allow(snapshot: &Value, device: &str, expected: &str, actual: &str, online: bool) -> Result<()> {
    ensure!(
        !device.is_empty()
            && snapshot["device"]["id"] == device
            && actual == expected
            && older(actual)
            && snapshot["network"] == online,
        "the running daemon or profile changed. Reconnect to check its status"
    );
    ensure!(
        snapshot["custom_network"] != true,
        "Restart this node with its existing network settings"
    );
    ensure!(
        snapshot["contribution"]["enabled"] == false
            && snapshot["jobs"].as_array().is_some_and(Vec::is_empty)
            && snapshot.get("installation").is_some_and(Value::is_null),
        "stop local work and wait for jobs and setup to finish first"
    );
    Ok(())
}

fn restart(device: String, expected: String, online: bool) -> Result<()> {
    let dir = home();
    let status = rpc(&dir, &json!({"op":"status"}))?;
    let actual = version(&dir, &status)?;
    allow(&status, &device, &expected, &actual, online)?;
    let exe = std::env::current_exe()?.with_file_name("confluxd");
    ensure!(
        exe.is_file() && !exe.is_symlink(),
        "install confluxd alongside Conflux"
    );
    let lock_path = dir.join("daemon.lock");
    ensure!(
        lock_path.symlink_metadata()?.is_file(),
        "expected a profile lock"
    );
    let lock = std::fs::File::open(lock_path)?;
    rpc(&dir, &json!({"op":"shutdown"}))?;
    for _ in 0..150 {
        std::thread::sleep(Duration::from_millis(100));
        if !dir.join("control.sock").try_exists()? {
            // The server removes the socket before draining its background
            // tasks. Wait for the real profile lock before launching another.
            if lock.try_lock().is_err() {
                continue;
            }
            lock.unlock()?;
            // The standard service and the GUI both use the same profile
            // lock. A separately managed daemon may restart on its own.
            connect_as(&dir, !online)?;
        }
        if let Ok(now) = rpc(&dir, &json!({"op":"status"}))
            && now["release"] == CURRENT
        {
            ensure!(
                now["device"]["id"] == device
                    && now["network"] == online
                    && now["contribution"]["enabled"] == false,
                "reconnected to a different configuration. Inspect the running service"
            );
            return Ok(());
        }
    }
    anyhow::bail!("cannot reconnect to the updated node. Check the service or reopen the dashboard")
}

#[tauri::command]
pub(super) async fn restart_paused_node(
    device: String,
    expected: String,
    online: bool,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        restart(device, expected, online).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_are_explicit_and_only_for_the_same_stopped_node() {
        let paused = json!({"device":{"id":"local"},"contribution":{"enabled":false},
            "network":false,"installation":null,"jobs":[]});
        let check = |state: &Value| allow(state, "local", "0.1.0", "0.1.0", false);
        assert!(check(&paused).is_ok());
        for (key, value) in [
            ("jobs", json!([{}])),
            ("installation", json!({"kind":"cargo"})),
            ("network", json!(true)),
            ("custom_network", json!(true)),
            ("device", json!({"id":"other"})),
            ("contribution", json!({"enabled":true})),
            ("jobs", Value::Null),
        ] {
            let mut changed = paused.clone();
            changed[key] = value;
            assert!(check(&changed).is_err());
        }
        assert!(allow(&paused, "local", "0.1.0", CURRENT, false).is_err());
        for value in [CURRENT, "99.0.0", "unknown"] {
            assert!(allow(&paused, "local", value, value, false).is_err());
        }
    }

    #[test]
    #[ignore = "set CONFLUX_OLD_DAEMON and CONFLUX_NEW_DAEMON to trusted binaries"]
    fn switch_between_preview_versions() -> Result<()> {
        // Launch the production connector beside the new binary. Never change
        // this test runner's environment or open the interactive user's home.
        if std::env::var_os("CONFLUX_UPGRADE_PROBE").is_none() {
            let scratch = tempfile::tempdir()?;
            let root = scratch.path().canonicalize()?;
            let probe = root.join("upgrade-probe");
            std::fs::copy(std::env::current_exe()?, &probe)?;
            std::fs::copy(std::env::var("CONFLUX_NEW_DAEMON")?, root.join("confluxd"))?;
            let result = Command::new(probe)
                .args([
                    "--ignored",
                    "--exact",
                    "upgrade::tests::switch_between_preview_versions",
                    "--nocapture",
                ])
                .current_dir(&root)
                .env_clear()
                .env(
                    "CONFLUX_UPGRADE_PROBE",
                    std::env::var("CONFLUX_OLD_DAEMON")?,
                )
                .env("CONFLUX_HOME", root.join("node"))
                .env("CONFLUX_KEY_FILE", root.join("key"))
                .env("HOME", &root)
                .env("TMPDIR", &root)
                .env("PATH", "/usr/bin:/bin")
                .status()?;
            ensure!(result.success(), "child upgrade test failed");
            return Ok(());
        }
        let root = std::env::current_dir()?;
        let dir = home();
        ensure!(
            dir == root.join("node")
                && std::env::current_exe()? == root.join("upgrade-probe")
                && std::env::var_os("CONFLUX_KEY_FILE") == Some(root.join("key").into_os_string())
                && !dir.try_exists()?
                && !root.join("key").try_exists()?,
            "requires a fresh private profile"
        );
        let mut old = Command::new(std::env::var("CONFLUX_UPGRADE_PROBE")?)
            .args(["serve", "--offline"])
            .stdin(Stdio::null())
            .spawn()?;
        let result = (|| -> Result<()> {
            for _ in 0..150 {
                if dir.join("control.sock").try_exists()? {
                    break;
                }
                ensure!(old.try_wait()?.is_none(), "old daemon exited early");
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut status = rpc(&dir, &json!({"op":"status"}))?;
            annotate(&dir, &mut status)?;
            let previous = status["upgrade"]["running"]
                .as_str()
                .context("expected an older binary")?
                .to_owned();
            let id = status["device"]["id"].as_str().unwrap().to_owned();
            status["contribution"]["enabled"] = json!(true);
            rpc(
                &dir,
                &json!({"op":"contribute","settings":status["contribution"]}),
            )?;
            ensure!(
                restart(id.clone(), previous.clone(), false).is_err() && old.try_wait()?.is_none(),
                "a node accepting contributions must not be restarted"
            );
            rpc(&dir, &json!({"op":"stop_local"}))?;
            restart(id.clone(), previous.clone(), false)?;
            let after = rpc(&dir, &json!({"op":"status"}))?;
            ensure!(
                after["device"]["id"] == id
                    && after["release"] == CURRENT
                    && after["network"] == false
                    && after["contribution"]["enabled"] == false,
                "device identity or offline mode changed during restart"
            );
            println!("Reopened {previous} on {CURRENT} with the same paused, offline identity");
            Ok(())
        })();
        let _ = rpc(&dir, &json!({"op":"shutdown"}));
        for _ in 0..150 {
            if old.try_wait()?.is_some() && !dir.join("control.sock").try_exists()? {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if old.try_wait()?.is_none() {
            let _ = old.kill();
        }
        old.wait()?;
        result?;
        ensure!(
            !dir.join("control.sock").try_exists()?,
            "test daemon did not stop"
        );
        Ok(())
    }

    #[test]
    fn same_release_requires_no_extra_inspection() -> Result<()> {
        let mut status = json!({"release":CURRENT});
        annotate(Path::new("/unavailable"), &mut status)?;
        assert!(status.get("upgrade").is_none());
        status["release"] = json!("0.1.0");
        annotate(Path::new("/unavailable"), &mut status)?;
        assert_eq!(status["upgrade"]["older"], true);
        Ok(())
    }
}
