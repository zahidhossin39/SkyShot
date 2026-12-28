mod ai;
mod applog;
mod capture;
mod history;
mod hotkeys;
mod ocr;
mod os;
mod output;
mod record;
// pub: examples/rec_engine.rs drives the engine on its own (measurements, tests).
pub mod recorder;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod portal_keys;
mod screens;
mod scroll;
mod settings;
mod shelf;
mod state;
mod tap_key;
mod toast;
mod tray;
mod update;

use serde::{Deserialize, Serialize};
use state::AppState;
use std::sync::{atomic::Ordering, Arc, Mutex};
use tauri::{
    ipc::{InvokeBody, Request},
    AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Normal capture: select, edit, copy/save.
    Capture,
    /// Instant text grab: select -> OCR -> clipboard.
    Text,
    /// Screen recording: select an area or click a window -> recording starts.
    Record,
}

pub fn open_settings(app: &AppHandle) {
    open_settings_at(app, None);
}

/// Settings on its Gallery page (tray "Gallery…", a screenshot's done card).
pub fn open_gallery(app: &AppHandle) {
    open_settings_at(app, Some("gallery"));
}

/// The Gallery's list changed: it reloads if it is open.
pub fn gallery_changed(app: &AppHandle) {
    let _ = app.emit_to("settings", "history:changed", ());
}

fn open_settings_at(app: &AppHandle, page: Option<&str>) {
    if let Some(w) = app.get_webview_window("settings") {
        *app.state::<AppState>().pending_settings_page.lock().unwrap() = None;
        if let Some(page) = page {
            let _ = app.emit_to("settings", "settings:page", page);
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    *app.state::<AppState>().pending_settings_page.lock().unwrap() = page.map(str::to_string);
    let url = format!("settings.html{}", page.map(|p| format!("#{p}")).unwrap_or_default());
    let show_self = app.state::<AppState>().settings.lock().unwrap().rec_show_self;
    if let Ok(win) = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(url.into()))
        .title("Sky Shot Settings")
        .inner_size(1040.0, 620.0) // the Gallery's 3 columns; 620 tall still fits a 1080p laptop at 150%
        .min_inner_size(720.0, 520.0)
        .resizable(true)
        .maximizable(true)
        .content_protected(!show_self)
        .center()
        .build()
    {
        let handle = app.clone();
        win.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed) {
                record::stop_mic_meter();
                if unpause_if_paused(&handle.state::<AppState>().hotkeys_paused) {
                    hotkeys::register_all(&handle);
                }
            }
        });
    }
}

fn unpause_if_paused(paused: &std::sync::atomic::AtomicBool) -> bool {
    paused.swap(false, Ordering::SeqCst)
}

/// Add a finished capture to history in the background (it runs OCR), and to the shelf if pinning is on.
/// Reuses `png` if already encoded when saving to disk so full-res PNG encoding runs only once.
fn remember(app: &AppHandle, rgba: Arc<Vec<u8>>, width: u32, height: u32, png: Option<Vec<u8>>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let png = match png {
            Some(bytes) => bytes,
            None => match output::encode_png(&rgba, width, height) {
                Ok(bytes) => bytes,
                Err(e) => {
                    crate::log!("[remember] png encode failed: {e}");
                    return;
                }
            },
        };
        if shelf::pinning(&app) {
            shelf::add(&app, &rgba, width, height, &png);
        }
        if let Err(e) = history::add(&app, &rgba, width, height, &png) {
            crate::log!("[history] save failed: {e}");
        }
    });
}

/// The byte span a `Range: bytes=a-b` header asks for, clamped to the file (`b` inclusive).
/// Players ask for the start, then jump around as you seek. Capped per reply so a long video
/// is never read into memory whole.
fn byte_range(header: Option<&str>, len: u64) -> Option<(u64, u64)> {
    const MAX: u64 = 4 << 20;
    if len == 0 {
        return None;
    }
    let (a, b) = header?.strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    let (start, end) = match (a.parse::<u64>().ok(), b.parse::<u64>().ok()) {
        (Some(s), Some(e)) => (s, e.min(len - 1)),
        (Some(s), None) => (s, len - 1),
        (None, Some(n)) => (len.saturating_sub(n), len - 1), // the last n bytes
        (None, None) => return None,
    };
    (start <= end).then(|| (start, end.min(start + MAX - 1)))
}

fn video_response(path: &std::path::Path, range: Option<&str>) -> tauri::http::Result<tauri::http::Response<Vec<u8>>> {
    use std::io::{Read, Seek, SeekFrom};
    let not_found = || tauri::http::Response::builder().status(404).body(Vec::new());
    let Ok(mut f) = std::fs::File::open(path) else { return not_found() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    // No range: the start, as a partial reply, so the player keeps asking for the rest.
    let Some((start, end)) = byte_range(Some(range.unwrap_or("bytes=0-")), len) else {
        // Never the whole file instead: a long recording is gigabytes.
        return tauri::http::Response::builder().status(416).header("Content-Range", format!("bytes */{len}")).body(Vec::new());
    };
    let mut buf = vec![0; (end + 1 - start) as usize];
    if f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut buf)).is_err() {
        return not_found();
    }
    tauri::http::Response::builder()
        .status(206)
        .header("Content-Type", "video/mp4")
        .header("Accept-Ranges", "bytes")
        .header("Content-Range", format!("bytes {start}-{end}/{len}"))
        .body(buf)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowRole {
    Overlay,
    Settings,
    Shelf,
    Toast,
}

fn check_window_role(label: &str, allowed: &[WindowRole]) -> Result<(), String> {
    let role = match label {
        "settings" => Some(WindowRole::Settings),
        "shelf" => Some(WindowRole::Shelf),
        "toast" => Some(WindowRole::Toast),
        _ => label
            .strip_prefix("overlay-")
            .filter(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
            .map(|_| WindowRole::Overlay),
    };
    if matches!(role, Some(r) if allowed.contains(&r)) {
        Ok(())
    } else {
        Err(format!("command not permitted from window '{label}'"))
    }
}

pub(crate) fn require_window(window: &WebviewWindow, allowed: &[WindowRole]) -> Result<(), String> {
    check_window_role(window.label(), allowed)
}

fn allowed_frame_origin(origin: Option<&str>) -> &'static str {
    #[cfg(dev)]
    match origin {
        Some("http://localhost:1430") => return "http://localhost:1430",
        Some("http://127.0.0.1:1430") => return "http://127.0.0.1:1430",
        _ => {}
    }
    match origin {
        Some("http://tauri.localhost") => "http://tauri.localhost",
        Some("https://tauri.localhost") => "https://tauri.localhost",
        Some("tauri://localhost") => "tauri://localhost",
        _ if cfg!(windows) => "http://tauri.localhost",
        _ => "tauri://localhost",
    }
}

/// Expected byte length for an RGBA image, guarding against zero dimensions and `u32`/`usize` overflow.
pub(crate) fn rgba_byte_len(w: u32, h: u32) -> Result<usize, String> {
    if w == 0 || h == 0 {
        return Err("image is empty".into());
    }
    usize::try_from(w)
        .ok()
        .and_then(|w| usize::try_from(h).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "image size overflows".into())
}

