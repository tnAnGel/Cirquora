//! System tray: show/hide, whole-system Connect/Disconnect, protection on/off, Restore network,
//! start/stop proxies, quit. The system items follow the live `SystemStatus` ([`model`] is the pure,
//! tested mapping from status to labels/actions).
//!
//! * "Protection off" never acts from the tray: it brings the window forward and asks there
//!   (`cirquora://tray-action` `confirm_protection_off`, answered with the same confirmation dialog as
//!   the Home screen). Turning protection ON needs no confirmation.
//! * "Restore network" is always enabled and works without the daemon: it goes through the daemon when it
//!   answers and through the elevated emergency tool (`cirquora-restore`) otherwise.

use crate::sysmode::{restore_with_fallback, EmergencyRestore};
use crate::{notify, quit, show_main, toggle_main, AppState};
use async_trait::async_trait;
use cirquora_core::{SystemState, SystemStatus};
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

const ID_TOGGLE: &str = "toggle";
const ID_START: &str = "start_all";
const ID_STOP: &str = "stop_all";
const ID_QUIT: &str = "quit";
const ID_SYS: &str = "system_toggle";
const ID_PROT: &str = "system_protection";
const ID_RESTORE: &str = "system_restore";

/// UI event for things the tray cannot do alone (a confirmation, the install dialog, the quit warning).
pub const EV_TRAY_ACTION: &str = "cirquora://tray-action";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysAction {
    Connect,
    Disconnect,
    /// Transitional state: nothing to do.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtAction {
    /// Needs confirmation (done in the window).
    TurnOff,
    TurnOn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayModel {
    pub sys_label: String,
    pub sys_action: SysAction,
    pub prot_label: String,
    pub prot_action: ProtAction,
    /// "Restore network" is available in every state.
    pub restore_label: &'static str,
    pub tooltip: String,
}

/// Rules of an earlier run are still in force but no session exists (the daemon/app restarted):
/// the Home screen must show the blocked banner with Restore/Retry.
pub fn is_leftover(s: &SystemStatus) -> bool {
    matches!(
        s.state,
        SystemState::Disconnected | SystemState::Failed { .. }
    ) && matches!(
        s.protection,
        cirquora_core::ProtectionState::Blocking { .. }
    )
}

pub fn model(status: Option<&SystemStatus>) -> TrayModel {
    let (state, prot_on) = match status {
        Some(s) => (Some(&s.state), s.ip_protection_enabled),
        None => (None, true),
    };
    let (sys_label, sys_action) = match state {
        None | Some(SystemState::Disconnected) | Some(SystemState::Failed { .. }) => {
            ("Connect (whole system)", SysAction::Connect)
        }
        Some(SystemState::Preparing) => ("Preparing\u{2026}", SysAction::None),
        Some(SystemState::Disconnecting) => ("Disconnecting\u{2026}", SysAction::None),
        Some(_) => ("Disconnect (whole system)", SysAction::Disconnect),
    };
    let (prot_label, prot_action) = if prot_on {
        (
            "Protection: on \u{2013} turn off\u{2026}",
            ProtAction::TurnOff,
        )
    } else {
        ("Protection: off \u{2013} turn on", ProtAction::TurnOn)
    };
    let tooltip = match status {
        None => "Cirquora".to_owned(),
        Some(s) => {
            let what = match &s.state {
                SystemState::Disconnected if is_leftover(s) => {
                    "network blocked by leftover protection rules".to_owned()
                }
                SystemState::Disconnected => "disconnected".to_owned(),
                SystemState::Preparing => "preparing".to_owned(),
                SystemState::Connecting {
                    lanes_up,
                    lanes_total,
                } => format!("connecting, {lanes_up}/{lanes_total} lanes"),
                SystemState::Connected => format!("connected, {} lanes", s.lanes_alive),
                SystemState::Degraded {
                    lanes_up,
                    lanes_total,
                } => format!("degraded, {lanes_up}/{lanes_total} lanes"),
                SystemState::Blocked => "network blocked, Tor unavailable".to_owned(),
                SystemState::Disconnecting => "disconnecting".to_owned(),
                SystemState::Failed { .. } => "connection failed".to_owned(),
            };
            format!("Cirquora \u{2013} {what}")
        }
    };
    TrayModel {
        sys_label: sys_label.to_owned(),
        sys_action,
        prot_label: prot_label.to_owned(),
        prot_action,
        restore_label: "Restore network (removes protection)",
        tooltip,
    }
}

/// Handles to the live menu items (updated when the status changes).
pub struct TrayItems {
    sys: MenuItem<tauri::Wry>,
    prot: MenuItem<tauri::Wry>,
    restore: MenuItem<tauri::Wry>,
}

#[derive(Default)]
pub struct TrayHandles(pub Mutex<Option<TrayItems>>);

/// Apply the model to the menu and tooltip.
pub fn apply(app: &AppHandle, m: &TrayModel) {
    if let Some(h) = app.try_state::<TrayHandles>() {
        if let Some(items) = h.0.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = items.sys.set_text(&m.sys_label);
            let _ = items.sys.set_enabled(m.sys_action != SysAction::None);
            let _ = items.prot.set_text(&m.prot_label);
            let _ = items.restore.set_text(m.restore_label);
            let _ = items.restore.set_enabled(true);
        }
    }
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_tooltip(Some(&m.tooltip));
    }
}

