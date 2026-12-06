# Sky Shot — Linux Screen Recording Research

> **Scope & prior docs:** This report deepens the Linux side of [video-pipeline.md](./video-pipeline.md) and [audio-and-file.md](./audio-and-file.md) without repeating their Windows/macOS design or general fMP4/AAC rationale. Sky Shot (`MIT`, Tauri 2, Rust edition 2024) currently builds on **Ubuntu 22.04 LTS** (glibc 2.35 baseline) and ships `.deb`, `.rpm`, and `AppImage` (with Flathub planned later). It already depends on `zbus = "5"` and `x11rb = "0.13"` on Linux ([Cargo.toml](../../../src-tauri/Cargo.toml)), and avoids `xcap` on Linux because `xcap` pulls `pipewire-rs` bindings requiring newer headers than Ubuntu 22.04 / Debian 12 provide ([screens.rs](../../../src-tauri/src/screens.rs#L1-L6)).
>
> **Verification note:** Claims below were checked against upstream repositories, official docs, and package metadata on **2026-12-07**. Where controlled cross-engine CPU/GPU benchmarks or exact implementation details could not be independently measured or confirmed, they are marked **UNVERIFIED**.

---

## Executive Summary

1. **OBS Studio's Linux pipeline cannot be copied into Sky Shot (`GPL-2.0-or-later`), and its architecture is heavier than Sky Shot needs:** OBS uses an OpenGL/EGL scene compositor fed by PipeWire `DMA-BUF` (`plugins/linux-pipewire/`) or X11 XSHM/XComposite (`plugins/linux-capture/`), encodes via FFmpeg VA-API/oneVPL/NVENC/x264, and muxes through an external `obs-ffmpeg-mux` helper or its native Hybrid MP4 output. Sky Shot can only learn from its portal/DMA-BUF patterns and must build an MIT-clean pipeline.
2. **GStreamer (`pipewiresrc` + `ximagesrc` + `va`/`nvcodec` + `mp4mux` fMP4) is the strongest MIT-compatible Linux engine, provided Sky Shot probes elements at runtime and builds safely against Ubuntu 22.04:** Tauri 2 on Linux already builds on a WebKitGTK/GStreamer stack, and GStreamer natively bridges PipeWire DMA-BUF, X11, NVIDIA NVENC (`nvh264enc`), AMD/Intel VA-API (`vah264enc` on GStreamer 1.22+ / `vaapih264enc` on Ubuntu 22.04's GStreamer 1.20), CFR (`videorate`), area crop (`videocrop`/`vapostproc`), and 3-track audio—avoiding `pipewire-rs` build-header breakages on Ubuntu 22.04.
3. **Linux's built-in recorders (GNOME Screencast & KDE Spectacle) cannot replace building our own:** GNOME's `org.gnome.Shell.Screencast` is a private D-Bus service increasingly restricted from third-party callers and ships without built-in audio capture; KDE Spectacle's `kpipewire` recorder is Wayland-only, KDE-only, only gained audio in Plasma 6.8 (Oct 2026), and lacks Sky Shot's 3-track audio, pause/resume, and fMP4 guarantees.
4. **Shipping on Linux has four non-negotiable traps:** (a) Fedora's stock Mesa strips H.264/HEVC VA-API encode/decode until the user installs `mesa-va-drivers-freeworld` from RPM Fusion; (b) NVIDIA on Wayland has no native VA-API encoder (`libva-nvidia-driver` is decode-only), requiring NVENC (`nvh264enc`/NVENC) plus a `memfd`/SHM fallback when DMA-BUF modifier negotiation fails; (c) Ubuntu 22.04 defaults to PulseAudio (not PipeWire audio) and GStreamer 1.20 (no `vah264enc`); and (d) an AppImage built on Ubuntu 22.04 must **never** bundle Mesa/`libGL`/`libEGL`/`libva`/`libdrm`, or it will break GPU acceleration on newer host distros.
5. **Wayland imposes strict UX and audio boundaries:** `xdg-desktop-portal` `ScreenCast` has no native area-capture type (must capture `MONITOR` and crop), no window-exclusion API to hide Sky Shot's own Stop/Pause bar (must use tray/notification/hotkeys or place controls outside an area crop), and single-use `restore_token`s that must be persisted and rotated on every session. Audio must be captured separately from the portal—using PulseAudio's client API (`libpulse` / GStreamer `pulsesrc` with `@DEFAULT_MONITOR@` and default mic) works uniformly on both Ubuntu 22.04's PulseAudio and modern distros' `pipewire-pulse`.

---

## 1. How OBS Studio Records on Linux

Repository: `https://github.com/obsproject/obs-studio`

### 1.1 Screen & Window Capture
* **Wayland & modern portal capture (`plugins/linux-pipewire/`):**
  * Core files: `plugins/linux-pipewire/linux-pipewire.c`, `plugins/linux-pipewire/pipewire.c`, `plugins/linux-pipewire/pipewire.h`, `plugins/linux-pipewire/screencast-portal.c` ([linux-pipewire](https://github.com/obsproject/obs-studio/tree/master/plugins/linux-pipewire)).
  * **Portal ScreenCast flow & restore tokens (`screencast-portal.c`):** OBS talks to `org.freedesktop.portal.ScreenCast` over D-Bus: `CreateSession` → `SelectSources` (passing `persist_mode` and any saved `restore_token`) → `Start` → `OpenPipeWireRemote`, receiving a PipeWire remote FD and stream node ID. OBS saves the returned `restore_token` in the user's scene collection JSON so the user is not re-prompted on every launch (though portal tokens are single-use and rotated on each restore, and compositor quirks can still re-trigger prompts).
  * **DMA-BUF zero-copy vs. memory copy (`pipewire.c`):** When negotiating stream parameters with PipeWire, OBS queries supported DRM format modifiers from its EGL/OpenGL graphics context and advertises `SPA_DATA_DmaBuf` formats first, alongside shared-memory (`memfd` / `MemPtr`) fallback formats. When `SPA_DATA_DmaBuf` succeeds, frames stay in GPU memory directly into OBS's OpenGL/EGL scene compositor (`libobs-opengl`) without a CPU pixel copy. When DMA-BUF/modifier negotiation fails (e.g., mismatched driver/software renderer), OBS falls back to `memfd`/SHM buffer uploads (fixed in `pipewire.c` for issue #7985 so modifier availability checks stay scoped to DMA-BUF paths).
* **X11 capture (`plugins/linux-capture/`):**
  * Core files: `plugins/linux-capture/CMakeLists.txt`, `plugins/linux-capture/xshm-input.c`, `plugins/linux-capture/xcomposite-input.c` ([linux-capture](https://github.com/obsproject/obs-studio/tree/master/plugins/linux-capture)).
  * **Display capture (`xshm-input.c`):** Uses the X Shared Memory (`XSHM`) extension (plus XFixes/Xinerama helpers) to read regions or full monitors from the X server framebuffer into shared RAM, then uploads to an OpenGL texture.
  * **Window capture (`xcomposite-input.c`):** Uses the X11 `XComposite` extension to redirect an individual top-level window's off-screen pixmap, allowing OBS to capture obscured windows cleanly—though hardware-accelerated/Vulkan apps can still exhibit glitches under XComposite.

### 1.2 Audio on Linux
* **Upstream plugins:**
  * PulseAudio: `plugins/linux-pulseaudio/pulse-input.c` (captures mics and `.monitor` sink sources via `libpulse`; works transparently on PipeWire systems via `pipewire-pulse`).
  * ALSA: `plugins/linux-alsa/alsa-input.c` (direct PCM capture via `libasound`).
  * JACK: `plugins/linux-jack/jack-input.c` (pro-audio client).
* **PipeWire audio status:** Upstream OBS Studio still relies on `linux-pulseaudio`, `linux-alsa`, and `linux-jack` rather than native PipeWire audio in `linux-pipewire` (upstream PR #6207 to add PipeWire audio capture to `linux-pipewire` stalled over architectural refactoring). Users needing native per-app PipeWire audio capture in OBS install the out-of-tree plugin [`obs-pipewire-audio-capture`](https://github.com/dimtpap/obs-pipewire-audio-capture) (packaged by distros/Flathub separately).

### 1.3 Video Encoders on Linux
* **VA-API (AMD & Intel):** `plugins/obs-ffmpeg/obs-ffmpeg-vaapi.c` wraps FFmpeg's VA-API encoders (`h264_vaapi`, `hevc_vaapi`, `av1_vaapi`). This is OBS's primary open-source GPU encode path on Linux.
* **NVENC (NVIDIA):** `plugins/obs-nvenc/` (introduced/separated in OBS 31+, alongside historical `plugins/obs-ffmpeg/obs-ffmpeg-nvenc.c`) calls NVIDIA's Video Codec SDK directly on Linux proprietary drivers (OBS 31/32 requires driver 550.54.14+ / 570+ depending on build and dropped Kepler).
* **Intel Quick Sync (QSV):** `plugins/obs-qsv11/` (`obs-qsv11.c`, `QSV_Encoder_Internal.cpp`, `common_utils_linux.cpp`) uses Intel **oneVPL (`libvpl`)** + `vpl-gpu-rt` + `libva` on Linux.
* **AMD AMF:** **Not supported upstream on Linux.** AMD hardware encoding in official OBS Linux builds uses VA-API; AMF on Linux only exists via unofficial third-party forks/AUR packages (`obs-studio-amf`) requiring proprietary `amf-amdgpu-pro` components.
* **Software fallback (CPU):** `plugins/obs-x264/obs-x264.c` wraps `libx264`.

### 1.4 Muxing & Crash Safety
* **External FFmpeg muxer (`plugins/obs-ffmpeg/obs-ffmpeg-mux.c`):** Standard recording spawns/pipes encoded packets to an out-of-process `obs-ffmpeg-mux` helper backed by FFmpeg `libavformat` (isolating file-I/O/muxer faults from the main process).
* **Native Hybrid MP4 (`plugins/obs-outputs/`):** Added in OBS 30.2 (PR #10608 by `derrod`, using native `mp4-output.c` / `mp4-mux.c` and a buffered serializer), Hybrid MP4 writes crash-safe fMP4 fragments continuously during recording and performs an instant soft-remux into a standard MP4 on clean stop.

### 1.5 License & Legal Impact on Sky Shot
OBS Studio's `COPYING` file is **GPL-2.0-or-later** ([COPYING](https://github.com/obsproject/obs-studio/blob/master/COPYING)). Because Sky Shot is **MIT-licensed**, **we cannot copy, adapt, or dynamically/statically link OBS Studio's `libobs` or plugin source code** without relicensing Sky Shot under the GPL. We may only learn from its architecture (portal flow, DMA-BUF negotiation with `memfd` fallback, and Hybrid MP4 semantics) and reimplement cleanly using public APIs and MIT/Apache/LGPL-compatible libraries.

---

## 2. Recording Engines Comparison & Performance

### 2.1 Candidate Engines Evaluated
1. **OBS-style custom compositor (`libobs` equivalent):** Full EGL/OpenGL scene graph + PipeWire DMA-BUF + FFmpeg encoders + muxer. Overkill for Sky Shot: heavy GPU/VRAM compositor loop even when recording a single screen without scenes/filters, and duplicates work GStreamer or a direct pipeline already handles.
2. **GStreamer (`gstreamer-rs` `0.25.4` or runtime GStreamer):**
   * *Pipeline:* `pipewiresrc` (with portal FD + node ID) or `ximagesrc` (X11) → `vapostproc` / `videocrop` → `videorate` (CFR) → `vah264enc` (GStreamer 1.22+ `va` plugin in `gst-plugins-bad`) / `vaapih264enc` (legacy `gstreamer-vaapi`) / `nvh264enc` (`nvcodec` in `gst-plugins-bad`) / `openh264enc` (`gst-plugins-bad`) / `x264enc` (`gst-plugins-ugly`) → `h264parse` → `mp4mux fragment-duration=2000 streamable=true` (fMP4 in `gst-plugins-good`, or `isofmp4mux`/`cmafmux` in newer `gst-plugin-rs`) → `filesink`, with `pulsesrc` + `audiomixer` + AAC/Opus for 3 audio tracks.
   * *Strengths:* Supports Wayland PipeWire DMA-BUF, X11, NVIDIA NVENC, AMD/Intel VA-API, software fallbacks, audio mixing, and fMP4 under one MIT/Apache-2.0 Rust binding (`gstreamer` `0.25.4`, LGPL-2.1+ C runtime). Supports version features (`v1_20`, `v1_22`, `v1_24`) so compiling against Ubuntu 22.04's GStreamer 1.20 works while probing `vah264enc` vs `vaapih264enc` at runtime.
3. **FFmpeg (`libav*` / `ffmpeg-next` `9.1.0` / `ffmpeg` CLI):**
   * *Status:* Has `x11grab` (X11, suffers stutter/lag at 1440p/4K), `kmsgrab` (zero-copy DRM/KMS via `CAP_SYS_ADMIN` root capability, **no mouse cursor**, fragile across compositors), and `h264_vaapi` / `h264_nvenc`.
   * *Dealbreaker:* As of late 2026, **upstream FFmpeg still lacks a native PipeWire/portal video capture input device**. To record Wayland with FFmpeg, you must write your own PipeWire client anyway and feed frames into `libavcodec`/`libavformat`. Also introduces LGPL/GPL (`libx264`) and patent bundling issues if shipped.
4. **Direct PipeWire + VA-API / NVENC from Rust (`pipewire` `0.10.1` + `cros-libva` `0.0.13` + raw NVENC):**
   * *Maturity:* `pipewire` `0.10.1` (`MIT`) is solid, and `cros-libva` `0.0.13` (`MIT OR Apache-2.0`, ChromeOS `libva` wrapper) exposes VA-API, **but** both run `bindgen` against system C headers at build time. Ubuntu 22.04 ships `libpipewire-0.3-dev` `0.3.48` and `libva-dev` `2.14.x`, which triggers the exact compile-time header trap that caused Sky Shot to reject `xcap` on Linux ([screens.rs](../../../src-tauri/src/screens.rs#L1-L6)). Moreover, `cros-libva` does not handle NVIDIA (NVENC), X11 capture, color conversion (`BGRA`→`NV12` on GPU shaders), or audio capture—forcing Sky Shot to maintain three separate low-level GPU/capture backends manually.
5. **`gpu-screen-recorder` (`git.dec05eba.com/gpu-screen-recorder`):**
   * *License:* **GPL-3.0-only** (incompatible with copying into MIT Sky Shot).
   * *Architecture:* C tool using FFmpeg `libavcodec`/`libavformat` + direct GPU pipelines: DRM/KMS via a privileged helper **`gsr-kms-server`** (`CAP_SYS_ADMIN` / pkexec, passing DMA-BUFs over `SCM_RIGHTS`), X11 (`libX11`/NvFBC), and Wayland via `-w portal` (`xdg-desktop-portal` + PipeWire).
6. **`wf-recorder` (MIT, C++) & `wl-screenrec` (MIT/Apache, Rust):**
   * *Architecture:* Uses Wayland `wlr-screencopy-v1` + FFmpeg. **wlroots-only** (Sway, Hyprland); **does not work on GNOME (Mutter) or KDE Plasma (KWin)**, so unusable as a general Linux solution.
7. **`Kooha` (GPL-3.0, Rust + GTK4):**
   * *Architecture:* Calls `xdg-desktop-portal` `ScreenCast` and feeds the PipeWire stream into **GStreamer** (`pipewiresrc` + hardware/software encoders). Proves the exact Portal + GStreamer architecture in Rust, though Kooha itself is GPL-3.0 and cannot be copied.
8. **`SimpleScreenRecorder` (GPL-3.0+, C++/Qt):**
   * *Architecture:* X11 SHM + OpenGL injection + FFmpeg. X11-only (broken on native Wayland) and built around CPU `libx264` defaults.
9. **`vokoscreenNG` (GPL-2.0, C++/Qt):**
   * *Architecture:* Qt GUI driving **GStreamer** (Portal/PipeWire + X11). GPL-2.0, heavy Qt UI wrapper.
10. **KDE `kpipewire` (`LGPL-2.1+`, C++/Qt):**
    * *Architecture:* KDE's Qt library wrapping PipeWire streams (`KPipeWireRecord`) into FFmpeg `libavcodec` (VA-API/software). Tied to Qt6/KDE Frameworks; poor fit for a Rust/Tauri GTK app.

### 2.2 Measured CPU / GPU Benchmarks
Only **`wl-screenrec` vs. `wf-recorder`** provides a reproducible, primary-source hardware benchmark ([wl-screenrec README](https://github.com/russelltg/wl-screenrec)):
* **Testbed:** 4Kp60 display, Intel Core i9-11900H (CPU + Intel iGPU), running `vkcube`:
  * `wf-recorder` (default CPU encoding): **~500% CPU**, +44% GPU 3D, 0% GPU Video, visible stuttering.
  * `wf-recorder -c h264_vaapi -d /dev/dri/card0`: **~75% CPU** (still copies/converts frames via CPU), +88% GPU 3D, +23% GPU Video, visible stuttering.
  * `wl-screenrec` (zero-copy `DMA-BUF` → GPU VA-API): **~2.5% CPU**, +91% GPU 3D, +30% GPU Video, smooth with no visible stuttering.
* **Other engines (`gpu-screen-recorder`, `OBS Studio`, `GStreamer` `pipewiresrc`+`vah264enc`, `Kooha`, `SimpleScreenRecorder`, `vokoscreenNG`, `kpipewire`, direct Rust):** Controlled, apples-to-apples Linux desktop benchmarks across identical hardware are **UNVERIFIED**. Community reports on `r/linux_gaming` commonly cite ~0–3% FPS impact for `gpu-screen-recorder` vs. ~5–15% for OBS Studio during gaming, and the `wl-screenrec` result confirms the architectural rule that matters for Sky Shot: **keeping `DMA-BUF` frames on the GPU (`~2.5%` CPU) vs. copying frames through system RAM (`~75%` CPU) or encoding on CPU (`~500%` CPU) is the dominant cost factor.**

---

## 3. Linux's Built-in Recorders (GNOME & KDE Spectacle)

### 3.1 GNOME Built-in Recorder (`Ctrl+Shift+Alt+R` / Screenshot UI)
* **Implementation:** GNOME Shell's `org.gnome.Shell.Screencast` service (`screencastService.js` in `gnome-shell`) runs **GStreamer** pipelines (`PIPELINES` array) ([GNOME Shell Issue #9165](https://gitlab.gnome.org/GNOME/gnome-shell/-/issues/9165)).
* **Pipeline, codec, container, & HW encoding status:**
  * Historically defaulted to CPU `vp8enc` into WebM (`webmmux`).
  * Recent GNOME releases added hardware-accelerated DMA-BUF VA-API H.264 pipelines (`vah264enc` / `vaapih264enc`) ahead of the `vp8enc` / `openh264enc` software fallbacks, with VA-API rate-control fixes for high-DPI/4K file bloat still landing in **GNOME 50.x** (GNOME 50.2).
* **Audio support:** **None natively.** `org.gnome.Shell.Screencast` records video only; users have to install third-party shell extensions (e.g., *Screencast extra Feature*) for audio.
* **Third-party control:** **No.** `org.gnome.Shell.Screencast` is a private internal Shell D-Bus service. GNOME has moved to hardcoded sender allowlists / D-Bus policies blocking unprivileged third-party apps from calling private Shell/Mutter screencast endpoints (forcing third-party apps onto `org.freedesktop.portal.ScreenCast`). Moreover, if the calling D-Bus client exits (like `gdbus`), the recording immediately aborts.

### 3.2 KDE Spectacle
* **Implementation:** Uses **`kpipewire`** (`libKPipeWireRecord.so`) backed by KWin's Wayland screencast protocol and **FFmpeg `libavcodec`**, supporting hardware VA-API or software encoding into **WebM** (VP8/VP9/AV1) and **MP4** (H.264).
* **Wayland vs. X11:** Wayland-only for screen recording (disabled on X11).
* **Audio support:** Historically video-only (KDE Bug #474798); native mic + system audio recording in Spectacle only arrived in **KDE Plasma 6.8 (October 2026)**, meaning Ubuntu 22.04/24.04, Debian 12, and older Plasma installs have no audio in Spectacle.
* **Third-party control:** Exposes `org.kde.Spectacle` over D-Bus (e.g., `RecordRegion`, `bringToFront`), **but** it only works on KDE Plasma Wayland, lacks Sky Shot's 3-track audio, pause/resume, and fMP4 crash-recovery workflow, and fails on older Plasma releases or GNOME/Sway/Hyprland/X11.

### 3.3 Verdict
Neither built-in recorder is a viable substitute for building our own pipeline.

---

## 4. Practical Traps for Shipping on Linux

### 4.1 Default Package Availability by Distro

| Component | Ubuntu 22.04 LTS | Ubuntu 24.04 LTS | Fedora Workstation (40–44) | Arch Linux | Debian 12 (Bookworm) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Audio Server** | **PulseAudio** (PipeWire `0.3.48` partial, ScreenCast only) | **PipeWire** + WirePlumber + `pipewire-pulse` | **PipeWire** + WirePlumber + `pipewire-pulse` | User choice (standard: `pipewire` + `pipewire-pulse`) | **PipeWire** + `pipewire-pulse` on GNOME; PulseAudio/ALSA on some non-GNOME spins |
| **GStreamer Version** | **1.20.x** (`vaapih264enc` only; **no `vah264enc`**) | **1.24.x** (`vah264enc` in `plugins-bad`) | **1.24+ / 1.26+** (`vah264enc` in `plugins-bad-free`) | Rolling latest (`1.24+`, `vah264enc`) | **1.22.x** (`vah264enc` in `plugins-bad`) |
| **`gst-plugins-base` & `-good`** (`mp4mux`, `ximagesrc`, `pulsesrc`, `videorate`, `videocrop`, `audiomixer`) | Installed / `main` | Installed / `main` | Installed | Optional / user-installed | Installed on desktop tasks |
| **`gstreamer-pipewire`** (`pipewiresrc`) | **Not default** (`gstreamer1.0-pipewire`) | **Installed by default** | Installed by default | Optional (`gst-plugin-pipewire`) | Installed on GNOME desktop |
| **`gst-plugins-bad`** (`vah264enc`, `nvh264enc`, `openh264enc`) | `universe` (not strict `ubuntu-desktop` dep) | `universe` (often pulled by desktop deps, not guaranteed on minimal) | `gstreamer1-plugins-bad-free` + `gstreamer1-plugin-openh264` | Optional (`gst-plugins-bad`) | Optional (`gstreamer1.0-plugins-bad`) |
| **`gst-plugins-ugly`** (`x264enc`) & **`gst-libav`** (`avenc_aac`) | **Not default** (`multiverse`/`universe`) | **Not default** | **Not default** (requires RPM Fusion) | Optional (`gst-plugins-ugly`, `gst-libav`) | **Not default** |
| **Mesa H.264/HEVC VA-API** | Enabled | Enabled | **Stripped in stock Mesa** (needs RPM Fusion `freeworld`) | **Enabled in `extra/mesa`** | Enabled |

### 4.2 The Fedora Mesa Patent Trap (and RPM Fusion Fix)
Fedora strips patented hardware codecs (`h264dec`, `h264enc`, `h265dec`, `h265enc`, `vc1dec`) from its official Mesa packages. Intel users get hardware H.264/HEVC via `intel-media-driver` (or non-free media driver), **but AMD GPU users on stock Fedora have zero VA-API H.264/HEVC hardware encoding** until they enable RPM Fusion (`free` + `nonfree`) and install the `freeworld` drivers:
* **Fedora ≤ 43:** `sudo dnf swap mesa-va-drivers mesa-va-drivers-freeworld`
* **Fedora 44+:** Upstream packaging folded `mesa-va-drivers` back into `mesa-dri-drivers`, so `dnf swap` fails; the fix is `sudo dnf install mesa-va-drivers-freeworld` (plus `sudo dnf swap mesa-vulkan-drivers{,-freeworld}` if needed).
* **Fallback implication for Sky Shot:** Because Fedora ships `gstreamer1-plugin-openh264` (`fedora-cisco-openh264`) by default, Sky Shot should probe encoders in order—hardware (`vah264enc` / `vaapih264enc` / `nvh264enc`) → `openh264enc` → `x264enc`—and surface an actionable tooltip on Fedora when VA-API H.264 is missing (*"Install `mesa-va-drivers-freeworld` from RPM Fusion for AMD hardware encoding"*).
* **AAC encoder trap on Linux:** Unlike Windows/macOS, Linux ships **no** built-in OS AAC library. `avenc_aac` lives in `gst-libav` (absent by default on Ubuntu/Fedora), `fdkaacenc` is disabled in Ubuntu/Fedora official repos, and `voaacenc` is absent on several distros. Sky Shot can either (a) probe `avenc_aac` / `fdkaacenc` / `voaacenc` in GStreamer, or (b) encode AAC in Rust via a pure-Rust MIT crate (such as `oxideav-aac`) or `dlopen`/`fdk-aac-rs` into `muxide::FragmentedMuxer`, or offer Opus fallback inside MKV/WebM when AAC plugins are absent.

### 4.3 NVIDIA on Wayland
* **No VA-API encoding:** NVIDIA's proprietary Linux driver does **not** implement VA-API encoding. The community `libva-nvidia-driver` wraps NVDEC for **hardware decoding only**—do not try `vah264enc`/`vaapih264enc` on NVIDIA.
* **Must use NVENC:** Use GStreamer `nvh264enc` (`nvcodec` in `gst-plugins-bad`) or direct NVENC (`libnvidia-encode.so.1`).
* **DMA-BUF & Explicit Sync friction:** Historically, even when PipeWire delivered `DMA-BUF` frames from a Wayland compositor, NVIDIA's driver struggled to ingest external DMA-BUFs directly into NVENC without a CPU/SHM copy, and pre-555 drivers suffered flickering/sync issues without Wayland explicit sync (`linux-drm-syncobj-v1`). Newer drivers (555+ explicit sync, R610+ modifier improvements) improve this, **but Sky Shot must always advertise `memfd`/SHM alongside `DMA-BUF` in PipeWire/GStreamer caps** so NVIDIA Wayland systems never stall negotiating modifiers.

### 4.4 AppImage Bundling vs. Runtime Loading (`dlopen`) on an Ubuntu 22.04 Build
Building on **Ubuntu 22.04** keeps `glibc` (`2.35`) compatible with Ubuntu 22.04+, Debian 12+, Fedora, and Arch—**if** you avoid bundling host-coupled graphics and audio drivers:
* **Rule 1 — NEVER bundle Mesa, `libGL*`, `libEGL*`, `libdrm*`, `libgbm*`, `libva*`, `dri/`, or `libwayland-client*` in the AppImage:** An Ubuntu 22.04 Mesa/`libva` binary inside `AppDir/usr/lib/` will ABI-mismatch newer host kernels/Mesa on Fedora/Arch/Ubuntu 24.04+ and crash or fall back to CPU rendering. Always purge these from `AppDir` after `linuxdeploy`.
* **Rule 2 — Don't link `pipewire-rs` (`0.10.1`) at compile time on Ubuntu 22.04 if avoidable, and don't hard-link GStreamer `1.22+` APIs:**
  * Option A (cleanest for `.deb`/`.rpm` + `AppImage`): Keep `zbus` (already in `Cargo.toml`) for the portal, and use **`gstreamer-rs` (`0.25.4`) targeting the `v1_20` baseline** (or `dlopen` `libgstreamer-1.0.so.0` / an optional helper process) so `screenshot-app` itself compiles cleanly on Ubuntu 22.04 (`GStreamer 1.20.3`) and checks element availability (`vah264enc` vs `vaapih264enc` vs `nvh264enc` vs `openh264enc` vs `x264enc`) dynamically at runtime!
  * Option B (AppImage self-containment): Tauri v2's `tauri.conf.json` has `"bundle": { "linux": { "appimage": { "bundleMediaFramework": true } } }`. If enabled, it bundles GStreamer + plugins (increasing AppImage size substantially), **but** you still must strip `libva*`/`dri/`/`libGL*`/`libEGL*` and configure `GST_PLUGIN_PATH_1_0` / `SPA_PLUGIN_DIR` cleanly in `AppRun` so bundled `libpipewire` / GStreamer doesn't clash with host SPA/VA-API drivers. Relying on host GStreamer (and showing a one-line install hint if `gstreamer1.0-plugins-bad` is missing in an AppImage, while declaring exact dependencies in `.deb`/`.rpm`) avoids AppImage GStreamer/Mesa ABI hell completely.
* **FUSE trap:** Ubuntu 22.04 users need `libfuse2` to launch AppImages, while Ubuntu 24.04+ users need `libfuse2t64`.

### 4.5 Flatpak (Future Flathub Target)
Flatpak solves almost every distro packaging headache above:
* **Runtime & Extensions:** `org.freedesktop.Platform` ships synchronized GStreamer (`base`/`good`/`bad`/`ugly`) and PipeWire libraries. Codecs and GPU backends come from official runtime extensions (`org.freedesktop.Platform.openh264`, `org.freedesktop.Platform.GStreamer.gstreamer-vaapi`, `org.freedesktop.Platform.GStreamer.Codecs`, plus host-matched NVIDIA GL extensions).
* **Permissions (`finish-args`):** `--socket=wayland`, `--socket=x11` (or `fallback-x11`), `--filesystem=xdg-run/pipewire-0` (or `--socket=pipewire` on newer Flatpak), `--socket=pulseaudio`, `--device=dri` (or `--device=all`), `--share=ipc`. `org.freedesktop.portal.ScreenCast` works natively inside the Flatpak sandbox without extra permissions.

---

## 5. Wayland Specifics (`org.freedesktop.portal.ScreenCast`)

Sky Shot already implements `org.freedesktop.portal.Screenshot` using `zbus 5` in [screens.rs](../../../src-tauri/src/screens.rs#L228-L312). Recording uses the sibling interface `org.freedesktop.portal.ScreenCast` ([ScreenCast Portal Spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html))—either directly over `zbus 5` or via `ashpd` (`0.14.3`).

### 5.1 Source Types, Cursor Modes & Restore Tokens
* **`AvailableSourceTypes` (bitmask `u32`):**
  * `1` = `MONITOR` (physical/logical display)
  * `2` = `WINDOW` (individual app window, tracks moved/occluded window)
  * `4` = `VIRTUAL` (virtual display)
* **`AvailableCursorModes` (bitmask `u32`):**
  * `1` = `HIDDEN`
  * `2` = `EMBEDDED` (cursor drawn into video frames)
  * `4` = `METADATA` (cursor sent as PipeWire stream metadata)
* **`persist_mode` & `restore_token` (ScreenCast interface v4+):**
  * Pass `persist_mode = 2` (*persist until explicitly revoked*, or `1` while app runs) in `SelectSources`.
  * `Start` returns a `restore_token` string alongside the stream `node_id` and `size`/`position` metadata.
  * **Critical single-use rule:** A `restore_token` is **single-use**. Passing it to `SelectSources` on the next recording skips the portal picker dialog, invalidates that token, and causes `Start` to issue a **fresh `restore_token`**. Sky Shot must save the latest token after every `Start` response (and clear it + re-prompt gracefully if the portal rejects a stale/revoked token).

### 5.2 Area Recording on Wayland
The `ScreenCast` portal has **no native "region/area" source type**. To support Sky Shot's Area recording on Wayland:
1. Reuse Sky Shot's existing `portal_screenshot()` + fullscreen selection overlay flow (or let the user draw the area first so they see a frozen/live frame and pick exact logical coordinates per monitor, as `screens.rs` already computes with `crop_desktop`).
2. Request a `MONITOR` stream for the target monitor (passing `restore_token` if available, or `multiple: false` scoped to `MONITOR`).
3. Map the selected area rectangle to the incoming PipeWire stream's physical pixel dimensions (using the portal stream's `size` property + GDK monitor scale factor, rounded to **even width/height** for H.264 encoders), and crop **on the GPU** (`vapostproc` / `vaapipostproc` / `videocrop` in GStreamer) before encoding.

### 5.3 Hiding Sky Shot's Own Stop/Pause Floating Window
* **Wayland:** **Not possible via any standard API.** Neither `xdg-desktop-portal` nor Mutter/KWin/wlroots exposes an `exclude_windows` flag or window-affinity property (unlike Windows `SetWindowDisplayAffinity` or macOS `SCContentFilter` exclusions). When recording a `MONITOR`, the compositor copies the final composited display including Sky Shot's own floating bar. (Only `WINDOW` capture naturally excludes other windows.)
* **X11:** **Also not reliably possible for Monitor/Area capture.** `XSHM` / `x11grab` reads the composited root framebuffer, so any visible floating window on screen is captured (`_NET_WM_STATE_SKIP_CAPTURE` has no universal adoption, and `override_redirect` does not hide a window from root grabs). Only `XComposite` single-window capture excludes other windows.
* **Design workaround for Sky Shot:**
  * When recording **Area**, position the Stop/Pause/Timer pill **outside the recorded crop rectangle** (so it is visible to the user but cropped out of the video).
  * When recording **Full Screen** on Linux, collapse controls into the **system tray icon** (with Pause/Stop menu items + live recording dot), **desktop notification action**, and **global hotkeys** (plus the DE's built-in Wayland top-bar sharing indicator), hiding the floating overlay window during full-screen capture.

---

## 6. Audio on Linux (System Sound + Mic as Separate Tracks from Rust)

Sky Shot's Windows recorder outputs **3 audio tracks** (Track 1: Mixed, Track 2: Microphone, Track 3: System Sound) in 48 kHz AAC-LC alongside CFR video in fMP4 → fast-start MP4 ([audio-and-file.md](./audio-and-file.md)).

### 6.1 Portal Audio vs. PulseAudio / PipeWire
* `xdg-desktop-portal` `ScreenCast` **does not deliver audio**—audio capture must be opened independently.
* **Why targeting the PulseAudio client API (`libpulse` / GStreamer `pulsesrc`) is the best compatibility choice:**
  * **Ubuntu 22.04** runs **PulseAudio 15.99** for audio (its PipeWire 0.3.48 only handles ScreenCast). Native PipeWire audio capture fails there.
  * **Ubuntu 24.04, Debian 12 (GNOME), Fedora, and Arch** run PipeWire with **`pipewire-pulse`**, which transparently translates `libpulse` calls to PipeWire nodes (mapping sink monitors to PipeWire's `PW_KEY_STREAM_CAPTURE_SINK` / `stream.capture.sink`).
  * Thus, **one PulseAudio client path works across every target distro**, whereas `pipewire-rs` fails on Ubuntu 22.04 headers and misses Ubuntu 22.04's default PulseAudio server.

### 6.2 Rust Options for Capturing Mic + System Monitor Simultaneously
1. **GStreamer `pulsesrc` (inside the recording pipeline):**
   * **System sound:** `pulsesrc device="@DEFAULT_MONITOR@"` (or explicit `*.monitor` device from `pactl`/Pulse introspection) → `audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2`.
   * **Mic:** `pulsesrc` (default source) → `audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2`.
   * **3 tracks:** `tee` both into `audiomixer` → Track 1 (mixed), plus raw branches for Track 2 (mic) and Track 3 (system), all muxed into `mp4mux` (which supports multiple audio pads).
   * *Caveat:* Make sure `pulsesrc` silence/cork behavior during silent desktop periods doesn't stall pipeline preroll (or pair with `audiotestsrc is-live=true volume=0` mixed into `audiomixer` as a continuous clock anchor, analogous to Sky Shot's Windows silence-padding rule!).
2. **`libpulse-binding` (`2.30.1`, `MIT OR Apache-2.0`) directly in Rust (or `dlopen` `libpulse.so.0`):**
   * Supports PulseAudio ≥ 8.0 out of the box (Ubuntu 22.04 has 15.99), zero `pipewire-rs` header issues, and captures raw `f32le` 48 kHz stereo PCM directly from both `@DEFAULT_MONITOR@` and default mic into Rust—giving Sky Shot identical timestamping (`CLOCK_MONOTONIC`), `rubato` drift compensation, soft limiting, and pause/resume offset logic as Windows, feeding either `muxide::FragmentedMuxer` or GStreamer `appsrc`.
3. **`cpal` (`0.18` with `pulseaudio` feature):**
   * Enumerates input devices containing `"monitor"`, **but** requires `libasound2-dev` at build time and has less explicit control over `@DEFAULT_MONITOR@` / hot-plug default-sink switching than `libpulse-binding`.

---

## 7. Engine Comparison Table

| Engine | License | Wayland | X11 | HW Encode (NVIDIA / AMD / Intel) | CPU Cost | On-Disk Availability by Distro | Rust Usability | Fit for an MIT App |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **OBS Studio pipeline (`libobs` + plugins)** | **GPL-2.0-or-later** | Yes (Portal + PipeWire DMA-BUF) | Yes (XSHM / XComposite) | **Yes / Yes (VA-API) / Yes (VA-API & oneVPL)** *(No upstream Linux AMF)* | Moderate–High (compositor + UI; ~5–15% game FPS impact anecdotal, **UNVERIFIED**) | Installed as app, not a system library | **Unusable** (GPL C/C++ monolith) | **Poor** (GPL incompatible; too heavy) |
| **GStreamer (`pipewiresrc` + `ximagesrc` + `va`/`nvcodec` + `mp4mux`)** | **LGPL-2.1+** (core/good/bad); `x264enc` in `ugly` is GPL; `gstreamer-rs` is **MIT OR Apache-2.0** | Yes (`pipewiresrc` + DMA-BUF via `zbus` portal) | Yes (`ximagesrc`) | **Yes (`nvh264enc`) / Yes (`vah264enc`/`vaapih264enc`) / Yes (`vah264enc`/`vaapih264enc`)** | **Low** when zero-copy (`DMA-BUF`→VAAPI/NVENC, exact % **UNVERIFIED**); High on CPU fallback | Core/base/good pre-installed on Ubuntu/Debian/Fedora; `pipewire`/`bad`/`ugly`/`libav` vary (Ubuntu 22.04 capped at 1.20) | **High** (`gstreamer` `0.25.4`, supports `v1_20` build baseline) | **Best** (MIT-clean bindings, runtime element probing, all 3 GPU vendors) |
| **FFmpeg `libav*` / CLI (`ffmpeg-next` / sidecar)** | **LGPL-2.1+ / GPL-2+** (if `--enable-gpl` / `x264`) | **No native PipeWire video indev** | Yes (`x11grab`) or root `kmsgrab` (no cursor) | **Yes (`h264_nvenc`) / Yes (`h264_vaapi`) / Yes (`h264_vaapi`)** | Low with `kmsgrab`+HW (**UNVERIFIED**); High/stuttery with `x11grab` at 1440p/4K | Not installed by default on Ubuntu/Fedora/Debian; Fedora `ffmpeg-free` lacks H.264/HEVC | **Medium–Poor** (`ffmpeg-next` `9.1.0` complex C build; CLI sidecar 40–100 MB) | **Poor** (no Wayland capture, heavy bundle/license risk) |
| **Direct Rust (`pipewire` `0.10.1` + `cros-libva` `0.0.13` + NVENC)** | **MIT / Apache-2.0** | Yes (with `zbus`/`ashpd`) | Separate `x11rb` XSHM code needed | **Manual CUDA/NVENC / Yes (`cros-libva`) / Yes (`cros-libva`)** | **Lowest** if zero-copy (~2.5% benchmarked on `wl-screenrec` VA-API path) | `libpipewire` & `libva` headers **too old on Ubuntu 22.04** for modern `bindgen` crates | **Low–Medium** (immature ecosystem, breaks Ubuntu 22.04 CI, no X11/NVENC/color-convert) | **Medium-Low** (huge maintenance burden, breaks oldest-glibc CI) |
| **`gpu-screen-recorder`** | **GPL-3.0-only** | Yes (`-w portal`) or root `gsr-kms-server` | Yes (X11 / NvFBC) | **Yes (NVENC) / Yes (VA-API/AMF) / Yes (VA-API)** | Very low (~0–3% FPS loss anecdotal, **UNVERIFIED**) | Not pre-installed (3rd-party / Flathub) | **Unusable** (GPL-3.0 C binary) | **Incompatible** (GPL-3.0; KMS needs `CAP_SYS_ADMIN` root helper) |
| **`wf-recorder` / `wl-screenrec`** | **MIT** (`wf-recorder`) / **MIT/Apache** (`wl-screenrec`) | **wlroots-only** (Sway/Hyprland; **fails GNOME/KDE**) | **No** | **No NVENC** (FFmpeg VA-API / CPU) | `wf-recorder`: ~500% CPU (SW) / ~75% CPU (VA-API); **`wl-screenrec`: ~2.5% CPU** (4Kp60 i9-11900H) | Not pre-installed | N/A (standalone CLI tools) | **Incompatible** (fails on GNOME & KDE & X11) |
| **`Kooha`** | **GPL-3.0** | Yes (Portal + GStreamer) | Partial (via GStreamer/Portal) | Depends on GStreamer plugins | Low–Moderate (GStreamer; **UNVERIFIED**) | Not pre-installed | N/A (GPL-3.0 app) | **Incompatible** (GPL-3.0; validates our GStreamer design) |
| **`SimpleScreenRecorder`** | **GPL-3.0+** | **No** (XWayland broken) | Yes (XSHM / GL inject) | Via FFmpeg (mostly CPU `x264` defaults) | High on CPU `x264` (**UNVERIFIED**) | Not pre-installed; effectively unmaintained | N/A | **Incompatible** (GPL-3.0+, X11-only) |
| **`vokoscreenNG`** | **GPL-2.0** | Yes (GStreamer + Portal) | Yes (GStreamer) | Via GStreamer | Moderate–High (**UNVERIFIED**) | Not pre-installed | N/A | **Incompatible** (GPL-2.0, Qt GUI app) |
| **KDE `kpipewire`** | **LGPL-2.1+** | Yes (KWin/Portal) | **No** | Via FFmpeg `libavcodec` (VA-API/SW) | Low with VA-API (**UNVERIFIED**) | KDE Plasma only | **Poor** (C++/Qt6 KDE Frameworks FFI) | **Poor** (Qt/KDE-coupled, no X11) |

---

## 8. Ranked Top 3 for Sky Shot

### 1. Portal (`zbus 5`) + Runtime-Probed GStreamer (`gstreamer-rs` `v1_20` baseline) + PulseAudio (`pulsesrc` / `libpulse-binding`)
**Why #1:** Sky Shot already uses `zbus 5` and `x11rb` on Linux and builds on Ubuntu 22.04 (`GStreamer 1.20.3`, `libpulse 15.99`). Targeting `gstreamer-rs` `0.25.4` with the `v1_20` feature flag compiles cleanly on Ubuntu 22.04 without touching `pipewire-rs` headers, while dynamically probing elements at runtime lets Sky Shot use zero-copy `pipewiresrc` → `vapostproc`/`vah264enc` on modern distros (Ubuntu 24.04+, Fedora+RPM Fusion, Arch, Debian 12+), fall back to `vaapih264enc` on Ubuntu 22.04, use `nvh264enc` on NVIDIA Wayland/X11, use `ximagesrc` on X11, and fall back to `openh264enc`/`x264enc` if no hardware encoder exists. It handles `DMA-BUF` with `memfd` fallback, `videocrop`, `videorate` (CFR), 3-track audio via `pulsesrc` (`@DEFAULT_MONITOR@` + default mic, working on both PulseAudio and `pipewire-pulse`), pause/resume, and `mp4mux fragment-duration=2000 streamable=true` (or `appsink` → `muxide::FragmentedMuxer` for identical Windows/Linux fast-start soft-remuxing).

### 2. Hybrid: `zbus` Portal + `dlopen` `libpipewire-0.3.so.0` / `libpulse.so.0` + `muxide::FragmentedMuxer` (with GStreamer or `openh264`/VA-API)
**Why #2:** If AppImage users frequently lack `gstreamer1.0-plugins-bad` / `gstreamer1.0-libav` on bare systems and bundling GStreamer in the AppImage causes too much bloat or plugin friction, Sky Shot can keep `zbus` + `dlopen`ed `libpulse` for 3-track audio + `muxide::FragmentedMuxer` in Rust (sharing the exact same fMP4 → fast-start MP4 remuxer and `oxideav-aac`/AAC pipeline as Windows/macOS), while using `gst-launch`/GStreamer (or later `dlopen`ed `libva`) strictly for video capture/encode. It trades higher engineering effort for 100% identical container/audio behavior with Windows and zero compile-time C header dependencies.

### 3. Direct Rust (`zbus` + `pipewire` `0.10.1` + `cros-libva` `0.0.13` + `libpulse-binding` + `muxide`)
**Why #3:** Technically capable of `wl-screenrec`-class `~2.5%` CPU efficiency on Intel/AMD Wayland, **but** currently ranks third because `pipewire-rs` and `cros-libva` break Ubuntu 22.04 CI headers, omit NVIDIA NVENC and X11 capture, and require writing custom GPU color-conversion (`BGRA`→`NV12`) and scaling/cropping shaders in Vulkan/EGL. It only makes sense later if Sky Shot drops Ubuntu 22.04 as its build floor (or moves to Flatpak-first) and wants zero external multimedia runtime dependencies.

### What Would Change This Ranking
* **Moving Linux builds to Flatpak-first (or dropping Ubuntu 22.04 for Ubuntu 24.04+):** Would remove the `libpipewire-0.3-dev` `0.3.48` / GStreamer `1.20` ceiling and make Flatpak `#1` for distribution, though GStreamer would still beat raw `cros-libva` because of NVIDIA NVENC (`nvh264enc`) + X11 (`ximagesrc`) parity.
* **Upstream FFmpeg shipping a native PipeWire/Portal video input device** *or* **GStreamer `mp4mux` / `avenc_aac` missing too often on user machines:** If missing distro `gstreamer1.0-plugins-bad`/`libav` packages prove too painful for `.AppImage` users, **#2** (keeping AAC + `muxide` inside Sky Shot and only using minimal runtime plugins or bundled `openh264` + `VA-API`) would overtake **#1**.
* **`cros-libva` + `libpipewire` switching to `dlopen` / header-free FFI:** Would eliminate the Ubuntu 22.04 build blocker and make **#3** much more attractive for AMD/Intel-only ultra-lightweight capture.

---

## Sources

* **Sky Shot codebase & prior research:** [Cargo.toml](../../../src-tauri/Cargo.toml), [screens.rs](../../../src-tauri/src/screens.rs), [video-pipeline.md](./video-pipeline.md), [audio-and-file.md](./audio-and-file.md)
* **OBS Studio source & license:** [obsproject/obs-studio](https://github.com/obsproject/obs-studio), [COPYING (GPL-2.0-or-later)](https://github.com/obsproject/obs-studio/blob/master/COPYING), [plugins/linux-pipewire](https://github.com/obsproject/obs-studio/tree/master/plugins/linux-pipewire) (`pipewire.c`, `screencast-portal.c`, `linux-pipewire.c`), [plugins/linux-capture](https://github.com/obsproject/obs-studio/tree/master/plugins/linux-capture) (`xshm-input.c`, `xcomposite-input.c`), [plugins/obs-ffmpeg](https://github.com/obsproject/obs-studio/blob/master/plugins/obs-ffmpeg/CMakeLists.txt) (`obs-ffmpeg-vaapi.c`, `obs-ffmpeg-nvenc.c`, `obs-ffmpeg-mux.c`), [plugins/obs-qsv11/obs-qsv11.c](https://github.com/obsproject/obs-studio/blob/master/plugins/obs-qsv11/obs-qsv11.c), [plugins/obs-outputs](https://github.com/obsproject/obs-studio/tree/master/plugins/obs-outputs), [OBS Hybrid MP4 Blog](https://obsproject.com/blog/obs-studio-hybrid-mp4), [obs-pipewire-audio-capture](https://github.com/dimtpap/obs-pipewire-audio-capture)
* **Portals, PipeWire & Wayland:** [xdg-desktop-portal ScreenCast Spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html), [ashpd](https://github.com/bilelmoussaoui/ashpd), [pipewire crate](https://crates.io/crates/pipewire)
* **GStreamer & Rust bindings:** [gstreamer-rs](https://gitlab.freedesktop.org/gstreamer/gstreamer-rs), [GStreamer `vah264enc`](https://gstreamer.freedesktop.org/documentation/va/vah264enc.html), [GStreamer `nvh264enc`](https://gstreamer.freedesktop.org/documentation/nvcodec/nvh264enc.html), [GStreamer `mp4mux`](https://gstreamer.freedesktop.org/documentation/isomp4/mp4mux.html), [GStreamer `ximagesrc`](https://gstreamer.freedesktop.org/documentation/ximagesrc/ximagesrc.html), [GStreamer `videorate`](https://gstreamer.freedesktop.org/documentation/videorate/videorate.html), [GStreamer `videocrop`](https://gstreamer.freedesktop.org/documentation/videocrop/videocrop.html), [GStreamer `audiomixer`](https://gstreamer.freedesktop.org/documentation/audiomixer/audiomixer.html)
* **Other engines & benchmarks:** [`wl-screenrec` README benchmark](https://github.com/russelltg/wl-screenrec), [`gpu-screen-recorder`](https://git.dec05eba.com/gpu-screen-recorder), [`cros-libva`](https://crates.io/crates/cros-libva), [`libpulse-binding`](https://crates.io/crates/libpulse-binding), [`cpal`](https://github.com/RustAudio/cpal), [`oxideav-aac`](https://lib.rs/crates/oxideav-aac), [`fdk-aac-rs`](https://crates.io/crates/fdk-aac-rs)
* **Built-in recorders:** [GNOME Shell Screencast Issue #9165](https://gitlab.gnome.org/GNOME/gnome-shell/-/issues/9165), [KDE Spectacle / KPipeWire](https://invent.kde.org/plasma/kpipewire)
* **Distros, Packaging & NVIDIA:** [RPM Fusion Howto/Multimedia](https://rpmfusion.org/Howto/Multimedia), [Arch Linux Wiki: Hardware video acceleration](https://wiki.archlinux.org/title/Hardware_video_acceleration), [libva-nvidia-driver](https://github.com/elFarto/nvidia-vaapi-driver), [Tauri v2 AppImage & Linux Bundle Docs](https://v2.tauri.app/distribute/appimage/)
