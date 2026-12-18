//! No credentials, models, billing services or external peers are used.
use anyhow::{Result, ensure};
use conflux_protocol::rpc;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn app(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_confluxd"));
    cmd.current_dir(root)
        .arg("--home")
        .arg(root.join("profile"))
        .arg("--key-file")
        .arg(root.join("seed"));
    cmd
}
fn account(root: &Path, args: &[&str], ok: bool) -> Result<Value> {
    let output = app(root).arg("account").args(args).output()?;
    ensure!(
        output.status.success() == ok,
        "unexpected account result: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if !ok {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn private_allowances_and_offline_restore() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let home = root.join("profile");
    let mut service = Running(app(root).args(["serve", "--offline"]).spawn()?);
    let start = Instant::now();
    loop {
        if rpc(&home, &json!({"op":"identity"})).is_ok() {
            break;
        }
        ensure!(
            start.elapsed().as_secs() < 20 && service.0.try_wait()?.is_none(),
            "offline service unavailable"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let show = || account(root, &["show", "fixture"], true);
    assert!(show()?["authorization"].is_null());
    let mut limits = vec![
        "metered",
        "claude",
        "fixture",
        "--calls",
        "50",
        "--hours",
        "1",
        "--budget-micros",
        "1000",
        "--provider-ceiling-micros",
        "1001",
    ];
    account(root, &limits, false)?;
    limits.push("--confirm-non-reloading-cap");
    account(root, &limits, false)?;
    assert_eq!(show()?["allowance"]["cap_micros"], 0);
    limits[10] = "1000";
    account(root, &limits, true)?;
    let authorized = show()?;
    assert_eq!(authorized["authorization"]["provider"], "claude");
    assert_eq!(authorized["remaining"]["units"], 40);
    assert_eq!(authorized["remaining"]["micros"], 1000);
    assert!(authorized["models"].as_array().unwrap().is_empty());
    account(
        root,
        &[
            "included",
            "cursor",
            "fixture",
            "--calls",
            "10",
            "--hours",
            "1",
            "--confirm-overages-disabled",
        ],
        false,
    )?;
    account(
        root,
        &[
            "settle",
            "fixture",
            "madeup",
            "--units",
            "0",
            "--micros",
            "0",
            "--confirmed",
        ],
        false,
    )?;
    account(root, &["withdraw", "fixture"], true)?;
    assert!(show()?["authorization"].is_null());
    let history = account(root, &["history", "fixture"], true)?;
    assert_eq!(history[0]["action"], "withdraw");
    assert_eq!(history.as_array().unwrap().len(), 3);
    assert_eq!(show()?["allowance"]["capacity"], 50);
    let mut included = vec![
        "included",
        "codex",
        "codex-included",
        "--calls",
        "10",
        "--hours",
        "2",
    ];
    account(root, &included, false)?;
    included.push("--confirm-overages-disabled");
    account(root, &included, true)?;
    let snapshot = rpc(&home, &json!({"op":"status"}))?;
    assert_eq!(snapshot["accounts"]["codex-included"]["capacity"], 10);
    assert_eq!(snapshot["contribution"]["enabled"], false);
    let mut settings = rpc(&home, &json!({"op":"settings"}))?;
    settings["contribution"]["enabled"] = json!(true);
    rpc(&home, &json!({"op":"configure","settings":settings}))?;
    let backup = root.join("encrypted");
    rpc(&home, &json!({"op":"backup","path":backup}))?;
    assert!(rpc(&home, &json!({"op":"backup","path":backup})).is_err());
    let report = app(root).arg("verify-backup").arg(&backup).output()?;
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let report: Value = serde_json::from_slice(&report.stdout)?;
    assert_eq!(report["verified"], true);
    assert_eq!(report["installed"], false);
    assert_eq!(report["device"], snapshot["device"]["id"]);
    assert_eq!(
        rpc(&home, &json!({"op":"status"}))?["contribution"]["enabled"],
        true
    );
    assert!(
        !app(root)
            .arg("verify-backup")
            .arg(home.join("organization.sqlite"))
            .output()?
            .status
            .success()
    );
    rpc(&home, &json!({"op":"shutdown"}))?;
    ensure!(service.0.wait()?.success(), "unclean shutdown");
    let restored = root.join("restored");
    let restore = || {
        Command::new(env!("CARGO_BIN_EXE_confluxd"))
            .arg("--home")
            .arg(&restored)
            .arg("--key-file")
            .arg(root.join("seed"))
            .arg("restore")
            .arg(&backup)
            .output()
    };
    let response = restore()?;
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stderr)
    );
    assert!(!restore()?.status.success());
    let key = std::fs::read_to_string(root.join("seed"))?;
    let db = conflux_store::Store::open(
        restored.join("organization.sqlite"),
        conflux_identity::Identity::from_recovery(&key)?,
    )?;
    assert!(db.local::<Value>("settings")?.is_none());
    assert!(
        db.local::<Value>("account-authorization/codex-included")?
            .is_none()
    );
    assert_eq!(db.allowance("codex-included")?.capacity, 10);
    Ok(())
}

#[test]
fn corrupted_or_mismatched_backups_are_never_installed() -> Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let origin = conflux_identity::Identity::generate();
    let wrong = conflux_identity::Identity::generate();
    for (id, file) in [(&origin, "key"), (&wrong, "other")] {
        conflux_store::save_private(&root.join(file), id.recovery().as_bytes())?;
    }
    let volume = root.join("archive");
    let store = conflux_store::Store::open(root.join("original"), origin.clone())?;
    let project = store.create(conflux_core::ProjectSpec::observe(
        "Recovery",
        "Recover a private organization",
    ))?;
    store.backup(&volume)?;
    let original = fs::read(&volume)?;
    let dest = root.join("replacement");
    let check = |key: &str, cmd: &str, file: &Path| {
        Command::new(env!("CARGO_BIN_EXE_confluxd"))
            .current_dir(root)
            .arg("--home")
            .arg(&dest)
            .arg("--key-file")
            .arg(root.join(key))
            .arg(cmd)
            .arg(file)
            .output()
    };
    let mut bad = original.clone();
    bad[2048] ^= 1;
    fs::write(root.join("bad"), bad)?;
    fs::write(root.join("short"), &original[..original.len() - 4096])?;
    fs::write(root.join("empty"), [])?;
    std::os::unix::fs::symlink(&volume, root.join("link"))?;
    for cmd in ["verify-backup", "restore"] {
        for (key, name) in [
            ("other", "archive"),
            ("key", "bad"),
            ("key", "short"),
            ("key", "empty"),
            ("key", "link"),
        ] {
            let result = check(key, cmd, &root.join(name))?;
            assert!(!result.status.success(), "{name} must fail");
            assert!(!String::from_utf8_lossy(&result.stderr).contains(origin.recovery().as_str()));
            assert!(!dest.join("organization.sqlite").exists());
            assert!(fs::read_dir(&dest)?.all(|entry| entry.unwrap().file_name() == "daemon.lock"));
        }
    }
    let result = check("key", "verify-backup", &volume)?;
    let report: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(report["projects"], json!([project]));
    assert_eq!(report["device"], origin.id());
    assert!(!dest.join("organization.sqlite").exists());
    assert!(check("key", "restore", &volume)?.status.success());
    assert!(!check("key", "restore", &volume)?.status.success());
    assert_eq!(fs::read(volume)?, original);
    assert_eq!(
        conflux_store::Store::open(dest.join("organization.sqlite"), origin)?
            .view(&project)?
            .spec
            .name,
        "Recovery"
    );
    Ok(())
}
