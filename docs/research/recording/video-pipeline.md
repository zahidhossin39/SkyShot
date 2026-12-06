# Sky Shot — Screen Recording Video Pipeline Research (Topic A)

> **Quick context:** Sky Shot is a Tauri 2 desktop screenshot app (MIT license) that already pulls in `windows = "0.62"`, `webview2-com = "0.39"`, `xcap = "0.9.8"` (Windows/macOS), `objc2 = "0.6"` (macOS), and `zbus = "5"` + `x11rb = "0.13"` (Linux) ([Cargo.toml](../../../src-tauri/Cargo.toml)). To beat OBS on lightness during heavy work without building an OBS clone, Sky Shot needs a **zero-copy GPU pipeline**: frames stay in video memory from screen capture straight into the hardware video encoder, avoiding CPU pixel readbacks and avoiding a bundled FFmpeg binary on Windows and macOS.

---

## Recommended Pipeline per OS

- **Windows 10/11 (Primary):** **Windows.Graphics.Capture (WGC)** (`windows` 0.62) -> **D3D11 GPU crop / BGRA-to-NV12 conversion** (`ID3D11DeviceContext::CopySubresourceRegion` or GPU shader / `ID3D11VideoProcessor`) -> **Windows Media Foundation Hardware Encoder** (`IMFSinkWriter` or `IMFTransform` with `IMFDXGIDeviceManager`, targeting **H.264** by default and **HEVC/AV1** where hardware supports it, with **CQP** or **Peak-Constrained VBR**). Use `windows-capture` `2.0.1` (MIT) to bootstrap WGC + Media Foundation fast, or keep its pattern inside Sky Shot's existing `windows 0.62` dependency for direct `IMFSinkWriter` + region-crop + AV1 control.
- **macOS:** **ScreenCaptureKit** (`SCStream` on macOS 12.3+, `SCRecordingOutput` on macOS 15+) delivering `IOSurface`-backed `CVPixelBuffer`s directly to **`AVAssetWriter` / VideoToolbox** hardware H.264/HEVC (zero-copy in unified/GPU memory).
- **Linux:** **Wayland `xdg-desktop-portal` (`ScreenCast`)** over Sky Shot's existing `zbus` -> **PipeWire `DMA-BUF`** -> **GStreamer (`pipewiresrc` -> `vapostproc` -> `vah264enc` / `vah265enc` / `vaav1enc` -> `matroskamux` or `mp4mux`)** for zero-copy GPU encoding; fall back to X11 (`ximagesrc` / FFmpeg `x11grab`) on X11 sessions and runtime-check GStreamer/PipeWire so Sky Shot's Ubuntu 22.04 / Debian 12 build targets keep compiling.

---

## 1. Windows Capture APIs: WGC vs. DXGI Desktop Duplication

