//! Windows recorder: DXGI Desktop Duplication -> ring of GPU textures -> Media Foundation sink
//! writer, all on one D3D11 device (no CPU copies). See mod.rs for why DXGI, not WGC.

use super::{Caps, Codec, Encoder, Monitor, Plan};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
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
                Monitor { width: mode.dmPelsWidth, height: mode.dmPelsHeight, refresh_hz: mode.dmDisplayFrequency }
            } else {
                Monitor { width: (r.right - r.left) as u32, height: (r.bottom - r.top) as u32, refresh_hz: 0 }
            };
            out.push((m, r, adapter.clone(), output1));
        }
    }
    out
}

/// What this PC can record with: every encoder (hardware first), and every monitor.
pub fn probe() -> Result<Caps, String> {
    let _mf = Mf::start()?;
    let mut caps = Caps { monitors: monitors().into_iter().map(|(m, ..)| m).collect(), ..Default::default() };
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

/// What to record: the monitor whose top-left is at `origin` (desktop px), and optionally an
/// area inside it (monitor px). Found by position, so it can't mix up monitor numbering.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub origin: (i32, i32),
    pub area: Option<(u32, u32, u32, u32)>,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub fresh: u64,
    pub repeated: u64,
    pub seconds: f64,
    /// Times Windows took the screen away (UAC prompt, lock screen, mode change) and we got it back.
    pub recovered: u32,
}

/// A recording in progress. Dropping it without `stop` still finalizes the file.
pub struct Recording {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<Stats, String>>>,
}

impl Recording {
    /// `skip_still`: write nothing while the screen doesn't change (variable frame rate,
    /// lightest); otherwise repeat the last frame (constant frame rate, what editors like).
    pub fn start(target: Target, plan: Plan, skip_still: bool, path: &std::path::Path) -> Result<Self, String> {
        let (stop, paused) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (ready_tx, ready_rx) = mpsc::channel();
        let path = path.to_path_buf();
        let (s, p) = (stop.clone(), paused.clone());
        let thread = std::thread::spawn(move || run(target, plan, skip_still, &path, &s, &p, ready_tx));
        // Setup errors (no such monitor, encoder refused) come back here, not later.
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { stop, paused, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(thread.join().map_or("recording thread crashed".into(), |r| r.err().unwrap_or_default())),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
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

struct Capture {
    output: IDXGIOutput1,
    device: ID3D11Device,
    dup: IDXGIOutputDuplication,
}

impl Capture {
    fn duplicate(&mut self) -> R<()> {
        self.dup = unsafe { self.output.DuplicateOutput(&self.device)? };
        Ok(())
    }
}

fn run(
    target: Target,
    plan: Plan,
    skip_still: bool,
    path: &std::path::Path,
    stop: &AtomicBool,
    paused: &AtomicBool,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<Stats, String> {
    let _mf = Mf::start()?;
    let setup = || -> Result<_, String> {
        // Origins are physical desktop px in a DPI-aware process (the app is).
        let (mon, _, adapter, output) = monitors()
            .into_iter()
            .find(|(_, r, ..)| (r.left, r.top) == target.origin)
            .ok_or("That monitor isn't connected any more")?;
        let (mon_w, mon_h) = (mon.width, mon.height);
        // Made even like plan() does (encoders need even sizes). Not clamped: the plan was made
        // for this size, so an area off the screen is the caller's bug, not something to hide.
        let (x, y, w, h) = target.area.unwrap_or((0, 0, mon_w, mon_h));
        let (w, h) = (w & !1, h & !1);
        if w < 2 || h < 2 || x + w > mon_w || y + h > mon_h {
            return Err(format!("The area {w}x{h} at {x},{y} isn't inside the {mon_w}x{mon_h} screen"));
        }
        unsafe {
            // The device must live on the GPU that drives this monitor.
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .map_err(err)?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            // Media Foundation uses the device from its own threads.
            let _ = device.cast::<ID3D11Multithread>().map_err(err)?.SetMultithreadProtected(true);
            let dup = output.DuplicateOutput(&device).map_err(err)?;
            let writer = writer(&device, &plan, (w, h), path).map_err(err)?;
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
            let ring = (0..RING)
                .map(|_| {
                    let mut t = None;
                    device.CreateTexture2D(&desc, None, Some(&mut t)).map(|_| t.unwrap())
                })
                .collect::<R<Vec<_>>>()
                .map_err(err)?;
            let crop = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
            Ok((Capture { output, device, dup }, ctx, writer, ring, crop))
        }
    };
    let (mut cap, ctx, writer, ring, crop) = match setup() {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(e.clone()));
            return Err(e);
        }
    };

    let tick = Duration::from_nanos(1_000_000_000 / plan.fps as u64);
    // Sample times are in 100 ns units; computed per frame so 1/60 s doesn't round and drift.
    let at = |n: i64| n * 10_000_000 / plan.fps as i64;
    let mut stats = Stats::default();
    let start = Instant::now();
    let mut due = start;
    let (mut active, mut slot, mut have) = (0i64, 0usize, false);
    while !stop.load(Ordering::SeqCst) {
        let wait = due.saturating_duration_since(Instant::now()).as_millis() as u32;
        let changed = unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match cap.dup.AcquireNextFrame(wait, &mut info, &mut res) {
                Ok(()) => {
                    let fresh = info.LastPresentTime != 0;
                    if fresh && let Some(tex) = res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                        slot = (slot + 1) % RING;
                        ctx.CopySubresourceRegion(&ring[slot], 0, 0, 0, 0, &tex, 0, Some(&crop));
                        have = true;
                    }
                    let _ = cap.dup.ReleaseFrame();
                    fresh
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
                // UAC prompt, lock screen, full-screen app, mode change: get the screen back
                // and keep the timeline going with the last frame meanwhile.
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                    std::thread::sleep(Duration::from_millis(100));
                    if cap.duplicate().is_ok() {
                        stats.recovered += 1;
                    }
                    false
                }
                Err(e) => return finalize(&writer, stats, start, Err(err(e))),
            }
        };
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        due += tick;
        if paused.load(Ordering::SeqCst) {
            continue; // paused time is left out of the video
        }
        if have && (changed || !skip_still) {
            if changed { stats.fresh += 1 } else { stats.repeated += 1 }
            if let Err(e) = unsafe { write(&writer, &ring[slot], at(active), at(active + 1) - at(active)) } {
                return finalize(&writer, stats, start, Err(err(e)));
            }
        }
        active += 1;
    }
    finalize(&writer, stats, start, Ok(()))
}

fn finalize(writer: &IMFSinkWriter, mut stats: Stats, start: Instant, result: Result<(), String>) -> Result<Stats, String> {
    stats.seconds = start.elapsed().as_secs_f64();
    let fin = unsafe { writer.Finalize() }.map_err(err);
    result.and(fin).map(|_| stats)
}

unsafe fn writer(device: &ID3D11Device, plan: &Plan, (w, h): (u32, u32), path: &std::path::Path) -> R<IMFSinkWriter> {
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
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;
        let out = video_type(&subtype(plan.encoder.codec), plan.width, plan.height, plan.fps)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, plan.bitrate)?;
        if plan.encoder.codec == Codec::H264 {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let stream = writer.AddStream(&out)?;
        // Input is the captured size; if the plan is smaller, Media Foundation scales on the GPU.
        writer.SetInputMediaType(stream, &video_type(&MFVideoFormat_ARGB32, w, h, plan.fps)?, None)?;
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
