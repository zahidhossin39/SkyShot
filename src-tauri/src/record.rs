//! Screen recording in the app (SPEC.md "Screen recording"). Started from the capture screen
//! (Record button, or the record hotkey which opens it in record mode) or the tray. Nothing
//! stays on screen while recording: the notification card (Pause / Stop, excluded from
//! capture) shows for a few seconds at the start and when the tray icon is clicked; the tray
//! icon carries a red dot (amber when paused); an area recording gets click-through corners
//! (`recframe.html`). The record hotkey stops, `hotkeys::PAUSE` pauses. The engine is `recorder`.

use crate::{recorder::MicDevice, settings, state::AppState};
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[cfg(windows)]
mod meter {
    use crate::recorder::wasapi::MicMeter;
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    };
    use tauri::{AppHandle, Emitter};

    static METER: Mutex<Option<MicMeter>> = Mutex::new(None);
    static GEN: AtomicU64 = AtomicU64::new(0);

    pub fn start(app: &AppHandle, device_id: Option<String>, voice_clarity: bool) {
        let my_gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        // Signal any existing meter to stop before waiting to drop it.
        if let Some(prev) = METER.lock().unwrap().take() {
            prev.signal_stop();
            drop(prev);
        }
        if GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let app_lvl = app.clone();
        let app_err = app.clone();
        let m = MicMeter::start(
            device_id,
            voice_clarity,
            move |lvl| {
                if GEN.load(Ordering::SeqCst) == my_gen {
                    let _ = app_lvl.emit_to("settings", "mic:level", lvl);
                }
            },
            move |err| {
                if GEN.load(Ordering::SeqCst) == my_gen {
                    let _ = app_err.emit_to("settings", "mic:error", err);
                }
            },
        );
        let mut slot = METER.lock().unwrap();
        if GEN.load(Ordering::SeqCst) == my_gen {
            *slot = Some(m);
        } else {
            m.signal_stop();
            drop(m);
        }
    }

    pub fn stop() {
        GEN.fetch_add(1, Ordering::SeqCst);
        if let Some(prev) = METER.lock().unwrap().take() {
            prev.signal_stop();
            drop(prev);
        }
    }
}

pub fn list_mics() -> Vec<MicDevice> {
    crate::recorder::list_mics()
}

pub fn start_mic_meter(app: &AppHandle, device_id: Option<String>, voice_clarity: bool) {
    #[cfg(windows)]
    meter::start(app, device_id, voice_clarity);
    #[cfg(not(windows))]
    {
        let _ = (app, device_id, voice_clarity);
    }
}

pub fn stop_mic_meter() {
    #[cfg(windows)]
    meter::stop();
}

/// What the Settings page needs to offer only what this PC can do.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordCaps {
    pub supported: bool,
    /// e.g. "Intel® Quick Sync Video H.264 Encoder MFT (graphics chip)".
    pub encoder: String,
    pub hardware: bool,
    /// Largest frame the best encoder takes, e.g. (4096, 2304).
    pub max: (u32, u32),
    /// The main monitor: native size and refresh rate.
    pub screen: (u32, u32, u32),
    /// Heights the Resolution menu offers (native first), all within what the PC allows.
    pub heights: Vec<u32>,
    /// Frame rates the menu offers.
    pub fps: Vec<u32>,
    /// What the current settings record the main screen at: (w, h, fps, Mbps).
    pub plan: Option<(u32, u32, u32, f64)>,
    pub dir: String,
}

#[cfg(any(windows, target_os = "linux"))]
pub use imp::*;

#[cfg(any(windows, target_os = "linux"))]
mod imp {
    use super::*;
    use crate::toast;
    use crate::recorder::{self, Caps, Monitor, Options, Recording, Request, Source, Target};
    use tauri::Emitter;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    struct Active {
        rec: Recording,
        path: PathBuf,
        started: Instant,
        paused_since: Option<Instant>,
        paused_total: Duration,
        label: String,
        /// Monitor index and area, for the done card's thumbnail.
        monitor: usize,
        area: (u32, u32, u32, u32),
        warning: Option<String>,
        /// The thread updating the bar's timer; Stop waits for it so its last update can't
        /// land on top of the "Saving" card.
        ticker: Option<std::thread::JoinHandle<()>>,
    }

