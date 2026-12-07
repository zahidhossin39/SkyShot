use crate::{capture, hotkeys, state::AppState, Mode};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

/// The Record item; its text flips to Stop while recording.
static RECORD_ITEM: std::sync::Mutex<Option<MenuItem<tauri::Wry>>> = std::sync::Mutex::new(None);
/// The menu and its Pause item, which is in the menu only while recording.
static PAUSE: std::sync::Mutex<Option<(Menu<tauri::Wry>, MenuItem<tauri::Wry>)>> = std::sync::Mutex::new(None);
/// The tray icon as shipped (the stars), drawn on for the recording dot.
const ICON: tauri::image::Image<'static> = tauri::include_image!("icons/tray.png");

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let capture_i = MenuItem::with_id(app, "capture", "Capture region", true, None::<&str>)?;
    let text_i = MenuItem::with_id(app, "text", "Grab text", true, None::<&str>)?;
    let record_i = MenuItem::with_id(app, "record", "Record screen", true, None::<&str>)?;
    let pin_i = CheckMenuItem::with_id(app, "pinning", "Pin shots to shelf", true, crate::shelf::pinning(app), None::<&str>)?;
    let history_i = MenuItem::with_id(app, "history", "Gallery…", true, None::<&str>)?;
    let settings_i = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &capture_i,
            &text_i,
            &record_i,
            &pin_i,
            &PredefinedMenuItem::separator(app)?,
            &history_i,
            &settings_i,
            &quit_i,
        ],
    )?;
    *app.state::<AppState>().pin_item.lock().unwrap() = Some(pin_i);
    *app.state::<AppState>().tray_items.lock().unwrap() = Some((capture_i, text_i));
    *RECORD_ITEM.lock().unwrap() = Some(record_i);
    let pause_i = MenuItem::with_id(app, "pause", "Pause recording", true, None::<&str>)?;
    *PAUSE.lock().unwrap() = Some((menu.clone(), pause_i));
    refresh_labels(app);

    // The "hidden icon" (src-tauri/icons/tray.png, 64x64): the stars alone on transparency,
    // cropped tight for crisp HiDPI scaling across Windows/macOS/Linux tray slots. The app icon
    // keeps its sky background for taskbar/Start. Embedded at compile time; build.rs watches icons/.
    TrayIconBuilder::with_id("main")
        .icon(ICON)
        .tooltip("Sky Shot")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "capture" => capture::start(app, Mode::Capture),
            "text" => capture::start(app, Mode::Text),
            "record" if crate::record::active() => crate::record::stop(app),
            "record" => capture::start(app, Mode::Record),
            "pause" => crate::record::toggle_pause(app),
            "pinning" => crate::shelf::set_pinning(app, !crate::shelf::pinning(app)),
            "history" => crate::open_gallery(app),
            "settings" => crate::open_settings(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // While recording there is no bar on screen: a click brings Pause and Stop back.
                if crate::record::active() {
                    crate::record::show_controls(tray.app_handle());
                } else {
                    capture::start(tray.app_handle(), Mode::Capture);
                }
            }
        })
        .build(app)?;
    Ok(())
}

/// Hover text; empty = just the app name. The recording timer updates it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn set_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(if text.is_empty() { "Sky Shot" } else { text }));
    }
}

/// Recording state on the tray: `None` = not recording (plain icon), `Some(paused)` = a red
/// dot (amber when paused) on the icon and a Pause item in the menu.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn set_recording(app: &AppHandle, state: Option<bool>) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let icon = match state {
        None => ICON,
        Some(paused) => {
            let (w, h) = (ICON.width(), ICON.height());
            let color = if paused { [255, 176, 32, 255] } else { [255, 59, 48, 255] };
            tauri::image::Image::new_owned(with_dot(ICON.rgba(), w, h, color), w, h)
        }
    };
    let _ = tray.set_icon(Some(icon));
    if let Some((menu, item)) = PAUSE.lock().unwrap().as_ref() {
        let listed = menu.get("pause").is_some();
        match state {
            Some(paused) => {
                let _ = item.set_text(format!("{}	{}", if paused { "Resume recording" } else { "Pause recording" }, hotkeys::pretty(hotkeys::PAUSE)));
                if !listed {
                    let _ = menu.insert(item, 3); // right after Record (Stop recording)
                }
            }
            None if listed => {
                let _ = menu.remove(item);
            }
            None => {}
        }
    }
}