/// Whether a tray icon we managed to create is also likely to be *visible*. GNOME removed the
/// legacy tray: without the AppIndicator extension the icon silently does not exist, so hiding the
/// window to "the tray" would strand the user. Ubuntu ships the extension (its session is
/// `ubuntu:GNOME`). `CIRQUORA_TRAY=1|0` overrides the heuristic.
pub fn likely_visible() -> bool {
    visible_for(
        std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
        std::env::var("CIRQUORA_TRAY").ok().as_deref(),
        cfg!(target_os = "linux"),
    )
}

fn visible_for(desktop: Option<&str>, force: Option<&str>, linux: bool) -> bool {
    match force {
        Some("1") => return true,
        Some("0") => return false,
        _ => {}
    }
    if !linux {
        return true;
    }
    let d = desktop.unwrap_or("").to_ascii_lowercase();
    !(d.split(':').any(|p| p == "gnome") && !d.contains("ubuntu"))
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let m = model(None);
    let sys = MenuItem::with_id(app, ID_SYS, &m.sys_label, true, None::<&str>)?;
    let prot = MenuItem::with_id(app, ID_PROT, &m.prot_label, true, None::<&str>)?;
    let restore = MenuItem::with_id(app, ID_RESTORE, m.restore_label, true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, ID_TOGGLE, "Show / Hide Cirquora", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &sys,
            &prot,
            &restore,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, ID_START, "Start all proxies", true, None::<&str>)?,
            &MenuItem::with_id(app, ID_STOP, "Stop all proxies", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, ID_QUIT, "Quit", true, None::<&str>)?,
        ],
    )?;
    let handles = TrayHandles::default();
    *handles.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(TrayItems { sys, prot, restore });
    app.manage(handles);
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip(&m.tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            ID_TOGGLE => toggle_main(app),
            ID_START => bulk(app, true),
            ID_STOP => bulk(app, false),
            ID_SYS => system_toggle(app),
            ID_PROT => protection_toggle(app),
            ID_RESTORE => restore_network(app),
            ID_QUIT => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                let app = tray.app_handle();
                if app
                    .get_webview_window("main")
                    .is_some_and(|w| w.is_visible().unwrap_or(false))
                {
                    toggle_main(app);
                } else {
                    show_main(app);
                }
            }
        });
    // Explicit PNG: relying on `default_window_icon()` alone left the tray icon invisible on macOS
    // (no image decoded -> an empty status item).
    match tauri::image::Image::from_bytes(include_bytes!("../icons/64x64.png")) {
        Ok(icon) => b = b.icon(icon),
        Err(e) => {
            tracing::warn!(error = %e, "tray icon decode failed; falling back to the window icon");
            if let Some(icon) = app.default_window_icon() {
                b = b.icon(icon.clone());
            }
        }
    }
    b.build(app)?;
    Ok(())
}

