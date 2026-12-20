//! Capture flow: hotkey -> grab every monitor -> show one overlay window per monitor.
//!
//! Overlay windows are created once and kept hidden ("warm"), so a capture only has to
//! grab pixels and hand them over. That's what keeps hotkey -> visible fast.

use crate::{
    screens::{self, Screen},
    state::{AppState, Frame, Session},
    Mode,
};
use serde::Serialize;
use std::time::Instant;
use tauri::{
    AppHandle, Emitter, EventTarget, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    window::Color,
};

const PREFIX: &str = "overlay-";

#[derive(Clone, Serialize)]
pub struct OpenPayload {
    pub mode: Mode,
    pub width: u32,
    pub height: u32,
    pub wayland: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<Vec<[i32; 4]>>,
}

fn is_wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        screens::wayland()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn overlay_windows(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(PREFIX))
        .map(|(_, w)| w)
        .collect()
}

fn get_or_create(app: &AppHandle, label: &str) -> Result<WebviewWindow, String> {
    if let Some(w) = app.get_webview_window(label) {
        return Ok(w);
    }
    let show_self = app.state::<AppState>().settings.lock().unwrap().rec_show_self;
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("overlay.html".into()))
        .title("Screenshot overlay")
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .content_protected(!show_self)
        .visible(false)
        .focused(false)
        .background_color(Color(0, 0, 0, 255))
        .build()
        .map_err(|e| e.to_string())
        .inspect(no_window_animation)
}

/// Windows plays a pop-in on show and a fade on hide. On a full-screen frozen screenshot that
/// reads as a glitch, so turn it off; the page does its own short fade of the dim layer.
#[cfg(windows)]
fn no_window_animation(win: &WebviewWindow) {
    use windows::{
        core::BOOL,
        Win32::{
            Foundation::HWND,
            Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
        },
    };
    if let Ok(h) = win.hwnd() {
        let off = BOOL(1);
        unsafe {
            let _ = DwmSetWindowAttribute(
                HWND(h.0 as _),
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &off as *const BOOL as *const _,
                std::mem::size_of::<BOOL>() as u32,
            );
        }
    }
}

/// macOS: above the menu bar and Dock (screen-saver level), on every Space and over
/// full-screen apps, with no zoom animation. AppKit wants this on the main thread.
#[cfg(target_os = "macos")]
fn no_window_animation(win: &WebviewWindow) {
    let w = win.clone();
    let _ = win.run_on_main_thread(move || {
        use objc2_app_kit::{NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior as B};
        let Ok(ptr) = w.ns_window() else { return };
        let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
        ns.setLevel(1000); // NSScreenSaverWindowLevel
        ns.setCollectionBehavior(B::CanJoinAllSpaces | B::FullScreenAuxiliary | B::Stationary);
        ns.setAnimationBehavior(NSWindowAnimationBehavior::None);
    });
}

#[cfg(target_os = "linux")]
fn no_window_animation(_: &WebviewWindow) {}

/// Create one hidden overlay per monitor at startup so the first capture is fast too.
pub fn warm_up(app: &AppHandle) {
    let count = screens::count(app);
    for i in 0..count {
        if let Err(e) = get_or_create(app, &format!("{PREFIX}{i}")) {
            crate::log!("[capture] warm-up failed: {e}");
        }
    }
}

pub fn start(app: &AppHandle, mode: Mode) {
    // A scrolling capture is driving the mouse; a new overlay would land in its frames.
    if crate::scroll::ACTIVE.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let state = app.state::<AppState>();
    {
        let mut session = state.session.lock().unwrap();
        if session.is_some() {
            return; // already capturing
        }
        *session = Some(Session { mode, started: Instant::now() });
    }
    // Capture off the main thread so the event loop stays responsive.
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = open(&app, mode) {
            crate::log!("[capture] failed: {e}");
            close(&app);
        }
    });
}

