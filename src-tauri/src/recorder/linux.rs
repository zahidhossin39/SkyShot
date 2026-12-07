//! Linux recorder: GStreamer (SPEC.md "Linux recording"). X11 reads the root window
//! (`ximagesrc`); Wayland lets no app read the screen, so the ScreenCast portal shares a
//! monitor as a PipeWire stream (the desktop asks once; the restore token skips the question
//! next time). The pipeline text and every choice in it come from `gst_plan` (tested on all
//! OSes). The file is a fragmented MP4 while recording (crash-safe) and becomes a normal MP4
//! on stop, like on Windows.

use super::gst_plan::{self, Spec, Src, VideoEnc};
use super::{final_path, part_path, Caps, Options, Plan, Stats};
use crate::portal::{new_token, portal_err_string, request, PortalError, Results, DEST, PATH};
use gstreamer as gst;
use gst::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

fn init() -> Result<(), String> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    INIT.get_or_init(|| gst::init().map_err(|e| format!("GStreamer didn't start: {e}"))).clone()
}

fn have(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

/// The encoders this machine has (monitors come from the app: GDK knows them on X11 and Wayland).
pub fn probe() -> Result<Caps, String> {
    init()?;
    Ok(Caps { encoders: gst_plan::encoders(have), monitors: Vec::new() })
}

#[derive(Clone, Debug)]
pub enum Source {
    /// X11: this rectangle of the root window (physical px).
    X11 { x: i32, y: i32, w: u32, h: u32 },
    /// Wayland: the monitor at `logical` (compositor coordinates), cropped to `area` of the
    /// `frame`-sized picture the user selected on.
    Portal { logical: (i32, i32), frame: (u32, u32), area: (u32, u32, u32, u32), restore_token: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Target {
    pub source: Source,
    /// Draw the mouse pointer.
    pub cursor: bool,
}

// ---------------------------------------------------------------------------- portal

/// A ScreenCast session; the stream lives as long as this (dropping it closes the session).
struct Share {
    conn: Connection,
    session: OwnedObjectPath,
    fd: std::os::fd::OwnedFd,
    node: u32,
    size: Option<(u32, u32)>,
    token: Option<String>,
}

impl Drop for Share {
    fn drop(&mut self) {
        if let Ok(p) = Proxy::new(&self.conn, DEST, self.session.clone(), "org.freedesktop.portal.Session") {
            let _: Result<(), _> = p.call("Close", &());
        }
    }
}

const IFACE: &str = "org.freedesktop.portal.ScreenCast";
const QUICK: Duration = Duration::from_secs(10);
/// The desktop's "share your screen" dialog waits for the user.
const PICK: Duration = Duration::from_secs(180);

fn fail(e: PortalError) -> String {
    format!("Screen sharing: {}", portal_err_string(e))
}

fn get<T: TryFrom<OwnedValue>>(r: &Results, key: &str) -> Option<T> {
    r.get(key).and_then(|v| v.try_clone().ok()).and_then(|v| T::try_from(v).ok())
}

/// Asks for one monitor. `token` (from last time) skips the dialog when the desktop still
/// honours it. Returns the stream and its position (compositor coordinates) when given.
fn share_monitor(cursor: bool, token: Option<&str>) -> Result<(Share, Option<(i32, i32)>), String> {
    let err = |e: zbus::Error| format!("Screen sharing portal: {e}");
    let conn = Connection::session().map_err(err)?;
    let portal = Proxy::new(&conn, DEST, PATH, IFACE).map_err(err)?;
    let version: u32 = portal.get_property("version").unwrap_or(1);
    let modes: u32 = portal.get_property("AvailableCursorModes").unwrap_or(1);

    let session_token = new_token();
    let res = request(&conn, "CreateSession", QUICK, |t| {
        let mut o: HashMap<&str, Value> = HashMap::new();
        o.insert("handle_token", Value::from(t));
        o.insert("session_handle_token", Value::from(session_token.as_str()));
        portal.call_method("CreateSession", &(o,)).map(drop).map_err(|e| e.to_string())
    })
    .map_err(fail)?;
    let session: String = get(&res, "session_handle").ok_or("Screen sharing: no session")?;
    let session = OwnedObjectPath::try_from(session).map_err(|e| e.to_string())?;

    request(&conn, "SelectSources", QUICK, |t| {
        let mut o: HashMap<&str, Value> = HashMap::new();
        o.insert("handle_token", Value::from(t));
        o.insert("types", Value::from(1u32)); // monitor
        o.insert("multiple", Value::from(false));
        // 2 = drawn into the picture; 1 = hidden.
        o.insert("cursor_mode", Value::from(if cursor && modes & 2 != 0 { 2u32 } else { 1u32 }));
        if version >= 4 {
            o.insert("persist_mode", Value::from(2u32)); // until the user revokes it
            if let Some(tok) = token {
                o.insert("restore_token", Value::from(tok));
            }
        }
        portal.call_method("SelectSources", &(&session, o)).map(drop).map_err(|e| e.to_string())
    })
    .map_err(fail)?;

    let res = request(&conn, "Start", PICK, |t| {
        let mut o: HashMap<&str, Value> = HashMap::new();
        o.insert("handle_token", Value::from(t));
        portal.call_method("Start", &(&session, "", o)).map(drop).map_err(|e| e.to_string())
    })
    .map_err(fail)?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = get(&res, "streams").ok_or("Screen sharing: no screen was shared")?;
    let (node, props) = streams.into_iter().next().ok_or("Screen sharing: no screen was shared")?;
    let pair = |key: &str| get::<(i32, i32)>(&props, key);
    let size = pair("size").map(|(w, h)| (w.max(0) as u32, h.max(0) as u32));
    let position = pair("position");
    let new_token: Option<String> = get(&res, "restore_token");

    let fd: zbus::zvariant::OwnedFd = portal
        .call("OpenPipeWireRemote", &(&session, HashMap::<&str, Value>::new()))
        .map_err(err)?;
    Ok((Share { conn, session, fd: fd.into(), node, size, token: new_token }, position))
}

// ---------------------------------------------------------------------------- recording

/// Pause drops frames and audio at the sources and shifts later timestamps back by the time
/// spent paused, so the file has no gap.
#[derive(Default)]
struct Pause {
    paused: AtomicBool,
    since: AtomicU64,
    offset: AtomicU64,
}

enum Event {
    FirstFrame,
    End(Result<(), String>),
}

/// A recording in progress. Dropping it without `stop` still finishes the file.
pub struct Recording {
    pipeline: gst::Element,
    pause: Arc<Pause>,
    events: mpsc::Receiver<Event>,
    ended: Arc<AtomicBool>,
    part: PathBuf,
    path: PathBuf,
    started: Instant,
    cast: Option<Share>,
    token: Option<String>,
    done: bool,
}

impl Recording {
    pub fn start(target: Target, plan: Plan, opts: Options, path: &Path) -> Result<Self, String> {
        init()?;
        let enc = VideoEnc::from_name(&plan.encoder.name).ok_or("Unknown encoder")?;
        let (src, cast) = match &target.source {
            Source::X11 { x, y, w, h } => (Src::X11 { x: *x, y: *y, w: *w, h: *h, cursor: target.cursor }, None),
            Source::Portal { logical, frame, area, restore_token } => {
                let mut shared = share_monitor(target.cursor, restore_token.as_deref())?;
                // The remembered screen isn't the one selected: ask again (once).
                let wrong = |p: Option<(i32, i32)>| p.is_some_and(|(px, py)| (px - logical.0).abs() > 2 || (py - logical.1).abs() > 2);
                if restore_token.is_some() && wrong(shared.1) {
                    drop(shared);
                    shared = share_monitor(target.cursor, None)?;
                }
                if wrong(shared.1) {
                    return Err("The shared screen isn't the one you selected on. Start again and pick that screen.".into());
                }
                let cast = shared.0;
                let stream = cast.size.unwrap_or(*frame);
                let crop = gst_plan::crop(*area, *frame, stream);
                use std::os::fd::AsRawFd;
                (Src::Portal { fd: cast.fd.as_raw_fd(), node: cast.node, crop }, Some(cast))
            }
        };
        let audio = opts.mic || opts.system_audio;
        let audio_enc = if audio { gst_plan::audio_encoder(have).ok_or("No audio encoder in GStreamer: install gstreamer1.0-libav")? } else { "" };
        let spec = Spec { src, enc, width: plan.width, height: plan.height, fps: plan.fps, cfr: !opts.skip_still, system_audio: opts.system_audio, mic: opts.mic, audio_enc };
        let (desc, need) = gst_plan::describe(&spec);
        let missing: Vec<&str> = need.into_iter().filter(|e| !have(e)).collect();
        if let Some(msg) = gst_plan::missing_message(&missing) {
            return Err(msg);
        }
        let pipeline = gst::parse::launch(&desc).map_err(|e| format!("Recording pipeline: {e}"))?;
        let bin = pipeline.clone().downcast::<gst::Bin>().map_err(|_| "Recording pipeline: not a bin")?;
        let part = part_path(path);
        let by = |name: &str| bin.by_name(name).ok_or_else(|| format!("Recording pipeline: no {name}"));
        by(gst_plan::SINK)?.set_property("location", part.to_string_lossy().as_ref());
        let encoder = by(gst_plan::ENC)?;
        for (k, v) in enc.props(plan.bitrate, plan.fps) {
            if encoder.has_property(k) {
                encoder.set_property_from_str(k, &v);
            }
        }
        let src_el = by(gst_plan::SRC)?;
        // Wayland sends frames only when the screen changes; resend the last one each second
        // so a still screen at the end isn't cut off.
        if src_el.has_property("keepalive-time") {
            src_el.set_property_from_str("keepalive-time", "1000");
        }

        let pause = Arc::new(Pause::default());
        for name in [gst_plan::SRC, gst_plan::MIC, gst_plan::SYS] {
            let Some(pad) = bin.by_name(name).and_then(|e| e.static_pad("src")) else { continue };
            let p = pause.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if p.paused.load(Ordering::SeqCst) {
                    return gst::PadProbeReturn::Drop;
                }
                let off = gst::ClockTime::from_nseconds(p.offset.load(Ordering::SeqCst));
                if off > gst::ClockTime::ZERO
                    && let Some(buf) = info.buffer_mut()
                {
                    let b = buf.make_mut();
                    if let Some(t) = b.pts() {
                        b.set_pts(t.saturating_sub(off));
                    }
                    if let Some(t) = b.dts() {
                        b.set_dts(t.saturating_sub(off));
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }

        let (tx, events) = mpsc::channel();
        if let Some(pad) = encoder.static_pad("src") {
            let tx = tx.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                let _ = tx.send(Event::FirstFrame);
                gst::PadProbeReturn::Remove
            });
        }
        let ended = Arc::new(AtomicBool::new(false));
        let bus = pipeline.bus().ok_or("Recording pipeline: no bus")?;
        let e2 = ended.clone();
        std::thread::spawn(move || {
            // Ends when the pipeline is shut down (the bus starts flushing).
            for msg in bus.iter_timed(gst::ClockTime::NONE) {
                let end = match msg.view() {
                    gst::MessageView::Eos(_) => Ok(()),
                    gst::MessageView::Error(e) => Err(format!("{} ({})", e.error(), e.debug().map(|d| d.to_string()).unwrap_or_default())),
                    _ => continue,
                };
                e2.store(true, Ordering::SeqCst);
                let _ = tx.send(Event::End(end));
                break;
            }
        });

        let token = cast.as_ref().and_then(|c| c.token.clone());
        let mut rec = Recording { pipeline, pause, events, ended, part, path: path.to_path_buf(), started: Instant::now(), cast, token, done: false };
        if let Err(e) = rec.pipeline.set_state(gst::State::Playing) {
            rec.done = true;
            let _ = rec.pipeline.set_state(gst::State::Null);
            return Err(format!("Recording didn't start: {e}"));
        }
        // Setup errors (encoder refused the size, no audio device) show up within a moment.
        if let Ok(Event::End(r)) = rec.events.recv_timeout(Duration::from_secs(8)) {
            rec.done = true;
            let _ = rec.pipeline.set_state(gst::State::Null);
            let _ = std::fs::remove_file(&rec.part);
            return Err(r.err().unwrap_or_else(|| "Recording stopped right away".into()));
        }
        rec.started = Instant::now();
        Ok(rec)
    }

    /// The desktop's newest permission token, to skip its dialog next time (Wayland).
    pub fn restore_token(&self) -> Option<String> {
        self.token.clone()
    }

    /// The stream ended on its own (the user clicked "Stop sharing", or an error).
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    fn now(&self) -> u64 {
        self.pipeline.current_running_time().map_or(0, |t| t.nseconds())
    }

    pub fn set_paused(&self, paused: bool) {
        let p = &self.pause;
        if paused == p.paused.load(Ordering::SeqCst) {
            return;
        }
        if paused {
            p.since.store(self.now(), Ordering::SeqCst);
        } else {
            let gap = self.now().saturating_sub(p.since.load(Ordering::SeqCst));
            p.offset.fetch_add(gap, Ordering::SeqCst);
        }
        p.paused.store(paused, Ordering::SeqCst);
    }

    pub fn stop(mut self) -> Result<Stats, String> {
        self.finish()
    }

    fn finish(&mut self) -> Result<Stats, String> {
        if std::mem::replace(&mut self.done, true) {
            return Ok(Stats::default());
        }
        let mut stream = Ok(());
        if !self.ended() {
            self.pipeline.send_event(gst::event::Eos::new());
            stream = loop {
                match self.events.recv_timeout(Duration::from_secs(20)) {
                    Ok(Event::End(r)) => break r,
                    Ok(Event::FirstFrame) => continue,
                    Err(_) => break Err("the recording didn't finish in time".into()),
                }
            };
        }
        let mut stats = Stats { seconds: self.started.elapsed().as_secs_f64(), ..Default::default() };
        if let Some(rate) = self.pipeline.clone().downcast::<gst::Bin>().ok().and_then(|b| b.by_name(gst_plan::RATE)) {
            let (fed, dup, drop) = (rate.property::<u64>("in"), rate.property::<u64>("duplicate"), rate.property::<u64>("drop"));
            stats.fresh = fed.saturating_sub(drop);
            stats.repeated = dup;
        }
        let _ = self.pipeline.set_state(gst::State::Null);
        self.cast = None;
        // A stream error mid-way still leaves every complete fragment: save those.
        match (finish_file(&self.part, &self.path), stream) {
            (Ok(()), _) => Ok(stats),
            (Err(e), Ok(())) => Err(e),
            (Err(e), Err(s)) => Err(format!("{s}; {e}")),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Turns the fragmented part file into a normal MP4 at `path` (no re-encoding) and deletes
/// the part. If that fails the part is kept under the final name: it still plays.
fn finish_file(part: &Path, path: &Path) -> Result<(), String> {
    if !part.exists() {
        return Err("Nothing was recorded".into());
    }
    match remux(part, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(part);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(path);
            std::fs::rename(part, path).map_err(|r| format!("Couldn't finish the recording ({e}), and couldn't rename it: {r}"))
        }
    }
}

/// Saves what a recording that never stopped (crash, power cut, killed) left behind, up to
/// its last complete fragment. Returns the playable file.
pub fn recover(part: &Path) -> Result<PathBuf, String> {
    init()?;
    let path = final_path(part);
    finish_file(part, &path)?;
    Ok(path)
}

/// Copies every track of `src` into a normal MP4 (index at the front) at `dst`, as is.
fn remux(src: &Path, dst: &Path) -> Result<(), String> {
    let make = |name: &str| gst::ElementFactory::make(name).build().map_err(|e| format!("{name}: {e}"));
    let pipeline = gst::Pipeline::new();
    let (file, demux, mux, sink) = (make("filesrc")?, make("qtdemux")?, make("mp4mux")?, make("filesink")?);
    file.set_property("location", src.to_string_lossy().as_ref());
    sink.set_property("location", dst.to_string_lossy().as_ref());
    mux.set_property("faststart", true);
    pipeline.add_many([&file, &demux, &mux, &sink]).map_err(|e| e.to_string())?;
    file.link(&demux).map_err(|e| e.to_string())?;
    mux.link(&sink).map_err(|e| e.to_string())?;
    let (weak, m) = (pipeline.downgrade(), mux.clone());
    demux.connect_pad_added(move |_, pad| {
        let (Some(pipeline), Ok(queue)) = (weak.upgrade(), gst::ElementFactory::make("queue").build()) else { return };
        let kind = if pad.name().starts_with("video") { "video_%u" } else { "audio_%u" };
        let Some(into) = m.request_pad_simple(kind) else { return };
        if pipeline.add(&queue).is_err() {
            return;
        }
        let _ = queue.sync_state_with_parent();
        if let (Some(qin), Some(qout)) = (queue.static_pad("sink"), queue.static_pad("src")) {
            let _ = pad.link(&qin);
            let _ = qout.link(&into);
        }
    });
    pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
    let bus = pipeline.bus().ok_or("no bus")?;
    let result = match bus.timed_pop_filtered(gst::ClockTime::from_seconds(600), &[gst::MessageType::Eos, gst::MessageType::Error]) {
        Some(msg) => match msg.view() {
            gst::MessageView::Error(e) => Err(e.error().to_string()),
            _ => Ok(()),
        },
        None => Err("timed out".into()),
    };
    let _ = pipeline.set_state(gst::State::Null);
    result
}