/// Raw RGBA image sent from the overlay, with its size in headers.
fn raw_image(request: &Request<'_>) -> Result<(Vec<u8>, u32, u32), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected raw image bytes".into());
    };
    let header = |name: &str| -> Result<u32, String> {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("missing header {name}"))
    };
    let (w, h) = (header("x-width")?, header("x-height")?);
    let expected = rgba_byte_len(w, h)?;
    if bytes.len() != expected {
        return Err("image size does not match".into());
    }
    Ok((bytes.clone(), w, h))
}

// ---------- overlay commands ----------

#[tauri::command]
fn overlay_pending(app: AppHandle, window: WebviewWindow) -> Result<Option<capture::OpenPayload>, String> {
    require_window(&window, &[WindowRole::Overlay])?;
    Ok(capture::pending(&app, window.label()))
}

#[tauri::command]
async fn overlay_frame(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let frame = capture::take_frame(&app, window.label()).ok_or("no frame")?;
    // Async command, so waiting here doesn't block the main thread `with_webview` runs on.
    let (tx, rx) = std::sync::mpsc::channel();
    window
        .with_webview(move |wv| {
            let _ = tx.send(capture::post_frame(&wv, &frame.rgba));
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

#[tauri::command]
fn overlay_shown(app: AppHandle, window: WebviewWindow) -> Result<u128, String> {
    require_window(&window, &[WindowRole::Overlay])?;
    Ok(capture::shown(&app, &window))
}

#[tauri::command]
fn overlay_hide(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    capture::hide(&app);
    Ok(())
}

#[tauri::command]
fn overlay_close(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    capture::close(&app);
    Ok(())
}

#[tauri::command]
async fn ocr_image(window: WebviewWindow, request: Request<'_>) -> Result<ocr::Ocr, String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let (rgba, w, h) = raw_image(&request)?;
    tauri::async_runtime::spawn_blocking(move || ocr::recognize(&rgba, w, h))
        .await
        .map_err(|e| e.to_string())?
}

/// Re-read the selection with the user's AI provider. Only this one image is sent.
#[tauri::command]
async fn ai_reread(app: AppHandle, window: WebviewWindow, request: Request<'_>) -> Result<String, String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let (rgba, w, h) = raw_image(&request)?;
    let provider = app.state::<AppState>().settings.lock().unwrap().ai_provider.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let key = ai::key(&provider)
            .ok_or_else(|| format!("No {} API key yet. Add one in Settings → AI re-read.", ai::label(&provider)))?;
        ai::reread(&provider, &key, &rgba, w, h)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn copy_text(window: WebviewWindow, text: String) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay, WindowRole::Settings])?;
    output::copy_text(&text)
}

/// Smart action: open a link found by OCR in the default browser. The text came from a
/// screenshot and could be anything, so only http(s) links, passed as an argument (no shell).
#[tauri::command]
fn open_url(app: AppHandle, window: WebviewWindow, url: String) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    if !is_web_link(&url) {
        return Err("Not a web link".into());
    }
    capture::close(&app); // the overlay is always on top and would hide the browser
    os::open(&url)
}

fn is_web_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"')
}

#[cfg(test)]
#[test]
fn only_web_links_open() {
    assert!(is_web_link("https://tauri.app/start"));
    assert!(is_web_link("HTTP://example.com/a?b=1"));
    for bad in ["file:///C:/Windows/System32/calc.exe", "javascript:alert(1)", "ms-settings:", "https://a.io\" & calc", "https://a b"] {
        assert!(!is_web_link(bad), "{bad}");
    }
}