fn open(app: &AppHandle, mode: Mode) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if !crate::os::mac::screen_access() {
        crate::output::notify(
            app,
            "Sky Shot needs Screen Recording",
            "Turn on Sky Shot in System Settings > Privacy & Security > Screen Recording, then quit and reopen Sky Shot.",
        );
        return Err("no Screen Recording permission".into());
    }
    let state = app.state::<AppState>();
    let t0 = Instant::now();
    let shots = screens::capture_all(app)?;
    let capture_ms = t0.elapsed().as_millis();
    let bounds: Vec<Screen> = shots.iter().map(|(b, _)| *b).collect();
    let mode_wayland = is_wayland();
    state.windows.lock().unwrap().clear();

    for (i, (b, img)) in shots.into_iter().enumerate() {
        let label = format!("{PREFIX}{i}");
        let win = get_or_create(app, &label)?;
        let (width, height) = img.dimensions();
        place(&win, &b);
        state.frames.lock().unwrap().insert(
            label.clone(),
            Frame { width, height, rgba: img.into_raw() },
        );
        app.emit_to(
            EventTarget::webview_window(&label),
            "overlay:open",
            OpenPayload { mode, width, height, wayland: mode_wayland, windows: None },
        )
        .map_err(|e| e.to_string())?;
    }
    // Hide overlays for monitors that were unplugged since last time.
    for w in overlay_windows(app) {
        let idx: usize = w.label()[PREFIX.len()..].parse().unwrap_or(usize::MAX);
        if idx >= bounds.len() {
            let _ = w.hide();
        }
    }
    crate::log!(
        "[capture] grabbed {} monitor(s) in {capture_ms} ms, events sent at {} ms",
        bounds.len(),
        since_hotkey(app)
    );
    // Window rects for snap-to-window. Sent after the frames, so they never slow the hotkey.
    let app = app.clone();
    std::thread::spawn(move || send_windows(&app, &bounds));
    Ok(())
}

/// Cover the monitor exactly. Position first: moving to another monitor can change the scale.
fn place(win: &WebviewWindow, b: &Screen) {
    #[cfg(target_os = "macos")]
    {
        let _ = win.set_position(tauri::LogicalPosition::new(b.x, b.y));
        let _ = win.set_size(tauri::LogicalSize::new(b.w, b.h));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = win.set_position(tauri::PhysicalPosition::new(b.x, b.y));
        let _ = win.set_size(tauri::PhysicalSize::new(b.w, b.h));
    }
    // Wayland ignores window positions; fullscreen on the specific output is what compositors honour.
    #[cfg(target_os = "linux")]
    if screens::wayland() {
        let cx = b.x as f64 + (b.w.max(2) as f64) * 0.5;
        let cy = b.y as f64 + (b.h.max(2) as f64) * 0.5;
        if win.set_fullscreen_on_monitor(tauri::PhysicalPosition::new(cx, cy)).is_err() {
            let _ = win.set_fullscreen(true);
        }
    }
}

/// Each overlay gets the visible windows on its monitor as `[x, y, w, h]` (monitor-relative
/// image px, clipped to the monitor), top-most first, so hovering can outline one.
fn send_windows(app: &AppHandle, monitors: &[Screen]) {
    let t = Instant::now();
    let include_self = app.state::<AppState>().settings.lock().unwrap().rec_show_self;
    let exclude = if include_self { screens::helper_window_ids(app) } else { Vec::new() };
    let wins = screens::windows(include_self, &exclude); // z-order, top-most first
    let state = app.state::<AppState>();
    if state.session.lock().unwrap().is_none() {
        return;
    }
    let mut all_rects = Vec::with_capacity(monitors.len());
    for (i, b) in monitors.iter().enumerate() {
        let k = b.scale;
        let rects: Vec<[i32; 4]> = clip_to_monitor(&wins, (b.x, b.y, b.w, b.h))
            .into_iter()
            .map(|r| r.map(|v| (v as f64 * k).round() as i32))
            .collect();
        all_rects.push((format!("{PREFIX}{i}"), rects));
    }
    {
        let session = state.session.lock().unwrap();
        if session.is_none() {
            return;
        }
        let mut stored = state.windows.lock().unwrap();
        for (label, rects) in &all_rects {
            stored.insert(label.clone(), rects.clone());
        }
    }
    for (label, rects) in all_rects {
        let _ = app.emit_to(EventTarget::webview_window(label), "overlay:windows", rects);
    }
    crate::log!("[capture] {} window rects in {} ms", wins.len(), t.elapsed().as_millis());
}

/// Window edges (left, top, right, bottom) -> `[x, y, w, h]` inside one monitor. Drops slivers
/// and the tiny hidden helper windows some apps park at (0, 0) (22x22 seen in the wild).
fn clip_to_monitor(wins: &[(i32, i32, i32, i32)], (mx, my, mw, mh): (i32, i32, u32, u32)) -> Vec<[i32; 4]> {
    wins.iter()
        .filter_map(|&(l, t, r, b)| {
            let (l, t) = (l.max(mx), t.max(my));
            let (r, b) = (r.min(mx + mw as i32), b.min(my + mh as i32));
            (r - l >= 40 && b - t >= 40).then_some([l - mx, t - my, r - l, b - t])
        })
        .collect()
}

