//! Cirquora desktop shell (Tauri 2).
//!
//! Layout: `backend` (Embedded | Remote seam), `api` (UI command contract + validation),
//! `commands` (Tauri wrappers), `events` (coalesced event forwarding), `secrets` (OS keychain),
//! `runtime` (start-up / daemon spawn / prefs), `tray`.

#![forbid(unsafe_code)]

pub mod api;
pub mod backend;
mod commands;
pub mod error;
pub mod events;
pub mod helper;
pub mod nav;
mod redact;
pub mod runtime;
pub mod secrets;
pub mod single;
pub mod sysmode;
pub mod tray;
pub mod update;

use api::Api;
use cirquora_core::SystemStatus;
use events::{Flags, Sink};
use runtime::ShellPrefs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::watch;

const MAIN: &str = "main";
/// Upper bound for the graceful shutdown on quit (the manager has its own per-stage deadlines).
const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(25);

pub struct AppState {
    pub api: Arc<Api>,
    pub flags: Arc<Flags>,
    pub data_dir: PathBuf,
    pub prefs: Mutex<ShellPrefs>,
    pub update_prefs: Mutex<update::UpdatePrefs>,
    pub quitting: AtomicBool,
    pub note: Option<String>,
    /// A system tray exists AND is likely visible (see `tray::likely_visible`).
    pub tray_ok: bool,
    /// Latest whole-system status (fed by the event forwarder; the tray and the quit rule read it).
    pub sys_rx: watch::Receiver<Option<SystemStatus>>,
    /// The "rules stay active" warning was shown (once per run).
    pub quit_warned: AtomicBool,
    /// Privileged-helper install / uninstall / emergency restore.
    pub helper: Arc<helper::HelperService>,
}

impl AppState {
    /// Progress sink of helper operations: `cirquora://helper-install` events.
    pub fn helper_emit(&self, app: &AppHandle) -> helper::Emit {
        let app = app.clone();
        Arc::new(move |p: helper::HelperProgress| {
            let _ = app.emit(helper::EV_HELPER, sysmode::to_value(&p));
        })
    }
}

/// What closing the window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Let the window close (the app quits).
    Allow,
    /// Hide to the tray; the app (and whole-system mode) keeps running.
    Hide,
    /// Keep the window and tell the user once that the protection rules stay active.
    Warn,
}

/// Closing the window must never disconnect whole-system mode: with protection armed it hides to the
/// tray (even if "close to tray" is off); without a usable tray it warns once, then quits.
pub fn close_action(
    armed: bool,
    close_to_tray: bool,
    tray_ok: bool,
    warned: bool,
    quitting: bool,
) -> CloseAction {
    if quitting {
        CloseAction::Allow
    } else if tray_ok && (close_to_tray || armed) {
        CloseAction::Hide
    } else if armed && !warned {
        CloseAction::Warn
    } else {
        CloseAction::Allow
    }
}

/// Native notification, honouring the notifications setting.
pub fn notify(app: &AppHandle, title: &str, body: &str) {
    if app
        .try_state::<AppState>()
        .is_some_and(|s| s.flags.notifications.load(Ordering::Relaxed))
    {
        TauriSink(app.clone()).notify(title, body);
    }
}

/// The "rules stay active" warning (UI toast + native notification when enabled).
fn warn_rules_stay(app: &AppHandle) {
    show_main(app);
    let _ = app.emit(
        tray::EV_TRAY_ACTION,
        serde_json::json!({ "action": "quit_warning" }),
    );
    notify(
        app,
        "Cirquora",
        "Rules stay active until you disconnect or restore the network.",
    );
}

struct TauriSink(AppHandle);

impl Sink for TauriSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        if let Err(e) = self.0.emit(event, payload) {
            tracing::debug!(error = %e, event, "emit failed");
        }
    }
    fn notify(&self, title: &str, body: &str) {
        if let Err(e) = self
            .0
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
        {
            tracing::debug!(error = %e, "notification failed");
        }
    }
}

/// Start-minimized hides the window at launch; without a usable tray that would leave no way to
/// reach the app on Windows/Linux, so the window is shown anyway.
pub fn start_hidden(start_minimized: bool, tray_ok: bool) -> bool {
    start_minimized && tray_ok
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn toggle_main(app: &AppHandle) {
    match app.get_webview_window(MAIN) {
        Some(w) if w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) => {
            let _ = w.hide();
        }
        _ => show_main(app),
    }
}