/// A notification-style dot in the bottom-right corner, with a transparent gap around it so
/// it reads on any taskbar color.
fn with_dot(rgba: &[u8], w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let r = w.min(h) as f32 * 0.24;
    let gap = r + w.min(h) as f32 * 0.08;
    let (cx, cy) = (w as f32 - r - 0.5, h as f32 - r - 0.5);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let i = ((y * w + x) * 4) as usize;
            if d <= r {
                out[i..i + 4].copy_from_slice(&color);
            } else if d <= gap {
                out[i + 3] = 0;
            }
        }
    }
    out
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn supports_macos_native_accel(accel: &str) -> bool {
    let trimmed = accel.trim();
    if trimmed.is_empty() {
        return false;
    }
    // PrintScreen/ScrollLock/Pause map to opaque private-use Unicode glyphs in NSMenu.
    let key = trimmed.rsplit('+').next().unwrap_or(trimmed).trim();
    !matches!(key, "PrintScreen" | "ScrollLock" | "Pause")
        && hotkeys::parse(trimmed).is_ok()
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn update_shortcut_item(item: &MenuItem<tauri::Wry>, base: &str, action: &str, accel: &str) {
    #[cfg(target_os = "macos")]
    {
        if supports_macos_native_accel(accel) && item.set_accelerator(Some(accel)).is_ok() {
            let _ = item.set_text(base);
            return;
        }
        let _ = item.set_accelerator(None::<&str>);
        let label = hotkeys::display_label(action, accel);
        let _ = item.set_text(if label.is_empty() {
            base.to_string()
        } else {
            format!("{base} ({label})")
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let label = hotkeys::display_label(action, accel);
        let _ = item.set_text(if label.is_empty() {
            base.to_string()
        } else {
            format!("{base}\t{label}")
        });
    }
}

/// Show the current hotkeys next to the menu items.
pub fn refresh_labels(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().clone();
    if let Some((capture_i, text_i)) = state.tray_items.lock().unwrap().as_ref() {
        update_shortcut_item(capture_i, "Capture region", "capture", &settings.hotkey_capture);
        update_shortcut_item(text_i, "Grab text", "text", &settings.hotkey_text);
    }
    if let Some(record_i) = RECORD_ITEM.lock().unwrap().as_ref() {
        let base = if crate::record::active() { "Stop recording" } else { "Record screen" };
        update_shortcut_item(record_i, base, "record", &settings.hotkey_record);
    }
}

#[cfg(test)]
mod tests {
    use super::{supports_macos_native_accel, with_dot};

    #[test]
    fn recording_dot_sits_bottom_right_with_a_gap() {
        let (w, h) = (64, 64);
        let out = with_dot(&vec![255u8; (w * h * 4) as usize], w, h, [255, 0, 0, 255]);
        let px = |x: u32, y: u32| &out[((y * w + x) * 4) as usize..][..4];
        assert_eq!(px(52, 52), [255, 0, 0, 255], "dot");
        assert_eq!(px(10, 10), [255, 255, 255, 255], "icon untouched away from it");
        assert_eq!(px(52, 30)[3], 0, "transparent ring around the dot");
    }

    #[test]
    fn macos_tray_accel_skips_non_mac_keys() {
        assert!(supports_macos_native_accel("Alt+KeyS"));
        assert!(supports_macos_native_accel("Alt+Shift+KeyS"));
        assert!(supports_macos_native_accel("Super+KeyC"));
        assert!(!supports_macos_native_accel("Ctrl+PrintScreen"));
        assert!(!supports_macos_native_accel(""));
    }
}
