use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};
use tauri::{AppHandle, Manager};

/// Persisted user settings (stored as JSON in the app config dir).
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Accelerators use KeyboardEvent.code names, e.g. "Ctrl+PrintScreen", "Alt+KeyS".
    pub hotkey_capture: String,
    pub hotkey_text: String,
    /// Empty = default folder (Pictures\Screenshots).
    pub save_dir: String,
    /// How long history keeps unstarred shots, in days. 0 = forever.
    pub history_days: u32,
    /// AI re-read provider: "claude" or "gemini". Its key is in Credential Manager (ai.rs).
    pub ai_provider: String,
    /// Pinning: also put every finished shot on the shelf (shelf.rs). Off by default.
    pub pinning: bool,
    /// Which screen edge the shelf sits on; it follows where the user last dropped it.
    pub shelf_side: crate::shelf::Side,
    /// Double-tap this key to capture (tap_key.rs): "RightCtrl", "RightAlt", "RightShift",
    /// "RightCmd" (Mac), or "" = off. Off by default: on a Mac it needs Input Monitoring.
    pub tap_key: String,
    /// True when the user cancelled the Wayland GlobalShortcuts portal prompt.
    pub wayland_shortcuts_declined: bool,
    /// Screen recording (record.rs). The hotkey opens the area picker in record mode.
    pub hotkey_record: String,
    /// Empty = Videos\Sky Shot.
    pub rec_dir: String,
    /// 0 = auto (60 on a GPU encoder, 30 on the CPU), capped at the monitor's refresh rate.
    pub rec_fps: u32,
    pub rec_quality: crate::recorder::Quality,
    /// Record at most this tall (aspect kept). 0 = native size.
    pub rec_max_height: u32,
    pub rec_mic: bool,
    /// Specific microphone endpoint ID (empty = system default). Windows WASAPI.
    pub rec_mic_device: String,
    /// Zero-latency Voice Clarity DSP (85 Hz HPF + gentle target leveler + -1 dBFS limiter).
    pub rec_voice_clarity: bool,
    pub rec_system_audio: bool,
    pub rec_cursor: bool,
    /// Repeat the last frame while nothing changes, so editors (Premiere, Resolve) stay in
    /// sync. Off = lighter and smaller files, fine for players and YouTube.
    pub rec_constant_fps: bool,
    /// Include Sky Shot's own windows, notification card, and area frame in captures and
    /// recordings (for tutorials/demos of the app). Off by default so pop-ups stay hidden.
    pub rec_show_self: bool,
    /// Linux/Wayland: the desktop's token for the screen it let us record, so its "share your
    /// screen" dialog shows only the first time.
    pub rec_portal_token: String,
}

/// Record hotkey: Ctrl+Alt+R (Option+R on a Mac). Not Ctrl+Shift+R (browsers' hard reload,
/// which a global hotkey would steal) nor Win+Alt+R (Game Bar's record).
pub fn default_record_hotkey(mac: bool) -> &'static str {
    if mac { "Alt+KeyR" } else { "Ctrl+Alt+KeyR" }
}

/// Default hotkeys, as short as each system allows:
/// - Windows: PrtSc alone (like Lightshot), when Windows 11's "Print screen opens Snipping Tool"
///   is off; with it on, both would open, so Ctrl+PrtSc (Settings offers a one-click switch).
/// - macOS: Macs have no PrtSc key (the old PrtSc defaults showed "Active" but could never be
///   pressed) and no spare single key (F-keys need fn), so Option+S / Option+T. Cmd+letter
///   would take an app shortcut everywhere; Option+S / T only type ß and †.
/// - Linux: Ctrl+PrtSc; the desktop's own screenshot tool owns PrtSc there.
pub fn default_hotkeys(mac: bool, prtsc_free: bool) -> (&'static str, &'static str) {
    if mac {
        ("Alt+KeyS", "Alt+KeyT")
    } else if prtsc_free {
        ("PrintScreen", "Ctrl+PrintScreen")
    } else {
        // Not Shift+PrtSc: Lightshot owns it, so it fails to register while Lightshot runs.
        ("Ctrl+PrintScreen", "Ctrl+Shift+PrintScreen")
    }
}