    impl Active {
        fn elapsed(&self) -> Duration {
            self.started.elapsed() - self.paused_total - self.paused_since.map_or(Duration::ZERO, |p| p.elapsed())
        }
    }

    static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
    /// The last saved video, for the done card's "show in folder".
    static LAST: Mutex<Option<PathBuf>> = Mutex::new(None);
    static CAPS: OnceLock<Caps> = OnceLock::new();

    /// The corners around an area recording: click-through, excluded from capture.
    const FRAME: &str = "recframe";
    /// The frame window is this much bigger than the area on each side (physical px).
    const FRAME_PAD: i32 = 3;

    /// Pre-created hidden, like the notification card (windows are built on the main thread).
    pub fn create_frame(app: &AppHandle) {
        let show_self = app.state::<AppState>().settings.lock().unwrap().rec_show_self;
        let built = tauri::WebviewWindowBuilder::new(app, FRAME, tauri::WebviewUrl::App("recframe.html".into()))
            .title("Sky Shot recording frame")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .content_protected(!show_self)
            .visible(false)
            .build();
        match built {
            Ok(w) => {
                let _ = w.set_ignore_cursor_events(true);
            }
            Err(e) => crate::log!("[record] frame window failed: {e}"),
        }
    }

    /// Shows the frame around `area` (screen px), hides it on `None`.
    fn frame(app: &AppHandle, area: Option<(i32, i32, u32, u32)>) {
        let Some(w) = app.get_webview_window(FRAME) else { return };
        match area {
            Some((x, y, aw, ah)) => {
                let _ = w.set_position(tauri::PhysicalPosition::new(x - FRAME_PAD, y - FRAME_PAD));
                let _ = w.set_size(tauri::PhysicalSize::new(aw + 2 * FRAME_PAD as u32, ah + 2 * FRAME_PAD as u32));
                let _ = w.eval("document.body.classList.remove('paused')");
                let _ = w.show();
            }
            None => {
                let _ = w.hide();
            }
        }
    }

    pub fn active() -> bool {
        ACTIVE.lock().unwrap().is_some()
    }

    /// Encoders are probed once (it loads every encoder, ~0.5 s) and kept; monitors are read
    /// fresh each time, since docking or a resolution change alters them.
    fn caps(app: &AppHandle) -> Result<Caps, String> {
        let cached = match CAPS.get() {
            Some(c) => c,
            None => {
                let c = recorder::probe()?;
                CAPS.get_or_init(|| c)
            }
        };
        Ok(Caps { monitors: monitors(app), ..cached.clone() })
    }

    #[cfg(windows)]
    fn monitors(_: &AppHandle) -> Vec<Monitor> {
        recorder::monitors_now()
    }

    /// From GDK (X11 and Wayland alike). shortcut: refresh rate assumed 60 Hz (GDK through
    /// Tauri doesn't say); read it from RandR / wl_output if 120 Hz screens record at 60.
    #[cfg(target_os = "linux")]
    fn monitors(app: &AppHandle) -> Vec<Monitor> {
        crate::screens::layout(app).unwrap_or_default().iter().map(|s| Monitor { x: s.x, y: s.y, width: s.w, height: s.h, refresh_hz: 60 }).collect()
    }

    fn request(s: &settings::Settings, (w, h): (u32, u32), refresh_hz: u32) -> Request {
        Request {
            width: w,
            height: h,
            refresh_hz,
            fps: (s.rec_fps > 0).then_some(s.rec_fps),
            quality: s.rec_quality,
            codec: None,
            max_height: (s.rec_max_height > 0).then_some(s.rec_max_height),
        }
    }