fn current(app: &AppHandle) -> Option<SystemStatus> {
    app.state::<AppState>().sys_rx.borrow().clone()
}

fn tell_ui(app: &AppHandle, action: &str) {
    show_main(app);
    let _ = app.emit(EV_TRAY_ACTION, serde_json::json!({ "action": action }));
}

fn system_toggle(app: &AppHandle) {
    let m = model(current(app).as_ref());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let r = match m.sys_action {
            SysAction::Connect => st.api.system_connect(Some("whole_system".into())).await,
            SysAction::Disconnect => st.api.system_disconnect(None).await,
            SysAction::None => return,
        };
        if let Err(e) = r {
            tracing::warn!(error = %e, "tray: system toggle failed");
            if e.code == crate::sysmode::HELPER_MISSING {
                // The Home screen explains the helper and offers the install.
                tell_ui(&app, "install_helper");
            } else {
                notify(&app, "Cirquora", &e.message);
            }
        }
    });
}

fn protection_toggle(app: &AppHandle) {
    let m = model(current(app).as_ref());
    match m.prot_action {
        ProtAction::TurnOff => tell_ui(app, "confirm_protection_off"),
        ProtAction::TurnOn => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let st = app.state::<AppState>();
                if let Err(e) = st.api.system_set_protection(true, None).await {
                    tracing::warn!(error = %e, "tray: protection on failed");
                    notify(&app, "Cirquora", &e.message);
                }
            });
        }
    }
}

struct Elevated(AppHandle);

#[async_trait]
impl EmergencyRestore for Elevated {
    async fn run(&self) -> Result<(), crate::error::AppError> {
        let st = self.0.state::<AppState>();
        st.helper.emergency_restore(&st.helper_emit(&self.0)).await
    }
}

/// Used by the tray and the `system_restore` command: through the daemon, else the emergency tool.
pub async fn do_restore(app: &AppHandle) -> Result<SystemStatus, crate::error::AppError> {
    let st = app.state::<AppState>();
    restore_with_fallback(&st.api, &Elevated(app.clone())).await
}

fn restore_network(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match do_restore(&app).await {
            Ok(_) => notify(&app, "Cirquora", "The network was restored."),
            Err(e) => {
                tracing::warn!(error = %e, "tray: restore failed");
                notify(&app, "Cirquora: restore failed", &e.message);
                show_main(&app);
            }
        }
    });
}