| Capability | Windows.Graphics.Capture (WGC) | DXGI Desktop Duplication (`IDXGIOutputDuplication`) |
| :--- | :--- | :--- |
| **Minimum Windows build** | Windows 10 v1803 (Build 17134); Win32 interop in v1903 (Build 18362) ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)) | Windows 8 (Build 9200) ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |
| **Per-monitor capture** | Yes (`IGraphicsCaptureItemInterop::CreateForMonitor`) ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)) | Yes (`IDXGIOutput1::DuplicateOutput`) ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |
| **Per-window capture** | **Yes** (`CreateForWindow`); captures occluded/GPU-accelerated windows cleanly without overlapping windows ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)) | **No**; captures the entire monitor output only (requires cropping and picks up overlapping windows) ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |
| **Region capture** | Capture monitor/window, then crop on GPU via `CopySubresourceRegion` or shader (shown in `windows-capture` `encoder.rs` / `xcap`) ([windows-capture](https://github.com/NiiightmareXD/windows-capture)) | Capture monitor, then crop on GPU via `CopySubresourceRegion` |
| **Yellow capture border** | Shown by default; controlled by `IsBorderRequired` (Build 20348 / Win11 Build 22000+) ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired?view=winrt-28000)) | **No yellow border** ([OBS Forums / source](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)) |
| **Cursor capture** | Built-in toggle via `IsCursorCaptureEnabled` (Win10 v2004 / Build 19041+) ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.iscursorcaptureenabled?view=winrt-28000)) | Separate cursor shape/position metadata returned per frame (`AcquireNextFrame`), must be composited manually if drawn ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |
| **Frame pacing & dirty regions** | Event-driven (`FrameArrived`) on DWM changes; Win11 24H2 (Build 26100) added `MinUpdateInterval` (overrides ~60 Hz default throttle) and `DirtyRegionMode` (`ReportOnly` / `ReportAndRender`) ([MinUpdateInterval](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.minupdateinterval?view=winrt-28000), [DirtyRegionMode](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.dirtyregionmode?view=winrt-28000)) | Pull-based (`AcquireNextFrame(timeout)`); reports move & dirty rects natively ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |
| **HDR handling** | `DirectXPixelFormat::R16G16B16A16Float` (FP16 scRGB) avoids washed-out SDR clipping ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)) | `DXGI_FORMAT_R16G16B16A16_FLOAT` via `DuplicateOutput1` (UNVERIFIED exact `DuplicateOutput1` Windows 10 build number) |
| **Mixed DPI & multi-monitor** | Captures each item at true physical pixel size; region crops must convert logical coords per monitor via `GetDpiForMonitor` | Physical monitor pixels, but **fails (`DXGI_ERROR_UNSUPPORTED`) on hybrid-GPU laptops** when running on the discrete GPU ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)) |

### Key Windows Capture Details to Design Around