    pub fn capabilities(app: &AppHandle) -> RecordCaps {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        let dir = settings::rec_dir(app, &s).display().to_string();
        let Ok(caps) = caps(app) else {
            return RecordCaps { supported: false, encoder: String::new(), hardware: false, max: (0, 0), screen: (0, 0, 0), heights: vec![], fps: vec![], plan: None, dir };
        };
        let screen = caps.monitors.iter().find(|m| (m.x, m.y) == (0, 0)).or(caps.monitors.first()).copied();
        let (sw, sh, hz) = screen.map_or((1920, 1080, 60), |m| (m.width, m.height, m.refresh_hz));
        let full = recorder::plan(&caps, &request(&settings::Settings::default(), (sw, sh), hz)).ok();
        let best = full.as_ref().map(|p| p.encoder.clone()).or_else(|| caps.encoders.first().cloned());
        let (max_w, max_h) = best.as_ref().map_or((0, 0), |e| (e.max_width, e.max_height));
        // Native first, then the usual steps below it.
        let native = full.as_ref().map_or(sh, |p| p.height);
        let mut heights = vec![native];
        heights.extend([2160, 1440, 1080, 720].into_iter().filter(|&h| h < native));
        let hw = best.as_ref().is_some_and(|e| e.hardware);
        let mut fps = vec![30, 60];
        if hw {
            fps.extend([120, 144].into_iter().filter(|&f| f <= hz));
        }
        let plan = recorder::plan(&caps, &request(&s, (sw, sh), hz)).ok().map(|p| (p.width, p.height, p.fps, (p.bitrate as f64 / 1e5).round() / 10.0));
        RecordCaps {
            supported: !caps.encoders.is_empty(),
            encoder: best.as_ref().map_or_else(String::new, |e| e.name.clone()),
            hardware: hw,
            max: (max_w, max_h),
            screen: (sw, sh, hz),
            heights,
            fps,
            plan,
            dir,
        }
    }

    /// The window the user clicked in the capture screen: the top-most one whose rect (clipped
    /// to the monitor, as the overlay showed it) is exactly the selection.
    #[cfg(windows)]
    fn window_at(app: &AppHandle, include_self: bool, origin: (i32, i32), (mw, mh): (u32, u32), area: (u32, u32, u32, u32)) -> Option<isize> {
        let me = std::process::id();
        let exclude = if include_self { crate::screens::helper_window_ids(app) } else { Vec::new() };
        xcap::Window::all().ok()?.into_iter().find_map(|w| {
            let id = w.id().ok()?;
            if !crate::screens::window_included(w.pid().ok()?, me, w.is_minimized().ok()?, id, include_self, &exclude) {
                return None;
            }
            let (l, t) = (w.x().ok()?, w.y().ok()?);
            let (r, b) = (l + w.width().ok()? as i32, t + w.height().ok()? as i32);
            let (l, t) = (l.max(origin.0), t.max(origin.1));
            let (r, b) = (r.min(origin.0 + mw as i32), b.min(origin.1 + mh as i32));
            let rect = ((l - origin.0) as u32, (t - origin.1) as u32, (r - l).max(0) as u32, (b - t).max(0) as u32);
            (rect == area).then_some(id as isize)
        })
    }

