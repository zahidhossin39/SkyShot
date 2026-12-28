//! Sky Shot's own notification card (bottom-right, app-styled), used instead of the OS
//! notification: the OS one showed "Windows PowerShell" for the dev build and looked foreign.
//! It also carries live progress for scrolling capture (with a Stop button).
//! The window is excluded from screen capture (`content_protected`), so it never shows up in a
//! screenshot or a scrolling-capture stitch, even when it sits over the area being captured.

use serde::Serialize;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const LABEL: &str = "toast";
/// Whether the card is invisible to screen capture here (Windows: WDA_EXCLUDEFROMCAPTURE,
/// macOS: sharingType none). Linux has no such flag, so the live card would be stitched in.
pub const HIDDEN_FROM_CAPTURE: bool = cfg!(any(windows, target_os = "macos"));
/// Card size in logical px, plus room for its shadow (the page draws the card inset by 12 px).
/// Tall enough for a second row of action buttons (Copy / Save / Open) without squeezing text.
const WIN_W: f64 = 424.0;
const WIN_H: f64 = 136.0;
/// Gap from the work area's edge (above the taskbar), logical px.
const MARGIN: f64 = 12.0;

struct LastImage {
    rgba: Arc<Vec<u8>>,
    width: u32,
    height: u32,
    png: Option<Vec<u8>>,
}

/// The most recent screenshot shown in a done card, kept only while the card is up so the
/// Copy and Save buttons work instantaneously, then freed when the card hides.
static LAST_IMAGE: Mutex<Option<LastImage>> = Mutex::new(None);
/// Monotonic id stamped on every non-refresh toast so a late `toast_hide` from a fading
/// previous card can never hide or wipe a newer card.
static TOAST_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn set_last_image(rgba: Arc<Vec<u8>>, width: u32, height: u32, png: Option<Vec<u8>>) {
    *LAST_IMAGE.lock().unwrap() = Some(LastImage { rgba, width, height, png });
}

pub fn clear_last_image() {
    *LAST_IMAGE.lock().unwrap() = None;
}

fn should_hide(id: Option<u64>) -> bool {
    id.is_none_or(|n| n == TOAST_SEQ.load(Ordering::SeqCst))
}

pub fn copy_last_image() -> Result<(), String> {
    let img = {
        let guard = LAST_IMAGE.lock().unwrap();
        let i = guard.as_ref().ok_or("Screenshot is no longer available — open it in Gallery.")?;
        (Arc::clone(&i.rgba), i.width, i.height)
    };
    crate::output::copy_image(&img.0, img.1, img.2)
}

pub fn save_last_image(app: &AppHandle) -> Result<String, String> {
    let (rgba, width, height, png) = {
        let guard = LAST_IMAGE.lock().unwrap();
        let img = guard.as_ref().ok_or("Screenshot is no longer available — open it in Gallery.")?;
        (Arc::clone(&img.rgba), img.width, img.height, img.png.clone())
    };
    let (path, encoded) = crate::output::save_default_png(app, &rgba, width, height, png.as_deref())?;
    if let Some(img) = LAST_IMAGE.lock().unwrap().as_mut()
        && img.png.is_none()
    {
        img.png = Some(encoded);
    }
    Ok(path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string()))
}

#[derive(Clone, Serialize, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Toast {
    /// "progress" (spinner, stays up), "done" (tick), "info", "error", "recording" (the
    /// Stop / Pause bar of a screen recording: up a few seconds at the start and when the
    /// tray icon is clicked).
    pub kind: &'static str,
    pub title: String,
    pub body: String,
    /// A Stop button (scrolling capture).
    pub stoppable: bool,
    /// Small PNG preview as a data: URL.
    pub thumb: Option<String>,
    /// Recording bar: whether it's paused (the button then says Resume).
    pub paused: bool,
    /// Done card: show a Copy button (re-copies the screenshot or video file).
    pub can_copy: bool,
    /// Done card: show a Save button (saves the screenshot to the Screenshots folder).
    pub can_save: bool,
    /// Done card for a video: enables the Rename button and tells Copy to copy the MP4 file.
    pub is_video: bool,
    /// Done card for a video: its current filename without `.mp4`, enabling the Rename button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_name: Option<String>,
    /// Done card for a video: open the name box immediately (no auto-hide until confirmed/closed).
    pub ask_name: bool,
    /// Monotonic id stamped by `show()`, echoed back by `toast_hide` to ignore stale hides.
    pub id: u64,
    /// Only refreshes a card already on screen (the recording timer); never brings one back.
    pub refresh: bool,
}

/// Whether the card is invisible to screen capture right now (Windows: WDA_EXCLUDEFROMCAPTURE,
/// macOS: sharingType none; off when the user enables "Show Sky Shot in recordings").
pub fn hidden_from_capture(app: &AppHandle) -> bool {
    HIDDEN_FROM_CAPTURE && !app.state::<crate::state::AppState>().settings.lock().unwrap().rec_show_self
}

