//! Global hotkeys on Wayland, through org.freedesktop.portal.GlobalShortcuts.
//! Wayland lets no app grab keys itself. The X11 grab the global-shortcut plugin uses still
//! "succeeds" through XWayland, but only fires while an X11 window has focus, so Settings
//! said "Active" and nothing happened (CachyOS + KDE report). KDE Plasma 6, GNOME 48+ and
//! Hyprland have this portal; the desktop asks the user once to confirm the keys, and they
//! can change them later in its own shortcut settings.

use crate::{capture, settings, state::AppState, Mode};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex, OnceLock,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION_TIMEOUT: Duration = Duration::from_secs(10);
const BIND_TIMEOUT: Duration = Duration::from_secs(60);

struct BindCmd {
    wanted: [(String, String); 2],
    force: bool,
}

enum PortalError {
    Cancelled,
    Other(String),
}

/// Trigger the desktop actually bound, per action ("capture" / "text"). Empty = not bound.
static BOUND: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static ACTIVE_SESSION: Mutex<Option<OwnedObjectPath>> = Mutex::new(None);
static FORCE_REBIND: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<mpsc::Sender<BindCmd>> = OnceLock::new();

/// The key the desktop bound for this action, e.g. "Alt+S", if any.
pub fn bound(action: &str) -> Option<String> {
    BOUND
        .lock()
        .unwrap()
        .iter()
        .find(|(a, _)| a == action)
        .map(|(_, t)| format_trigger(t, "+"))
}

pub fn bound_spaced(action: &str) -> Option<String> {
    BOUND
        .lock()
        .unwrap()
        .iter()
        .find(|(a, _)| a == action)
        .map(|(_, t)| format_trigger(t, " + "))
}

/// Mark that the next `bind()` call must re-prompt `BindShortcuts` (e.g. after editing hotkeys in Settings).
pub fn request_rebind() {
    FORCE_REBIND.store(true, Ordering::SeqCst);
}

/// (Re)bind both hotkeys. Runs on a worker thread: binding can wait on a desktop dialog.
pub fn bind(app: &AppHandle, capture_accel: &str, text_accel: &str) {
    let wanted = [
        ("capture".to_string(), capture_accel.to_string()),
        ("text".to_string(), text_accel.to_string()),
    ];
    let force = FORCE_REBIND.swap(false, Ordering::SeqCst);
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let app = app.clone();
        std::thread::spawn(move || worker(app, rx));
        tx
    });
    let _ = tx.send(BindCmd { wanted, force });
}

fn worker(app: AppHandle, rx: mpsc::Receiver<BindCmd>) {
    let conn = match Connection::session() {
        Ok(c) => c,
        Err(e) => return crate::log!("[hotkeys] no session bus: {e}"),
    };
    spawn_activated_listener(conn.clone(), app.clone());
    spawn_changed_listener(conn.clone(), app.clone());

    let mut session: Option<OwnedObjectPath> = None;
    let mut last_wanted: Option<[(String, String); 2]> = None;

    while let Ok(mut cmd) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            cmd.force |= newer.force;
            cmd.wanted = newer.wanted; // only the latest settings matter
        }

        if session.is_some() && !cmd.force && last_wanted.as_ref() == Some(&cmd.wanted) {
            continue;
        }

        // A session binds once (GNOME refuses a second BindShortcuts), so start a fresh one.
        close_session(&conn, &mut session);

        let new_session = match create_session(&conn) {
            Ok(s) => s,
            Err(e) => {
                crate::log!("[hotkeys] GlobalShortcuts portal: {e}");
                BOUND.lock().unwrap().clear();
                last_wanted = Some(cmd.wanted);
                notify(&app);
                continue;
            }
        };
        *ACTIVE_SESSION.lock().unwrap() = Some(new_session.clone());
        session = Some(new_session.clone());

        // Check if the desktop already persisted shortcuts for this app before prompting BindShortcuts.
        if !cmd.force {
            if let Ok(existing) = list_shortcuts(&conn, &new_session)
                && has_any_trigger(&existing)
            {
                crate::log!("[hotkeys] portal restored {existing:?}");
                *BOUND.lock().unwrap() = existing;
                last_wanted = Some(cmd.wanted);
                notify(&app);
                continue;
            }
            if app.state::<AppState>().settings.lock().unwrap().wayland_shortcuts_declined {
                crate::log!("[hotkeys] Wayland shortcuts previously declined; skipping prompt");
                BOUND.lock().unwrap().clear();
                last_wanted = Some(cmd.wanted);
                notify(&app);
                continue;
            }
        }

        match bind_shortcuts(&conn, &new_session, &cmd.wanted) {
            Ok(triggers) => {
                crate::log!("[hotkeys] portal bound {triggers:?}");
                set_declined(&app, false);
                *BOUND.lock().unwrap() = triggers;
                last_wanted = Some(cmd.wanted);
            }
            Err(PortalError::Cancelled) => {
                crate::log!("[hotkeys] GlobalShortcuts prompt cancelled by user");
                set_declined(&app, true);
                BOUND.lock().unwrap().clear();
                last_wanted = Some(cmd.wanted);
            }
            Err(PortalError::Other(e)) => {
                crate::log!("[hotkeys] GlobalShortcuts portal: {e}");
                BOUND.lock().unwrap().clear();
                last_wanted = Some(cmd.wanted);
            }
        }
        notify(&app);
    }
}

