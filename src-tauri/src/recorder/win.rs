//! Windows recorder: DXGI Desktop Duplication -> ring of GPU textures -> Media Foundation sink
//! writer, all on one D3D11 device (no CPU copies). See mod.rs for why DXGI, not WGC.

use super::dsp::VoiceClarity;
use super::gpu_cursor::CursorPass;
use super::mix::{Block, Mixer, RATE, to_pcm16};
use super::wasapi::Source as AudioSource;
use super::{final_path, part_path, Caps, Codec, Encoder, Monitor, Options, Plan, Stats};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use windows::Foundation::TimeSpan;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, Interface, PCWSTR};

type R<T> = windows::core::Result<T>;
fn err(e: windows::core::Error) -> String {
    e.message().to_string()
}

/// Media Foundation must be started on every thread that uses it (it's reference counted).
struct Mf;
impl Mf {
    fn start() -> Result<Self, String> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(err)?;
        Ok(Mf)
    }
}
impl Drop for Mf {
    fn drop(&mut self) {
        // Declared first in each scope, so dropped last: after every MF object is released
        // (shutting MF down under live objects crashed the spike on exit).
        let _ = unsafe { MFShutdown() };
    }
}

fn subtype(c: Codec) -> GUID {
    match c {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Av1 => MFVideoFormat_AV1,
    }
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

fn video_type(sub: &GUID, w: u32, h: u32, fps: u32) -> R<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        Ok(t)
    }
}

// ------------------------------------------------------------------------------------ probe

/// Sizes tried, biggest first; the first one an encoder accepts is its limit.
const PROBE_SIZES: [(u32, u32); 7] = [(8192, 4320), (7680, 4320), (5120, 2880), (4096, 2304), (3840, 2160), (2560, 1440), (1920, 1080)];

/// The largest frame `mft` accepts for `codec` (output type first: encoders negotiate that way).
unsafe fn max_size(mft: &IMFTransform, codec: Codec) -> Option<(u32, u32)> {
    PROBE_SIZES.into_iter().find(|&(w, h)| unsafe {
        video_type(&subtype(codec), w, h, 60)
            .and_then(|t| {
                t.SetUINT32(&MF_MT_AVG_BITRATE, 20_000_000)?;
                mft.SetOutputType(0, &t, 0)
            })
            .is_ok()
    })
}

unsafe fn encoders(codec: Codec, hardware: bool) -> Vec<Encoder> {
    let mut out = Vec::new();
    let info = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype(codec) };
    let flags = MFT_ENUM_FLAG_SORTANDFILTER | if hardware { MFT_ENUM_FLAG_HARDWARE } else { MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT };
    let (mut list, mut count) = (std::ptr::null_mut(), 0u32);
    if unsafe { MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&info), &mut list, &mut count) }.is_err() || list.is_null() {
        return out;
    }
    for activate in unsafe { std::slice::from_raw_parts_mut(list, count as usize) }.iter_mut().filter_map(Option::take) {
        let name = unsafe {
            let (mut s, mut len) = (windows::core::PWSTR::null(), 0u32);
            activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut s, &mut len).map_or_else(
                |_| "Unnamed encoder".to_string(),
                |_| {
                    let v = s.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(s.0 as _));
                    v
                },
            )
        };
        let size = unsafe {
            activate.ActivateObject::<IMFTransform>().ok().and_then(|mft| {
                if hardware {
                    // Hardware encoders are asynchronous and refuse calls until unlocked.
                    let _ = mft.GetAttributes().and_then(|a| a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1));
                }
                max_size(&mft, codec)
            })
        };
        let _ = unsafe { activate.ShutdownObject() };
        if let Some((max_width, max_height)) = size {
            out.push(Encoder { name, codec, hardware, max_width, max_height });
        }
    }
    unsafe { CoTaskMemFree(Some(list as _)) };
    out
}

fn monitors() -> Vec<(Monitor, RECT, IDXGIAdapter1, IDXGIOutput1)> {
    let mut out = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return out };
    for a in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(a) }) else { break };
        for o in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else { break };
            let (Ok(desc), Ok(output1)) = (unsafe { output.GetDesc() }, output.cast::<IDXGIOutput1>()) else { continue };
            let r = desc.DesktopCoordinates;
            let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
            let m = if unsafe { EnumDisplaySettingsW(PCWSTR(desc.DeviceName.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() {
                // The display mode is in physical pixels even when this process isn't DPI aware
                // (DesktopCoordinates are then scaled down, e.g. 1280x720 for 1080p at 150%).
                Monitor { x: r.left, y: r.top, width: mode.dmPelsWidth, height: mode.dmPelsHeight, refresh_hz: mode.dmDisplayFrequency }
            } else {
                Monitor { x: r.left, y: r.top, width: (r.right - r.left) as u32, height: (r.bottom - r.top) as u32, refresh_hz: 0 }
            };
            out.push((m, r, adapter.clone(), output1));
        }
    }
    out
}