/// Graceful quit: stop the embedded manager (or just disconnect from the daemon), then exit.
pub fn quit(app: &AppHandle) {
    let st = app.state::<AppState>();
    if st.quitting.load(Ordering::SeqCst) {
        return;
    }
    // Quitting while protection is armed: warn once; the next quit goes through.
    let status = st.sys_rx.borrow().clone();
    if sysmode::quit_decision(status.as_ref(), st.quit_warned.load(Ordering::SeqCst))
        == sysmode::QuitDecision::Warn
    {
        st.quit_warned.store(true, Ordering::SeqCst);
        warn_rules_stay(app);
        return;
    }
    if st.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        st.api.backend().shutdown(SHUTDOWN_DEADLINE).await;
        app.exit(0);
    });
}

/// Follows the system status: keeps the tray in step with it, and brings the window up when rules of
/// an earlier run are found still blocking the network (never a silent continue).
async fn follow_system(app: AppHandle, mut rx: watch::Receiver<Option<SystemStatus>>) {
    let mut announced = false;
    while rx.changed().await.is_ok() {
        let status = rx.borrow_and_update().clone();
        tray::apply(&app, &tray::model(status.as_ref()));
        if let Some(s) = &status {
            if tray::is_leftover(s) {
                if !announced {
                    announced = true;
                    tracing::warn!("protection rules from an earlier run are blocking the network");
                    show_main(&app);
                    notify(
                        &app,
                        "Cirquora: network blocked",
                        "Protection rules from an earlier run are still active. Open Cirquora to restore the network or reconnect.",
                    );
                }
            } else {
                announced = false;
            }
        }
    }
}

fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("info,arti_client=warn,tor_=warn")
            }),
        )
        .with_target(false)
        .try_init();
}