fn notify(app: &AppHandle) {
    crate::tray::refresh_labels(app);
    let _ = app.emit_to("settings", "hotkeys:changed", ());
}

fn set_declined(app: &AppHandle, declined: bool) {
    let state = app.state::<AppState>();
    let mut s = state.settings.lock().unwrap().clone();
    if s.wayland_shortcuts_declined == declined {
        return;
    }
    s.wayland_shortcuts_declined = declined;
    if let Err(e) = settings::save(app, &s) {
        crate::log!("[hotkeys] failed saving wayland_shortcuts_declined: {e}");
    }
    *state.settings.lock().unwrap() = s;
}

fn spawn_activated_listener(conn: Connection, app: AppHandle) {
    std::thread::spawn(move || {
        let Ok(portal) = Proxy::new(&conn, DEST, PATH, IFACE) else {
            return;
        };
        let Ok(signals) = portal.receive_signal("Activated") else {
            return;
        };
        for msg in signals {
            let Ok((session_path, id, _ts, _opts)) =
                msg.body()
                    .deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
            else {
                continue;
            };
            if ACTIVE_SESSION.lock().unwrap().as_ref() != Some(&session_path) {
                continue;
            }
            if app.state::<AppState>().hotkeys_paused.load(Ordering::SeqCst) {
                continue; // Settings is recording a new shortcut
            }
            let mode = match id.as_str() {
                "capture" => Mode::Capture,
                "text" => Mode::Text,
                _ => continue,
            };
            let h = app.clone();
            let _ = app.run_on_main_thread(move || capture::start(&h, mode));
        }
    });
}

fn spawn_changed_listener(conn: Connection, app: AppHandle) {
    std::thread::spawn(move || {
        let Ok(portal) = Proxy::new(&conn, DEST, PATH, IFACE) else {
            return;
        };
        let Ok(signals) = portal.receive_signal("ShortcutsChanged") else {
            return;
        };
        for msg in signals {
            let Ok((session_path, shortcuts)) =
                msg.body()
                    .deserialize::<(OwnedObjectPath, Vec<(String, HashMap<String, OwnedValue>)>)>()
            else {
                continue;
            };
            if ACTIVE_SESSION.lock().unwrap().as_ref() != Some(&session_path) {
                continue;
            }
            let triggers = extract_triggers(shortcuts);
            crate::log!("[hotkeys] portal shortcuts changed: {triggers:?}");
            *BOUND.lock().unwrap() = triggers;
            notify(&app);
        }
    });
}

fn close_session(conn: &Connection, session: &mut Option<OwnedObjectPath>) {
    *ACTIVE_SESSION.lock().unwrap() = None;
    if let Some(old) = session.take()
        && let Ok(p) = Proxy::new(conn, DEST, old, "org.freedesktop.portal.Session")
    {
        let _: Result<(), _> = p.call("Close", &());
    }
}

type Results = HashMap<String, OwnedValue>;

