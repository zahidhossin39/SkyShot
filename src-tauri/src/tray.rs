use crate::{capture, hotkeys, state::AppState, Mode};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

/// The Record item; its text flips to Stop while recording.
static RECORD_ITEM: std::sync::Mutex<Option<MenuItem<tauri::Wry>>> = std::sync::Mutex::new(None);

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
    refresh_labels(app);

    // The "hidden icon" (src-tauri/icons/tray.png, 64x64): the stars alone on transparency,
    // cropped tight for crisp HiDPI scaling across Windows/macOS/Linux tray slots. The app icon
    // keeps its sky background for taskbar/Start. Embedded at compile time; build.rs watches icons/.
    TrayIconBuilder::with_id("main")
        .icon(tauri::include_image!("icons/tray.png"))
        .tooltip("Sky Shot")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "capture" => capture::start(app, Mode::Capture),
            "text" => capture::start(app, Mode::Text),
            "record" if crate::record::active() => crate::record::stop(app),
            "record" => capture::start(app, Mode::Record),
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
                capture::start(tray.app_handle(), Mode::Capture);
            }
        })
        .build(app)?;
    Ok(())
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
    use super::supports_macos_native_accel;

    #[test]
    fn macos_tray_accel_skips_non_mac_keys() {
        assert!(supports_macos_native_accel("Alt+KeyS"));
        assert!(supports_macos_native_accel("Alt+Shift+KeyS"));
        assert!(supports_macos_native_accel("Super+KeyC"));
        assert!(!supports_macos_native_accel("Ctrl+PrintScreen"));
        assert!(!supports_macos_native_accel(""));
    }
}
