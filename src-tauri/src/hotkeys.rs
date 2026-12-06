use crate::{capture, state::AppState, tray, Mode};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

/// Pause / Resume while recording. Registered only during a recording, so the rest of the
/// time Ctrl+Alt+P stays with other apps. shortcut: fixed, not in Settings; make it a setting
/// if someone needs that key while recording.
pub const PAUSE: &str = if cfg!(target_os = "macos") { "Alt+KeyP" } else { "Ctrl+Alt+KeyP" };

pub fn parse(accel: &str) -> Result<Shortcut, String> {
    accel
        .parse::<Shortcut>()
        .map_err(|e| format!("Invalid shortcut \"{accel}\": {e}"))
}

/// A hotkey needs a modifier, except PrtSc and F-keys which are safe on their own.
pub fn validate(accel: &str) -> Result<Shortcut, String> {
    let sc = parse(accel)?;
    let standalone_ok = matches!(
        sc.key,
        Code::PrintScreen
            | Code::F1 | Code::F2 | Code::F3 | Code::F4 | Code::F5 | Code::F6
            | Code::F7 | Code::F8 | Code::F9 | Code::F10 | Code::F11 | Code::F12
    );
    if sc.mods.is_empty() && !standalone_ok {
        return Err(if cfg!(target_os = "macos") {
            "Add a modifier key (Cmd, Control, Option or Shift).".into()
        } else {
            "Add a modifier key (Ctrl, Alt, Shift or Win).".into()
        });
    }
    Ok(sc)
}

/// Windows 11's "Use the Print screen key to open screen capture" (Settings > Accessibility >
/// Keyboard). On by default there; with it on, PrtSc alone opens Snipping Tool even while we
/// hold the key, so both appear. No value means the default: on (Windows 11), so we stay safe.
#[cfg(windows)]
pub fn snipping_owns_prtsc() -> bool {
    use windows::{
        core::w,
        Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
    };
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\Keyboard"),
            w!("PrintScreenKeyForSnippingEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if r.is_ok() { value != 0 } else { true }
}

#[cfg(not(windows))]
pub fn snipping_owns_prtsc() -> bool {
    false
}

/// Called by the global-shortcut plugin for every registered hotkey.
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state != ShortcutState::Pressed {
        return;
    }
    let settings = app.state::<AppState>().settings.lock().unwrap().clone();
    if parse(&settings.hotkey_capture).ok().as_ref() == Some(shortcut) {
        capture::start(app, Mode::Capture);
    } else if parse(&settings.hotkey_text).ok().as_ref() == Some(shortcut) {
        capture::start(app, Mode::Text);
    } else if parse(&settings.hotkey_record).ok().as_ref() == Some(shortcut) {
        // Same key starts (picker in record mode) and stops.
        if crate::record::active() {
            crate::record::stop(app);
        } else {
            capture::start(app, Mode::Record);
        }
    } else if parse(PAUSE).ok().as_ref() == Some(shortcut) {
        crate::record::toggle_pause(app);
    }
}

/// (Re)register both hotkeys from settings. Failures (key taken by another app) are
/// left unregistered; the settings window shows them as inactive.
pub fn register_all(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.hotkeys_paused.load(std::sync::atomic::Ordering::SeqCst) {
        #[cfg(not(target_os = "linux"))]
        let _ = app.global_shortcut().unregister_all();
        #[cfg(target_os = "linux")]
        if !wayland() {
            let _ = app.global_shortcut().unregister_all();
        }
        return;
    }
    #[cfg(target_os = "linux")]
    if wayland() {
        // No X11 grab here: through XWayland it only fires while an X11 window has focus.
        let s = state.settings.lock().unwrap().clone();
        crate::portal_keys::bind(app, &s.hotkey_capture, &s.hotkey_text);
        return;
    }
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let settings = state.settings.lock().unwrap().clone();
    let pause = PAUSE.to_string();
    let recording = crate::record::active().then_some(&pause);
    for accel in [&settings.hotkey_capture, &settings.hotkey_text, &settings.hotkey_record].into_iter().chain(recording) {
        if let Ok(sc) = parse(accel)
            && let Err(e) = gs.register(sc) {
                crate::log!("[hotkeys] could not register {accel}: {e}");
            }
    }
    tray::refresh_labels(app);
}

pub fn is_active(app: &AppHandle, action: &str, accel: &str) -> bool {
    #[cfg(target_os = "linux")]
    if wayland() {
        return crate::portal_keys::bound(action).is_some_and(|t| !t.is_empty());
    }
    let _ = action;
    parse(accel)
        .map(|sc| app.global_shortcut().is_registered(sc))
        .unwrap_or(false)
}

/// Active display string for tray menu (Wayland uses desktop-assigned portal trigger).
pub fn display_label(action: &str, accel: &str) -> String {
    #[cfg(target_os = "linux")]
    if wayland() {
        return crate::portal_keys::bound(action).unwrap_or_default();
    }
    let _ = action;
    pretty(accel)
}