fn create_session(conn: &Connection) -> Result<OwnedObjectPath, String> {
    let err = |e: zbus::Error| e.to_string();
    let portal = Proxy::new(conn, DEST, PATH, IFACE).map_err(err)?;
    let session_token = new_token();
    let res = request(conn, "CreateSession", SESSION_TIMEOUT, |t| {
        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("session_handle_token", Value::from(session_token.as_str()));
        opts.insert("handle_token", Value::from(t));
        portal.call_method("CreateSession", &(opts,)).map(drop).map_err(err)
    })
    .map_err(portal_err_string)?;
    let session: String = res
        .get("session_handle")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| String::try_from(v).ok())
        .ok_or("no session handle")?;
    OwnedObjectPath::try_from(session).map_err(|e| e.to_string())
}

fn list_shortcuts(conn: &Connection, session: &OwnedObjectPath) -> Result<Vec<(String, String)>, String> {
    let err = |e: zbus::Error| e.to_string();
    let portal = Proxy::new(conn, DEST, PATH, IFACE).map_err(err)?;
    let res = request(conn, "ListShortcuts", SESSION_TIMEOUT, |t| {
        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("handle_token", Value::from(t));
        portal.call_method("ListShortcuts", &(session, opts)).map(drop).map_err(err)
    })
    .map_err(portal_err_string)?;
    Ok(parse_shortcuts_map(&res))
}

fn bind_shortcuts(
    conn: &Connection,
    session: &OwnedObjectPath,
    wanted: &[(String, String); 2],
) -> Result<Vec<(String, String)>, PortalError> {
    let err = |e: zbus::Error| e.to_string();
    let portal = Proxy::new(conn, DEST, PATH, IFACE).map_err(|e| PortalError::Other(e.to_string()))?;
    let names = [("capture", "Capture an area"), ("text", "Grab text only")];
    let shortcuts: Vec<(&str, HashMap<&str, Value>)> = wanted
        .iter()
        .map(|(id, accel)| {
            let mut m: HashMap<&str, Value> = HashMap::new();
            let desc = names.iter().find(|(n, _)| n == id).map_or(id.as_str(), |(_, d)| d);
            m.insert("description", Value::from(desc));
            if let Some(t) = crate::hotkeys::xdg_trigger(accel) {
                m.insert("preferred_trigger", Value::from(t));
            }
            (id.as_str(), m)
        })
        .collect();
    let res = request(conn, "BindShortcuts", BIND_TIMEOUT, |t| {
        let mut o: HashMap<&str, Value> = HashMap::new();
        o.insert("handle_token", Value::from(t));
        portal.call_method("BindShortcuts", &(session, shortcuts, "", o)).map(drop).map_err(err)
    })?;
    Ok(parse_shortcuts_map(&res))
}

fn parse_shortcuts_map(res: &Results) -> Vec<(String, String)> {
    let bound: Vec<(String, HashMap<String, OwnedValue>)> = res
        .get("shortcuts")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| v.try_into().ok())
        .unwrap_or_default();
    extract_triggers(bound)
}

fn extract_triggers(shortcuts: Vec<(String, HashMap<String, OwnedValue>)>) -> Vec<(String, String)> {
    shortcuts
        .into_iter()
        .map(|(id, m)| {
            let t = m
                .get("trigger_description")
                .and_then(|v| v.try_clone().ok())
                .and_then(|v| String::try_from(v).ok())
                .unwrap_or_default();
            (id, t)
        })
        .collect()
}

fn has_any_trigger(triggers: &[(String, String)]) -> bool {
    triggers.iter().any(|(_, t)| !t.trim().is_empty())
}

fn portal_err_string(e: PortalError) -> String {
    match e {
        PortalError::Cancelled => "cancelled by the user".into(),
        PortalError::Other(s) => s,
    }
}