/// This system's defaults.
pub fn system_hotkeys() -> (&'static str, &'static str) {
    default_hotkeys(cfg!(target_os = "macos"), cfg!(windows) && !crate::hotkeys::snipping_owns_prtsc())
}

/// Saved hotkeys a Mac can't press (PrtSc, from before 1.1.1) go back to the Mac defaults.
/// Returns whether anything changed.
pub fn fix_for_mac(s: &mut Settings, mac: bool) -> bool {
    if !mac {
        return false;
    }
    let (capture, text) = default_hotkeys(true, false);
    let mut changed = false;
    for (accel, default) in [(&mut s.hotkey_capture, capture), (&mut s.hotkey_text, text)] {
        if accel.contains("PrintScreen") {
            *accel = default.into();
            changed = true;
        }
    }
    changed
}

impl Default for Settings {
    fn default() -> Self {
        let (capture, text) = system_hotkeys();
        Self {
            hotkey_capture: capture.into(),
            hotkey_text: text.into(),
            save_dir: String::new(),
            history_days: 30,
            ai_provider: "claude".into(),
            pinning: false,
            shelf_side: crate::shelf::Side::Left,
            tap_key: String::new(),
            wayland_shortcuts_declined: false,
            hotkey_record: default_record_hotkey(cfg!(target_os = "macos")).into(),
            rec_dir: String::new(),
            rec_fps: 0,
            rec_quality: crate::recorder::Quality::Standard,
            rec_max_height: 0,
            // Tutorials: your voice and the app's sound, both on.
            rec_mic: true,
            rec_mic_device: String::new(),
            rec_voice_clarity: true,
            rec_system_audio: true,
            rec_cursor: true,
            rec_constant_fps: true,
            rec_show_self: false,
            rec_portal_token: String::new(),
        }
    }
}

/// Folder recordings are saved to, resolving the default when unset.
pub fn rec_dir(app: &AppHandle, settings: &Settings) -> PathBuf {
    if settings.rec_dir.is_empty() {
        app.path()
            .video_dir()
            .unwrap_or_else(|_| app.path().home_dir().unwrap_or_default())
            .join("Sky Shot")
    } else {
        PathBuf::from(&settings.rec_dir)
    }
}

fn file(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .expect("no app config dir")
        .join("settings.json")
}

pub fn exists(app: &AppHandle) -> bool {
    file(app).exists()
}

/// Settings from the file's contents. A file that exists but can't be read or parsed (locked
/// by antivirus, hand-edited, written by a newer version) gives defaults that keep History
/// forever: the 30-day default would make the startup prune delete shots the user kept.
/// Returns whether the file was unusable.
fn parse(read: std::io::Result<String>) -> (Settings, bool) {
    match read.map(|s| serde_json::from_str::<Settings>(&s)) {
        Ok(Ok(s)) => (s, false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), false),
        _ => (Settings { history_days: 0, ..Settings::default() }, true),
    }
}

pub fn load(app: &AppHandle) -> Settings {
    let path = file(app);
    let (mut s, bad) = parse(fs::read_to_string(&path));
    if bad {
        // Keep the user's file: the next change would otherwise write defaults over it.
        let _ = fs::copy(&path, path.with_extension("json.bad"));
        crate::log!("[settings] {} unreadable; using defaults (kept a copy as settings.json.bad)", path.display());
    }
    if fix_for_mac(&mut s, cfg!(target_os = "macos")) {
        let _ = save(app, &s);
    }
    s
}

