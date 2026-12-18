//! Thin local client. Closing this process leaves confluxd running. Only the
//! small UI intent set below crosses the IPC boundary.
mod files;
mod upgrade;
use conflux_protocol::{home, rpc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tauri::{
    Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Intent {
    Status,
    Doctor,
    CheckRelease,
    InspectIntake,
    EnableIntake,
    DisableIntake,
    CheckIntake,
    IntakeStatus,
    DismissIntake,
    CheckGuest,
    Portrait,
    LocalTemplate,
    PreviewCheckouts,
    ConnectCheckouts,
    GameTemplate,
    ConfluxTemplate,
    InspectRepository,
    InspectRevisions,
    UpdateRevisions,
    PreviewRepository,
    ImportRepository,
    CreateExample,
    Create,
    UpdateProject,
    Objective,
    Steer,
    Plan,
    Audience,
    Announce,
    Message,
    Mention,
    Respond,
    Note,
    Answer,
    Reopen,
    Cancel,
    Permit,
    VisualAssessment,
    Pause,
    StopLocal,
    Contribute,
    Account,
    BillingHistory,
    Withdraw,
    WithdrawPublisher,
    Thread,
    Decisions,
    Decision,
    Search,
    Symbols,
    Evidence,
    Patch,
    Invite,
    Join,
    Revoke,
    Ticket,
    Pair,
    Profile,
    Refresh,
    SetupEnvironment,
    SetupLocal,
    SetupTeam,
    ProjectFocus,
    SetProjectFocus,
    ModelLicenses,
    SetModelLicenses,
    OllamaTerms,
    InspectOllama,
    ImportOllama,
    TestOllama,
    InspectCargo,
    PrepareCargo,
    RemoveCargo,
    CancelInstall,
    CodexLogin,
    CodexLogout,
    CancelLogin,
    ProviderModels,
    SetupProvider,
    Detach,
    Baseline,
    BenchmarkModel,
    Adoption,
    Share,
}
#[derive(Serialize, Deserialize)]
struct Request {
    op: Intent,
    #[serde(flatten)]
    data: serde_json::Map<String, Value>,
}

#[tauri::command]
async fn control(request: Request) -> Result<Value, String> {
    let data = serde_json::to_value(request).map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let dir = home();
        let mut reply = rpc(&dir, &data).map_err(|e| e.to_string())?;
        if data["op"] == "status" {
            upgrade::annotate(&dir, &mut reply).map_err(|e| e.to_string())?;
        }
        Ok(reply)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn connect(dir: &Path) -> anyhow::Result<()> {
    connect_as(dir, verifying())
}

fn connect_as(dir: &Path, offline: bool) -> anyhow::Result<()> {
    if rpc(dir, &json!({"op":"revision"})).is_ok() {
        return Ok(());
    }
    let executable = std::env::current_exe()?.with_file_name("confluxd");
    anyhow::ensure!(
        executable.is_file() && !executable.is_symlink(),
        "install confluxd alongside Conflux"
    );
    let mut cmd = Command::new(executable);
    cmd.arg("serve").current_dir("/").env_clear();
    if offline {
        cmd.arg("--offline");
    }
    // Pass only the desktop session information needed by the node.
    for key in [
        "HOME",
        "USER",
        "PATH",
        "XDG_DATA_HOME",
        "XDG_SESSION_ID",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "TMPDIR",
        "CONFLUX_HOME",
        "CONFLUX_KEY_FILE",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    for _ in 0..80 {
        if rpc(dir, &json!({"op":"revision"})).is_ok() {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!(
        "Cannot launch confluxd. Check the private profile directory and unlock your credential store."
    )
}

#[tauri::command]
async fn connect_node() -> Result<(), String> {
    tokio::task::spawn_blocking(|| connect(&home()).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}
fn verifying() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--verify-desktop")
}
#[tauri::command]
fn dashboard_ready(app: tauri::AppHandle, version: u16) {
    if verifying() && version == 1 {
        #[cfg(target_os = "macos")]
        {
            let window = app.get_webview_window("main").expect("verification window");
            if window.is_visible().unwrap_or(true) || window.is_focused().unwrap_or(true) {
                eprintln!("The verification window became visible or focused");
                app.exit(1);
                return;
            }
            println!("Verified hidden and unfocused dashboard");
        }
        println!("Conflux dashboard connected");
        app.exit(0);
    }
}

#[cfg(target_os = "linux")]
fn tray_available() -> bool {
    // The tray library panics if neither optional host library can be
    // loaded. A desktop session without an indicator can still run Conflux.
    // Keep the loader handle for the entire lifetime of the GTK process.
    static INDICATOR: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    INDICATOR
        .get_or_init(|| {
            ["libayatana-appindicator3.so.1", "libappindicator3.so.1"]
                .iter()
                .find_map(|name| {
                    // SAFETY: identical fixed system libraries used by the Tauri tray,
                    // probed only during application setup on the GTK main thread.
                    unsafe { libloading::Library::new(name).ok() }
                })
        })
        .is_some()
}
#[cfg(not(target_os = "linux"))]
fn tray_available() -> bool {
    true
}

fn main() {
    let mut context = tauri::generate_context!();
    if verifying() {
        assert!(
            std::env::var_os("CONFLUX_KEY_FILE").is_some()
                && std::env::var_os("CONFLUX_HOME").is_some(),
            "use a separate test profile"
        );
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
            window.focusable = false;
            window.incognito = true;
        }
    }
    let builder = tauri::Builder::default();
    // A hidden window alone still lets AppKit activate the process and
    // interrupt the foreground app. Apply this before the event loop starts.
    #[cfg(target_os = "macos")]
    let builder = builder
        .activate_ignoring_other_apps(!verifying())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Focused(true)) && verifying() {
                eprintln!("Unexpected activation during desktop verification");
                window.app_handle().exit(1);
            }
        });
    let app = builder
        .invoke_handler(tauri::generate_handler![
            control,
            connect_node,
            upgrade::restart_paused_node,
            dashboard_ready,
            files::choose_repository,
            files::choose_ollama_directory,
            files::save_record,
            files::verify_backup
        ])
        .setup(|app| {
            if verifying() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(30));
                    handle.exit(1);
                });
            }
            let test_without_tray = cfg!(target_os = "macos") && verifying();
            if !test_without_tray && tray_available() {
                let show = MenuItem::with_id(app, "show", "Open Conflux", true, None::<&str>)?;
                let stop = MenuItem::with_id(app, "stop", "Stop local work", true, None::<&str>)?;
                let exit = MenuItem::with_id(app, "quit", "Quit dashboard", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show, &stop, &exit])?;
                let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Conflux");
                if let Some(icon) = app.default_window_icon() {
                    tray = tray.icon(icon.clone());
                }
                tray.on_menu_event(|app, e| match e.id().as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "stop" => {
                        std::thread::spawn(|| {
                            let _ = rpc(&home(), &json!({"op":"stop_local"}));
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            } else if !test_without_tray {
                eprintln!("System tray unavailable. Use the dashboard for local controls.");
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut last = None;
                loop {
                    std::thread::sleep(Duration::from_millis(700));
                    let now = rpc(&home(), &json!({"op":"revision"}))
                        .ok()
                        .and_then(|n| n.as_u64());
                    if now != last {
                        let _ = handle.emit("organization-changed", now);
                        last = now;
                    }
                }
            });
            Ok(())
        })
        .build(context)
        .expect("cannot launch Conflux dashboard");
    #[cfg(target_os = "macos")]
    let app = if verifying() {
        let mut hidden = app;
        hidden.set_activation_policy(tauri::ActivationPolicy::Prohibited);
        hidden
    } else {
        app
    };
    app.run(|_, _| {});
}