/// The monitors as they are now (cheap; re-read it, they change when docking or switching modes).
pub fn monitors_now() -> Vec<Monitor> {
    monitors().into_iter().map(|(m, ..)| m).collect()
}

/// What this PC can record with: every encoder (hardware first), and every monitor.
pub fn probe() -> Result<Caps, String> {
    let _mf = Mf::start()?;
    let mut caps = Caps { monitors: monitors_now(), ..Default::default() };
    for hardware in [true, false] {
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            caps.encoders.extend(unsafe { encoders(codec, hardware) });
        }
    }
    // The same encoder can be registered once per adapter/driver path.
    let mut seen = Vec::new();
    caps.encoders.retain(|e| {
        let key = (e.name.clone(), e.codec, e.hardware);
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    Ok(caps)
}

// ------------------------------------------------------------------------------- recording

#[derive(Clone, Debug)]
pub enum Source {
    /// The monitor whose top-left is at `origin` (physical desktop px), optionally an area
    /// inside it (monitor px). Found by position, so it can't mix up monitor numbering.
    Screen { origin: (i32, i32), area: Option<(u32, u32, u32, u32)> },
    /// One window (its HWND), even while other windows cover it.
    Window(isize),
}

#[derive(Clone, Debug)]
pub struct Target {
    pub source: Source,
    /// Draw the mouse pointer.
    pub cursor: bool,
}

fn capture_item(hwnd: isize) -> R<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { interop.CreateForWindow(HWND(hwnd as _)) }
}

/// The size a window records at (physical px, even), to plan with.
pub fn window_size(hwnd: isize) -> Result<(u32, u32), String> {
    let s = capture_item(hwnd).and_then(|i| i.Size()).map_err(err)?;
    Ok((s.Width.max(0) as u32 & !1, s.Height.max(0) as u32 & !1))
}

/// A recording in progress. Dropping it without `stop` still finalizes the file.
pub struct Recording {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<Stats, String>>>,
}

impl Recording {
    /// With both mic and PC sound the file gets three audio tracks: the mix (what players
    /// play), the mic alone, PC sound alone (for rebalancing in an editor).
    pub fn start(target: Target, plan: Plan, opts: Options, path: &std::path::Path) -> Result<Self, String> {
        let (stop, paused) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (ready_tx, ready_rx) = mpsc::channel();
        let path = path.to_path_buf();
        let (s, p) = (stop.clone(), paused.clone());
        let thread = std::thread::spawn(move || run(target, plan, opts, &path, &s, &p, ready_tx));
        // Setup errors (no such monitor, encoder refused, no mic) come back here, not later.
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { stop, paused, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(thread.join().map_or("recording thread crashed".into(), |r| r.err().unwrap_or_default())),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// The recording thread ended by itself (an error it couldn't recover from).
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.is_finished())
    }

    pub fn stop(mut self) -> Result<Stats, String> {
        self.finish()
    }