/// Instant text grab: close overlay right away, then OCR and copy.
#[tauri::command]
async fn grab_text(app: AppHandle, window: WebviewWindow, request: Request<'_>) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let (rgba, w, h) = raw_image(&request)?;
    capture::close(&app);
    tauri::async_runtime::spawn_blocking(move || {
        match ocr::recognize(&rgba, w, h).map(|o| o.text) {
            Ok(text) if !text.trim().is_empty() => {
                output::copy_text(&text)?;
                let preview: String = text.chars().take(80).collect();
                output::notify(&app, &format!("Copied {} characters", text.chars().count()), &preview);
            }
            Ok(_) => output::notify(&app, "No text found", "Try selecting a larger area."),
            Err(e) => output::notify(&app, "Text extraction failed", &e),
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Copy / Save / Both / Save as. Closes the overlay first so it feels instant
/// (and so the Save-as dialog isn't hidden behind it).
#[tauri::command]
async fn finish(app: AppHandle, window: WebviewWindow, request: Request<'_>) -> Result<Option<String>, String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let (rgba, w, h) = raw_image(&request)?;
    let action = request
        .headers()
        .get("x-action")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("copy")
        .to_string();
    crate::log!("[finish] {action} {w}x{h}, {} ms after hotkey", capture::since_hotkey(&app));
    capture::close(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let rgba = Arc::new(rgba);
        let done = output::finish(&app, &action, &rgba, w, h);
        match done {
            Err(e) => {
                crate::log!("[finish] {action} failed: {e}");
                output::notify(&app, "Something went wrong", &e);
                // The overlay is gone: History is where the shot survives.
                remember(&app, rgba, w, h, None);
                Err(e)
            }
            Ok(d) => {
                if d.path.is_some() || action != "saveas" {
                    remember(&app, rgba, w, h, d.png);
                }
                Ok(d.path)
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Scrolling capture of the selection (`x, y, w, h` in this overlay's monitor pixels).
/// The overlay closes so the wheel reaches the real window under it.
#[tauri::command]
fn scroll_capture(app: AppHandle, window: WebviewWindow, x: u32, y: u32, w: u32, h: u32) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    #[cfg(target_os = "linux")]
    if screens::wayland() {
        return Err("Scrolling capture isn't supported on Wayland yet (switch to an X11 session for scrolling capture).".into());
    }
    let idx: usize = window.label().trim_start_matches("overlay-").parse().map_err(|_| "not an overlay")?;
    #[cfg(target_os = "macos")]
    if !os::mac::input_access() {
        // The overlay is already fading out for the scroll, so say it where it will be seen.
        output::notify(
            &app,
            "Scrolling capture needs Accessibility",
            "Turn on Sky Shot in System Settings > Privacy & Security > Accessibility, then try again.",
        );
        capture::close(&app);
        return Ok(());
    }
    capture::close(&app);
    scroll::ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
    scroll::STOP.store(false, std::sync::atomic::Ordering::SeqCst);
    scroll::watch_esc();
    if toast::hidden_from_capture(&app) {
        toast::progress(&app, "Scrolling capture", "Starting…", true);
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250)); // let the overlay disappear
        let back = app.cursor_position().ok();
        let parked = std::cell::Cell::new(None); // (x, y, points per pixel) where the cursor was put
        let input = scroll::Input::new();
        let result = (|| -> Result<image::RgbaImage, String> {
            let (mon, capture) = screens::grabber(&app, idx)?;
            let (mx, my) = (mon.x, mon.y);
            let grab = || capture().map(|img| image::imageops::crop_imm(&img, x, y, w, h).to_image());
            // Each step points the wheel at the middle of the area. Esc or Stop ends it.
            // Cursor coordinates are points on macOS, pixels elsewhere.
            let k = mon.scale;
            let (cx, cy) = (mx + ((x + w / 2) as f64 / k) as i32, my + ((y + h / 2) as f64 / k) as i32);
            parked.set(Some((cx, cy, k)));
            input.move_cursor(cx, cy);
            // No "hands off" toast here: it slid into the area being captured and got stitched in.
            let frames = std::cell::Cell::new(1u32);
            let step = |n| {
                frames.set(frames.get() + 1);
                let f = frames.get();
                if toast::hidden_from_capture(&app) {
                    toast::progress(&app, "Scrolling capture", &format!("Frame {f} · Esc or Stop to finish"), true);
                }
                input.step(cx, cy, n)
            };
            let img = scroll::run_with(grab, step, scroll::SETTLE_MS);
            toast::progress(&app, "Stitching", "Joining the frames into one long screenshot…", false);
            img
        })();
        // Put the cursor back, unless the user already moved it somewhere else.
        if let (Some(p), Some((cx, cy, k))) = (back, parked.get())
            && input.cursor() == Some((cx, cy)) {
                input.move_cursor((p.x / k) as i32, (p.y / k) as i32);
            }
        scroll::ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::log!("[scroll] {x},{y} {w}x{h} -> {:?}", result.as_ref().map(|i| i.dimensions()));
        match result {
            Ok(img) => {
                let (iw, ih) = img.dimensions();
                let thumb = toast::thumb(img.as_raw(), iw, ih);
                let copied = output::copy_image(img.as_raw(), iw, ih);
                let raw = Arc::new(img.into_raw());
                toast::set_last_image(Arc::clone(&raw), iw, ih, None);
                let (title, body) = match copied {
                    Ok(()) => ("Long screenshot copied".into(), format!("{iw} × {ih} px · in Gallery")),
                    Err(e) => ("Long screenshot captured".into(), format!("Not copied ({e}) · in Gallery")),
                };
                toast::show(
                    &app,
                    toast::Toast {
                        kind: "done",
                        title,
                        body,
                        thumb,
                        can_copy: true,
                        can_save: true,
                        ..Default::default()
                    },
                );
                remember(&app, raw, iw, ih, None);
            }
            Err(e) => toast::error(&app, "Scrolling capture failed", &e),
        }
    });
    Ok(())
}

// ---------- pinning + shelf commands ----------

#[tauri::command]
fn get_pinning(app: AppHandle, window: WebviewWindow) -> Result<bool, String> {
    require_window(&window, &[WindowRole::Overlay, WindowRole::Settings])?;
    Ok(shelf::pinning(&app))
}

#[tauri::command]
fn set_pinning(app: AppHandle, window: WebviewWindow, enabled: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay, WindowRole::Settings])?;
    shelf::set_pinning(&app, enabled);
    Ok(())
}

#[tauri::command]
fn shelf_list(app: AppHandle, window: WebviewWindow) -> Result<Vec<shelf::Item>, String> {
    require_window(&window, &[WindowRole::Shelf])?;
    Ok(shelf::list(&app))
}

/// `dropped`: the shot was dragged into another app (its file is deleted a little later).
#[tauri::command]
fn shelf_remove(app: AppHandle, window: WebviewWindow, id: String, dropped: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Shelf])?;
    shelf::remove(&app, &id, dropped);
    Ok(())
}

#[tauri::command]
fn shelf_clear(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Shelf])?;
    shelf::clear(&app);
    Ok(())
}

/// The shelf page reports its content height (logical px) so the window can fit it.
#[tauri::command]
fn shelf_fit(app: AppHandle, window: WebviewWindow, height: f64) -> Result<(), String> {
    require_window(&window, &[WindowRole::Shelf])?;
    shelf::fit(&app, height);
    Ok(())
}

/// Absolute path of a shelf PNG, for the OS drag.
#[tauri::command]
fn shelf_path(app: AppHandle, window: WebviewWindow, name: String) -> Result<String, String> {
    require_window(&window, &[WindowRole::Shelf])?;
    shelf::file_for(&app, &name).map(|p| p.display().to_string())
}

// ---------- history commands ----------

#[derive(Serialize)]
struct HistoryView {
    entries: Vec<history::Entry>,
}

#[tauri::command]
fn history_list(app: AppHandle, window: WebviewWindow) -> Result<HistoryView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    Ok(HistoryView { entries: history::list(&app) })
}

#[tauri::command]
fn history_star(app: AppHandle, window: WebviewWindow, id: String, starred: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    history::set_star(&app, &id, starred)
}

#[tauri::command]
fn history_delete(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    history::delete(&app, &id)
}

#[tauri::command]
fn history_rename(app: AppHandle, window: WebviewWindow, id: String, name: String) -> Result<String, String> {
    require_window(&window, &[WindowRole::Settings])?;
    let (old_path, new_path) = history::rename_video(&app, &id, &name)?;
    record::update_last_path(&old_path, &new_path);
    gallery_changed(&app);
    Ok(new_path.display().to_string())
}

#[tauri::command]
async fn history_copy(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    if let Some(video) = history::video_path(&app, &id)? {
        // Copied as a file, like a finished recording: paste into Explorer, a chat, an upload page.
        return output::copy_files(&[&video]);
    }
    let img = image::open(history::image_path(&app, &id)?).map_err(|e| e.to_string())?.to_rgba8();
    output::copy_image(img.as_raw(), img.width(), img.height())
}

#[tauri::command]
fn history_reveal(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let path = match history::video_path(&app, &id)? {
        Some(video) => video,
        None => history::image_path(&app, &id)?,
    };
    os::reveal(&path)
}

/// Async on purpose: building a window inside a sync command deadlocks WebView2 on Windows,
/// which left the old History window unable to close.
#[tauri::command]
async fn open_gallery_window(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    open_gallery(&app);
    Ok(())
}

/// Returns and clears the page requested when opening Settings (e.g. "gallery").
#[tauri::command]
fn take_settings_page(app: AppHandle, window: WebviewWindow) -> Result<Option<String>, String> {
    require_window(&window, &[WindowRole::Settings])?;
    Ok(app.state::<AppState>().pending_settings_page.lock().unwrap().take())
}

// ---------- toast commands ----------