/// Pre-create the hidden window (setup runs on the main thread; building windows from other
/// threads or sync commands deadlocks WebView2).
pub fn create(app: &AppHandle) {
    let show_self = app.state::<crate::state::AppState>().settings.lock().unwrap().rec_show_self;
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("toast.html".into()))
        .title("Sky Shot")
        .inner_size(WIN_W, WIN_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(false) // never take focus from what the user is doing
        .focusable(false)
        .content_protected(!show_self) // invisible unless "Show Sky Shot in recordings" is on
        .visible(false)
        .build();
    if let Err(e) = built {
        crate::log!("[toast] window failed: {e}");
    }
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

/// Bottom-right of the work area of the monitor under the cursor.
fn place(app: &AppHandle, win: &WebviewWindow) {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let k = m.scale_factor();
    let area = m.work_area();
    let (w, h) = ((WIN_W * k) as i32, (WIN_H * k) as i32);
    let x = area.position.x + area.size.width as i32 - w - (MARGIN * k) as i32;
    let y = area.position.y + area.size.height as i32 - h - (MARGIN * k) as i32;
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

pub fn show(app: &AppHandle, mut toast: Toast) {
    toast.id = TOAST_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(win) = window(app) else {
        // No window (it failed to build): fall back to the OS notification.
        use tauri_plugin_notification::NotificationExt;
        let _ = app.notification().builder().title(&toast.title).body(&toast.body).show();
        return;
    };
    if !win.is_visible().unwrap_or(false) {
        place(app, &win);
        let _ = win.show();
    }
    let _ = win.emit_to(LABEL, "toast", toast);
}

/// Updates the card only if it's showing (the page drops it if the card is on its way out).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn update(app: &AppHandle, toast: Toast) {
    if let Some(win) = window(app).filter(|w| w.is_visible().unwrap_or(false)) {
        let id = TOAST_SEQ.load(Ordering::SeqCst);
        let _ = win.emit_to(LABEL, "toast", Toast { id, refresh: true, ..toast });
    }
}

pub fn hide(app: &AppHandle, id: Option<u64>) {
    if !should_hide(id) {
        return;
    }
    clear_last_image();
    if let Some(win) = window(app) {
        let _ = win.set_focusable(false);
        let _ = win.hide();
    }
}

/// Temporarily allow keyboard focus on the toast while the user renames a saved video.
pub fn set_focusable(app: &AppHandle, focusable: bool) {
    if let Some(win) = window(app) {
        let _ = win.set_focusable(focusable);
        if focusable {
            let _ = win.set_focus();
        }
    }
}

pub fn info(app: &AppHandle, title: &str, body: &str) {
    show(app, Toast { kind: "info", title: title.into(), body: body.into(), stoppable: false, ..Default::default() });
}

pub fn error(app: &AppHandle, title: &str, body: &str) {
    show(app, Toast { kind: "error", title: title.into(), body: body.into(), ..Default::default() });
}

pub fn progress(app: &AppHandle, title: &str, body: &str, stoppable: bool) {
    show(app, Toast { kind: "progress", title: title.into(), body: body.into(), stoppable, ..Default::default() });
}

/// A small preview for the card: the top of the image, 2x the card's 56 px slot so it stays sharp.
pub fn thumb(rgba: &[u8], width: u32, height: u32) -> Option<String> {
    use base64::Engine;
    let tw = 112u32.min(width.max(1));
    let th = ((height as u64 * tw as u64 / width.max(1) as u64) as u32).clamp(1, 140);
    let crop_h = ((th as u64 * width as u64 / tw as u64) as u32).min(height);
    // Copy only the top rows (contiguous in RGBA): a long capture is 100+ MB.
    let top_bytes = rgba.get(..width as usize * crop_h as usize * 4)?;
    let top = image::RgbaImage::from_raw(width, crop_h, top_bytes.to_vec())?;
    let small = image::imageops::resize(&top, tw, th, image::imageops::FilterType::Triangle);
    let mut png = Vec::new();
    small.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_keeps_the_top_of_a_long_image() {
        let (w, h) = (1000u32, 9000u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        rgba[..(w * 100 * 4) as usize].fill(0); // a black band at the top
        let url = thumb(&rgba, w, h).unwrap();
        let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, url.trim_start_matches("data:image/png;base64,")).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (112, 140), "capped height, not squashed");
        assert_eq!(img.get_pixel(50, 2)[0], 0, "starts at the top of the shot");
        assert!(img.get_pixel(50, 139)[0] > 200);
    }

    #[test]
    fn stale_hide_does_not_clear_newer_toast() {
        let old_id = TOAST_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let new_id = TOAST_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        set_last_image(Arc::new(vec![1, 2, 3, 4]), 1, 1, None);
        assert!(!should_hide(Some(old_id)), "late hide from previous toast must be ignored");
        assert!(LAST_IMAGE.lock().unwrap().is_some());
        assert!(should_hide(Some(new_id)), "matching hide id is accepted");
        clear_last_image();
    }
}