    fn finish(&mut self) -> Result<Stats, String> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().map_or(Ok(Stats::default()), |t| t.join().unwrap_or_else(|_| Err("recording thread crashed".into())))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Textures in flight: the encoder reads them asynchronously, so one isn't reused until
/// several frames later.
const RING: usize = 8;

struct Frame {
    /// The latest picture without the pointer; each frame written is clean + pointer.
    clean: ID3D11Texture2D,
    clean_view: ID3D11RenderTargetView,
    ring: Vec<ID3D11Texture2D>,
    views: Vec<ID3D11RenderTargetView>,
    /// x, y, w, h on the monitor (window capture: 0, 0, w, h).
    area: (u32, u32, u32, u32),
}

/// Where pictures come from.
enum Grabber {
    /// DXGI Desktop Duplication: nearly free, whole monitor, pointer drawn by us.
    Screen { output: IDXGIOutput1, dup: IDXGIOutputDuplication, pointer: Option<CursorPass> },
    /// Windows.Graphics.Capture: one window, pointer drawn by Windows.
    Window { pool: Direct3D11CaptureFramePool, session: GraphicsCaptureSession, device: IDirect3DDevice, size: SizeInt32 },
}

unsafe fn rtv(device: &ID3D11Device, t: &ID3D11Texture2D) -> R<ID3D11RenderTargetView> {
    let mut v = None;
    unsafe { device.CreateRenderTargetView(t, None, Some(&mut v))? };
    Ok(v.unwrap())
}

unsafe fn d3d_device(adapter: Option<&IDXGIAdapter1>) -> R<(ID3D11Device, ID3D11DeviceContext)> {
    unsafe {
        let (mut device, mut ctx) = (None, None);
        // With an adapter the driver type must be UNKNOWN; without one, the default GPU.
        let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        let adapter: Option<IDXGIAdapter> = adapter.map(|a| a.cast()).transpose()?;
        D3D11CreateDevice(
            adapter.as_ref(),
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
        let device = device.unwrap();
        // Media Foundation uses the device from its own threads.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        Ok((device, ctx.unwrap()))
    }
}

impl Grabber {
    /// Waits up to `wait_ms` for news and copies a new picture into `frame.clean`.
    /// Returns (got a picture, the frame changed).
    unsafe fn grab(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext, frame: &Frame, wait_ms: u32, stats: &mut Stats) -> Result<(bool, bool), String> {
        let (x, y, w, h) = frame.area;
        match self {
            Grabber::Screen { output, dup, pointer } => unsafe {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut res = None;
                match dup.AcquireNextFrame(wait_ms, &mut info, &mut res) {
                    Ok(()) => {
                        let mut changed = pointer.as_mut().is_some_and(|p| p.update(dup, &info, frame.area));
                        let mut got = false;
                        if info.LastPresentTime != 0 && let Some(tex) = res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                            let crop = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
                            ctx.CopySubresourceRegion(&frame.clean, 0, 0, 0, 0, &tex, 0, Some(&crop));
                            (got, changed) = (true, true);
                        }
                        let _ = dup.ReleaseFrame();
                        Ok((got, changed))
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok((false, false)),
                    // UAC prompt, lock screen, full-screen app, mode change: get the screen back
                    // and keep the timeline going with the last frame meanwhile.
                    Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                        std::thread::sleep(Duration::from_millis(100));
                        if let Ok(d) = output.DuplicateOutput(device) {
                            *dup = d;
                            stats.recovered += 1;
                        }
                        Ok((false, false))
                    }
                    Err(e) => Err(err(e)),
                }
            },
            Grabber::Window { pool, device: winrt, size, .. } => {
                // Polled, not waited on: the main loop sleeps to the frame time anyway. Take
                // the newest frame, dropping older ones.
                let mut latest = None;
                while let Ok(f) = pool.TryGetNextFrame() {
                    latest = Some(f);
                }
                let Some(f) = latest else { return Ok((false, false)) };
                let content = f.ContentSize().map_err(err)?;
                unsafe {
                    if content != *size {
                        // The window was resized: new buffers; the old picture is wiped so no
                        // stale strip stays at the right or bottom edge.
                        pool.Recreate(&*winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, content).map_err(err)?;
                        *size = content;
                        ctx.ClearRenderTargetView(&frame.clean_view, &[0.0, 0.0, 0.0, 1.0]);
                    }
                    let tex: ID3D11Texture2D = f.Surface().and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>()).and_then(|a| a.GetInterface()).map_err(err)?;
                    // Bigger than at the start: the top-left part (the recording's size is fixed).
                    let (cw, ch) = ((content.Width.max(0) as u32).min(w), (content.Height.max(0) as u32).min(h));
                    if cw > 0 && ch > 0 {
                        let crop = D3D11_BOX { left: 0, top: 0, front: 0, right: cw, bottom: ch, back: 1 };
                        ctx.CopySubresourceRegion(&frame.clean, 0, 0, 0, 0, &tex, 0, Some(&crop));
                    }
                }
                let _ = f.Close();
                Ok((true, true))
            }
        }
    }

    unsafe fn draw_pointer(&self, ctx: &ID3D11DeviceContext, view: &ID3D11RenderTargetView, area: (u32, u32, u32, u32)) {
        if let Grabber::Screen { pointer: Some(p), .. } = self {
            unsafe { p.draw(ctx, view, area) };
        }
    }

    fn close(&self) {
        if let Grabber::Window { pool, session, .. } = self {
            let _ = session.Close();
            let _ = pool.Close();
        }
    }
}

type Setup = (ID3D11Device, ID3D11DeviceContext, Grabber, IMFSinkWriter, Frame);