/// Copy the screenshot or video shown in the current done card to the clipboard.
#[tauri::command]
async fn toast_copy(window: WebviewWindow, is_video: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    tauri::async_runtime::spawn_blocking(move || {
        if is_video {
            record::copy_last()
        } else {
            toast::copy_last_image()
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Save the screenshot shown in the current done card (e.g. a scrolling capture) to the
/// user's configured Screenshots folder. Returns the saved file name.
#[tauri::command]
async fn toast_save(app: AppHandle, window: WebviewWindow) -> Result<String, String> {
    require_window(&window, &[WindowRole::Toast])?;
    tauri::async_runtime::spawn_blocking(move || toast::save_last_image(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// The card finished hiding itself (after its fade-out).
#[tauri::command]
fn toast_hide(app: AppHandle, window: WebviewWindow, id: Option<u64>) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    toast::hide(&app, id);
    Ok(())
}

/// Allow keyboard focus briefly while renaming a saved video on the toast card.
#[tauri::command]
fn toast_set_focusable(app: AppHandle, window: WebviewWindow, focusable: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    toast::set_focusable(&app, focusable);
    Ok(())
}

/// The Stop button on the scrolling-capture card.
#[tauri::command]
fn scroll_stop(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    scroll::STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

// ---------- recording commands ----------

/// Record button / record mode in the capture screen: `x, y, w, h` in this overlay's monitor
/// pixels. `clicked_window`: the selection is a window the user clicked, so that window is
/// recorded itself (it stays in the video even when covered).
#[tauri::command]
fn record_start(app: AppHandle, window: WebviewWindow, x: u32, y: u32, w: u32, h: u32, clicked_window: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Overlay])?;
    let idx: usize = window.label().trim_start_matches("overlay-").parse().map_err(|_| "not an overlay")?;
    // The picture the selection was drawn on (Wayland's portal stream may be another size).
    let frame = app.state::<AppState>().frames.lock().unwrap().get(window.label()).map_or((w, h), |f| (f.width, f.height));
    capture::close(&app);
    std::thread::spawn(move || {
        // Let the overlay disappear first, or its fade-out is in the first frames.
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Err(e) = record::start(&app, idx, (x, y, w, h), frame, clicked_window) {
            crate::log!("[record] couldn't start: {e}");
            toast::error(&app, "Couldn't start recording", &e);
        }
    });
    Ok(())
}

/// Pause / Resume on the recording bar (the notification card).
#[tauri::command]
fn record_pause(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    record::toggle_pause(&app);
    Ok(())
}

#[tauri::command]
fn record_stop(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Toast])?;
    record::stop(&app);
    Ok(())
}

/// Rename the just-saved recording from the "Recording saved" card.
#[tauri::command]
fn record_rename(app: AppHandle, window: WebviewWindow, name: String) -> Result<String, String> {
    require_window(&window, &[WindowRole::Toast])?;
    record::rename_last(&app, &name)
}

/// What this PC can record (encoder, sizes, frame rates). Async: the first call loads every
/// video encoder once.
#[tauri::command]
async fn record_caps(app: AppHandle, window: WebviewWindow) -> Result<record::RecordCaps, String> {
    require_window(&window, &[WindowRole::Settings])?;
    Ok(record::capabilities(&app))
}

/// Active microphones on this PC (Windows WASAPI; empty on other OSes).
#[tauri::command]
async fn record_mics(window: WebviewWindow) -> Result<Vec<recorder::MicDevice>, String> {
    require_window(&window, &[WindowRole::Settings])?;
    Ok(tauri::async_runtime::spawn_blocking(record::list_mics).await.unwrap_or_default())
}

/// Start the live mic input-level meter while Settings -> Recording is visible.
#[tauri::command]
async fn mic_meter_start(app: AppHandle, window: WebviewWindow, device_id: String, voice_clarity: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let dev = (!device_id.is_empty()).then_some(device_id);
    let _ = tauri::async_runtime::spawn_blocking(move || record::start_mic_meter(&app, dev, voice_clarity)).await;
    Ok(())
}

/// Stop the live mic input-level meter (tab changed, mic toggled off, or Settings closed).
#[tauri::command]
async fn mic_meter_stop(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let _ = tauri::async_runtime::spawn_blocking(record::stop_mic_meter).await;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingSettings {
    fps: u32,
    quality: recorder::Quality,
    max_height: u32,
    mic: bool,
    mic_device: String,
    voice_clarity: bool,
    system_audio: bool,
    cursor: bool,
    constant_fps: bool,
    show_self: bool,
}

#[tauri::command]
fn set_recording(app: AppHandle, window: WebviewWindow, r: RecordingSettings) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    if r.fps > 240 || r.max_height > 8640 || r.mic_device.len() > 512 {
        return Err("That recording setting is out of range".into());
    }
    settings::update(&app, |s| {
        s.rec_fps = r.fps;
        s.rec_quality = r.quality;
        s.rec_max_height = r.max_height;
        s.rec_mic = r.mic;
        s.rec_mic_device = r.mic_device;
        s.rec_voice_clarity = r.voice_clarity;
        s.rec_system_audio = r.system_audio;
        s.rec_cursor = r.cursor;
        s.rec_constant_fps = r.constant_fps;
        s.rec_show_self = r.show_self;
    })?;
    // Apply immediately to every open Sky Shot window (Settings, overlays, Shelf, toast, frame).
    apply_capture_visibility(&app, r.show_self);
    Ok(settings_view(&app))
}

fn apply_capture_visibility(app: &AppHandle, show_self: bool) {
    for w in app.webview_windows().values() {
        let _ = w.set_content_protected(!show_self);
    }
}

#[tauri::command]
async fn pick_rec_dir(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    use tauri_plugin_dialog::DialogExt;
    let picked = app.dialog().file().blocking_pick_folder();
    if let Some(dir) = picked.and_then(|p| p.into_path().ok()) {
        settings::update(&app, |s| s.rec_dir = dir.display().to_string())?;
    }
    Ok(settings_view(&app))
}

#[tauri::command]
fn open_rec_dir(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    let dir = settings::rec_dir(&app, &s);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    os::open(&dir.to_string_lossy())
}

// ---------- settings commands ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    hotkey_capture: String,
    hotkey_text: String,
    capture_active: bool,
    text_active: bool,
    /// Hotkeys go through the desktop's GlobalShortcuts portal (Settings explains that).
    wayland: bool,
    wayland_capture_trigger: String,
    wayland_text_trigger: String,
    wayland_declined: bool,
    /// Windows: a hotkey is PrtSc alone, but Snipping Tool also opens on PrtSc.
    prtsc_conflict: bool,
    /// Windows: offer "Use PrtSc alone" (capture isn't PrtSc alone yet).
    prtsc_offer: bool,
    save_dir: String,
    save_dir_is_default: bool,
    autostart: bool,
    /// True when installed from Microsoft Store (MSIX): updates are handled by the Store.
    store_managed: bool,
    history_days: u32,
    ai_provider: String,
    /// Double-tap key ("" = off), whether this system can do it (not Wayland), and whether
    /// macOS has granted Input Monitoring.
    tap_key: String,
    tap_supported: bool,
    tap_allowed: bool,
    /// "…ab12" for the saved key, or empty. The key itself never goes to the page.
    ai_key_hint: String,
    hotkey_record: String,
    record_active: bool,
    rec_dir: String,
    rec_fps: u32,
    rec_quality: recorder::Quality,
    rec_max_height: u32,
    rec_mic: bool,
    rec_mic_device: String,
    rec_voice_clarity: bool,
    rec_system_audio: bool,
    rec_cursor: bool,
    rec_constant_fps: bool,
    rec_show_self: bool,
}

fn settings_view(app: &AppHandle) -> SettingsView {
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    let rec_dir = settings::rec_dir(app, &s).display().to_string();
    let record_active = hotkeys::is_active(app, "record", &s.hotkey_record);
    SettingsView {
        capture_active: hotkeys::is_active(app, "capture", &s.hotkey_capture),
        text_active: hotkeys::is_active(app, "text", &s.hotkey_text),
        wayland: hotkeys::wayland(),
        wayland_capture_trigger: hotkeys::wayland_trigger_spaced("capture"),
        wayland_text_trigger: hotkeys::wayland_trigger_spaced("text"),
        wayland_declined: s.wayland_shortcuts_declined,
        prtsc_conflict: cfg!(windows)
            && (s.hotkey_capture == "PrintScreen" || s.hotkey_text == "PrintScreen")
            && hotkeys::snipping_owns_prtsc(),
        prtsc_offer: cfg!(windows) && s.hotkey_capture != "PrintScreen",
        save_dir: settings::save_dir(app, &s).display().to_string(),
        save_dir_is_default: s.save_dir.is_empty(),
        autostart: autostart_is_enabled(app),
        store_managed: os::is_msix_packaged(),
        history_days: s.history_days,
        ai_key_hint: ai::key(&s.ai_provider).map(|k| ai::hint(&k)).unwrap_or_default(),
        ai_provider: s.ai_provider,
        tap_key: s.tap_key,
        tap_supported: tap_key::supported(),
        tap_allowed: tap_key::allowed(),
        record_active,
        rec_dir,
        rec_fps: s.rec_fps,
        rec_quality: s.rec_quality,
        rec_max_height: s.rec_max_height,
        rec_mic: s.rec_mic,
        rec_mic_device: s.rec_mic_device,
        rec_voice_clarity: s.rec_voice_clarity,
        rec_system_audio: s.rec_system_audio,
        rec_cursor: s.rec_cursor,
        rec_constant_fps: s.rec_constant_fps,
        rec_show_self: s.rec_show_self,
        hotkey_record: s.hotkey_record,
        hotkey_capture: s.hotkey_capture,
        hotkey_text: s.hotkey_text,
    }
}

#[tauri::command]
fn get_settings(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    Ok(settings_view(&app))
}

#[tauri::command]
fn pause_hotkeys(app: AppHandle, window: WebviewWindow, paused: bool) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    app.state::<AppState>().hotkeys_paused.store(paused, Ordering::SeqCst);
    hotkeys::register_all(&app);
    Ok(())
}

#[tauri::command]
fn set_hotkey(app: AppHandle, window: WebviewWindow, action: String, accel: String) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    hotkeys::set(&app, &action, &accel)?;
    Ok(settings_view(&app))
}