    /// Starts recording `area` (monitor px) of monitor `monitor` (overlay order), selected on a
    /// `frame`-sized picture of it. `window`: the area came from clicking a window, so record
    /// that window itself (even if covered later; Windows only).
    pub fn start(app: &AppHandle, monitor: usize, area: (u32, u32, u32, u32), frame: (u32, u32), window: bool) -> Result<(), String> {
        // Stop Settings' live preview meter before opening the recording mic stream.
        stop_mic_meter();
        let _ = app.emit_to("settings", "mic:stopped", ());
        let mut slot = ACTIVE.lock().unwrap();
        if slot.is_some() {
            return Err("Already recording".into());
        }
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        let caps = caps(app)?;
        let (source, size, mon, corners) = source(app, &caps, &s, monitor, area, frame, window)?;
        let plan = recorder::plan(&caps, &request(&s, size, mon.refresh_hz))?;
        let dir = settings::rec_dir(app, &s);
        std::fs::create_dir_all(&dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
        let path = dir.join(format!("Sky Shot {}.mp4", chrono::Local::now().format("%Y-%m-%d %H-%M-%S")));
        let target = Target { source, cursor: s.rec_cursor };
        let mut opts = Options {
            skip_still: !s.rec_constant_fps,
            mic: s.rec_mic,
            system_audio: s.rec_system_audio,
            mic_device: (!s.rec_mic_device.is_empty()).then(|| s.rec_mic_device.clone()),
            voice_clarity: s.rec_voice_clarity,
        };
        let mut warning = None;
        let rec = match Recording::start(target.clone(), plan.clone(), opts.clone(), &path) {
            // No mic (none plugged in, or blocked in Windows privacy settings): record without it.
            Err(e) if opts.mic && e.contains("microphone") => {
                crate::log!("[record] {e}; recording without the mic");
                opts.mic = false;
                warning = Some("No microphone, recording without it".to_string());
                Recording::start(target, plan.clone(), opts.clone(), &path)?
            }
            r => r?,
        };
        let kind = if window { "window" } else if area == (0, 0, frame.0, frame.1) { "screen" } else { "area" };
        #[cfg(target_os = "linux")]
        if let Some(token) = rec.restore_token().filter(|t| *t != s.rec_portal_token) {
            let state = app.state::<AppState>();
            let mut cur = state.settings.lock().unwrap();
            cur.rec_portal_token = token;
            let _ = settings::save(app, &cur);
        }
        crate::log!(
            "[record] {kind} {}x{} -> {}x{} {} fps {:.1} Mbps on {} ({}), mic {} sound {} -> {}",
            size.0,
            size.1,
            plan.width,
            plan.height,
            plan.fps,
            plan.bitrate as f64 / 1e6,
            plan.encoder.name,
            if plan.encoder.hardware { "GPU" } else { "CPU" },
            opts.mic,
            opts.system_audio,
            path.display()
        );
        let label = format!("{}×{} · {} fps", plan.width, plan.height, plan.fps);
        let started = Instant::now();
        *slot = Some(Active { rec, path, started, paused_since: None, paused_total: Duration::ZERO, label, monitor, area, warning, ticker: None });
        drop(slot);
        // The Pause hotkey exists only while recording; this also relabels the tray menu.
        crate::hotkeys::register_all(app);
        crate::tray::set_recording(app, Some(false));
        if corners.is_some() {
            self::frame(app, corners);
        }
        // Linux can't hide our windows from the recording: the card would be in the first
        // seconds of the video. The tray icon has Pause / Stop, and clicking it shows the card.
        if cfg!(windows) || s.rec_show_self {
            show_bar(app, false);
        } else {
            show_bar(app, true);
        }
        let app = app.clone();
        // The timer on the card and the tray tooltip. Ends with this recording (not a next one
        // started quickly).
        let mine = move || ACTIVE.lock().unwrap().as_ref().is_some_and(|a| a.started == started);
        let ticker = std::thread::spawn(move || {
            while mine() {
                std::thread::sleep(Duration::from_millis(500));
                show_bar(&app, true);
                // The recording ended by itself (Linux: "Stop sharing"; an error): save it.
                if ACTIVE.lock().unwrap().as_ref().is_some_and(|a| a.started == started && a.rec.ended()) {
                    stop(&app);
                }
            }
        });
        if let Some(a) = ACTIVE.lock().unwrap().as_mut().filter(|a| a.started == started) {
            a.ticker = Some(ticker);
        }
        Ok(())
    }

    /// What to record, its size (to plan with), its monitor, and where the area's corners go
    /// on screen (`None`: no outline, for a whole screen, a window, or Wayland).
    type Picked = (Source, (u32, u32), Monitor, Option<(i32, i32, u32, u32)>);

    /// Whether a recording should isolate a single window via WGC (`Source::Window`) rather
    /// than capture the composited desktop (`Source::Screen`).
    /// - Whole-screen recordings always use `Source::Screen` so fullscreen desktop/overlay
    ///   windows (`Program Manager`, cursor overlays) never hijack them into a black video.
    /// - When "Show Sky Shot in recordings" is on, we always use `Source::Screen` so Sky Shot's
    ///   Settings, screenshot overlay, annotations, and toast appear on top of other windows.
    #[cfg(windows)]
    fn use_window_capture(clicked_window: bool, whole: bool, show_self: bool) -> bool {
        clicked_window && !whole && !show_self
    }

    #[cfg(windows)]
    fn source(app: &AppHandle, caps: &Caps, s: &settings::Settings, monitor: usize, area: (u32, u32, u32, u32), _: (u32, u32), window: bool) -> Result<Picked, String> {
        let m = xcap::Monitor::all().map_err(|e| e.to_string())?.into_iter().nth(monitor).ok_or("That monitor is gone")?;
        let origin = (m.x().map_err(|e| e.to_string())?, m.y().map_err(|e| e.to_string())?);
        let mon = caps.monitors.iter().find(|c| (c.x, c.y) == origin).copied().ok_or("Can't record this monitor")?;
        let whole = area == (0, 0, mon.width, mon.height);
        let hwnd = if use_window_capture(window, whole, s.rec_show_self) {
            window_at(app, s.rec_show_self, origin, (mon.width, mon.height), area)
        } else {
            None
        };
        Ok(match hwnd {
            Some(h) => (Source::Window(h), recorder::window_size(h)?, mon, None),
            None => {
                let corners = (!whole).then_some((origin.0 + area.0 as i32, origin.1 + area.1 as i32, area.2, area.3));
                (Source::Screen { origin, area: (!whole).then_some(area) }, (area.2 & !1, area.3 & !1), mon, corners)
            }
        })
    }

    #[cfg(target_os = "linux")]
    fn source(app: &AppHandle, caps: &Caps, s: &settings::Settings, monitor: usize, area: (u32, u32, u32, u32), frame: (u32, u32), _: bool) -> Result<Picked, String> {
        let screen = *crate::screens::layout(app)?.get(monitor).ok_or("That monitor is gone")?;
        let mon = caps.monitors.iter().find(|c| (c.x, c.y) == (screen.x, screen.y)).copied().ok_or("Can't record this monitor")?;
        let size = (area.2 & !1, area.3 & !1);
        if crate::screens::wayland() {
            // Wayland ignores window positions, so no corners there.
            let k = if screen.scale > 0.0 { screen.scale } else { 1.0 };
            let logical = ((screen.x as f64 / k).round() as i32, (screen.y as f64 / k).round() as i32);
            let token = (!s.rec_portal_token.is_empty()).then(|| s.rec_portal_token.clone());
            return Ok((Source::Portal { logical, frame, area, restore_token: token }, size, mon, None));
        }
        // X11: the overlay showed the monitor at its real pixels.
        let (x, y) = (screen.x + area.0 as i32, screen.y + area.1 as i32);
        let whole = area == (0, 0, frame.0, frame.1);
        Ok((Source::X11 { x, y, w: size.0, h: size.1 }, size, mon, (!whole).then_some((x, y, area.2, area.3))))
    }

    fn clock(d: Duration) -> String {
        let s = d.as_secs();
        if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
    }

    /// The Pause / Stop card. `tick`: the timer moved, so only update a card that's showing
    /// (and the tray tooltip); otherwise bring the card up for a few seconds.
    fn show_bar(app: &AppHandle, tick: bool) {
        let (toast, tip) = {
            let g = ACTIVE.lock().unwrap();
            let Some(a) = g.as_ref() else { return };
            let paused = a.paused_since.is_some();
            let state = format!("{} · {}", if paused { "Paused" } else { "Recording" }, clock(a.elapsed()));
            let tip = format!("Sky Shot · {state} · {}", a.label);
            let stop_key = crate::hotkeys::pretty(&app.state::<AppState>().settings.lock().unwrap().hotkey_record);
            let keys = format!("{stop_key} stops · {} pauses", crate::hotkeys::pretty(crate::hotkeys::PAUSE));
            let body = a.warning.clone().unwrap_or(keys);
            (toast::Toast { kind: "recording", title: state, body, stoppable: true, paused, ..Default::default() }, tip)
        };
        crate::tray::set_tooltip(app, &tip);
        if tick { toast::update(app, toast) } else { toast::show(app, toast) }
    }

    /// The tray icon was clicked while recording: Pause and Stop for a few seconds.
    pub fn show_controls(app: &AppHandle) {
        show_bar(app, false);
    }

    pub fn toggle_pause(app: &AppHandle) {
        {
            let mut g = ACTIVE.lock().unwrap();
            let Some(a) = g.as_mut() else { return };
            match a.paused_since.take() {
                Some(p) => a.paused_total += p.elapsed(),
                None => a.paused_since = Some(Instant::now()),
            }
            a.rec.set_paused(a.paused_since.is_some());
            let paused = a.paused_since.is_some();
            crate::tray::set_recording(app, Some(paused));
            if let Some(w) = app.get_webview_window(FRAME) {
                let _ = w.eval(format!("document.body.classList.toggle('paused', {paused})"));
            }
        }
        show_bar(app, false);
    }

    /// Stops and saves: the file is finished (a few seconds for long recordings), copied to the
    /// clipboard as a file (paste into Explorer, a chat, an upload page), and a card shows it.
    pub fn stop(app: &AppHandle) {
        let Some(mut a) = ACTIVE.lock().unwrap().take() else { return };
        // Nothing more goes into the video while the timer thread winds down (up to 0.5 s).
        a.rec.set_paused(true);
        let length = a.elapsed();
        crate::hotkeys::register_all(app);
        crate::tray::set_recording(app, None);
        frame(app, None);
        let app = app.clone();
        std::thread::spawn(move || {
            if let Some(t) = a.ticker.take() {
                let _ = t.join();
            }
            // After the join: a last tick could otherwise put "Recording · 0:42" back after this.
            crate::tray::set_tooltip(&app, "");
            toast::progress(&app, "Saving the recording", "Finishing the video file…", false);
            let (path, monitor, area) = (a.path.clone(), a.monitor, a.area);
            match a.rec.stop() {
                Ok(stats) => {
                    crate::log!("[record] saved {} ({:.1} s, {} new frames, {} repeated, recovered {})", path.display(), stats.seconds, stats.fresh, stats.repeated, stats.recovered);
                    let mb = std::fs::metadata(&path).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
                    let copied = crate::output::copy_files(&[&path]).is_ok();
                    *LAST.lock().unwrap() = Some(path.clone());
                    let video_name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
                    let body = format!("{} · {mb:.0} MB{} · in Gallery", clock(length), if copied { " · copied" } else { "" });
                    let end = end_frame(&app, monitor, area);
                    let card = end.as_ref().and_then(|i| toast::thumb(i.as_raw(), i.width(), i.height()));
                    // Record in Gallery index BEFORE showing the auto-opened rename prompt,
                    // so an immediate Save/Enter updates the entry instead of orphaning it.
                    match crate::history::add_video(&app, &path, length.as_secs_f64(), (area.2, area.3), end.as_ref()) {
                        Ok(()) => crate::gallery_changed(&app),
                        Err(e) => crate::log!("[history] recording not added: {e}"),
                    }
                    toast::clear_last_image();
                    toast::show(
                        &app,
                        toast::Toast {
                            kind: "done",
                            title: "Recording saved".into(),
                            body,
                            thumb: card,
                            can_copy: true,
                            is_video: true,
                            video_name,
                            ask_name: true,
                            ..Default::default()
                        },
                    );
                }
                Err(e) => {
                    crate::log!("[record] failed: {e}");
                    toast::error(&app, "Recording failed", &e);
                }
            }
        });
    }

    /// The app is quitting: finish the file right here (the process ends after this returns).
    pub fn finish_now() {
        if let Some(a) = ACTIVE.lock().unwrap().take() {
            let path = a.path.clone();
            match a.rec.stop() {
                Ok(_) => crate::log!("[record] saved on quit: {}", path.display()),
                Err(e) => crate::log!("[record] failed on quit: {e}"),
            }
        }
    }

    /// The recorded area as it looks now (the end of the video), for the card and the Gallery.
    fn end_frame(app: &AppHandle, monitor: usize, (x, y, w, h): (u32, u32, u32, u32)) -> Option<image::RgbaImage> {
        let (_, grab) = crate::screens::grabber(app, monitor).ok()?;
        let img = grab().ok()?;
        Some(image::imageops::crop_imm(&img, x, y, w.min(img.width().saturating_sub(x)), h.min(img.height().saturating_sub(y))).to_image())
    }

    /// Copy the most recently saved video file to the clipboard from the done card.
    pub fn copy_last() -> Result<(), String> {
        let path = LAST.lock().unwrap().clone().ok_or("No recording yet")?;
        if !path.exists() {
            return Err("Video file is missing.".into());
        }
        crate::output::copy_files(&[&path])
    }

    /// Rename the most recently saved video from the done card, keeping Gallery and clipboard in sync.
    pub fn rename_last(app: &AppHandle, new_name: &str) -> Result<String, String> {
        let old = LAST.lock().unwrap().clone().ok_or("No recording yet")?;
        if !old.exists() {
            return Err("Video file is missing.".into());
        }
        let new_path = crate::history::rename_video_file(&old, new_name)?;
        *LAST.lock().unwrap() = Some(new_path.clone());
        crate::history::update_video_path(app, &old, &new_path);
        let _ = crate::output::copy_files(&[&new_path]);
        crate::gallery_changed(app);
        Ok(new_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// Keep `LAST` pointing to the new path when the user renames the latest video in the Gallery.
    pub fn update_last_path(old: &std::path::Path, new: &std::path::Path) {
        let mut last = LAST.lock().unwrap();
        if last.as_deref() == Some(old) {
            *last = Some(new.to_path_buf());
        }
    }

    /// Recordings that never finished (Sky Shot or the PC stopped mid-recording) are saved up
    /// to their last complete 2 seconds. Runs once at startup, in the background.
    pub fn recover_leftovers(app: &AppHandle) {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        let dir = settings::rec_dir(app, &s);
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        // Listed up front: a recording started while a long leftover is being fixed adds its
        // own part file, which must not be taken for a leftover.
        let parts: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".part.mp4")).collect();
        for part in parts {
            let live = ACTIVE.lock().unwrap().as_ref().is_some_and(|a| recorder::part_path(&a.path) == part);
            if live {
                continue;
            }
            match recorder::recover(&part) {
                Ok(path) => {
                    crate::log!("[record] recovered {}", path.display());
                    let video_name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
                    match crate::history::add_video(app, &path, 0.0, (0, 0), None) {
                        Ok(()) => crate::gallery_changed(app),
                        Err(e) => crate::log!("[history] recovered recording not added: {e}"),
                    }
                    *LAST.lock().unwrap() = Some(path);
                    toast::clear_last_image();
                    toast::show(
                        app,
                        toast::Toast {
                            kind: "done",
                            title: "Recording recovered".into(),
                            body: "Saved up to its last seconds · in Gallery".into(),
                            can_copy: true,
                            is_video: true,
                            video_name,
                            ..Default::default()
                        },
                    );
                }
                Err(e) => crate::log!("[record] couldn't recover {}: {e}", part.display()),
            }
        }
    }

    #[cfg(all(test, windows))]
    mod tests {
        use super::use_window_capture;

        #[test]
        fn whole_screen_and_show_self_always_use_screen_capture() {
            assert!(use_window_capture(true, false, false), "normal clicked window uses WGC");
            assert!(!use_window_capture(false, false, false), "dragged area uses DXGI");
            assert!(!use_window_capture(true, true, false), "whole screen must never be hijacked by a fullscreen window");
            assert!(!use_window_capture(true, false, true), "Show Sky Shot in recordings must use DXGI so overlays/pop-ups show");
            assert!(!use_window_capture(true, true, true));
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub use other::*;

/// macOS: not yet.
#[cfg(not(any(windows, target_os = "linux")))]
mod other {
    use super::*;
    const NOT_YET: &str = "Screen recording isn't on macOS yet";
    pub fn active() -> bool {
        false
    }
    pub fn capabilities(app: &AppHandle) -> RecordCaps {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        RecordCaps { supported: false, encoder: String::new(), hardware: false, max: (0, 0), screen: (0, 0, 0), heights: vec![], fps: vec![], plan: None, dir: settings::rec_dir(app, &s).display().to_string() }
    }
    pub fn start(_: &AppHandle, _: usize, _: (u32, u32, u32, u32), _: (u32, u32), _: bool) -> Result<(), String> {
        Err(NOT_YET.into())
    }
    pub fn toggle_pause(_: &AppHandle) {}
    pub fn show_controls(_: &AppHandle) {}
    pub fn create_frame(_: &AppHandle) {}
    pub fn stop(_: &AppHandle) {}
    pub fn finish_now() {}
    pub fn copy_last() -> Result<(), String> {
        Err(NOT_YET.into())
    }
    pub fn rename_last(_: &AppHandle, _: &str) -> Result<String, String> {
        Err(NOT_YET.into())
    }
    pub fn update_last_path(_: &std::path::Path, _: &std::path::Path) {}
    pub fn recover_leftovers(_: &AppHandle) {}
}
