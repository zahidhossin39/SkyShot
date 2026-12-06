//! Recording spike (throwaway): DXGI Desktop Duplication -> GPU texture -> Media Foundation
//! sink writer with hardware encoding, all on ONE D3D11 device (no CPU copies).
//! Constant frame rate: when the screen hasn't changed, the last frame is sent again
//! (or, with "vfr", nothing is sent).
//!
//!   cargo run --release --example mf_spike -- <seconds> <fps> <mbps> <out.mp4> [cfr|vfr] [h264|hevc] [default|fast] [out_height]
//!
//! out_height (e.g. 720): the GPU scales the frame down before encoding.
//!
//! "fast": ask the encoder for its fastest / lowest-power mode (speed over quality, no
//! B-frames, low latency), to see how much GPU power that saves.

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::core::{HSTRING, Interface};

    let a: Vec<String> = std::env::args().collect();
    let secs: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let fps: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let mbps: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(16);
    let out = a.get(4).cloned().unwrap_or_else(|| "mf_spike.mp4".into());
    let vfr = a.get(5).is_some_and(|s| s == "vfr");
    let hevc = a.get(6).is_some_and(|s| s == "hevc");
    let fast = a.get(7).is_some_and(|s| s == "fast");
    let out_h: Option<u32> = a.get(8).and_then(|s| s.parse().ok()).filter(|&h| h > 0);

    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;

        // One device for capture, conversion and encoding.
        let (mut device, mut ctx) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
        let (device, ctx) = (device.unwrap(), ctx.unwrap());
        // Media Foundation uses the device from its own threads.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);

        let output: IDXGIOutput1 = device.cast::<IDXGIDevice>()?.GetAdapter()?.EnumOutputs(0)?.cast()?;
        let dup = output.DuplicateOutput(&device)?;
        let mode = dup.GetDesc().ModeDesc;
        let (w, h) = (mode.Width, mode.Height);

        let mut token = 0u32;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(&device, token)?;

        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 4)?;
        let attrs = attrs.unwrap();
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(&out), None, &attrs)?;

        let pack = |hi: u32, lo: u32| ((hi as u64) << 32) | lo as u64;
        let video_type = |sub: &windows::core::GUID, (w, h): (u32, u32)| -> windows::core::Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            Ok(t)
        };
        // Encoded size: the screen, or scaled to out_height (even numbers for the encoder).
        let enc_size = out_h.map_or((w, h), |oh| ((w * oh / h) & !1, oh & !1));
        let enc = video_type(if hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 }, enc_size)?;
        enc.SetUINT32(&MF_MT_AVG_BITRATE, mbps * 1_000_000)?;
        if !hevc {
            // High profile: better compression than the default Constrained Baseline.
            enc.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let stream = writer.AddStream(&enc)?;
        writer.SetInputMediaType(stream, &video_type(&MFVideoFormat_ARGB32, (w, h))?, None)?;
        // Which encoder Windows picked (proves hardware), and the speed knobs.
        let mut ptr = std::ptr::null_mut();
        writer.GetServiceForStream(stream, &windows::core::GUID::zeroed(), &IMFTransform::IID, &mut ptr)?;
        let mft = IMFTransform::from_raw(ptr);
        let mut name = [0u16; 256];
        let mut len = 0u32;
        let _ = mft.GetAttributes()?.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut name, Some(&mut len));
        println!("encoder: {}", String::from_utf16_lossy(&name[..len as usize]));
        if fast {
            let api: ICodecAPI = mft.cast()?;
            use windows::Win32::System::Variant::VARIANT;
            for (label, key, value) in [
                ("speed", CODECAPI_AVEncCommonQualityVsSpeed, 0u32),
                ("b-frames", CODECAPI_AVEncMPVDefaultBPictureCount, 0),
                ("low latency", CODECAPI_AVLowLatencyMode, 1),
            ] {
                let ok = api.SetValue(&key, &VARIANT::from(value)).is_ok();
                println!("  {label} = {value}: {}", if ok { "set" } else { "not supported" });
            }
        }
        writer.BeginWriting()?;

        // A small ring of textures: the encoder reads them asynchronously, so a texture is
        // not overwritten until several frames later.
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let ring: Vec<ID3D11Texture2D> = (0..8)
            .map(|_| {
                let mut t = None;
                device.CreateTexture2D(&desc, None, Some(&mut t)).map(|_| t.unwrap())
            })
            .collect::<Result<_, _>>()?;

        let tick = Duration::from_nanos(1_000_000_000 / fps as u64);
        let dur = 10_000_000i64 / fps as i64; // 100 ns units
        let start = Instant::now();
        let (mut n, mut fresh, mut repeats, mut slot, mut have) = (0i64, 0u64, 0u64, 0usize, false);
        let mut write_us = 0u128;
        while start.elapsed().as_secs() < secs {
            let due = start + tick * n as u32;
            let wait = due.saturating_duration_since(Instant::now()).as_millis() as u32;
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            let changed = match dup.AcquireNextFrame(wait, &mut info, &mut res) {
                Ok(()) => {
                    let new = info.LastPresentTime != 0;
                    if new {
                        slot = (slot + 1) % ring.len();
                        let tex: ID3D11Texture2D = res.unwrap().cast()?;
                        ctx.CopyResource(&ring[slot], &tex);
                        have = true;
                    }
                    dup.ReleaseFrame()?;
                    new
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
                Err(e) => return Err(e),
            };
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if !have || (!changed && vfr) {
                n += 1;
                continue;
            }
            if changed { fresh += 1 } else { repeats += 1 }
            let t = Instant::now();
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &ring[slot], 0, false)?;
            let len = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(len)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(n * dur)?;
            sample.SetSampleDuration(dur)?;
            writer.WriteSample(stream, &sample)?;
            write_us += t.elapsed().as_micros();
            n += 1;
        }
        let t = Instant::now();
        writer.Finalize()?;
        let sent = fresh + repeats;
        println!(
            "mf: {w}x{h} -> {}x{} {} {fps} fps {}: {fresh} new + {repeats} repeated frames in {:.1} s; write avg {} us; finalize {} ms",
            enc_size.0,
            enc_size.1,
            if hevc { "HEVC" } else { "H.264" },
            if vfr { "vfr" } else { "cfr" },
            start.elapsed().as_secs_f64(),
            write_us / sent.max(1) as u128,
            t.elapsed().as_millis()
        );
        // No MFShutdown: the COM objects above are still alive here, and shutting MF down
        // under them crashed on exit. The process ends anyway.
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