fn new_token() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("skyshot{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// Portal calls answer through a Request object's Response signal. Subscribe on the path the
/// portal will use before calling, then wait with a bounded timeout and Close on expiry.
fn request(
    conn: &Connection,
    what: &str,
    timeout: Duration,
    call: impl FnOnce(&str) -> Result<(), String>,
) -> Result<Results, PortalError> {
    let token = new_token();
    let sender = conn
        .unique_name()
        .ok_or_else(|| PortalError::Other("no bus name".into()))?
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");

    let (ready_tx, ready_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    let conn2 = conn.clone();
    let path2 = path.clone();
    let what_owned = what.to_string();
    std::thread::spawn(move || {
        let setup = (|| -> Result<zbus::blocking::proxy::SignalIterator<'static>, String> {
            let req = Proxy::new(&conn2, DEST, path2, "org.freedesktop.portal.Request")
                .map_err(|e| e.to_string())?;
            req.receive_signal("Response").map_err(|e| e.to_string())
        })();
        match setup {
            Ok(mut replies) => {
                let _ = ready_tx.send(Ok(()));
                let res = replies.next().ok_or_else(|| format!("{what_owned}: no answer"));
                let _ = reply_tx.send(res);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    });

    match ready_rx.recv_timeout(timeout) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(PortalError::Other(e)),
        Err(_) => return Err(PortalError::Other(format!("{what}: timed out subscribing for response"))),
    }

    call(&token).map_err(PortalError::Other)?;

    let reply = match reply_rx.recv_timeout(timeout) {
        Ok(Ok(msg)) => msg,
        Ok(Err(e)) => return Err(PortalError::Other(e)),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            if let Ok(req) = Proxy::new(conn, DEST, path, "org.freedesktop.portal.Request") {
                let _: Result<(), _> = req.call_method("Close", &()).map(drop);
            }
            return Err(PortalError::Other(format!("{what}: timed out after {}s", timeout.as_secs())));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err(PortalError::Other(format!("{what}: no answer")));
        }
    };

    let (code, results): (u32, Results) = reply
        .body()
        .deserialize()
        .map_err(|e| PortalError::Other(e.to_string()))?;
    match code {
        0 => Ok(results),
        1 => Err(PortalError::Cancelled),
        _ => Err(PortalError::Other(format!("{what}: failed (code {code})"))),
    }
}

/// Normalize portal-reported trigger strings (`"CTRL+SHIFT+Print"`, `"<Alt>s"`, `"Meta+Alt+S"`)
/// into human-friendly labels.
pub fn format_trigger(raw: &str, sep: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let parts = if raw.contains('<') && raw.contains('>') {
        parse_gtk_trigger(raw)
    } else {
        raw.split('+').map(normalize_trigger_token).collect()
    };
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(sep)
}

fn parse_gtk_trigger(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = s;
    while rest.starts_with('<') {
        if let Some(end) = rest.find('>') {
            let tok = &rest[1..end];
            parts.push(normalize_trigger_token(tok));
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    if !rest.is_empty() {
        parts.push(normalize_trigger_token(rest));
    }
    parts
}

fn normalize_trigger_token(tok: &str) -> String {
    let t = tok.trim();
    match t.to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "primary" => "Ctrl".into(),
        "alt" | "mod1" => "Alt".into(),
        "shift" => "Shift".into(),
        "logo" | "super" | "meta" | "mod4" => "Super".into(),
        "print" | "printscreen" | "sys_req" => "PrtSc".into(),
        "space" => "Space".into(),
        "escape" => "Esc".into(),
        other if other.len() == 1 => other.to_ascii_uppercase(),
        other if other.starts_with('f') && other[1..].parse::<u8>().is_ok() => other.to_ascii_uppercase(),
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_portal_triggers_consistently() {
        assert_eq!(format_trigger("", "+"), "");
        assert_eq!(format_trigger("CTRL+SHIFT+Print", "+"), "Ctrl+Shift+PrtSc");
        assert_eq!(format_trigger("CTRL+SHIFT+Print", " + "), "Ctrl + Shift + PrtSc");
        assert_eq!(format_trigger("LOGO+SHIFT+s", " + "), "Super + Shift + S");
        assert_eq!(format_trigger("<Control><Alt>p", " + "), "Ctrl + Alt + P");
        assert_eq!(format_trigger("<Primary>Print", "+"), "Ctrl+PrtSc");
        assert_eq!(format_trigger("Meta+Shift+S", " + "), "Super + Shift + S");
    }

    #[test]
    fn detects_bound_vs_empty_triggers() {
        assert!(!has_any_trigger(&[]));
        assert!(!has_any_trigger(&[("capture".into(), "".into()), ("text".into(), "   ".into())]));
        assert!(has_any_trigger(&[("capture".into(), "Alt+S".into())]));
    }
}
