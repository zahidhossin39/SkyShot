//! Audio capture through WASAPI: PC sound (loopback of the default output) and any active
//! microphone (default or user-picked), converted by Windows to 48 kHz f32 and handed out as
//! balanced stereo `[L, R, ...]`.
//!
//! For microphones, we request `AUDCLNT_STREAMOPTIONS_RAW` with `AudioCategory_Media` via
//! `IAudioClient2::SetClientProperties` to bypass Windows/OEM "voice call" APO processing
//! (narrowband muffling, aggressive noise suppression, auto-ducking). If a driver refuses RAW
//! mode (`AUDCLNT_E_RAW_MODE_UNSUPPORTED`), we log it and fall back cleanly to default mode.

use super::MicDevice;
use super::dsp::{MicLevel, VoiceClarity, ensure_balanced_stereo, measure_level, mono_to_stereo};
use super::mix::RATE;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::core::{HSTRING, Interface, Result};

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

/// RAII COM initializer that only uninitializes if this call actually initialized COM.
struct ComGuard(bool);
impl ComGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

unsafe fn read_device_id(device: &IMMDevice) -> Option<String> {
    let raw = unsafe { device.GetId() }.ok()?;
    let id = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0 as _)) };
    id
}

unsafe fn read_device_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let val = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let name = val.to_string();
    (!name.is_empty()).then_some(name)
}

/// Enumerates all active Windows capture (microphone) endpoints.
/// Default mic is listed first, followed by other active mics alphabetically.
pub fn list_mics() -> Vec<MicDevice> {
    let _com = ComGuard::init();
    unsafe {
        let Ok(devices) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return Vec::new();
        };
        let default_id = devices
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .ok()
            .and_then(|d| read_device_id(&d));
        let Ok(collection) = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else { continue };
            let Some(id) = read_device_id(&dev) else { continue };
            let name = read_device_name(&dev).unwrap_or_else(|| format!("Microphone {}", i + 1));
            let is_default = default_id.as_deref() == Some(id.as_str());
            out.push(MicDevice { id, name, is_default });
        }
        out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        out
    }
}

fn float_format(channels: u16) -> WAVEFORMATEX {
    let block_align = channels * 4;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
        nChannels: channels,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * block_align as u32,
        nBlockAlign: block_align,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

unsafe fn mix_channels(client: &IAudioClient) -> u16 {
    let Ok(ptr) = (unsafe { client.GetMixFormat() }) else {
        return 2;
    };
    if ptr.is_null() {
        return 2;
    }
    let ch = unsafe { (*ptr).nChannels };
    unsafe { CoTaskMemFree(Some(ptr as _)) };
    ch
}

unsafe fn activate_client(device: &IMMDevice, mic: bool, request_raw: bool) -> Result<(IAudioClient, bool)> {
    if mic
        && request_raw
        && let Ok(client2) = unsafe { device.Activate::<IAudioClient2>(CLSCTX_ALL, None) }
    {
        let props = AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: AudioCategory_Media,
            Options: AUDCLNT_STREAMOPTIONS_RAW,
        };
        match unsafe { client2.SetClientProperties(&props) } {
            Ok(()) => return Ok((client2.cast()?, true)),
            Err(e) if e.code() == AUDCLNT_E_RAW_MODE_UNSUPPORTED => {
                crate::log!("[wasapi] RAW mic mode unsupported by driver; falling back to default processing");
                return Ok((client2.cast()?, false));
            }
            Err(e) => {
                crate::log!("[wasapi] SetClientProperties(RAW) failed ({}); falling back to default processing", e.message());
                return Ok((client2.cast()?, false));
            }
        }
    }
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }?;
    Ok((client, false))
}

unsafe fn init_client(device: &IMMDevice, mic: bool) -> Result<(IAudioClient, u16, bool)> {
    // High-quality WASAPI PCM conversion + resampling to 48 kHz f32.
    let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if !mic {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }

    let (mut client, mut raw_mode) = unsafe { activate_client(device, mic, mic) }?;
    // For true mono microphones, request 1-channel float and duplicate to balanced L+R center
    // ourselves so no driver/upmixer can ever strand voice on the left channel.
    let mut channels = if mic && unsafe { mix_channels(&client) } == 1 { 1 } else { 2 };
    let mut format = float_format(channels);

    let mut init_res = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000 /* 200 ms */, 0, &format, None) };
    if let Err(ref e) = init_res
        && raw_mode
    {
        crate::log!("[wasapi] RAW mic mode failed on Initialize ({}); retrying with default processing", e.message());
        (client, raw_mode) = unsafe { activate_client(device, mic, false) }?;
        init_res = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None) };
    }
    if init_res.is_err() && channels == 1 {
        // Fallback to stereo if a driver refuses 1-channel auto-convert.
        (client, raw_mode) = unsafe { activate_client(device, mic, raw_mode) }?;
        channels = 2;
        format = float_format(2);
        init_res = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None) };
    }
    init_res?;
    Ok((client, channels, raw_mode))
}

pub struct Source {
    mic: bool,
    device_id: Option<String>,
    channels: u16,
    raw_mode: bool,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    scratch: Vec<f32>,
}

