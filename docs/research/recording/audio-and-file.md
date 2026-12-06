# Sky Shot Screen Recording Research — Topic B: Audio, Sync, and Output File

**Context:** Sky Shot is a Tauri 2 desktop screenshot app (`edition = "2024"`, Rust core, TypeScript UI) targeting Windows first, plus macOS and Linux. Its `src-tauri/Cargo.toml` already pins `windows = "0.62"`, `webview2-com = "0.39"`, `xcap = "0.9.8"` (Windows/macOS), `objc2 = "0.6"` (macOS), and `zbus = "5"` / `x11rb = "0.13"` (Linux). For screen recording during heavy work, the audio and file pipeline must stay lightweight, never lose an hour-long recording if the PC crashes, keep audio locked to video, and produce files that play and edit cleanly everywhere.

> **Source freshness note:** All crate versions and repository checks below were verified live on December 6, 2026. Anything not directly confirmed from an official primary page or source file is marked **UNVERIFIED**.

---

## Executive Recommendations

1. **Windows Audio Capture:** Use `wasapi` **0.28.0** (released **2026-11-28**, uses `windows = "0.62.2"`, matches Sky Shot's `windows = "0.62"` with zero duplicate bindings) for system loopback, microphone, and per-app loopback (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` on Windows 10 build **20348+**). Convert all inputs to **48 kHz stereo `f32`**, mix system + mic into one default track (with an optional separate-track toggle later for editors), and pad silence by timestamp when loopback sends no packets.
2. **A/V Sync & Frame Rate:** Anchor both video (`SystemRelativeTime`) and audio (`pu64QPCPosition`) to Windows **QPC** (`QueryPerformanceCounter`). Output **Constant Frame Rate (CFR)** (30 or 60 fps, duplicating the previous frame when the screen is idle) and gently nudge/resample audio via `rubato` **5.1.0** (released **2026-11-12**) if hardware clock drift exceeds ~5–10 ms.
3. **Audio Codec:** Default to **AAC-LC (48 kHz, stereo, 160–192 kbps)** via Windows Media Foundation (`CLSID_AACMFTEncoder`) on Windows and AudioToolbox on macOS. Opus in MP4 breaks in Safari, Adobe Premiere Pro, and many WhatsApp/Windows Photos flows.
4. **Container & Crash Safety:** Record incrementally as **fragmented MP4 (fMP4)** (`moof` + `mdat` flushed every 1–2 seconds at keyframes) using **`muxide` 0.5.0** (`FragmentedMuxer`, released **2026-10-19**), then **remux (or soft-remux like OBS Hybrid MP4) to a standard fast-start MP4 on stop**. Do **not** use `muxide`'s default `MuxerBuilder::build()` for recording—it holds the entire video in RAM until `finish()`.
5. **Buffering & Pause:** Buffer only *encoded* packets in a tiny bounded RAM channel (2–4 seconds, ~10–60 MB), write via `BufWriter` to disk, and track a `paused_duration_qpc` offset so pause/resume works seamlessly without reopening devices.

---

## Comparison Table: Core Choices

| Decision Area | Recommended Option | Alternative(s) | Why Recommended for Sky Shot | Key Risk / Caveat |
| :--- | :--- | :--- | :--- | :--- |
| **Windows Audio API** | `wasapi` **0.28.0** (2026-11-28) | Raw `windows` 0.62 COM calls | Same `windows 0.62` dep tree; built-in examples for per-app loopback, device notifications, AEC | Per-app loopback fails on Windows 10 older than build **20348** |
| **System + Mic Layout** | Mix into **1 stereo track** (default) | 2 separate audio tracks | Plays both voices + desktop audio in Photos, browsers, Discord, WhatsApp | Cannot rebalance mic vs game/app volume later unless multi-track is enabled |
| **Frame Pacing** | **CFR** (30 / 60 fps) | Raw VFR | Premiere Pro and DaVinci Resolve drift or lag on VFR | Slightly more muxing/duplicate-frame work when screen is static (cheap with GPU encoder skip/repeat) |
| **Audio Codec** | **AAC-LC** (48 kHz) | Opus | Plays in Windows Photos, Safari, Chrome, Discord, WhatsApp, Premiere, Resolve | Requires reviewing Via LA patent pool terms for commercial distribution |
| **Recording Container** | **fMP4 during record → standard fast-start MP4 on stop** | Standard MP4, raw fMP4, MKV | Survives power cuts (like OBS Hybrid MP4 / MKV) and plays/edits everywhere once stopped | Needs a clean finalize/remux step on stop + crash recovery prompt on next launch |
| **Rust MP4 Muxer** | `muxide` **0.5.0** (`FragmentedMuxer` + stop-time remux) | `mp4` 0.14.0 (2023), `mp4e` 1.0.5 (2025), MF `IMFSinkWriter` | Pure Rust, actively maintained (Oct 2026), >4 GB `co64`/`largesize`, fMP4 + AAC/Opus | Progressive `Muxer::build()` buffers payloads in RAM; `build_streaming()` is not crash-safe |

---

## 1. Windows Audio

### 1.1 System Sound (WASAPI Loopback) & Microphone Capture
- **How it works:** WASAPI shared-mode loopback opens an output render endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK` so Windows feeds back the mixed audio playing through speakers or headphones ([Microsoft Learn: Loopback Recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)). Microphone capture opens an input endpoint normally (`Direction::Capture`).
- **Rust crate fit:** `wasapi` **0.28.0** (updated **2026-11-28**, Rust edition 2024) depends directly on `windows = "0.62.2"` ([GitHub: wasapi-rs Cargo.toml](https://github.com/HEnquist/wasapi-rs/blob/master/Cargo.toml), [docs.rs/wasapi 0.28.0](https://docs.rs/wasapi/0.28.0/wasapi/)). Because Sky Shot already uses `windows = "0.62"`, `wasapi` adds virtually no dependency bloat.

### 1.2 Per-Application Audio Capture
- **API & Windows build requirement:** Per-process loopback uses `ActivateAudioInterfaceAsync` with virtual device `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` and `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` (with `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE` or `EXCLUDE`). Microsoft's official minimum requirement is **Windows 10 build 20348** (and Windows Server 2022 / Windows 11) ([Microsoft Learn: AUDIOCLIENT_ACTIVATION_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ne-audioclientactivationparams-audioclient_activation_type)).
- **Rust support:** `wasapi` **0.28.0** wraps this directly via `AudioClient::new_application_loopback_client(process_id, include_tree)` ([wasapi-rs `record_application.rs`](https://github.com/HEnquist/wasapi-rs/blob/master/examples/record_application.rs)). Note that targeting a child helper process (e.g., a browser tab process) can miss audio unless you target the parent process ID with `include_tree = true` (as noted in `wasapi-rs`'s `record_application.rs`).
- **Fallback:** On Windows 10 builds earlier than **20348**, disable per-app capture in the UI and fall back to full-device loopback.

### 1.3 Silence When Nothing Plays (Zero-Packet Loopback Problem)
- **Why it breaks naive recorders:** In WASAPI loopback mode, the Windows audio engine **stops generating packets when no app is playing sound**, so `IAudioCaptureClient::GetNextPacketSize` returns `0` ([Microsoft Learn: Loopback Recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)). Also, packets flagged with `AUDCLNT_BUFFERFLAGS_SILENT` must be treated as silence rather than reading the buffer contents ([Microsoft Learn: _AUDCLNT_BUFFERFLAGS](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/ne-audioclient-_audclnt_bufferflags)). If your recorder only advances the audio timeline when packets arrive, silent gaps disappear and audio jumps out of sync with video.
- **How OBS handles it:** OBS Studio opens a silent `IAudioRenderClient` on the same output device and repeatedly plays an all-zero buffer (`Silent loopback fix`) so the audio engine never stops clocking loopback packets ([OBS `win-wasapi.cpp`](https://raw.githubusercontent.com/obsproject/obs-studio/master/plugins/win-wasapi/win-wasapi.cpp)).
- **What Sky Shot should do:** Use **timestamp-driven silence padding** in the audio mixer/pipeline: compare the current QPC time against the last written audio sample time, and emit zero-filled frames whenever no packet arrives for >20 ms. You can *also* run a silent render keepalive for full-device loopback, but timestamp-driven silence padding is mandatory anyway because an external silent render stream does not force a *per-app* loopback target to emit packets.

### 1.4 Mixing System + Mic
- **Single mixed track by default:** Windows Photos, browsers, Discord, and WhatsApp only play Track 1 of an MP4. Mixing system audio + mic into one stereo `48 kHz` track guarantees the viewer hears everything everywhere. (Multi-track MP4 can be an optional power-user toggle later.)
- **Mixing rules:** Convert both streams to `f32` stereo (`[-1.0, 1.0]`). Duplicate mono mic input equally into Left/Right (e.g., attenuated by `-3 dB` / `0.707` or user-controlled gain), sum `system + mic`, and apply a soft limiter/clamp so loud bursts never wrap or harshly clip.
- **Echo warning:** If the user records speakers + mic without headphones, system sound leaks into the mic. Consider an optional mic noise gate or WASAPI Acoustic Echo Cancellation (supported in `wasapi` 0.28.0's `aec` example, [wasapi-rs README](https://github.com/HEnquist/wasapi-rs/blob/master/README.md)).

### 1.5 Device Changes Mid-Recording
- **What happens:** Unplugging USB headphones or switching default speakers causes WASAPI calls to fail with `AUDCLNT_E_DEVICE_INVALIDATED` (`0x88890004`) ([Microsoft Learn: Stream Routing / Device Invalidation](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nn-mmdeviceapi-immnotificationclient)).
- **How to survive it:**
  1. Register an `IMMNotificationClient` via `IMMDeviceEnumerator::RegisterEndpointNotificationCallback` to listen for `OnDefaultDeviceChanged`, `OnDeviceStateChanged`, and `OnDeviceRemoved` ([Microsoft Learn: IMMNotificationClient](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nn-mmdeviceapi-immnotificationclient); supported in `wasapi` **0.28.0**).
  2. When either `OnDefaultDeviceChanged` fires (if tracking "Default Device") or `AUDCLNT_E_DEVICE_INVALIDATED` occurs, release the old `IAudioClient`, open the new default endpoint, and keep feeding the mixer along the **same QPC timeline** (timestamp-driven silence fills the ~50–200 ms switchover gap so A/V sync stays locked).
  3. Whether Windows's automatic stream routing (`playsine_autorouted` in `wasapi-rs`) handles all shared-mode *capture* endpoints transparently without manual teardown is **UNVERIFIED**—implement the explicit `IMMNotificationClient` + `AUDCLNT_E_DEVICE_INVALIDATED` reopen loop.

### 1.6 Sample-Rate Conversion (SRC)
- **Target format:** Standardize internal mixing and encoding at **48,000 Hz, 2 channels (stereo)**.
- **Easiest OS-level SRC:** Pass `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` to `IAudioClient::Initialize` (built into `wasapi` 0.28.0 `StreamMode::EventsShared { autoconvert: true, .. }`) so Windows automatically converts 44.1 kHz mics or 16 kHz Bluetooth headsets to 48 kHz ([Microsoft Learn: AUDCLNT_STREAMFLAGS_XXX](https://learn.microsoft.com/en-us/windows/win32/coreaudio/audclnt-streamflags-xxx-constants)).
- **High-precision / Drift-compensating SRC:** Use pure-Rust `rubato` **5.1.0** (updated **2026-11-12**, [docs.rs/rubato 5.1.0](https://docs.rs/rubato/5.1.0/rubato/)) or Windows's `Audio Resampler DSP` (`Resampledmo.dll`, [Microsoft Learn: Audio Resampler DSP](https://learn.microsoft.com/en-us/windows/win32/medfound/audio-resampler-dsp)) if you need dynamic fractional resampling to cancel long-recording clock drift.

---

## 2. Audio/Video Sync

### 2.1 Shared Clock: QPC Timestamps
- **One clock for both streams:** Windows `QueryPerformanceCounter` (QPC) is a monotonic, high-resolution system clock ([Microsoft Learn: Acquiring high-resolution time stamps](https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps)).
  - **Video:** `Windows.Graphics.Capture` `Direct3D11CaptureFrame::SystemRelativeTime` is explicitly the QPC time when the compositor rendered the frame ([Microsoft Learn: Direct3D11CaptureFrame.SystemRelativeTime](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe.systemrelativetime)).
  - **Audio:** `IAudioCaptureClient::GetBuffer` returns `pu64QPCPosition`, already converted by Windows to **100-nanosecond units** via `(10,000,000 * QPC) / QPC_Freq` ([Microsoft Learn: IAudioCaptureClient::GetBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer)).
- **Start anchor:** Record `t0_qpc` when capture begins. Drop packets with timestamps earlier than `t0_qpc` (or trim leading audio samples) and express every video frame and audio frame as `pts = timestamp_qpc - t0_qpc - paused_duration_qpc`.

### 2.2 Clock Drift Over Long Recordings
- **Why drift happens:** A USB mic or motherboard audio codec has its own physical quartz crystal. If its crystal runs at 48,001.5 Hz instead of 48,000.0 Hz (+31 ppm), a 1-hour recording accumulates **~112 ms** of audio/video drift if you count raw samples assuming exact 48 kHz.
- **How to prevent it:**
  - Compare the cumulative sample count fed into the AAC encoder (`samples_emitted / 48000.0`) against the QPC elapsed clock from `pu64QPCPosition`.
  - If drift stays within ±5 ms, do nothing (inaudible).
  - If drift exceeds ~5–10 ms, smoothly adjust the `rubato` **5.1.0** resampling ratio by a tiny fraction (e.g., ±0.05%)—or during silent pauses insert/drop a few zero samples—so audio tracks QPC without audible pitch warble or clicks.

### 2.3 Variable Frame Rate (VFR) vs. Constant Frame Rate (CFR)
- **Reality of screen capture:** Desktop capture naturally arrives at irregular intervals (nothing changes on screen → fewer frames; heavy compile/game load → jittery intervals).
- **Which tools dislike VFR:**
  - **Media players (Windows Photos, VLC, Chrome/Edge, Discord):** Play VFR fine.
  - **Adobe Premiere Pro:** Detects VFR and falls back to *"Preserve Audio Sync"* (dropping/duplicating frames on decode), which Adobe's documentation notes can make motion look choppy and still cause timeline lag or subtle sync issues on long captures ([Adobe HelpX: Variable Frame Rate](https://helpx.adobe.com/premiere-pro/using/variable-frame-rate.html)).
  - **DaVinci Resolve:** Uses fixed-frame-rate timelines; VFR screen recordings regularly drift out of sync or glitch when scrubbing, forcing users to transcode to CFR first via HandBrake/Shutter Encoder (confirmed across 2025–2026 editing workflows; exact Resolve build changelog table for VFR improvements is **UNVERIFIED**).
- **Recommendation:** Output **CFR** (e.g., **60 fps** or **30 fps**). Run a fixed-cadence frame pacer driven by QPC: if no new frame arrived before the next tick (e.g., 16.667 ms), re-submit the previous GPU texture/frame to the encoder (modern hardware encoders skip/P-skip static frames at near-zero CPU and file size cost).

---

## 3. Audio Codec

### 3.1 AAC via Windows Media Foundation
- **Capabilities:** Windows ships a built-in Media Foundation AAC encoder (`CLSID_AACMFTEncoder`) producing **AAC-LC** at **44.1 kHz or 48 kHz**, **1, 2, or 6 channels** (5.1 requires Windows 10+), accepting **16-bit PCM input** ([Microsoft Learn: AAC Encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/aac-encoder)).
- **Licensing on Windows:** Microsoft Learn documents only the API and makes **no** patent licensing grant to third-party developers ([Microsoft Learn: AAC Encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/aac-encoder)). AAC standard-essential patents are licensed by **Via Licensing Alliance (Via LA)** ([Via LA: AAC Licensing](https://www.via-la.com/licensing/aac/)). Using the OS-provided Media Foundation encoder avoids bundling AAC codec binaries in Sky Shot, which many Windows desktop apps rely on—however, whether commercial distribution of an app invoking OS-provided AAC triggers end-product patent obligations is a legal question to check with counsel if Sky Shot is distributed commercially at scale.

### 3.2 Opus & What MP4 Players Actually Accept
- **Opus advantages:** Completely royalty-free, crisp speech and music quality at low bitrates (64–128 kbps), natively 48 kHz.
- **Compatibility matrix (Opus in MP4 vs. AAC-LC in MP4):**

| Target App / Platform | AAC-LC in `.mp4` | Opus in `.mp4` | Source / Notes |
| :--- | :--- | :--- | :--- |
| **Windows Photos / Media Player** | Yes (native) | Partial / unreliable | Relies on OS Media Foundation extensions; AAC is built in ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/medfound/aac-encoder)) |
| **Chrome / Edge / Firefox** | Yes | Yes | Both supported in modern Chromium & Firefox ([MDN Audio Codecs](https://developer.mozilla.org/en-US/docs/Web/Media/Guides/Formats/Audio_codecs)) |
| **Safari (macOS / iOS)** | Yes | **No / rejected in MP4** | Safari supports Opus in WebM/CAF contexts, but rejects Opus inside standard MP4 `<video>` ([Can I Use: Opus](https://caniuse.com/opus), [MDN Containers](https://developer.mozilla.org/en-US/docs/Web/Media/Guides/Formats/Containers)) |
| **Discord** | Yes | Works in Chromium clients, inconsistent across Safari/mobile embeds | Discord uses Opus internally for voice, but video embeds rely on client MP4 decoding |
| **WhatsApp** | Yes | **Poor / often fails** | WhatsApp uses Ogg `.opus` for voice notes, but expects AAC + H.264 for video uploads |
| **Adobe Premiere Pro** | Yes | **No** | Premiere does not natively import Opus audio in MP4 |
| **DaVinci Resolve** | Yes | **UNVERIFIED / inconsistent** | Community reports indicate missing or unstable Opus-in-MP4 support; AAC is standard |

- **Recommendation:** Use **AAC-LC (48 kHz, stereo, 160–192 kbps)** as the default audio codec.

---

## 4. Container Format, Crash Resilience & Rust Muxers

### 4.1 MP4 vs. Fragmented MP4 (fMP4) vs. MKV
- **Standard MP4:** Places the `moov` index box at the end (or buffers the whole file to put `moov` at the front). If Sky Shot or Windows crashes or loses power mid-recording during heavy work, **`moov` is never written and the recording is unplayable** without donor-file repair tools like `untrunc` ([OBS Hybrid MP4 Blog](https://obsproject.com/blog/obs-studio-hybrid-mp4)).
- **MKV (Matroska):** Writes incremental clusters, so crashes only lose the last second or two. Downside: Windows Photos, Safari, WhatsApp, Discord inline players, and Premiere Pro handle MKV poorly or reject it unless remuxed to MP4, and pure-Rust MKV muxing libraries are missing (`webm` **2.2.1** on 2026-08-25 only handles WebM/VP8/VP9/Opus, not H.264/AAC; `matroska-muxer` does not exist on crates.io).
- **Raw Fragmented MP4 (fMP4):** Writes `ftyp` + initial `moov` up front, then periodic `moof` + `mdat` fragments (every 1–2 seconds). Crash-safe up to the last flushed fragment! **However, OBS explicitly stopped using raw fMP4 as default** because editors (Premiere/Resolve) stutter across fragment borders, Windows Explorer often fails to show duration, Windows Media Player may treat it like a live stream without seeking, and Discord/WhatsApp frequently fail to embed or upload raw fMP4 ([OBS Hybrid MP4 Blog](https://obsproject.com/blog/obs-studio-hybrid-mp4)).

### 4.2 How OBS Solves This (Hybrid MP4) & How Sky Shot Should Do It
- Introduced in **OBS Studio 30.2** (June 2024; extended to Hybrid MOV in 32.0), **Hybrid MP4** records as crash-safe fMP4 fragments (`moof` + `mdat`) behind a placeholder `free` box at the front of the file. On a normal stop, OBS performs an instant **"soft-remux"**: it writes a full standard `moov` box at the end and overwrites the front `free` box with a giant `mdat` header covering the entire body, hiding the internal `moof` boxes ([OBS Hybrid MP4 KB](https://obsproject.com/kb/hybrid-mp4), [OBS Hybrid MP4 Blog](https://obsproject.com/blog/obs-studio-hybrid-mp4)).
- **How to make MP4 play *everywhere* (including fast web seeking on Discord):**
  - **Best practical workflow for Sky Shot:** Record to **fMP4** (`recording.part.mp4`, flushing `moof` + `mdat` every 1–2s at each GOP keyframe). On clean stop, **remux (or soft-remux) to a standard fast-start MP4** (`moov` before `mdat`) and delete the `.part` file. Because remuxing just copies compressed frames without re-encoding, a 1 GB file remuxes in ~1–3 seconds on an SSD. If the PC crashed, Sky Shot sees the leftover `.part.mp4` on next launch and recovers it into a playable MP4 in one click.

### 4.3 Rust Crates & Media Foundation Sink Writer Evaluation

| Option | Version & Date | Crash-Safe? | Fast-Start MP4? | >4 GB (`co64`)? | Fit for Sky Shot |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`muxide`** (`FragmentedMuxer` + stop remux) | **0.5.0** (2026-10-19) | **Yes** (per-fragment flush) | Via stop-time remux (or custom soft-remux) | **Yes** (tested >4 GiB `largesize` + `co64`) | **Best pure-Rust pick** ([GitHub: muxide](https://github.com/Michael-A-Kuykendall/muxide), [docs.rs/muxide 0.5.0](https://docs.rs/muxide/0.5.0/muxide/)) |
| **`muxide`** (`MuxerBuilder::build()`) | **0.5.0** (2026-10-19) | **No** (buffers all frames in RAM!) | Yes | Yes | **Avoid for recording**—RAM blows up on long recordings ([muxide `mp4.rs`](https://github.com/Michael-A-Kuykendall/muxide/blob/main/src/muxer/mp4.rs)) |
| **`muxide`** (`build_streaming()`) | **0.5.0** (2026-10-19) | **No** (`moov` written only at `finish()`) | No (`moov` at end) | Yes | Low RAM, but loses recording on crash ([muxide `api.rs`](https://github.com/Michael-A-Kuykendall/muxide/blob/main/src/api.rs)) |
| **`mp4`** (`alfg/mp4-rust`) | **0.14.0** (2023-08-01) | Partial (manual) | No | Partial | Stale since 2023; superseded by `muxide` ([GitHub: alfg/mp4-rust](https://github.com/alfg/mp4-rust)) |
| **`mp4e`** | **1.0.5** (2025-10-14) | Yes (fMP4 mode) | Standard mode | **UNVERIFIED** | Newer/minimal (`~3.9k` downloads vs `muxide` `~53.5k`); fewer invariants ([GitHub: xjunl22/mp4e](https://github.com/xjunl22/mp4e)) |
| **MF `IMFSinkWriter`** (standard) | Windows 7+ | **No** (`moov` at end; `MOOV_BEFORE_MDAT` copies on close) | Optional (slow close copy) | Yes | Windows-only ([Microsoft Learn: MPEG-4 File Sink](https://learn.microsoft.com/en-us/windows/win32/medfound/mpeg-4-file-sink)) |
| **MF `MFCreateFMPEG4MediaSink`** | Windows 8+ | Yes (fMP4) | No (fMP4 only) | Yes | Windows-only, max 1 video + 1 audio track, sensitive to timestamp/hardware MFT quirks ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nf-mfidl-mfcreatefmpeg4mediasink)) |
| **`ffmpeg-next`** | **9.1.0** (2026-11-11) | Yes (MKV/fMP4/Hybrid) | Yes | Yes | Heavy C/FFmpeg DLL bundle + LGPL/GPL licensing complexity ([GitHub: rust-ffmpeg](https://github.com/zmwangx/rust-ffmpeg)) |

> **Important `muxide` 0.5.0 nuance verified in source:** `muxide`'s `MuxerBuilder::build()` stores every encoded video/audio frame in `video_payloads: Vec` / `audio_payloads: Vec` until `finish()`. Only `build_streaming()` or `FragmentedMuxer` avoids unbounded RAM growth, and only `FragmentedMuxer` survives a crash.

---

## 5. Pause/Resume, Max File Size, Disk Speed & Buffering

### 5.1 Pause / Resume
- **Keep devices open:** Do not close WASAPI or screen capture streams on Pause—closing and reopening causes hardware glitches and latency spikes.
- **Timestamp math:** On Pause, store `pause_start_qpc` and drop/ignore incoming frames and audio samples (after finishing the current 1024-sample AAC frame cleanly). On Resume, add `now_qpc - pause_start_qpc` to `paused_duration_qpc`, force a new IDR keyframe on the video encoder, and subtract `paused_duration_qpc` from all subsequent timestamps (`muxide` requires strictly monotonic timestamps, [muxide `contract.md`](https://github.com/Michael-A-Kuykendall/muxide/blob/main/docs/contract.md)).

### 5.2 Max File Size & Share Limits
- **Container & filesystem limits:** Always support 64-bit MP4 boxes (`largesize` `mdat` + `co64` chunk offsets, which `muxide` 0.5.0 validates via `large_offsets.rs`) so recordings past **4 GiB** succeed on NTFS/APFS/ext4. FAT32 drives still hard-cap at 4 GiB − 1 byte, so surface a clear error or auto-split if saving to FAT32.
- **Free disk space guard:** Poll free disk space every few seconds; warn at < 1 GB free and auto-stop + finalize cleanly before disk hits 0 bytes (so the final `moov`/remux never fails for lack of space).
- **Platform share presets (helpful for a "Quick Share" preset):**
  - **Discord:** Nitro Basic is **50 MB**, Nitro is **500 MB–1 GB** ([Discord Nitro](https://discord.com/nitro)); free accounts are **UNVERIFIED** against live `support.discord.com` (HTTP 403), with 2025–2026 reports citing **20 MB** (and rolling 10–25 MB tests).
  - **WhatsApp:** Standard inline video limit is **100 MB** (compressed to 720p) or **64 MB** on slow connections; sending as a **Document** supports up to **2 GB** uncompressed ([WhatsApp Help Center](https://faq.whatsapp.com/149093591288332)).

### 5.3 Disk Write Speed & Where to Buffer
- **Never buffer raw frames in RAM:** Uncompressed 1080p60 RGBA is ~497 MB/s (~30 GB/min). Always send raw frames straight to the hardware video encoder and audio straight to the AAC encoder.
- **Where to buffer:** Place a **bounded channel (`std::sync::mpsc::sync_channel`) in RAM** holding **encoded** packets (e.g., 2–4 seconds capacity, ~10–60 MB max at 20–100 Mbps). If the user is running a heavy build (`cargo build`, Docker, games) and disk I/O briefly stalls, the encoder won't drop frames.
- **Disk flush cadence:** Write through `std::io::BufWriter` (256 KB–1 MB buffer) on a dedicated writer thread and flush at each fMP4 fragment boundary (every 1–2 seconds). Do not `sync_all()` (`fsync`) every frame—that bottlenecks SSDs during heavy background work—just flush once per fragment.

---

## 6. macOS and Linux Notes

### 6.1 macOS (`ScreenCaptureKit`)
- **System & per-app audio:** Available on **macOS 13.0+** via `SCStreamConfiguration.capturesAudio = true` ([Apple Developer: capturesAudio](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/capturesaudio)). Use `excludesCurrentProcessAudio` ([Apple Developer](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/excludescurrentprocessaudio)) and `SCContentFilter` for per-app audio without third-party virtual drivers like BlackHole.
- **Microphone:** **macOS 15.0+ (Sequoia)** added native `SCStreamConfiguration.captureMicrophone = true` (delivering `.microphone` `CMSampleBuffer` callbacks synced to the same `CMClock` as screen/system audio) ([Apple Developer: captureMicrophone](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/capturemicrophone)). Requires `NSMicrophoneUsageDescription` in `Info.plist` and `com.apple.security.device.audio-input` if sandboxed/hardened. On macOS 13–14, fall back to `AVAudioEngine` / `AVCaptureSession` for mic and align via host time.
- **Rust crate fit:** `screencapturekit` **12.0.1** (updated **2026-12-02**, [docs.rs/screencapturekit 12.0.1](https://docs.rs/screencapturekit/12.0.1/screencapturekit/)) explicitly supports `macos_13_0` audio and `macos_15_0` `with_captures_microphone`. Sky Shot already depends on `objc2 = "0.6"`, and `objc2-screen-capture-kit` **0.3.2** (2025-10-04) exists, though whether 0.3.2 exposes macOS 15's `captureMicrophone` selector is **UNVERIFIED**.

### 6.2 Linux (`PipeWire` + `xdg-desktop-portal`)
- **Video + Audio architecture:** Use **`ashpd` 0.14.3** (updated **2026-11-21**, [GitHub: ashpd](https://github.com/bilelmoussaoui/ashpd)) to request an `org.freedesktop.portal.ScreenCast` session (`OpenPipeWireRemote()`, [xdg-desktop-portal ScreenCast spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)), and **`pipewire` 0.10.1** (`pipewire-rs`, updated **2026-08-19**, [docs.rs/pipewire 0.10.1](https://docs.rs/pipewire/0.10.1/pipewire/)) to read video buffers plus separate PipeWire capture streams for **system audio** (default sink monitor) and **microphone** (`Audio/Source`), as well as per-app node capture.
- **Build compatibility risk in Sky Shot:** `src-tauri/Cargo.toml` notes that Sky Shot avoids `xcap` on Linux because *"xcap's Linux side needs newer PipeWire headers than the oldest distros we build for."* Compiling `pipewire-rs` requires `libpipewire-0.3-dev` headers on the build machine—verify your CI base image's PipeWire header version (or gate/dynamically load audio capture) before adding `pipewire` as an unconditional Linux build dependency.

---

## 7. Key Risks & Mitigations

| Risk | Impact | Mitigation |
| :--- | :--- | :--- |
| **Crash / power cut mid-recording** | Standard MP4 loses `moov` and becomes unplayable | Record as fMP4 (`muxide::FragmentedMuxer`) flushing every 1–2s; remux to fast-start MP4 on stop; offer recovery on next app start |
| **Silent gaps in WASAPI loopback** | Audio jumps ahead and loses A/V sync when nothing plays | Pad zero samples using QPC timeline gaps (plus optional silent render keepalive for system loopback) |
| **Audio/video clock drift on 1h+ recordings** | Mic/system crystal runs faster/slower than GPU/QPC clock | Track cumulative samples vs QPC `pu64QPCPosition`; gently adjust via `rubato` if drift > 5–10 ms |
| **VFR output** | Premiere Pro & DaVinci Resolve drift or lag | Output strict CFR (30/60 fps) by repeating the previous frame on idle ticks |
| **Mid-recording headphone/mic unplug** | `AUDCLNT_E_DEVICE_INVALIDATED` stops audio silently | Listen via `IMMNotificationClient`, reopen default device on error, fill transition gap with silence |
| **Per-app capture on older Windows 10** | Fails before Windows 10 build 20348 | Check Windows build number; disable per-app option and fall back to system loopback on < 20348 |
| **Using `muxide::MuxerBuilder::build()`** | Buffers entire recording in RAM → OOM during heavy work | Use `FragmentedMuxer` (or `build_streaming()` only for non-crash-safe temp streams) |
| **AAC commercial patent licensing** | Potential Via LA royalty question if commercialized | Rely on OS Media Foundation encoder; consult legal counsel on Via LA AAC terms if selling/distributing at scale |
| **Linux old-distro PipeWire headers** | CI build fails if `libpipewire-0.3-dev` is too old | Pin or upgrade Linux CI container's PipeWire dev headers, or check `pipewire` 0.10.1 minimum `libpipewire` version before adopting |