- **Turning off the yellow border (`IsBorderRequired`):**
  - `GraphicsCaptureSession.IsBorderRequired` was introduced in SDK Build 20348 / Windows 11 Build 22000 ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired?view=winrt-28000)). On Windows 10 consumer builds (`<= 19045`), the property is absent and querying it without `ApiInformation::IsPropertyPresent` returns `E_NOINTERFACE` (`0x80004002`).
  - Microsoft's documentation states apps should call `GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)` and declare `graphicsCaptureWithoutBorder` in a package manifest ([RequestAccessAsync](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscaptureaccess.requestaccessasync?view=winrt-28000)).
  - **Unpackaged Win32 nuance:** Unpackaged apps like OBS Studio still call `RequestAccessAsync(Borderless)` followed by `session.IsBorderRequired(false)` ([OBS `winrt-capture.cpp`](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)), and `windows-capture` calls `session.SetIsBorderRequired(false)` directly ([`graphics_capture_api.rs`](https://github.com/NiiightmareXD/windows-capture/blob/main/src/graphics_capture_api.rs)). However, whether unpackaged Win32 `.exe` builds without MSIX/sparse-package identity can suppress the border consistently across *every* Windows 11 build (22000, 22621, 24H2) is **UNVERIFIED** without a runtime test on each build. Also, if any other running app requires the border on the same target, Windows keeps the border visible ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired?view=winrt-28000)).
- **Idle screens vs. video frame rate:** Because WGC only fires `FrameArrived` when pixels or cursor move, a 60 fps recorder must duplicate the previous GPU texture (or feed variable-frame-rate timestamps that the muxer/encoder handles) during static desktop moments—otherwise a 10-second pause produces missing frames or audio/video drift.
- **Hybrid-GPU laptops (Optimus / AMD switchable):** DXGI Desktop Duplication fails with `DXGI_ERROR_UNSUPPORTED` if the process runs on the discrete GPU while the display is wired to the integrated GPU ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)). WGC avoids this because DWM owns the compositor surface ([Microsoft Blog](https://blogs.windows.com/windowsdeveloper/2019/09/16/new-ways-to-do-screen-capture/)).

---

## 2. Zero-Copy Architecture on Windows (GPU Texture -> Hardware Encoder)

A "slow" recorder copies each captured GPU texture across PCIe to system RAM (`Staging` texture + `Map`), converts BGRA to YUV on the CPU, and uploads it back to the GPU encoder. At 1440p60 or 4K60, that wastes hundreds of MB/s of memory bandwidth and noticeably heats up the CPU during heavy work.

A **zero-copy GPU pipeline** keeps every pixel in VRAM:

1. **Capture on GPU:** WGC delivers an `IDirect3DSurface` backed by an `ID3D11Texture2D` (usually `B8G8R8A8_UNORM`, or `R16G16B16A16_FLOAT` for HDR) on the app's `ID3D11Device` ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)).
2. **GPU Crop / Scale / Color Convert (still on GPU):**
   - For region capture, crop with `ID3D11DeviceContext::CopySubresourceRegion` into a reusable `ID3D11Texture2D` of the exact even target dimensions (H.264/HEVC hardware encoders generally require even width/height).
   - Hardware encoders expect `NV12` (8-bit 4:2:0) or `P010` (10-bit HDR), whereas WGC outputs `BGRA8` or `RGBA16F`. Doing BGRA->NV12 conversion (and HDR->SDR tone mapping if needed) via `ID3D11VideoProcessor` or a tiny compute/pixel shader—or letting a D3D11-aware Media Foundation `MediaTranscoder` / Video Processor MFT handle it on GPU—avoids CPU readback.
3. **Share the GPU Device with Media Foundation:** Create an `IMFDXGIDeviceManager` via `MFCreateDXGIDeviceManager` and bind the `ID3D11Device` (`ResetDevice`), then pass the manager to `IMFSinkWriter` (`MF_SINK_WRITER_D3D_MANAGER` + `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`) or directly to the encoder `IMFTransform` via `MFT_MESSAGE_SET_D3D_MANAGER` ([`MFCreateDXGIDeviceManager`](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfcreatedxgidevicemanager), [`MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-readwrite-enable-hardware-transforms)).
4. **Wrap Texture without Copying:** Wrap the GPU texture in an `IMFMediaBuffer` via `MFCreateDXGISurfaceBuffer`, attach it to an `IMFSample`, and pass it to `IMFSinkWriter::WriteSample` / `IMFTransform::ProcessInput` (or `MediaStreamSample::CreateFromDirect3D11Surface` if using `MediaTranscoder`, as `windows-capture` does) ([`encoder.rs`](https://github.com/NiiightmareXD/windows-capture/blob/main/src/encoder.rs)).

### How Existing Windows Apps Do It

- **OBS Studio:** Uses WGC (`winrt-capture.cpp`), DXGI Desktop Duplication, or DX hook Game Capture to obtain GPU textures, scales/converts via D3D11 shaders, and feeds shared textures directly into NVENC/AMF/QSV ([OBS `winrt-capture.cpp`](https://github.com/obsproject/obs-studio/blob/master/libobs-winrt/winrt-capture.cpp)).
- **ShareX (v16+):** Spawns an external FFmpeg CLI configured to use FFmpeg's `ddagrab` filter (DXGI Desktop Duplication on GPU) paired with hardware encoders such as `h264_nvenc` to stay on the GPU ([ShareX](https://github.com/ShareX/ShareX), [FFmpeg `ddagrab`](https://ffmpeg.org/ffmpeg-filters.html)).
- **Windows Snipping Tool & Xbox Game Bar:** Use WGC / DWM composition surfaces routed into Media Foundation hardware encoding pipelines to write MP4 files ([Microsoft Screen Capture Docs](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture); exact internal Media Foundation flags inside closed-source Snipping Tool and Game Bar binaries are **UNVERIFIED**).

---

## 3. Hardware Encoders, Rust Reachability, Licensing, and Quality Settings

### Reachability in Rust Without Bundling FFmpeg

A pure Rust app using `windows = "0.62"` (already in Sky Shot's `Cargo.toml`) can reach **all three GPU vendors—NVIDIA NVENC, AMD AMF, and Intel QSV—without bundling FFmpeg** by going through **Windows Media Foundation Hardware MFTs** (`MFTEnumEx` with `MFT_CATEGORY_VIDEO_ENCODER` and `MFT_ENUM_FLAG_HARDWARE`, or `IMFSinkWriter` with `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`) ([`MFTEnumEx`](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mftenumex), [Sink Writer](https://learn.microsoft.com/en-us/windows/win32/medfound/sink-writer)):

- **H.264 (AVC):** Hardware MFTs ship with NVIDIA, AMD, and Intel GPU drivers; Windows also includes a built-in Microsoft H.264 encoder MFT ([Microsoft H.264 Encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)).
- **HEVC (H.265):** Supported via vendor hardware MFTs on modern GPUs and Windows Media Foundation's HEVC pipeline ([Microsoft H.265 / HEVC Encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-265---hevc-video-encoder)).
- **AV1:** Hardware AV1 encoding requires **NVIDIA RTX 40-series (Ada Lovelace)+**, **AMD Radeon RX 7000-series (RDNA 3)+**, or **Intel Arc / modern Xe** GPUs, exposed via vendor MFTs / Windows 11 24H2 D3D12 video encoding layers (exact per-driver Media Foundation AV1 MFT availability on older Windows 11 builds is **UNVERIFIED**; always probe via `MFTEnumEx` and fall back to HEVC/H.264).

### Licensing for a Free MIT App

- **OS Media Foundation MFTs (H.264 / HEVC / AV1):** Sky Shot calls Windows' own pre-installed OS/driver codecs rather than distributing codec binaries inside its MIT repo or installer. *(Note: This is standard practice for lightweight Windows apps, though this is technical research, not formal legal advice.)*
- **Via LA (H.264/AVC) & Access Advance (HEVC) Patent Pools:** Distributing *your own bundled* H.264 or HEVC software encoder/decoder binary triggers patent-pool rules once a product exceeds **100,000 units/downloads per year** (historically the *de minimis* threshold; Via LA also restructured streaming license tiers up to $4.5M/year for large platforms starting 2026, while divesting its HEVC/VVC program to Access Advance) ([Via LA AVC](https://www.via-la.com/licensing-programs/avc-h-264/), [Access Advance HEVC](https://accessadvance.com/hevc-advance-patent-pool-detailed-royalty-rates/)).
- **x264 (Software H.264):** Licensed under **GPL v2+** ([VideoLAN x264](https://www.videolan.org/developers/x264.html)). Linking x264 into Sky Shot would violate Sky Shot's **MIT** license unless isolated in a separate external GPL-compliant executable.
- **OpenH264 (Software H.264):** Source is **BSD 2-Clause**, and Cisco pays Via LA royalties *only* for **Cisco's own pre-compiled binary downloaded directly from Cisco** at runtime—compiling it yourself does not carry Cisco's patent coverage ([OpenH264](https://www.openh264.org/), [GitHub `cisco/openh264`](https://github.com/cisco/openh264)).
- **AV1 / SVT-AV1:** Designed by AOMedia under a **royalty-free** patent policy; SVT-AV1 is **BSD 2-Clause** ([AOMedia](https://aomedia.org/about/)). Ideal if you ever ship a software fallback or want patent-free hardware encoding on newer GPUs.

### Quality, Rate Control, and CPU Cost

- **Rate Control (`CODECAPI_AVEncCommonRateControlMode`):**
  - **Use CQP (`eAVEncCommonRateControlMode_Quality`) or Peak-Constrained VBR for local screen recording** (`VideoEncoder` in `windows-capture` exposes all four `eAVEncCommonRateControlMode_*` modes) ([`encoder.rs`](https://github.com/NiiightmareXD/windows-capture/blob/main/src/encoder.rs)). Static desktops (reading docs, coding) drop near 0 Mbps; fast scrolling spikes cleanly without blocking. Avoid **CBR** for local recording—it wastes disk space on static frames and smears fast motion.
  - **CQP targets (general recording guides):** H.264 `18–20`, HEVC `19–22`, AV1 `22–26` (lower = higher quality).
  - **VBR target bitrates if bitrate-capped (general guidelines; exact optimal numbers vary by motion):**
    - `1080p60`: ~10–15 Mbps (H.264) / ~8–12 Mbps (HEVC/AV1)
    - `1440p60`: ~18–25 Mbps (H.264) / ~14–20 Mbps (HEVC/AV1)
    - `4K30`: ~25–35 Mbps (H.264) / ~18–25 Mbps (HEVC/AV1)
    - *(Exact Media Foundation hardware MFT output bitrates per driver under `Quality` mode are driver-dependent and **UNVERIFIED** without benchmarking on target GPUs.)*
- **B-frames & Lookahead:** Setting **B-frames = 2** improves text/UI compression without major latency; **disable Lookahead** during heavy gaming/GPU work because lookahead consumes extra shader/CUDA/encode-queue resources and can cause frame pacing stutter.
- **Software Fallback & CPU Cost:**
  - **Hardware MFT (zero-copy):** Typically **< 2–5% CPU** (mostly audio capture, WGC event dispatch, and MP4 muxing). *(Exact % depends on CPU/GPU and is **UNVERIFIED** until profiled inside Sky Shot.)*
  - **Software fallbacks (only if no hardware MFT exists, e.g., VMs/very old iGPUs):** Media Foundation's built-in CPU H.264 encoder (no bundling, high CPU), **OpenH264** runtime-downloaded Cisco binary (BSD, low-to-moderate quality, noticeable CPU), **SVT-AV1** (BSD, royalty-free, fast presets `8–12` usable on modern CPUs), or **x264** via external GPL sidecar (best software quality, heavy CPU at 1080p60/1440p60).

---

## 4. Rust Crates Evaluation

All version numbers, release dates, and licenses below were verified directly against the crates.io API on **2026-12-06**:

| Crate | Latest Version & Date | License | Backends / Scope | Built-in Encoder? | Zero-Copy GPU? | Fits Tauri 2 (Sky Shot)? |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`windows-capture`** ([repo](https://github.com/NiiightmareXD/windows-capture)) | `2.0.1` (2026-08-08) | **MIT** | Windows-only (`windows 0.62.2`): WGC + DXGI | **Yes** (`MediaStreamSource` + `MediaTranscoder` -> MP4) | **Yes** (`VideoEncoderSource::DirectX` passes `IDirect3DSurface` on GPU) | **Best Windows fit.** Matches Sky Shot's exact `windows 0.62` major version and MIT license. Supports `IsBorderRequired`, `IsCursorCaptureEnabled`, `DirtyRegionMode`, `MinUpdateInterval`, `Rgba16F`. Caveat: `VideoEncoder` lacks AV1 enum & forces `Bgra8` uncompressed input descriptor (`encoder.rs`). |
| **`scap`** ([repo](https://github.com/helmerapp/scap)) | `0.1.0-beta.1` (2025-08-04) | **MIT** | Cross-platform: wraps `windows-capture 1.5.0` (`windows 0.58`), `cidre` (macOS), `pipewire 0.8.0` (Linux) | No (capture only) | Partial/WIP | **Poor fit.** Pulls an older `windows 0.58` alongside Sky Shot's `0.62`, still beta, and links `pipewire 0.8.0` at build time (which hits the exact Ubuntu 22.04 / Debian 12 header problem Sky Shot's `screens.rs` avoids). |
| **`crabgrab`** ([repo](https://github.com/AugmendTech/CrabGrab)) | `0.4.0` (2024-06-14) | **MIT OR Apache-2.0** | Win + macOS (`windows 0.52`, `wgpu`) | No (capture only) | Yes (exposes DX11/Metal/IOSurface) | **Poor fit.** No updates since June 2024, pulls old `windows 0.52`, no Linux support, no encoder. |
| **`xcap`** ([repo](https://github.com/nashaofu/xcap)) | `0.9.11` (2026-11-28) | **Apache-2.0** | Win, macOS, Linux (`pipewire 0.10` / `xcb` / `wayshot`), OHOS | **No** (`video_recorder` yields raw CPU `Frame`s) | **No** (CPU readback in `wgc_video_recorder.rs`) | **Keep for screenshots only.** Even though Sky Shot already uses `xcap 0.9.8` (`windows 0.62`), its recorder reads pixels back to CPU, lacks encoding, and lacks Windows border/cursor toggles. |
| **`gstreamer`** (`gstreamer-rs`) ([repo](https://gitlab.freedesktop.org/gstreamer/gstreamer-rs)) | `0.25.4` (2026-09-21) | **MIT OR Apache-2.0** (bindings); **LGPL-2.1+** (C libs) | Cross-platform multimedia framework | Yes (via plugins) | Yes (on Linux DMA-BUF / D3D11 plugins) | **Heavy on Win/macOS, great on Linux.** Shipping GStreamer runtime DLLs on Windows/macOS bloats a Tauri installer; on Linux, using system GStreamer (or CLI/runtime check) is the cleanest zero-copy PipeWire+VA-API path. |
| **`ffmpeg-next`** ([repo](https://github.com/zmwangx/rust-ffmpeg)) | `9.1.0` (2026-11-11) | **WTFPL** (bindings); **LGPL/GPL** (FFmpeg libs) | FFmpeg C FFI | Yes | Complex raw C hardware frames | **Poor fit.** Heavy C build toolchain on all 3 OSes and patent/GPL licensing headaches if bundling codecs. |
| **`ffmpeg-sidecar`** ([repo](https://github.com/nathanbabcock/ffmpeg-sidecar)) | `2.7.1` (2026-11-27) | **MIT** (wrapper); FFmpeg binary **LGPL/GPL** | Spawns FFmpeg CLI | Yes | Only if FFmpeg captures (`ddagrab`); CPU pipe otherwise | **Optional fallback / post-processor only.** Great for remuxing MKV/fMP4 or GIF/clip export if user installs/downloads FFmpeg, but heavier than OS encoders and adds ~40–100 MB binary if bundled. |
| **`nokhwa`** ([repo](https://github.com/l1npengtul/nokhwa)) | `0.10.11` (2026-05-15) | **Apache-2.0** | Webcams only (MSMF, AVFoundation, V4L2) | No | Optional `wgpu` | **Not applicable.** Webcam capture crate, not screen recording (only useful later if adding a webcam PiP bubble). |

### Best Choice for Sky Shot

1. **Short-to-medium path on Windows:** Use **`windows-capture` `2.0.1`** (`MIT`, shares `windows 0.62`) for WGC + GPU-surface `VideoEncoder` to ship fast, **or** adopt its exact `windows 0.62` WGC + Media Foundation pattern directly inside a small `src-tauri/src/recorder_win.rs` module using **`IMFSinkWriter`** + **`IMFDXGIDeviceManager`** so you gain **D3D11 region cropping**, **CQP / AV1 hardware MFT support**, and **fragmented MP4 (`MF_MPEG4SINK_MOOV_BEFORE_MDAT` / crash-safe fMP4)** without waiting on upstream crate changes.

---

## 5. macOS and Linux Equivalents

### macOS: ScreenCaptureKit + VideoToolbox (`AVAssetWriter`)

- **Capture:** `ScreenCaptureKit` (`SCStream`, macOS 12.3+) delivers `CMSampleBuffer`s wrapping `IOSurface`-backed `CVPixelBuffer`s directly in GPU/unified memory ([Apple SCStream](https://developer.apple.com/documentation/screencapturekit/scstream)).
- **Encoding (zero-copy):** Pass `CVPixelBuffer`s straight to `AVAssetWriterInputPixelBufferAdaptor` + `AVAssetWriter` configured with VideoToolbox hardware H.264 or HEVC (`kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` + `kCVPixelBufferIOSurfacePropertiesKey`), initializing `startSession(atSourceTime:)` on the first frame's `presentationTimeStamp` to avoid leading black padding ([Apple AVAssetWriter](https://developer.apple.com/documentation/avfoundation/avassetwriter), [Apple VideoToolbox](https://developer.apple.com/documentation/videotoolbox)). On **macOS 15+**, `SCRecordingOutput` writes MP4/MOV straight from `SCStream` with minimal boilerplate ([Apple SCRecordingOutput](https://developer.apple.com/documentation/screencapturekit/screcordingoutput)).
- **Sky Shot fit:** Sky Shot already uses `objc2 0.6` (`objc2-app-kit`, `objc2-vision`) and `xcap` pulls `objc2-screen-capture-kit 0.3.2` ([Cargo.toml](../../../src-tauri/Cargo.toml)), so a lightweight Rust/Objective-C++ or `objc2` helper fits naturally with zero external binaries.

### Linux: `xdg-desktop-portal` + PipeWire (`DMA-BUF`) + GStreamer VA-API

- **Capture:** On Wayland, call `org.freedesktop.portal.ScreenCast` via Sky Shot's existing `zbus 5` (`CreateSession` -> `SelectSources` -> `Start` -> `OpenPipeWireRemote`) to obtain a PipeWire stream FD and node ID ([ScreenCast Portal Spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)).
- **Zero-copy Encode:** PipeWire passes GPU `DMA-BUF` file descriptors; GStreamer consumes them with `pipewiresrc ! video/x-raw(memory:DMABuf) ! vapostproc ! vah264enc ! h264parse ! mp4mux ! filesink` (the modern `va` plugin replaces legacy `gstreamer-vaapi` `vaapih264enc`) ([GStreamer `vah264enc`](https://gstreamer.freedesktop.org/documentation/va/vah264enc.html), [PipeWire `src/gst`](https://gitlab.freedesktop.org/pipewire/pipewire/-/tree/master/src/gst)). NVIDIA Linux systems use `nvh264enc` instead of `vah264enc`.
- **Sky Shot distro constraint:** `screens.rs` notes Sky Shot avoids compile-time `pipewire` crate bindings because Ubuntu 22.04 / Debian 12 lack newer PipeWire headers ([screens.rs](../../../src-tauri/src/screens.rs#L1-L6)). Avoid linking `libpipewire-dev` at build time—use `zbus` for the portal + runtime-spawned `gst-launch-1.0` (or `dlopen`/optional GStreamer) on Wayland, with an X11 fallback (`ximagesrc` or FFmpeg `x11grab`).

---

## 6. Architecture Comparison Table

| Option (Windows-first + Cross-OS) | CPU Cost | Output Quality | Licensing / Patents | Implementation Effort |
| :--- | :--- | :--- | :--- | :--- |
| **Native Zero-Copy (`windows 0.62` WGC + MF `IMFSinkWriter` / `windows-capture 2.0.1` + SCKit + Portal/GStreamer)** | **Lowest (~1–5% CPU)** | **Top** (Hardware H.264/HEVC/AV1 CQP) | **MIT-clean** (OS-provided codecs; no GPL/FFmpeg bundle) | **Medium** (1–2 weeks Win; 1 wk each Mac/Linux) |
| **`ffmpeg-sidecar` (`ddagrab` on Win, `avfoundation`/`screencapturekit` on Mac, PipeWire/x11grab on Linux)** | **Low on Win (`ddagrab`+NVENC); High if CPU-piped** | **Top** (access to NVENC/AMF/QSV/x264) | **Mixed/Risky** (~40–100 MB external FFmpeg binary; GPL builds if x264 included; patent exposure if bundling codecs) | **Low** (days to prototype, harder polish & crash safety) |
| **`scap` `0.1.0-beta.1` + software encoder** | **High** (CPU encoding/readback) | **Good–High** (if paired with heavy CPU encode) | **MIT** (capture) + encoder license issues | **Medium** (and breaks Ubuntu 22.04 build headers + `windows` version clash) |
| **`xcap 0.9.11` video_recorder + CPU encoder** | **Very High** (CPU pixel readback per frame) | **Fair–Good** | **Apache-2.0** (capture) + encoder license issues | **Medium–High** (still have to build entire encoder + audio + pacing yourself) |

---

## 7. Key Risks & Mitigations

1. **Yellow Border in Unpackaged Tauri Builds:** `IsBorderRequired = false` requires Windows 11 (Build 22000+) and, per Microsoft docs, `graphicsCaptureWithoutBorder` capability + `RequestAccessAsync(Borderless)` ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired?view=winrt-28000)). Test early on target Win10/Win11 machines; if unpackaged `.exe` cannot hide the border reliably without MSIX/sparse package, offer an optional DXGI Desktop Duplication fallback for whole-monitor capture.
2. **Static Screen / Variable Frame Rate Audio Desync:** WGC only delivers frames when the screen changes. If the user pauses on a static document for 15 seconds while talking into a mic, naive frame-forwarding causes A/V drift or unplayable timestamps. *Mitigation:* Run a monotonic QPC/audio clock and re-submit the last `ID3D11Texture2D` (or use `MediaStreamSource` / `IMFSinkWriter` tick pacing) when idle.
3. **MP4 Corruption on Crash / Force-Quit:** Standard MP4 writes the `moov` atom at the end of recording; a crash during heavy work loses the whole video. *Mitigation:* Write **Fragmented MP4 (fMP4)** or **MKV** and remux/finalize cleanly on stop.
4. **HDR "Washed-Out" Colors:** Capturing an HDR monitor with `B8G8R8A8UIntNormalized` clips highlights ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)). *Mitigation:* Detect HDR displays (`IDXGIOutput6`), capture `R16G16B16A16Float`, and either encode 10-bit `P010` HEVC/AV1 or run a tiny D3D11 tone-map shader to SDR `NV12`.
5. **Mixed-DPI & Odd-Dimension Region Crops:** Hardware H.264/HEVC encoders reject odd widths/heights and mixed-DPI monitors offset virtual coordinates. *Mitigation:* Map logical selection rects via per-monitor DPI (`GetDpiForMonitor`) and round/clamp cropped texture dimensions to multiples of 2 (or 16 for strict legacy MFTs).
6. **Win11 24H2 60 Hz Cap:** Windows 11 24H2 (Build 26100) throttles WGC to ~60 Hz by default unless `MinUpdateInterval` is set ([Microsoft Learn](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.minupdateinterval?view=winrt-28000)). Guard with `ApiInformation::IsPropertyPresent`.
7. **Driver / VM Hardware MFT Failures:** Headless VMs, RDP sessions, or outdated GPU drivers may have no hardware encoder MFT. *Mitigation:* Probe `MFTEnumEx` and gracefully fall back to Microsoft's built-in CPU H.264 MFT (or an optional user-downloaded OpenH264/FFmpeg fallback).
8. **Linux Packaging Compatibility:** Linking `pipewire-rs` at compile time breaks Ubuntu 22.04 / Debian 12 builds ([screens.rs](../../../src-tauri/src/screens.rs#L1-L6)). *Mitigation:* Keep `zbus` for `org.freedesktop.portal.ScreenCast` and invoke GStreamer / PipeWire dynamically at runtime.