fn setup(target: &Target, plan: &Plan, audio_tracks: usize, path: &std::path::Path) -> Result<Setup, String> {
    unsafe {
        let (device, ctx, grabber, (x, y, w, h)) = match target.source {
            Source::Screen { origin, area } => {
                let (mon, _, adapter, output) = monitors()
                    .into_iter()
                    .find(|(_, r, ..)| (r.left, r.top) == origin)
                    .ok_or("That monitor isn't connected any more")?;
                let (mw, mh) = (mon.width, mon.height);
                // Made even like plan() does (encoders need even sizes). Not clamped: the plan
                // was made for this size, so an area off the screen is the caller's bug.
                let (x, y, w, h) = area.unwrap_or((0, 0, mw, mh));
                let (w, h) = (w & !1, h & !1);
                if w < 2 || h < 2 || x + w > mw || y + h > mh {
                    return Err(format!("The area {w}x{h} at {x},{y} isn't inside the {mw}x{mh} screen"));
                }
                // The device must live on the GPU that drives this monitor.
                let (device, ctx) = d3d_device(Some(&adapter)).map_err(err)?;
                let dup = output.DuplicateOutput(&device).map_err(err)?;
                let pointer = if target.cursor { Some(CursorPass::new(&device).map_err(err)?) } else { None };
                (device, ctx, Grabber::Screen { output, dup, pointer }, (x, y, w, h))
            }
            Source::Window(hwnd) => {
                let item = capture_item(hwnd).map_err(|_| "That window can't be recorded (closed, or a system window)".to_string())?;
                let size = item.Size().map_err(err)?;
                let (w, h) = (size.Width.max(0) as u32 & !1, size.Height.max(0) as u32 & !1);
                if w < 2 || h < 2 {
                    return Err("The window is too small to record".into());
                }
                let (device, ctx) = d3d_device(None).map_err(err)?;
                let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>().map_err(err)?).and_then(|d| d.cast()).map_err(err)?;
                let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size).map_err(err)?;
                let session = pool.CreateCaptureSession(&item).map_err(err)?;
                session.SetIsCursorCaptureEnabled(target.cursor).map_err(err)?;
                // Newer Windows only; older ones just keep their defaults.
                let _ = session.SetIsBorderRequired(false); // no yellow frame around the window
                let _ = session.SetMinUpdateInterval(TimeSpan { Duration: 10_000_000 / plan.fps as i64 }); // no wasted frames
                session.StartCapture().map_err(err)?;
                (device, ctx, Grabber::Window { pool, session, device: winrt, size }, (0, 0, w, h))
            }
        };
        let writer = writer(&device, plan, (w, h), audio_tracks, path).map_err(err)?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let texture = || -> R<ID3D11Texture2D> {
            let mut t = None;
            device.CreateTexture2D(&desc, None, Some(&mut t))?;
            Ok(t.unwrap())
        };
        let clean = texture().map_err(err)?;
        let clean_view = rtv(&device, &clean).map_err(err)?;
        let ring = (0..RING).map(|_| texture()).collect::<R<Vec<_>>>().map_err(err)?;
        let views = ring.iter().map(|t| rtv(&device, t)).collect::<R<Vec<_>>>().map_err(err)?;
        Ok((device, ctx, grabber, writer, Frame { clean, clean_view, ring, views, area: (x, y, w, h) }))
    }
}

/// Now on the performance counter, in 100 ns units (what WASAPI stamps packets with).
fn qpc_now() -> u64 {
    let (mut count, mut freq) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut freq);
    }
    (count as u128 * 10_000_000 / freq.max(1) as u128) as u64
}