fn bulk(app: &AppHandle, start: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let r = async {
            let ids: Vec<String> = st
                .api
                .list_proxies()
                .await?
                .into_iter()
                .map(|p| p.config.id.to_string())
                .collect();
            if start {
                st.api.start_proxies(ids).await
            } else {
                st.api.stop_proxies(ids).await
            }
        }
        .await;
        if let Err(e) = r {
            tracing::warn!(error = %e, start, "tray bulk action failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::{ProtectionState, SystemSettings};

    fn st(state: SystemState, prot: ProtectionState, protection_on: bool) -> SystemStatus {
        let mut s = SystemStatus::disconnected(&SystemSettings::default());
        s.state = state;
        s.protection = prot;
        s.ip_protection_enabled = protection_on;
        s
    }

    #[test]
    fn gnome_without_indicator_has_no_tray() {
        assert!(!visible_for(Some("GNOME"), None, true));
        assert!(!visible_for(Some("fedora:GNOME"), None, true));
        assert!(visible_for(Some("ubuntu:GNOME"), None, true));
        assert!(visible_for(Some("KDE"), None, true));
        assert!(visible_for(Some("XFCE"), None, true));
        assert!(visible_for(None, None, true));
        assert!(
            visible_for(Some("GNOME"), None, false),
            "only a Linux heuristic"
        );
        assert!(visible_for(Some("GNOME"), Some("1"), true));
        assert!(!visible_for(Some("KDE"), Some("0"), true));
    }

    #[test]
    fn idle_and_unknown_status_offer_connect() {
        let m = model(None);
        assert_eq!(m.sys_action, SysAction::Connect);
        assert_eq!(m.sys_label, "Connect (whole system)");
        assert_eq!(
            m.prot_action,
            ProtAction::TurnOff,
            "protection defaults to on"
        );
        let m = model(Some(&st(
            SystemState::Disconnected,
            ProtectionState::Off,
            true,
        )));
        assert_eq!(m.sys_action, SysAction::Connect);
        assert!(m.tooltip.contains("disconnected"));
        let m = model(Some(&st(
            SystemState::Failed { reason: "x".into() },
            ProtectionState::Off,
            true,
        )));
        assert_eq!(m.sys_action, SysAction::Connect, "retry after a failure");
    }

    #[test]
    fn active_states_offer_disconnect_and_transitions_offer_nothing() {
        for state in [
            SystemState::Connecting {
                lanes_up: 1,
                lanes_total: 12,
            },
            SystemState::Connected,
            SystemState::Degraded {
                lanes_up: 5,
                lanes_total: 12,
            },
            SystemState::Blocked,
        ] {
            let m = model(Some(&st(state.clone(), ProtectionState::Armed, true)));
            assert_eq!(m.sys_action, SysAction::Disconnect, "{state:?}");
            assert_eq!(m.sys_label, "Disconnect (whole system)");
        }
        for state in [SystemState::Preparing, SystemState::Disconnecting] {
            let m = model(Some(&st(state, ProtectionState::Armed, true)));
            assert_eq!(m.sys_action, SysAction::None);
        }
    }

    #[test]
    fn protection_item_follows_the_setting_and_off_needs_confirmation() {
        let on = model(Some(&st(
            SystemState::Connected,
            ProtectionState::Armed,
            true,
        )));
        assert_eq!(on.prot_action, ProtAction::TurnOff);
        assert!(on.prot_label.contains("on"));
        let off = model(Some(&st(
            SystemState::Connected,
            ProtectionState::Off,
            false,
        )));
        assert_eq!(off.prot_action, ProtAction::TurnOn);
        assert!(off.prot_label.contains("off"));
    }

    #[test]
    fn restore_is_always_offered_and_tooltip_reflects_state() {
        for s in [
            None,
            Some(st(SystemState::Disconnected, ProtectionState::Off, true)),
            Some(st(
                SystemState::Blocked,
                ProtectionState::Blocking { since_ms: 1 },
                true,
            )),
        ] {
            assert!(model(s.as_ref())
                .restore_label
                .starts_with("Restore network"));
        }
        let m = model(Some(&st(
            SystemState::Blocked,
            ProtectionState::Blocking { since_ms: 1 },
            true,
        )));
        assert!(m.tooltip.contains("blocked"));
        let m = model(Some(&st(
            SystemState::Degraded {
                lanes_up: 3,
                lanes_total: 12,
            },
            ProtectionState::Armed,
            true,
        )));
        assert!(m.tooltip.contains("3/12"));
    }

    #[test]
    fn leftover_rules_are_recognised_only_without_a_session() {
        let b = ProtectionState::Blocking { since_ms: 1 };
        assert!(is_leftover(&st(SystemState::Disconnected, b.clone(), true)));
        assert!(is_leftover(&st(
            SystemState::Failed { reason: "x".into() },
            b.clone(),
            true
        )));
        assert!(
            !is_leftover(&st(SystemState::Blocked, b, true)),
            "a live session is not leftover"
        );
        assert!(!is_leftover(&st(
            SystemState::Disconnected,
            ProtectionState::Off,
            true
        )));
        let m = model(Some(&st(
            SystemState::Disconnected,
            ProtectionState::Blocking { since_ms: 1 },
            true,
        )));
        assert!(m.tooltip.contains("leftover"));
    }
}