#[cfg(target_os = "linux")]
pub fn wayland_trigger_spaced(action: &str) -> String {
    if wayland() {
        crate::portal_keys::bound_spaced(action).unwrap_or_default()
    } else {
        String::new()
    }
}

#[cfg(not(target_os = "linux"))]
pub fn wayland_trigger_spaced(_action: &str) -> String {
    String::new()
}

/// Change one hotkey. Test-registers it first so we can tell the user if it's taken.
pub fn set(app: &AppHandle, action: &str, accel: &str) -> Result<(), String> {
    let new = validate(accel)?;
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().clone();
    let others: [&String; 2] = match action {
        "capture" => [&settings.hotkey_text, &settings.hotkey_record],
        "text" => [&settings.hotkey_capture, &settings.hotkey_record],
        "record" => [&settings.hotkey_capture, &settings.hotkey_text],
        _ => return Err(format!("Unknown action {action}")),
    };
    if others.iter().any(|o| parse(o).ok() == Some(new)) || parse(PAUSE).ok() == Some(new) {
        return Err("That shortcut is already used for another action.".into());
    }

    // Test-register (X11/Windows/macOS). On Wayland the desktop decides when binding.
    if !wayland() {
        let gs = app.global_shortcut();
        let _ = gs.unregister_all();
        if gs.register(new).is_err() {
            register_all(app);
            return Err("That shortcut is already used by another app. Pick another one.".into());
        }
        let _ = gs.unregister(new);
    }

    let _s = crate::settings::update(app, |s| {
        match action {
            "capture" => s.hotkey_capture = accel.to_string(),
            "record" => s.hotkey_record = accel.to_string(),
            _ => s.hotkey_text = accel.to_string(),
        }
        s.wayland_shortcuts_declined = false;
    })?;
    #[cfg(target_os = "linux")]
    if wayland() {
        crate::portal_keys::request_rebind();
        crate::portal_keys::bind(app, &_s.hotkey_capture, &_s.hotkey_text);
        return Ok(());
    }
    register_all(app);
    Ok(())
}

pub fn wayland() -> bool {
    #[cfg(target_os = "linux")]
    let w = crate::screens::wayland();
    #[cfg(not(target_os = "linux"))]
    let w = false;
    w
}

/// Our accelerator as an XDG shortcut trigger for the GlobalShortcuts portal:
/// "Ctrl+Shift+PrintScreen" -> "CTRL+SHIFT+Print", "Alt+KeyS" -> "ALT+s".
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn xdg_trigger(accel: &str) -> Option<String> {
    let parts: Vec<String> = accel
        .split('+')
        .map(|p| match p {
            "Ctrl" | "Control" | "CommandOrControl" | "CmdOrCtrl" => Some("CTRL".into()),
            "Alt" | "Option" => Some("ALT".into()),
            "Shift" => Some("SHIFT".into()),
            "Super" | "Meta" | "Win" | "Cmd" | "Command" => Some("LOGO".into()),
            "PrintScreen" => Some("Print".into()),
            "Space" => Some("space".into()),
            p if p.starts_with("Key") && p.len() == 4 => Some(p[3..].to_lowercase()),
            p if p.starts_with("Digit") && p.len() == 6 => Some(p[5..].into()),
            p if p.starts_with('F') && p[1..].parse::<u8>().is_ok() => Some(p.into()),
            p if p.len() == 1 => Some(p.to_lowercase()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(parts.join("+"))
}

/// Human-friendly label, e.g. "Ctrl+PrintScreen" -> "Ctrl+PrtSc", "Alt+KeyS" -> "Alt+S".
pub fn pretty(accel: &str) -> String {
    accel
        .split('+')
        .map(|part| match part {
            "PrintScreen" => "PrtSc".to_string(),
            "Super" | "Meta" if cfg!(target_os = "macos") => "Cmd".to_string(),
            "Super" | "Meta" if cfg!(target_os = "linux") => "Super".to_string(),
            "Alt" if cfg!(target_os = "macos") => "Option".to_string(),
            "Super" | "Meta" => "Win".to_string(),
            p if p.starts_with("Key") && p.len() == 4 => p[3..].to_string(),
            p if p.starts_with("Digit") && p.len() == 6 => p[5..].to_string(),
            p => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_triggers() {
        assert_eq!(xdg_trigger("Ctrl+Shift+PrintScreen").as_deref(), Some("CTRL+SHIFT+Print"));
        assert_eq!(xdg_trigger("Alt+KeyS").as_deref(), Some("ALT+s"));
        assert_eq!(xdg_trigger("Super+Digit3").as_deref(), Some("LOGO+3"));
        assert_eq!(xdg_trigger("Ctrl+F12").as_deref(), Some("CTRL+F12"));
        assert_eq!(xdg_trigger("Ctrl+ArrowUp"), None); // unknown: bind without a preference
    }
}