pub fn run() {
    init_logging();
    let mut builder = tauri::Builder::default();
    if single::may_use_plugin() {
        // A second launch connects to the first instance, whose callback brings the main window
        // back (also from the tray-hidden or minimized state); the second process then exits 0.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }));
    }
    let app = builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(nav::guard())
        .invoke_handler(tauri::generate_handler![
            commands::engine_status,
            commands::engine_start,
            commands::engine_stop,
            commands::engine_refresh_circuits,
            commands::overview,
            commands::list_proxies,
            commands::create_proxy,
            commands::update_proxy,
            commands::delete_proxies,
            commands::start_proxies,
            commands::stop_proxies,
            commands::restart_proxies,
            commands::rotate_ip,
            commands::rotate_ip_all,
            commands::suggest_port,
            commands::set_proxy_secret,
            commands::list_groups,
            commands::upsert_group,
            commands::delete_group,
            commands::list_countries,
            commands::list_geo_profiles,
            commands::upsert_geo_profile,
            commands::delete_geo_profile,
            commands::geoip_status,
            commands::geoip_check_now,
            commands::get_settings,
            commands::set_settings,
            commands::activity_query,
            commands::export_diagnostics,
            commands::export_profile,
            commands::import_profile,
            commands::stats_report,
            commands::stats_overview,
            commands::stats_exit_ips,
            commands::stats_export,
            commands::stats_reset,
            commands::shell_info,
            commands::stop_background_service,
            commands::get_shell_prefs,
            commands::set_shell_prefs,
            commands::open_external,
            commands::check_for_update,
            commands::install_update,
            commands::get_update_prefs,
            commands::set_update_prefs,
            commands::system_status,
            commands::system_connect,
            commands::system_disconnect,
            commands::system_restore,
            commands::system_set_protection,
            commands::system_refresh_lanes,
            commands::system_settings_get,
            commands::system_settings_set,
            commands::system_helper_status,
            commands::system_install_helper,
            commands::system_uninstall_helper,
        ])
        .setup(|app| {
            single::harden_socket();
            let data_dir = cirquora_storage::ensure_data_dir()?;
            let store: Arc<dyn secrets::SecretStore> = Arc::new(secrets::Keychain);
            let started = tauri::async_runtime::block_on(runtime::start(&data_dir, store.clone()))?;
            if let Some(n) = &started.note {
                tracing::info!("{n}");
            }
            let flags = Arc::new(Flags::default());
            flags.set_notifications(started.settings.notifications);
            // Whole-system mode lives in the installed background service (a dedicated account), never in this
            // process: when it is there, `system_*` commands go to it.
            let backend: Arc<dyn backend::Backend> =
                match tauri::async_runtime::block_on(runtime::connect_service()) {
                    Some((svc, route)) => {
                        tracing::info!("connected to the whole-system background service");
                        backend::SplitBackend::new(started.backend.clone(), Arc::new(svc), Some(route))
                    }
                    None => started.backend.clone(),
                };
            let api = Arc::new(Api::new(backend.clone(), store));
            let (sys_tx, sys_rx) = watch::channel::<Option<SystemStatus>>(None);
            let helper = Arc::new(helper::HelperService::new(
                &app.path().resource_dir().unwrap_or_default(),
            ));
            let tray_ok = match tray::build(app.handle()) {
                Ok(()) => tray::likely_visible(),
                Err(e) => {
                    tracing::warn!(error = %e, "system tray unavailable; close-to-tray disabled");
                    false
                }
            };
            if !tray_ok {
                tracing::info!("no usable system tray: closing the window quits the app");
            }
            app.manage(AppState {
                api,
                flags: flags.clone(),
                prefs: Mutex::new(ShellPrefs::load(&data_dir)),
                update_prefs: Mutex::new(update::UpdatePrefs::load(&data_dir)),
                data_dir,
                quitting: AtomicBool::new(false),
                note: started.note,
                tray_ok,
                sys_rx: sys_rx.clone(),
                quit_warned: AtomicBool::new(false),
                helper,
            });
            app.manage(update::UpdateState::default());
            tauri::async_runtime::spawn(update::schedule(app.handle().clone()));
            let sink: Arc<dyn Sink> = Arc::new(TauriSink(app.handle().clone()));
            tauri::async_runtime::spawn(events::run_with(
                backend,
                sink,
                flags,
                Some(sys_tx),
            ));
            tauri::async_runtime::spawn(follow_system(app.handle().clone(), sys_rx));

            if !start_hidden(started.settings.start_minimized, tray_ok) {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let Some(st) = app.try_state::<AppState>() else {
                    return;
                };
                let pref = st
                    .prefs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .close_to_tray;
                let armed = st
                    .sys_rx
                    .borrow()
                    .as_ref()
                    .is_some_and(sysmode::rules_armed);
                let tray = st.tray_ok && app.tray_by_id("main").is_some();
                match close_action(
                    armed,
                    pref,
                    tray,
                    st.quit_warned.load(Ordering::SeqCst),
                    st.quitting.load(Ordering::SeqCst),
                ) {
                    CloseAction::Allow => {}
                    CloseAction::Hide => {
                        api.prevent_close();
                        let _ = window.hide();
                        if armed && !pref {
                            notify(
                                app,
                                "Cirquora",
                                "Whole-system mode stays connected. Use the tray icon to disconnect or quit.",
                            );
                        }
                    }
                    CloseAction::Warn => {
                        api.prevent_close();
                        st.quit_warned.store(true, Ordering::SeqCst);
                        warn_rules_stay(app);
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building the Cirquora application");

    app.run(|app, event| match event {
        // Last window closed (or an external exit request): shut down gracefully first.
        RunEvent::ExitRequested { api, code, .. } => {
            let quitting = app
                .try_state::<AppState>()
                .is_none_or(|s| s.quitting.load(Ordering::SeqCst));
            if code.is_none() && !quitting {
                api.prevent_exit();
                quit(app);
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::{close_action, start_hidden, CloseAction};

    #[test]
    fn closing_the_window_never_disconnects_system_mode() {
        use CloseAction::*;
        // (armed, close_to_tray, tray_ok, warned, quitting)
        assert_eq!(
            close_action(true, false, true, false, false),
            Hide,
            "armed: hide even if close-to-tray is off"
        );
        assert_eq!(close_action(true, true, true, false, false), Hide);
        assert_eq!(close_action(false, true, true, false, false), Hide);
        assert_eq!(close_action(false, false, true, false, false), Allow);
        // No usable tray: warn once, then the close goes through.
        assert_eq!(close_action(true, true, false, false, false), Warn);
        assert_eq!(close_action(true, true, false, true, false), Allow);
        assert_eq!(close_action(false, true, false, false, false), Allow);
        // An explicit quit always closes.
        assert_eq!(close_action(true, true, true, false, true), Allow);
    }

    #[test]
    fn start_minimized_needs_a_usable_tray() {
        assert!(start_hidden(true, true));
        assert!(
            !start_hidden(true, false),
            "no tray: never strand the window"
        );
        assert!(!start_hidden(false, true));
        assert!(!start_hidden(false, false));
    }
}