impl Source {
    /// Opens the requested microphone (`mic = true`, optional `device_id`; `None` or missing
    /// device falls back to the Windows default capture endpoint), or (`mic = false`) loopback
    /// of whatever plays through the default speakers.
    pub fn open(mic: bool, device_id: Option<&str>) -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = if mic && let Some(id) = device_id.filter(|s| !s.is_empty()) {
                match devices.GetDevice(&HSTRING::from(id)) {
                    Ok(dev) if dev.GetState().ok() == Some(DEVICE_STATE_ACTIVE) => dev,
                    _ => {
                        crate::log!("[wasapi] saved microphone unavailable; falling back to Windows default");
                        devices.GetDefaultAudioEndpoint(eCapture, eConsole)?
                    }
                }
            } else {
                devices.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?
            };
            let (client, channels, raw_mode) = init_client(&device, mic)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            if mic {
                let name = read_device_name(&device).unwrap_or_else(|| "default".into());
                crate::log!("[wasapi] mic opened: '{name}' ({channels}ch, raw={raw_mode})");
            }
            Ok(Self {
                mic,
                device_id: device_id.filter(|s| !s.is_empty()).map(str::to_string),
                channels,
                raw_mode,
                client,
                capture,
                scratch: Vec::with_capacity(4096),
            })
        }
    }

    pub fn raw_mode(&self) -> bool {
        self.raw_mode
    }

    /// Reopens on the configured device (or current default if unplugged/switched).
    pub fn reopen(&mut self) -> Result<()> {
        let id = self.device_id.clone();
        *self = Self::open(self.mic, id.as_deref())?;
        Ok(())
    }

    /// Hands every waiting packet to `f(captured_at, stereo_samples)`; `captured_at` is in
    /// 100 ns units of the performance counter (the clock video frames use too). Always emits
    /// interleaved 48 kHz stereo f32 `[L0, R0, ...]`.
    pub fn read(&mut self, f: &mut dyn FnMut(u64, &[f32])) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                let stereo_len = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    // Must not read the buffer: it's "silence", whatever it holds.
                    self.scratch.clear();
                    self.scratch.resize(stereo_len, 0.0);
                    f(qpc, &self.scratch);
                } else if self.channels == 1 {
                    let mono = std::slice::from_raw_parts(data as *const f32, frames as usize);
                    mono_to_stereo(mono, &mut self.scratch);
                    f(qpc, &self.scratch);
                } else {
                    let stereo = std::slice::from_raw_parts(data as *const f32, stereo_len);
                    self.scratch.clear();
                    self.scratch.extend_from_slice(stereo);
                    if self.mic {
                        ensure_balanced_stereo(&mut self.scratch);
                    }
                    f(qpc, &self.scratch);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
            Ok(())
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Lightweight live input-level meter for Settings -> Recording.
/// Reads the selected mic with the exact same WASAPI RAW + optional Voice Clarity DSP chain
/// used during recording, emitting ~20 Hz RMS/peak dBFS updates until dropped.
pub struct MicMeter {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MicMeter {
    pub fn start(
        device_id: Option<String>,
        voice_clarity: bool,
        on_level: impl Fn(MicLevel) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let _com = ComGuard::init();
            let mut src = match Source::open(true, device_id.as_deref()) {
                Ok(s) => s,
                Err(e) => {
                    on_error(format!("Couldn't open microphone: {}", e.message()));
                    return;
                }
            };
            let mut dsp = voice_clarity.then(VoiceClarity::default);
            let mut window: Vec<f32> = Vec::with_capacity(8192);
            let mut last_emit = Instant::now();
            let mut last_audio = Instant::now();
            while !flag.load(Ordering::SeqCst) {
                if src
                    .read(&mut |_, data| {
                        if !data.is_empty() {
                            last_audio = Instant::now();
                            window.extend_from_slice(data);
                        }
                    })
                    .is_err()
                {
                    // Device unplugged or switched: try to reopen once on the next tick.
                    if src.reopen().is_err() {
                        on_error("Microphone disconnected".into());
                        return;
                    }
                }
                if last_emit.elapsed() >= Duration::from_millis(50) {
                    if !window.is_empty() {
                        if let Some(d) = dsp.as_mut() {
                            d.process_stereo(&mut window);
                        }
                        on_level(measure_level(&window));
                        window.clear();
                        last_emit = Instant::now();
                    } else if last_audio.elapsed() >= Duration::from_millis(200) {
                        on_level(measure_level(&[]));
                        last_emit = Instant::now();
                    }
                }
                std::thread::sleep(Duration::from_millis(16));
            }
        });
        Self { stop, thread: Some(thread) }
    }

    pub fn signal_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for MicMeter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_mics_does_not_panic_and_has_at_most_one_default() {
        let mics = list_mics();
        let defaults = mics.iter().filter(|m| m.is_default).count();
        assert!(defaults <= 1, "at most one default mic, got {mics:?}");
        for m in &mics {
            assert!(!m.id.is_empty() && !m.name.is_empty());
        }
    }

    #[test]
    fn default_mic_opens_with_raw_or_fallback_and_reads_balanced_stereo() {
        let _com = ComGuard::init();
        let mics = list_mics();
        if mics.is_empty() {
            return; // headless CI runner without an audio input device
        }
        let mut src = Source::open(true, None).expect("default mic should open cleanly");
        let _raw = src.raw_mode();
        std::thread::sleep(Duration::from_millis(60));
        let mut even_packets = true;
        src.read(&mut |_, stereo| {
            if !stereo.len().is_multiple_of(2) {
                even_packets = false;
            }
        })
        .expect("reading from mic should succeed");
        assert!(even_packets, "mic read must always deliver interleaved stereo pairs");
    }
}