#[cfg(test)]
#[test]
fn windows_clip_to_their_monitor() {
    // Second monitor at x=1920. A window straddling both, one off it, one too thin, one tiny.
    let wins = [(1800, 100, 2200, 500), (0, 0, 800, 600), (2000, 0, 2010, 300), (1920, 0, 1942, 22)];
    assert_eq!(clip_to_monitor(&wins, (1920, 0, 1920, 1080)), vec![[0, 100, 280, 400]]);
}

/// Overlay asks on load whether a frame is already waiting (covers a window that was
/// created after the open event fired).
pub fn pending(app: &AppHandle, label: &str) -> Option<OpenPayload> {
    let state = app.state::<AppState>();
    let mode = state.session.lock().unwrap().as_ref()?.mode;
    let frames = state.frames.lock().unwrap();
    let f = frames.get(label)?;
    let windows = state.windows.lock().unwrap().get(label).cloned();
    Some(OpenPayload { mode, width: f.width, height: f.height, wayland: is_wayland(), windows })
}

pub fn take_frame(app: &AppHandle, label: &str) -> Option<Frame> {
    app.state::<AppState>().frames.lock().unwrap().remove(label)
}

/// Hand raw RGBA to the page through WebView2 shared memory. Pushing 8+ MB through
/// Tauri IPC costs ~100 ms; this is one memcpy. The page gets a `sharedbufferreceived` event.
#[cfg(windows)]
pub fn post_frame(wv: &tauri::webview::PlatformWebview, rgba: &[u8]) -> Result<(), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment12, ICoreWebView2_17, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
    };
    use windows::core::{Interface, PCWSTR};
    let err = |e: windows::core::Error| e.to_string();    unsafe {
        let env: ICoreWebView2Environment12 = wv.environment().cast().map_err(err)?;
        let core: ICoreWebView2_17 = wv.controller().CoreWebView2().map_err(err)?.cast().map_err(err)?;
        let buf = env.CreateSharedBuffer(rgba.len() as u64).map_err(err)?;
        let mut ptr = std::ptr::null_mut();
        buf.Buffer(&mut ptr).map_err(err)?;
        std::ptr::copy_nonoverlapping(rgba.as_ptr(), ptr, rgba.len());
        core.PostSharedBufferToScript(&buf, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, PCWSTR::null())
            .map_err(err)
    }
}

#[cfg(not(windows))]
pub fn post_frame(_wv: &tauri::webview::PlatformWebview, _rgba: &[u8]) -> Result<(), String> {
    Err("shared-buffer frames are Windows-only for now".into())
}

/// Overlay has drawn its frame: show it. Focus goes to the monitor under the cursor.
pub fn shown(app: &AppHandle, win: &WebviewWindow) -> u128 {
    let _ = win.show();
    let under_cursor = (|| {
        let c = app.cursor_position().ok()?;
        let p = win.outer_position().ok()?;
        let s = win.outer_size().ok()?;
        Some(
            c.x >= p.x as f64
                && c.x < (p.x + s.width as i32) as f64
                && c.y >= p.y as f64
                && c.y < (p.y + s.height as i32) as f64,
        )
    })()
    .unwrap_or(true);
    if under_cursor {
        let _ = win.set_focus();
    }
    let ms = since_hotkey(app);
    crate::log!("[capture] {} visible {ms} ms after hotkey", win.label());
    ms
}

/// Milliseconds since the hotkey that started the current session (0 if none).
pub fn since_hotkey(app: &AppHandle) -> u128 {
    app.state::<AppState>()
        .session
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| s.started.elapsed().as_millis())
        .unwrap_or(0)
}

/// Hide the overlays right away, before the selection's pixels are sent over (a full-screen
/// selection took 150-300 ms, and the frozen screenshot sat there undimmed meanwhile, then
/// snapped to the live screen: a visible blink). The session stays until `close`.
pub fn hide(app: &AppHandle) {
    for w in overlay_windows(app) {
        let _ = w.hide();
    }
}

pub fn close(app: &AppHandle) {
    let state = app.state::<AppState>();
    *state.session.lock().unwrap() = None;
    state.frames.lock().unwrap().clear();
    state.windows.lock().unwrap().clear();
    for w in overlay_windows(app) {
        #[cfg(target_os = "linux")]
        if screens::wayland() {
            let _ = w.set_fullscreen(false);
        }
        // Hide first: the reset shrinks the canvases, which flashed black while still visible.
        let _ = w.hide();
        let _ = app.emit_to(EventTarget::webview_window(w.label()), "overlay:reset", ());
    }
}