pub fn save(app: &AppHandle, settings: &Settings) -> Result<(), String> {
    let path = file(app);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    // Write then rename: a half-written file would load as defaults (30-day History), and the
    // startup prune would then delete shots the user kept forever.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Change settings, save, and keep the in-memory copy in step. The lock is held through the
/// save, so two changes at once (a Settings click and a shelf drag) can't undo each other.
pub fn update(app: &AppHandle, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let state = app.state::<crate::state::AppState>();
    let mut current = state.settings.lock().unwrap();
    let mut next = current.clone();
    change(&mut next);
    save(app, &next)?;
    *current = next.clone();
    Ok(next)
}

/// Folder screenshots are saved to, resolving the default when unset.
pub fn save_dir(app: &AppHandle, settings: &Settings) -> PathBuf {
    if settings.save_dir.is_empty() {
        app.path()
            .picture_dir()
            .unwrap_or_else(|_| app.path().home_dir().unwrap_or_default())
            .join("Screenshots")
    } else {
        PathBuf::from(&settings.save_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs_get_pressable_hotkeys() {
        let mut s = Settings { hotkey_capture: "Ctrl+PrintScreen".into(), hotkey_text: "Ctrl+Shift+PrintScreen".into(), ..Settings::default() };
        assert!(!fix_for_mac(&mut s.clone(), false)); // Windows/Linux keep PrtSc
        assert!(fix_for_mac(&mut s, true));
        assert_eq!((s.hotkey_capture.as_str(), s.hotkey_text.as_str()), ("Alt+KeyS", "Alt+KeyT"));
        // A key the user picked on the Mac stays.
        s.hotkey_capture = "Alt+KeyS".into();
        assert!(!fix_for_mac(&mut s, true));
        assert_eq!(s.hotkey_capture, "Alt+KeyS");
    }

    #[test]
    fn saved_hotkeys_survive_new_defaults() {
        // Existing installs: settings.json is written on first run with both hotkeys, so the
        // new (shorter) defaults only reach new installs.
        let s: Settings = serde_json::from_str(r#"{"hotkeyCapture":"Ctrl+PrintScreen","hotkeyText":"Alt+KeyS"}"#).unwrap();
        assert_eq!((s.hotkey_capture.as_str(), s.hotkey_text.as_str()), ("Ctrl+PrintScreen", "Alt+KeyS"));
        // A file without them (hand-edited) gets this system's defaults.
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!((s.hotkey_capture.as_str(), s.hotkey_text.as_str()), system_hotkeys());
    }

    #[test]
    fn unreadable_settings_keep_history_forever() {
        use std::io::{Error, ErrorKind};
        let (s, bad) = parse(Err(Error::from(ErrorKind::NotFound)));
        assert!(!bad && s.history_days == 30, "first run gets the normal default");
        for read in [Err(Error::from(ErrorKind::PermissionDenied)), Ok(r#"{"historyDays":"30"}"#.into()), Ok("{\"hotkeyCapture\":".into())] {
            let (s, bad) = parse(read);
            assert!(bad && s.history_days == 0, "an unusable file must not shorten retention");
        }
        let (s, bad) = parse(Ok(r#"{"historyDays":7}"#.into()));
        assert!(!bad && s.history_days == 7);
    }

    #[test]
    fn defaults_are_short_and_valid() {
        assert_eq!(default_hotkeys(false, true), ("PrintScreen", "Ctrl+PrintScreen"));
        assert_eq!(default_hotkeys(false, false), ("Ctrl+PrintScreen", "Ctrl+Shift+PrintScreen"));
        assert!(!Settings::default().rec_show_self, "Sky Shot stays hidden from captures by default");
        assert!(Settings::default().rec_voice_clarity, "Voice Clarity defaults on for mic");
        assert!(Settings::default().rec_mic_device.is_empty(), "mic device defaults to system default");
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.rec_show_self, "existing settings.json without recShowSelf keeps it off");
        assert!(old.rec_voice_clarity, "existing settings.json without recVoiceClarity defaults it on");
        for (mac, free) in [(true, false), (false, true), (false, false)] {
            let (a, b) = default_hotkeys(mac, free);
            assert_ne!(crate::hotkeys::parse(a).ok(), crate::hotkeys::parse(b).ok());
            for k in [a, b] {
                assert!(crate::hotkeys::validate(k).is_ok(), "{k}");
            }
            // The record hotkey is valid and never one of the other two.
            let r = default_record_hotkey(mac);
            assert!(crate::hotkeys::validate(r).is_ok(), "{r}");
            assert!(![a, b].iter().any(|k| crate::hotkeys::parse(k).ok() == crate::hotkeys::parse(r).ok()));
        }
    }
}