/// Settings → "Double-tap to capture". On a Mac, macOS shows its Input Monitoring prompt.
#[tauri::command]
fn set_tap_key(app: AppHandle, window: WebviewWindow, key: String) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    let s = settings::update(&app, |s| s.tap_key = key)?;
    tap_key::set(&app, &s.tap_key);
    Ok(settings_view(&app))
}

/// Settings → "Use PrtSc alone": capture on PrtSc, text on Ctrl+PrtSc. If Windows' Snipping
/// Tool also owns PrtSc, open its setting so the user can turn that off (we don't flip it).
#[tauri::command]
fn use_prtsc_alone(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    let (capture, text) = settings::default_hotkeys(false, true);
    settings::update(&app, |s| {
        s.hotkey_capture = capture.into();
        s.hotkey_text = text.into();
    })?;
    hotkeys::register_all(&app);
    if hotkeys::snipping_owns_prtsc() {
        let _ = os::open("ms-settings:easeofaccess-keyboard");
    }
    Ok(settings_view(&app))
}

/// Settings → "Open Windows setting": where Snipping Tool's PrtSc is turned off.
#[tauri::command]
fn open_prtsc_setting(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    os::open("ms-settings:easeofaccess-keyboard")
}

#[tauri::command]
fn reset_hotkeys(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    let d = settings::Settings::default();
    let _s = settings::update(&app, |s| {
        s.hotkey_capture = d.hotkey_capture;
        s.hotkey_text = d.hotkey_text;
        s.hotkey_record = d.hotkey_record;
        s.wayland_shortcuts_declined = false;
    })?;
    #[cfg(target_os = "linux")]
    if hotkeys::wayland() {
        let s = _s;
        crate::portal_keys::request_rebind();
        crate::portal_keys::bind(&app, &s.hotkey_capture, &s.hotkey_text);
        return Ok(settings_view(&app));
    }
    hotkeys::register_all(&app);
    Ok(settings_view(&app))
}

#[tauri::command]
async fn pick_save_dir(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    use tauri_plugin_dialog::DialogExt;
    let picked = app.dialog().file().blocking_pick_folder();
    if let Some(dir) = picked.and_then(|p| p.into_path().ok()) {
        settings::update(&app, |s| s.save_dir = dir.display().to_string())?;
    }
    Ok(settings_view(&app))
}

#[tauri::command]
fn reset_save_dir(app: AppHandle, window: WebviewWindow) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    settings::update(&app, |s| s.save_dir.clear())?;
    Ok(settings_view(&app))
}

/// Settings → Settings page → Show logs: the folder with shutter.log, for bug reports.
#[tauri::command]
fn open_logs(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let dir = applog::dir().ok_or("No log folder")?;
    os::open(&dir.to_string_lossy())
}

#[tauri::command]
fn open_save_dir(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &[WindowRole::Settings])?;
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    let dir = settings::save_dir(&app, &s);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    os::open(&dir.to_string_lossy())
}

/// Also applies to shots already in history (shortening deletes older ones, except starred).
#[tauri::command]
fn set_history_days(app: AppHandle, window: WebviewWindow, days: u32) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    if days > 3650 {
        return Err("Pick up to 10 years".into());
    }
    settings::update(&app, |s| s.history_days = days)?;
    history::prune(&app);
    gallery_changed(&app);
    Ok(settings_view(&app))
}

/// Pick the provider and save (or, with an empty key, keep / remove) its key.
#[tauri::command]
fn set_ai(app: AppHandle, window: WebviewWindow, provider: String, key: Option<String>) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    if !ai::PROVIDERS.contains(&provider.as_str()) {
        return Err("Unknown AI provider".into());
    }
    match key.as_deref().map(str::trim) {
        Some("") => ai::remove_key(&provider),
        Some(k) => ai::save_key(&provider, k)?,
        None => {} // only switching provider
    }
    settings::update(&app, |s| s.ai_provider = provider)?;
    Ok(settings_view(&app))
}

fn autostart_is_enabled(app: &AppHandle) -> bool {
    #[cfg(windows)]
    if os::is_msix_packaged() {
        return os::msix_autostart_enabled();
    }
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, window: WebviewWindow, enabled: bool) -> Result<SettingsView, String> {
    require_window(&window, &[WindowRole::Settings])?;
    #[cfg(windows)]
    if os::is_msix_packaged() {
        os::msix_set_autostart(enabled)?;
        return Ok(settings_view(&app));
    }
    let al = app.autolaunch();
    if enabled {
        enable_autostart(&app)?;
    } else {
        al.disable().map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        remove_legacy_autostart(&app);
    }
    Ok(settings_view(&app))
}