/// The audio thread: reads the sources every 10 ms, places their packets on the recording's
/// timeline (`start` = performance-counter time of video frame 0, 0 until it's known) and
/// sends mixed blocks to the video thread, which owns the file.
fn audio(
    mics: &[bool],
    opts: &Options,
    start: &AtomicU64,
    stop: &AtomicBool,
    paused: &AtomicBool,
    ready: mpsc::Sender<Result<(), String>>,
    out: mpsc::Sender<Block>,
) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mic_device = opts.mic_device.as_deref();
    let opened = mics
        .iter()
        .map(|&mic| {
            AudioSource::open(mic, if mic { mic_device } else { None })
                .map_err(|e| format!("Couldn't open {}: {}", if mic { "the microphone" } else { "PC sound" }, e.message()))
        })
        .collect::<Result<Vec<_>, _>>();
    let mut sources = match opened {
        Ok(s) => {
            let _ = ready.send(Ok(()));
            s
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut mixer = Mixer::new(sources.len());
    let mut mic_dsp = opts.voice_clarity.then(VoiceClarity::default);
    let mut dsp_buf = Vec::with_capacity(4096);
    let (mut paused_total, mut pause_from, mut retry_at) = (0u64, None::<u64>, 0u64);
    let mut broken = vec![false; sources.len()];
    loop {
        let stopping = stop.load(Ordering::SeqCst);
        let now = qpc_now();
        match (paused.load(Ordering::SeqCst), pause_from) {
            (true, None) => pause_from = Some(now),
            (false, Some(p)) => {
                paused_total += now - p;
                pause_from = None;
            }
            _ => {}
        }
        let t0 = start.load(Ordering::SeqCst);
        // Timeline frame of a performance-counter time (paused time taken out).
        let pos = |t: u64| (t as i64 - t0 as i64 - paused_total as i64) * RATE as i64 / 10_000_000;
        for (i, source) in sources.iter_mut().enumerate() {
            let lane = &mut mixer.lanes[i];
            let keep = t0 != 0 && pause_from.is_none();
            let is_mic = mics[i];
            if source
                .read(&mut |t, data| {
                    if !keep {
                        return;
                    }
                    if is_mic && let Some(dsp) = mic_dsp.as_mut() {
                        dsp_buf.clear();
                        dsp_buf.extend_from_slice(data);
                        dsp.process_stereo(&mut dsp_buf);
                        lane.place(pos(t), &dsp_buf);
                    } else {
                        lane.place(pos(t), data);
                    }
                })
                .is_err()
            {
                broken[i] = true; // unplugged or switched device
            }
        }
        if broken.contains(&true) && now >= retry_at {
            for (i, b) in broken.iter_mut().enumerate() {
                *b = *b && sources[i].reopen().is_err();
            }
            retry_at = now + 5_000_000;
        }
        // Stopping while paused (Stop always pauses first): the timeline ended at the pause.
        if t0 != 0 && (pause_from.is_none() || stopping) {
            let now_pos = pos(pause_from.unwrap_or(now)).max(0) as u64;
            for lane in &mut mixer.lanes {
                // Silence for a source that sends nothing (loopback while no app plays sound,
                // a device being reopened). Kept 50 ms behind, so late packets still fit.
                // On stop every lane is filled to the end, or the mixer drops the tail.
                if stopping {
                    lane.fill_to(now_pos);
                } else if now_pos > lane.end() + RATE / 10 {
                    lane.fill_to(now_pos - RATE / 20);
                }
            }
        }
        while let Some(block) = mixer.take() {
            if out.send(block).is_err() {
                return;
            }
        }
        if stopping {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run(target: Target, plan: Plan, opts: Options, path: &std::path::Path, stop: &AtomicBool, paused: &AtomicBool, ready: mpsc::Sender<Result<(), String>>) -> Result<Stats, String> {
    // Window capture is a WinRT API; fails harmlessly if this thread is already initialized.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let _mf = Mf::start()?;
    // Lanes in this order give tracks: mix, mic, PC sound.
    let mics: Vec<bool> = [opts.mic.then_some(true), opts.system_audio.then_some(false)].into_iter().flatten().collect();
    let fail = |e: String| {
        let _ = ready.send(Err(e.clone()));
        Err(e)
    };
    let part = part_path(path);
    let (device, ctx, mut grabber, writer, frame) = match setup(&target, &plan, Mixer::tracks(mics.len()), &part) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let (start_qpc, audio_stop) = (AtomicU64::new(0), AtomicBool::new(false));
    std::thread::scope(|scope| {
        let (block_tx, blocks) = mpsc::channel::<Block>();
        let audio_thread = if mics.is_empty() {
            None
        } else {
            let (audio_ready, audio_ready_rx) = mpsc::channel();
            let h = scope.spawn(|| audio(&mics, &opts, &start_qpc, &audio_stop, paused, audio_ready, block_tx));
            if let Err(e) = audio_ready_rx.recv().unwrap_or_else(|_| Err("The audio thread crashed".into())) {
                grabber.close();
                drop(writer);
                let _ = std::fs::remove_file(&part);
                return fail(e);
            }
            Some(h)
        };
        let _ = ready.send(Ok(()));

        let tick = Duration::from_nanos(1_000_000_000 / plan.fps as u64);
        // Sample times are in 100 ns units; computed per frame so 1/60 s doesn't round and drift.
        let at = |n: i64| n * 10_000_000 / plan.fps as i64;
        let mut stats = Stats::default();
        let start = Instant::now();
        start_qpc.store(qpc_now(), Ordering::SeqCst);
        let mut due = start;
        let (mut active, mut slot, mut have, mut dirty) = (0i64, 0usize, false, false);
        let mut result = loop {
            if stop.load(Ordering::SeqCst) {
                break Ok(());
            }
            let wait = due.saturating_duration_since(Instant::now()).as_millis() as u32;
            match unsafe { grabber.grab(&device, &ctx, &frame, wait, &mut stats) } {
                Ok((got, changed)) => {
                    have |= got;
                    dirty |= changed;
                }
                Err(e) => break Err(e),
            }
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            due += tick;
            if let Err(e) = blocks.try_iter().try_for_each(|b| unsafe { write_audio(&writer, &b) }) {
                break Err(err(e));
            }
            if paused.load(Ordering::SeqCst) {
                continue; // paused time is left out of the video
            }
            let changed = std::mem::take(&mut dirty);
            if have && changed {
                // A new texture each time: the encoder may still be reading the previous ones.
                slot = (slot + 1) % RING;
                unsafe {
                    ctx.CopyResource(&frame.ring[slot], &frame.clean);
                    grabber.draw_pointer(&ctx, &frame.views[slot], frame.area);
                }
            }
            if have && (changed || !opts.skip_still) {
                if changed { stats.fresh += 1 } else { stats.repeated += 1 }
                if let Err(e) = unsafe { write(&writer, &frame.ring[slot], at(active), at(active + 1) - at(active)) } {
                    break Err(err(e));
                }
            }
            active += 1;
        };
        // The audio thread pads every track to now and hands over its last blocks.
        audio_stop.store(true, Ordering::SeqCst);
        if let Some(h) = audio_thread {
            let _ = h.join();
        }
        if result.is_ok() {
            result = blocks.try_iter().try_for_each(|b| unsafe { write_audio(&writer, &b) }).map_err(err);
        }
        grabber.close();
        let stats = finalize(&writer, stats, start, result)?;
        drop(writer);
        finish(&part, path)?;
        Ok(stats)
    })
}

fn finalize(writer: &IMFSinkWriter, mut stats: Stats, start: Instant, result: Result<(), String>) -> Result<Stats, String> {
    stats.seconds = start.elapsed().as_secs_f64();
    let fin = unsafe { writer.Finalize() }.map_err(err);
    result.and(fin).map(|_| stats)
}

/// Turns the fragmented part file into a normal MP4 at `path` (no re-encoding) and deletes
/// the part. If that fails the part is kept under the final name: it still plays.
fn finish(part: &std::path::Path, path: &std::path::Path) -> Result<(), String> {
    match remux(part, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(part);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(path);
            std::fs::rename(part, path).map_err(|r| format!("Couldn't finish the recording ({}), and couldn't rename it: {r}", err(e)))
        }
    }
}

/// Saves what a recording that never stopped (crash, power cut, killed) left behind, up to
/// its last complete fragment. Returns the playable file.
pub fn recover(part: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let _mf = Mf::start()?;
    let path = final_path(part);
    finish(part, &path)?;
    Ok(path)
}

/// Copies every stream of `src` into a normal MP4 at `dst` as is. Stops cleanly at the
/// first unreadable sample (the torn last fragment of a crashed recording).
fn remux(src: &std::path::Path, dst: &std::path::Path) -> R<()> {
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(src.as_os_str()), None)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(dst.as_os_str()), None, &attrs)?;
        // Media Foundation's MP4 source enumerates multiple audio tracks in reverse order
        // compared to the MP4 file on disk. Reverse audio streams back when adding them to
        // the output writer so track 0 stays the Mix (followed by Mic, then PC sound).
        let mut other_streams = Vec::new();
        let mut audio_streams = Vec::new();
        let mut streams = 0u32;
        while let Ok(t) = reader.GetNativeMediaType(streams, 0) {
            if t.GetGUID(&MF_MT_MAJOR_TYPE).ok() == Some(MFMediaType_Audio) {
                audio_streams.push(streams);
            } else {
                other_streams.push(streams);
            }
            streams += 1;
        }
        if streams == 0 {
            return Err(windows::core::Error::new(MF_E_INVALIDSTREAMNUMBER, "nothing recorded"));
        }
        audio_streams.reverse();
        let mut to_writer = vec![0u32; streams as usize];
        for r_idx in other_streams.into_iter().chain(audio_streams) {
            let t = reader.GetNativeMediaType(r_idx, 0)?;
            let w_idx = writer.AddStream(&t)?;
            writer.SetInputMediaType(w_idx, &t, None)?; // same type in and out: copied, not encoded
            reader.SetStreamSelection(r_idx, true)?;
            to_writer[r_idx as usize] = w_idx;
        }
        writer.BeginWriting()?;
        let (mut ended, mut wrote) = (0u32, false);
        while ended < streams {
            let (mut index, mut flags, mut sample) = (0u32, 0u32, None);
            if reader.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32, 0, Some(&mut index), Some(&mut flags), None, Some(&mut sample)).is_err() {
                break;
            }
            if let Some(s) = sample {
                writer.WriteSample(to_writer[index as usize], &s)?;
                wrote = true;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                ended += 1;
            }
        }
        if !wrote {
            return Err(windows::core::Error::new(MF_E_INVALIDSTREAMNUMBER, "nothing recorded"));
        }
        writer.Finalize()
    }
}

fn audio_type(sub: &GUID) -> R<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        Ok(t)
    }
}

unsafe fn writer(device: &ID3D11Device, plan: &Plan, (w, h): (u32, u32), audio_tracks: usize, path: &std::path::Path) -> R<IMFSinkWriter> {
    unsafe {
        let mut token = 0u32;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(device, token)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs = attrs.unwrap();
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, plan.encoder.hardware as u32)?;
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        // Fragmented MP4: each fragment is complete on disk once written, so a crash or power
        // cut loses only the last ~2 s. Remuxed to a normal MP4 on stop (see `remux`).
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_FMPEG4)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;
        let out = video_type(&subtype(plan.encoder.codec), plan.width, plan.height, plan.fps)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, plan.bitrate)?;
        if plan.encoder.codec == Codec::H264 {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let stream = writer.AddStream(&out)?;
        // Input is the captured size; if the plan is smaller, Media Foundation scales on the GPU.
        writer.SetInputMediaType(stream, &video_type(&MFVideoFormat_ARGB32, w, h, plan.fps)?, None)?;
        // A keyframe every 2 s: fragments close at keyframes (crash loss stays small) and
        // editors seek fast. Encoders that refuse keep their default.
        let mut encoder: Option<IMFTransform> = None;
        if writer.GetServiceForStream(stream, &GUID::zeroed(), &IMFTransform::IID, &mut encoder as *mut _ as _).is_ok()
            && let Some(codec) = encoder.and_then(|e| e.cast::<ICodecAPI>().ok())
        {
            let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(plan.fps * 2));
        }
        // Audio streams 1.. : AAC-LC 192 kbps @ 48 kHz (plays and edits everywhere), fed 16-bit PCM.
        const AAC_BYTES_PER_SEC: u32 = 24_000; // 192 kbps
        for _ in 0..audio_tracks {
            let aac = audio_type(&MFAudioFormat_AAC)?;
            aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AAC_BYTES_PER_SEC)?;
            let s = writer.AddStream(&aac)?;
            let pcm = audio_type(&MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE as u32 * 4)?;
            writer.SetInputMediaType(s, &pcm, None)?;
        }
        writer.BeginWriting()?;
        Ok(writer)
    }
}