fn is_stray_autostart_exe(exe: &std::path::Path, has_appimage_env: bool) -> bool {
    let s = exe.to_string_lossy();
    #[cfg(windows)]
    {
        let _ = has_appimage_env;
        // A launch from a packaged app (virtualized AppData), or a dev build: neither may own
        // "start when you sign in" (a dev run once pointed the owner's startup entry at target\debug).
        (s.contains(r"\Packages\") && s.contains(r"\LocalCache\"))
            || s.contains(r"\target\debug\")
            || s.contains(r"\target\release\")
    }
    #[cfg(target_os = "linux")]
    {
        (!has_appimage_env && s.contains("/tmp/.mount_"))
            || s.contains("/target/debug/")
            || s.contains("/target/release/")
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (s, has_appimage_env);
        false
    }
}

/// Turn on "start when you sign in" for this exe, then fix what the plugin writes wrong.
fn enable_autostart(app: &AppHandle) -> Result<(), String> {
    app.autolaunch().enable().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    quote_windows_autostart(app)?;
    #[cfg(target_os = "linux")]
    fix_linux_autostart(app)?;
    Ok(())
}

/// The Run key value: the exe path in quotes, then the flag. The plugin writes the path bare
/// (`C:\Users\Jane Doe\AppData\Local\Sky Shot\screenshot-app.exe --autostart`); that entry never
/// started at sign-in, while the quoted entries beside it did.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_run_value(exe: &str) -> String {
    format!("\"{exe}\" {AUTOSTART_ARG}")
}

#[cfg(windows)]
fn quote_windows_autostart(app: &AppHandle) -> Result<(), String> {
    use windows::{
        core::HSTRING,
        Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ},
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let value = windows_run_value(&exe.display().to_string());
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            &HSTRING::from(app.package_info().name.as_str()),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
    };
    r.ok().map_err(|e| format!("quote Run entry: {e}"))
}

/// Argument the sign-in launch carries (Run key on Windows, LaunchAgent on macOS, .desktop on Linux).
const AUTOSTART_ARG: &str = "--autostart";

fn launched_at_sign_in(mut args: impl Iterator<Item = String>) -> bool {
    args.any(|a| a == AUTOSTART_ARG)
}

/// A screenshot tool is only useful if its shortcuts work right after sign-in, so a fresh install
/// starts with the computer (Settings turns it off). Not from a dev build or a packaged launch.
fn enable_autostart_by_default(app: &AppHandle) {
    #[cfg(windows)]
    if os::is_msix_packaged() {
        if let Err(e) = os::msix_set_autostart(true) {
            crate::log!("[autostart] MSIX startup task default enable skipped: {e}");
        }
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    if is_stray_autostart_exe(&exe, std::env::var_os("APPIMAGE").is_some()) {
        return;
    }
    if let Err(e) = enable_autostart(app) {
        crate::log!("[autostart] default enable failed: {e}");
    }
}

/// Re-point autostart at the current install on launch (moving an AppImage or upgrading
/// from "Sky Shot.desktop" -> "skyshot.desktop"), and keep AppImages runnable without FUSE 2.
fn refresh_autostart(app: &AppHandle) {
    if os::is_msix_packaged() {
        return;
    }
    let al = app.autolaunch();
    let Ok(exe) = std::env::current_exe() else { return };
    let stray = is_stray_autostart_exe(&exe, std::env::var_os("APPIMAGE").is_some());
    if stray {
        return;
    }
    #[cfg(target_os = "linux")]
    let should_refresh = al.is_enabled().unwrap_or(false)
        || legacy_autostart_file(app).is_some_and(|p| p.exists());
    #[cfg(not(target_os = "linux"))]
    let should_refresh = al.is_enabled().unwrap_or(false);

    if should_refresh
        && let Err(e) = enable_autostart(app)
    {
        crate::log!("[autostart] refresh failed: {e}");
    }
}

#[cfg(target_os = "linux")]
fn autostart_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().home_dir().ok().map(|h| h.join(".config").join("autostart"))
}

#[cfg(target_os = "linux")]
fn legacy_autostart_file(app: &AppHandle) -> Option<std::path::PathBuf> {
    autostart_dir(app).map(|d| d.join("Sky Shot.desktop"))
}

#[cfg(target_os = "linux")]
fn remove_legacy_autostart(app: &AppHandle) {
    if let Some(p) = legacy_autostart_file(app)
        && p.exists()
    {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(target_os = "linux")]
fn fix_linux_autostart(app: &AppHandle) -> Result<(), String> {
    let Some(dir) = autostart_dir(app) else {
        return Ok(());
    };
    let desktop = dir.join(format!("{}.desktop", app.package_info().name));
    if !desktop.exists() {
        return Ok(());
    }
    let current = std::fs::read_to_string(&desktop).map_err(|e| e.to_string())?;
    let appimage_env = std::env::var("APPIMAGE").ok().filter(|v| !v.is_empty());
    let target = if let Some(ref ai) = appimage_env {
        ai.clone()
    } else if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy().into_owned();
        if s.contains("/tmp/.mount_") {
            app.path()
                .home_dir()
                .ok()
                .map(|h| h.join(".local/bin/SkyShot.AppImage"))
                .filter(|p| p.exists())
                .map(|p| p.display().to_string())
                .unwrap_or(s)
        } else {
            s
        }
    } else {
        return Ok(());
    };
    let is_appimage = appimage_env.is_some() || target.ends_with(".AppImage");
    let extract = is_appimage
        && (!linux_has_fuse2()
            || std::env::var("APPIMAGE_EXTRACT_AND_RUN")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")));
    let patched = patch_linux_autostart_desktop(&current, &target, extract);
    if patched != current {
        std::fs::write(&desktop, patched).map_err(|e| e.to_string())?;
    }
    remove_legacy_autostart(app);
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_has_fuse2() -> bool {
    let dirs = [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/lib/x86_64-linux-gnu",
        "/usr/lib/x86_64-linux-gnu",
        "/lib/aarch64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
    ];
    for d in dirs {
        if let Ok(entries) = std::fs::read_dir(d) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with("libfuse.so.2") {
                    return true;
                }
            }
        }
    }
    for root in ["/lib", "/usr/lib"] {
        if let Ok(entries) = std::fs::read_dir(root) {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir())
                    && let Ok(sub) = std::fs::read_dir(e.path())
                {
                    for f in sub.flatten() {
                        if f.file_name().to_string_lossy().starts_with("libfuse.so.2") {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn quote_desktop_exec_arg(s: &str) -> String {
    if !s.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\\' | '$' | '`' | '\'' | ';')) {
        return s.to_string();
    }
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{escaped}\"")
}

#[cfg(any(target_os = "linux", test))]
fn patch_linux_autostart_desktop(content: &str, target_path: &str, extract_and_run: bool) -> String {
    let quoted = quote_desktop_exec_arg(target_path);
    // Keep the plugin's --autostart flag: without it the sign-in launch opens Settings.
    let exec_line = if extract_and_run {
        format!("Exec=env APPIMAGE_EXTRACT_AND_RUN=1 {quoted} {AUTOSTART_ARG}")
    } else {
        format!("Exec={quoted} {AUTOSTART_ARG}")
    };
    let mut lines: Vec<String> = Vec::new();
    let mut has_wmclass = false;
    let mut has_icon = false;
    for line in content.lines() {
        if line.starts_with("Exec=") {
            lines.push(exec_line.clone());
        } else if line == "Name=skyshot" {
            lines.push("Name=Sky Shot".to_string());
        } else {
            if line.starts_with("StartupWMClass=") {
                has_wmclass = true;
            } else if line.starts_with("Icon=") {
                has_icon = true;
            }
            lines.push(line.to_string());
        }
    }
    if !has_icon {
        lines.push("Icon=skyshot".to_string());
    }
    if !has_wmclass {
        lines.push("StartupWMClass=skyshot".to_string());
    }
    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch forwards its args here instead of starting again.
        // `--capture` / `--text` let other tools (or tests) trigger a capture; `--close` ends it.
        // `--record` works like the record hotkey: opens the picker, or stops a recording.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv.iter().any(|a| a == "--capture") {
                capture::start(app, Mode::Capture);
            } else if argv.iter().any(|a| a == "--text") {
                capture::start(app, Mode::Text);
            } else if argv.iter().any(|a| a == "--record") {
                if record::active() {
                    record::stop(app);
                } else {
                    capture::start(app, Mode::Record);
                }
            } else if argv.iter().any(|a| a == "--close") {
                capture::close(app);
            } else {
                open_settings(app);
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(hotkeys::on_shortcut)
                .build(),
        )
        // Gallery files: shot://<id>.png / <id>.thumb.png / <id>.mp4 (http://shot.localhost/… on Windows).
        // Read with plain file access, not the asset protocol: that one compares canonical paths,
        // and Windows can keep files somewhere else (a launch from a packaged app virtualizes
        // AppData), which gave every thumbnail a 403. Off the main thread: History loads dozens.
        .register_asynchronous_uri_scheme_protocol("shot", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let name = request.uri().path().trim_start_matches('/').to_string();
                let range = request.headers().get("range").and_then(|v| v.to_str().ok()).map(str::to_string);
                let response = match history::file_for(&app, &name) {
                    Ok(p) if name.ends_with(".mp4") => video_response(&p, range.as_deref()),
                    Ok(p) => match std::fs::read(p) {
                        Ok(bytes) => tauri::http::Response::builder()
                            .header("Content-Type", "image/png")
                            .header("Cache-Control", "max-age=31536000, immutable") // an id's image never changes
                            .body(bytes),
                        Err(_) => tauri::http::Response::builder().status(404).body(Vec::new()),
                    },
                    Err(_) => tauri::http::Response::builder().status(404).body(Vec::new()),
                };
                responder.respond(response.unwrap());
            });
        })
        // Overlay frame where WebView2 shared memory doesn't exist (macOS, Linux): the page
        // fetches frame://… and gets the raw RGBA, no JSON. Keyed by the asking webview, so a
        // window can only ever take its own frame.
        .register_uri_scheme_protocol("frame", |ctx, request| {
            let label = ctx.webview_label().to_string();
            let origin = request.headers().get("origin").and_then(|v| v.to_str().ok());
            let allow_origin = allowed_frame_origin(origin);
            match capture::take_frame(ctx.app_handle(), &label) {
                Some(f) => tauri::http::Response::builder()
                    .header("Content-Type", "application/octet-stream")
                    .header("Access-Control-Allow-Origin", allow_origin)
                    .header("Vary", "Origin")
                    .header("Cache-Control", "no-store")
                    .body(f.rgba),
                None => tauri::http::Response::builder()
                    .status(404)
                    .header("Access-Control-Allow-Origin", allow_origin)
                    .header("Vary", "Origin")
                    .body(Vec::new()),
            }
            .unwrap()
        })
        // Shelf thumbnails: shelf://<id>.thumb.png (see shelf.rs).
        .register_asynchronous_uri_scheme_protocol("shelf", shelf::protocol)
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // The sign-in launch carries --autostart, so it starts quietly in the tray.
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![AUTOSTART_ARG])))
        .setup(|app| {
            if let Ok(dir) = app.path().app_data_dir() {
                applog::init(dir.join("logs"));
            }
            // A tray utility: no Dock icon, and its windows may float over full-screen apps.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            #[cfg(target_os = "linux")]
            if let Ok(dir) = app.path().resource_dir() {
                ocr::set_model_dir(dir.join("ocr-models"));
            }
            let handle = app.handle();
            let first_run = !settings::exists(handle);
            let s = settings::load(handle);
            if first_run {
                let _ = settings::save(handle, &s);
            }
            app.manage(AppState {
                settings: Mutex::new(s),
                frames: Mutex::new(Default::default()),
                windows: Mutex::new(Default::default()),
                shelf: Mutex::new(Vec::new()),
                pin_item: Mutex::new(None),
                session: Mutex::new(None),
                hotkeys_paused: Default::default(),
                tray_items: Mutex::new(None),
                pending_settings_page: Mutex::new(None),
            });
            shelf::cleanup_on_start(handle);
            tray::create(handle)?;
            hotkeys::register_all(handle);
            tap_key::set(handle, &app.state::<AppState>().settings.lock().unwrap().tap_key.clone());
            capture::warm_up(handle);
            toast::create(handle);
            record::create_frame(handle);
            // Recordings cut off by a crash or power cut are saved now (record.rs).
            let h = handle.clone();
            std::thread::spawn(move || record::recover_leftovers(&h));
            update::check_on_start(handle);
            // Retention also runs on start, so shots expire even without new captures.
            let h = handle.clone();
            std::thread::spawn(move || history::prune(&h));
            // Started by the user (Start menu, desktop, installer): show Settings at once, so one
            // click opens the app. Started at sign-in: stay quietly in the tray.
            if first_run || (!launched_at_sign_in(std::env::args()) && !os::is_msix_startup_activation()) {
                open_settings(handle);
            }
            if first_run {
                enable_autostart_by_default(handle);
            }
            refresh_autostart(handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            update::check_update,
            update::install_update,
            overlay_pending,
            overlay_frame,
            overlay_shown,
            overlay_hide,
            overlay_close,
            ocr_image,
            copy_text,
            ai_reread,
            set_ai,
            open_url,
            grab_text,
            finish,
            get_pinning,
            set_pinning,
            shelf_list,
            shelf_remove,
            shelf_clear,
            shelf_fit,
            shelf_path,
            scroll_capture,
            history_list,
            history_star,
            history_delete,
            history_rename,
            history_copy,
            history_reveal,
            open_gallery_window,
            take_settings_page,
            toast_copy,
            toast_save,
            toast_hide,
            toast_set_focusable,
            scroll_stop,
            record_start,
            record_pause,
            record_stop,
            record_rename,
            record_caps,
            record_mics,
            mic_meter_start,
            mic_meter_stop,
            set_recording,
            pick_rec_dir,
            open_rec_dir,
            set_history_days,
            get_settings,
            pause_hotkeys,
            set_hotkey,
            set_tap_key,
            reset_hotkeys,
            pick_save_dir,
            reset_save_dir,
            open_save_dir,
            open_logs,
            use_prtsc_alone,
            open_prtsc_setting,
            set_autostart,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // Quitting mid-recording still leaves a finished video.
            if let RunEvent::Exit = event {
                record::stop_mic_meter();
                record::finish_now();
            }
            // Keep running in the tray when the settings window closes.
            // `app.exit(0)` from the tray menu has a code, so it still quits.
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}

#[cfg(test)]
mod autostart_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn desktop_patching_adds_extract_and_run_and_quotes_spaces() {
        let sample = "[Desktop Entry]\nType=Application\nName=skyshot\nExec=/tmp/.mount_SkySho123/usr/bin/skyshot \nTerminal=false\n";
        let out = patch_linux_autostart_desktop(sample, "/home/alice my/.local/bin/SkyShot.AppImage", true);
        assert!(out.contains("Name=Sky Shot\n"));
        assert!(out.contains("Exec=env APPIMAGE_EXTRACT_AND_RUN=1 \"/home/alice my/.local/bin/SkyShot.AppImage\" --autostart\n"), "keeps the quiet sign-in flag");
        assert!(out.contains("Icon=skyshot\n"));
        assert!(out.contains("StartupWMClass=skyshot\n"));
    }

    #[test]
    fn desktop_patching_with_fuse2_avoids_extract_env() {
        let sample = "[Desktop Entry]\nType=Application\nName=skyshot\nExec=/opt/SkyShot.AppImage\n";
        let out = patch_linux_autostart_desktop(sample, "/opt/SkyShot.AppImage", false);
        assert!(out.contains("Exec=/opt/SkyShot.AppImage --autostart\n"));
        assert!(!out.contains("APPIMAGE_EXTRACT_AND_RUN"));
    }

    #[test]
    fn windows_run_value_quotes_a_path_with_spaces() {
        assert_eq!(
            windows_run_value(r"C:\Users\Jane Doe\AppData\Local\Sky Shot\screenshot-app.exe"),
            r#""C:\Users\Jane Doe\AppData\Local\Sky Shot\screenshot-app.exe" --autostart"#
        );
    }

    #[test]
    fn stray_autostart_detects_unpacked_and_target_builds() {
        assert!(is_stray_autostart_exe(Path::new("/tmp/.mount_SkyShoXYZ/usr/bin/skyshot"), false) || !cfg!(target_os = "linux"));
        assert!(!is_stray_autostart_exe(Path::new("/tmp/.mount_SkyShoXYZ/usr/bin/skyshot"), true));
        assert!(is_stray_autostart_exe(Path::new("/work/SkyShot/src-tauri/target/debug/skyshot"), false) || !cfg!(target_os = "linux"));
        assert!(!is_stray_autostart_exe(Path::new("/usr/bin/skyshot"), false));
        assert!(is_stray_autostart_exe(Path::new(r"D:\work\SkyShot\src-tauri\target\debug\screenshot-app.exe"), false) || !cfg!(windows));
        assert!(!is_stray_autostart_exe(Path::new(r"C:\Users\me\AppData\Local\Sky Shot\screenshot-app.exe"), false));
    }

    #[test]
    fn only_the_sign_in_launch_starts_quietly() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert!(launched_at_sign_in(args(&["screenshot-app.exe", "--autostart"])));
        assert!(!launched_at_sign_in(args(&["screenshot-app.exe"])), "Start menu / desktop click");
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn rgba_byte_len_guards_zero_and_u32_wrap() {
        assert_eq!(rgba_byte_len(100, 50), Ok(20_000));
        assert!(rgba_byte_len(0, 50).is_err());
        assert!(rgba_byte_len(50, 0).is_err());
        let big = rgba_byte_len(65_536, 16_384);
        assert!(big.is_err() || big == Ok(4_294_967_296));
        assert!(rgba_byte_len(u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn window_role_acls_isolate_shelf_and_roles() {
        assert!(check_window_role("overlay-0", &[WindowRole::Overlay]).is_ok());
        assert!(check_window_role("overlay-12", &[WindowRole::Overlay]).is_ok());
        assert!(check_window_role("overlay-", &[WindowRole::Overlay]).is_err());
        assert!(check_window_role("overlay-abc", &[WindowRole::Overlay]).is_err());
        assert!(check_window_role("shelf", &[WindowRole::Overlay]).is_err());
        assert!(check_window_role("shelf", &[WindowRole::Settings]).is_err());
        assert!(check_window_role("shelf", &[WindowRole::Shelf]).is_ok());
        assert!(check_window_role("settings", &[WindowRole::Settings]).is_ok());
        assert!(check_window_role("history", &[WindowRole::Settings]).is_err(), "the History window is gone");
        assert!(check_window_role("unknown", &[WindowRole::Overlay, WindowRole::Settings]).is_err());
    }

    #[test]
    fn video_ranges_follow_the_header_and_stay_in_the_file() {
        assert_eq!(byte_range(Some("bytes=0-"), 1000), Some((0, 999)));
        assert_eq!(byte_range(Some("bytes=100-199"), 1000), Some((100, 199)));
        assert_eq!(byte_range(Some("bytes=900-5000"), 1000), Some((900, 999)), "end clamped to the file");
        assert_eq!(byte_range(Some("bytes=-100"), 1000), Some((900, 999)), "the last 100 bytes");
        assert_eq!(byte_range(Some("bytes=0-"), 100 << 20), Some((0, (4 << 20) - 1)), "capped per reply");
        for bad in ["bytes=500-100", "bytes=1000-", "items=0-1", "bytes=-", "nonsense"] {
            assert_eq!(byte_range(Some(bad), 1000), None, "{bad}");
        }
        assert_eq!(byte_range(Some("bytes=0-"), 0), None);
    }

    #[test]
    fn frame_origin_allowlist_never_echoes_untrusted() {
        assert_eq!(allowed_frame_origin(Some("tauri://localhost")), "tauri://localhost");
        assert_eq!(allowed_frame_origin(Some("http://tauri.localhost")), "http://tauri.localhost");
        assert_eq!(
            allowed_frame_origin(Some("https://evil.example")),
            if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }
        );
    }
}

#[cfg(test)]
mod settings_tests {
    use super::unpause_if_paused;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn settings_close_unpauses_only_when_paused() {
        let paused = AtomicBool::new(false);
        assert!(!unpause_if_paused(&paused));
        assert!(!paused.load(Ordering::SeqCst));

        paused.store(true, Ordering::SeqCst);
        assert!(unpause_if_paused(&paused));
        assert!(!paused.load(Ordering::SeqCst));
        assert!(!unpause_if_paused(&paused));
    }
}