unsafe fn write(writer: &IMFSinkWriter, tex: &ID3D11Texture2D, time: i64, dur: i64) -> R<()> {
    unsafe {
        let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
        buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(dur)?;
        writer.WriteSample(0, &sample)
    }
}

unsafe fn write_audio(writer: &IMFSinkWriter, block: &Block) -> R<()> {
    let ticks = |frames: u64| (frames as u128 * 10_000_000 / RATE as u128) as i64;
    for (i, track) in block.tracks.iter().enumerate() {
        let bytes = to_pcm16(track);
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buffer.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(ticks(block.start))?;
            sample.SetSampleDuration(ticks(block.start + block.frames as u64) - ticks(block.start))?;
            writer.WriteSample(1 + i as u32, &sample)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the peak absolute PCM sample of each audio stream in an MP4 via Media Foundation.
    /// Note: MF's MP4 source enumerates audio streams in reverse order of the file on disk, so
    /// a file with `[Mix, Mic, PC]` on disk reads back as `[PC, Mic, Mix]` here.
    fn audio_stream_peaks(path: &std::path::Path) -> Vec<i16> {
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).unwrap();
            let mut audio_streams = Vec::new();
            let mut idx = 0u32;
            while let Ok(t) = reader.GetNativeMediaType(idx, 0) {
                if t.GetGUID(&MF_MT_MAJOR_TYPE).ok() == Some(MFMediaType_Audio) {
                    let pcm = audio_type(&MFAudioFormat_PCM).unwrap();
                    reader.SetCurrentMediaType(idx, None, &pcm).unwrap();
                    reader.SetStreamSelection(idx, true).unwrap();
                    audio_streams.push(idx);
                } else {
                    let _ = reader.SetStreamSelection(idx, false);
                }
                idx += 1;
            }
            let mut peaks = vec![0i16; audio_streams.len()];
            let mut ended = 0usize;
            while ended < audio_streams.len() {
                let (mut s_idx, mut flags, mut sample) = (0u32, 0u32, None);
                if reader.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32, 0, Some(&mut s_idx), Some(&mut flags), None, Some(&mut sample)).is_err() {
                    break;
                }
                if let Some(pos) = audio_streams.iter().position(|&x| x == s_idx)
                    && let Some(s) = sample
                    && let Ok(buf) = s.ConvertToContiguousBuffer()
                {
                    let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                    if buf.Lock(&mut ptr, None, Some(&mut len)).is_ok() {
                        let bytes = std::slice::from_raw_parts(ptr, len as usize);
                        for &chunk in bytes.as_chunks::<2>().0 {
                            let v = i16::from_le_bytes(chunk).saturating_abs();
                            if v > peaks[pos] {
                                peaks[pos] = v;
                            }
                        }
                        let _ = buf.Unlock();
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    ended += 1;
                }
            }
            peaks
        }
    }

    #[test]
    fn remux_preserves_audio_track_order_mix_first() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _mf = Mf::start().unwrap();
        let dir = std::env::temp_dir().join(format!("skyshot-audio-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("test.part.mp4");
        let final_mp4 = dir.join("test.mp4");

        let plan = Plan {
            encoder: Encoder { name: "sw".into(), codec: Codec::H264, hardware: false, max_width: 1920, max_height: 1080 },
            width: 320,
            height: 240,
            fps: 30,
            bitrate: 1_000_000,
        };
        let (device, _ctx) = unsafe { d3d_device(None) }.unwrap();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 320,
            Height: 240,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }.unwrap();
        let tex = tex.unwrap();

        let w = unsafe { writer(&device, &plan, (320, 240), 3, &part) }.unwrap();
        // Write 15 video frames (0.5 s)
        for n in 0..15i64 {
            let t0 = n * 10_000_000 / 30;
            let t1 = (n + 1) * 10_000_000 / 30;
            unsafe { write(&w, &tex, t0, t1 - t0) }.unwrap();
        }
        // Write 0.5 s of audio: track 0 (mix) = loud 0.6, track 1 (mic) = quiet 0.15, track 2 (pc) = silent 0.0
        let frames = (RATE / 2) as usize;
        let sine = |amp: f32| -> Vec<f32> {
            (0..frames)
                .flat_map(|i| {
                    let s = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * amp;
                    [s, s]
                })
                .collect()
        };
        let block = Block { start: 0, frames, tracks: vec![sine(0.6), sine(0.15), vec![0.0; frames * 2]] };
        unsafe { write_audio(&w, &block) }.unwrap();
        unsafe { w.Finalize() }.unwrap();
        drop(w);

        let part_peaks = audio_stream_peaks(&part);
        remux(&part, &final_mp4).unwrap();
        let final_peaks = audio_stream_peaks(&final_mp4);
        // Both part and final have [Mix, Mic, PC] on disk, so MF reads both as [PC, Mic, Mix].
        assert_eq!(part_peaks.len(), 3);
        assert_eq!(final_peaks.len(), 3);
        // Verify AAC encoding parameters on the remuxed MP4: 48 kHz stereo at >= 192 kbps.
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(final_mp4.as_os_str()), None).unwrap();
            let mut idx = 0u32;
            let mut checked_audio = 0;
            while let Ok(t) = reader.GetNativeMediaType(idx, 0) {
                if t.GetGUID(&MF_MT_MAJOR_TYPE).ok() == Some(MFMediaType_Audio) {
                    assert_eq!(t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap(), 48_000);
                    assert_eq!(t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap(), 2);
                    assert!(t.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).unwrap() >= 24_000);
                    checked_audio += 1;
                }
                idx += 1;
            }
            assert_eq!(checked_audio, 3);
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(final_peaks[0] < 500, "on-disk track 2 (PC sound) must be silent, got {final_peaks:?} (part={part_peaks:?})");
        assert!(final_peaks[1] > 2_000 && final_peaks[1] < final_peaks[2], "on-disk track 1 (Mic) must be medium, got {final_peaks:?}");
        assert!(final_peaks[2] > 10_000, "on-disk track 0 (Mix) must be loud, got {final_peaks:?}");
    }
}
