# Sky Shot Screen Recorder — Product Research (Topic C)

**Quick context:** Sky Shot is a lightweight Tauri 2 screenshot app (MIT-licensed, Rust core + TypeScript UI, Windows first plus macOS and Linux) ([Sky Shot Cargo.toml](../../../src-tauri/Cargo.toml)). Adding video recording that feels simpler than OBS and stays fast while you do heavy work means copying what makes quick recorders effortless—and avoiding the traps that slow them down.

> **Verification note:** All claims below include source URLs and versions/dates where available (preferring 2025–2026). Any metric or detail that could not be verified from an observed source is explicitly marked **UNVERIFIED**.

---

## 1. The 11 Recorders People Pick Over OBS

### 1.1 ShareX (Windows)
* **Version / Date:** `v22.5.0` (2026-11-26); major UI & native recording rewrite landed in `v22.0.0` (2026-10-20) ([ShareX Releases](https://github.com/ShareX/ShareX/releases), [ShareX Changelog](https://getsharex.com/changelog)).
* **How you start/stop:** Press a global hotkey (e.g., `Ctrl + Shift + Print Screen` or custom), drag/pick an area, and press the same hotkey or click the bar/tray icon to stop ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1m486e3/possible_to_have_sharex_start_screen_recording/)). `v22.0.0` added a compact recorder bar with a "Restart" button and start delay toggle ([ShareX Changelog](https://getsharex.com/changelog)).
* **Region vs window vs full screen:** Supports custom drag region, window snap, and full screen ([ShareX Changelog](https://getsharex.com/changelog)).
* **Audio options:** Historically required manual FFmpeg setup and virtual audio drivers to capture system sound, which caused constant Reddit support threads ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/14fj5or/how_do_i_record_with_sound/)). `v22.0.0` (2026-10-20) added built-in system audio and mic toggles without relying on FFmpeg ([ShareX Changelog](https://getsharex.com/changelog)).
* **Output format:** Defaults to **MP4 (H.264)**; also supports GIF, WebM, and custom FFmpeg codecs like HEVC/AV1 ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1og2b4r/recommended_video_format_for_screen_recordings_to/)). `v22.0.0` added a built-in video and GIF trimmer ([ShareX Changelog](https://getsharex.com/changelog)).
* **Praise & complaints:** Praised for being free, fast for short clips, and having instant upload/copy workflows; criticized for a confusing default 2–3s start delay and historically broken out-of-the-box system audio ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1m486e3/possible_to_have_sharex_start_screen_recording/), [Reddit r/sharex](https://www.reddit.com/r/sharex/comments/14fj5or/how_do_i_record_with_sound/)). Note: the devs warned `v22.0.0` could be less stable during the rewrite ([ShareX Changelog](https://getsharex.com/changelog)).
* **Performance reputation:** Very light tray footprint; FFmpeg CPU encoding (`libx264`) can choke 1080p60/4K unless switched to hardware encoding (NVENC/QSV/AMF) or `v22+` native capture ([ShareX Changelog](https://getsharex.com/changelog), [Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1og2b4r/recommended_video_format_for_screen_recordings_to/)). Exact 1080p60 CPU/GPU/RAM lab numbers: **UNVERIFIED**.

### 1.2 Windows Snipping Tool (Windows 11)
* **Version / Date:** Built into Windows 11 (current Microsoft Support docs, checked 2026) ([Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots)).
* **How you start/stop:** Press `Win + Shift + R` (or open Snipping Tool -> Record -> New), drag a box, click **Start**, then click **Stop** on the small floating bar ([Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots)). **No Pause button** in the standard recorder ([Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots)).
* **Region vs window vs full screen:** Custom rectangular region (drag to cover a window or full monitor if needed) ([Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots), [Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)).
* **Audio options:** Simple mic toggle and system audio toggle mixed into one track; no multi-track separation ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)).
* **Output format:** **MP4**, saved to `Videos\Screen Recordings`, with an "Edit in Clipchamp" handoff for trimming ([Microsoft Learn](https://learn.microsoft.com/en-us/answers/questions/6085003/how-do-you-open-screen-recordings-in-snipping-tool), [Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots)).
* **Praise & complaints:** Praised for zero setup and letting you crop a specific region (unlike Game Bar); criticized for lacking pause, basic trimming without Clipchamp, and occasional system-audio permission hiccups ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)).
* **Performance reputation:** Built for quick bug reports and short UI clips rather than heavy long sessions ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)). Exact 1080p60 CPU/GPU/RAM numbers: **UNVERIFIED**.

### 1.3 Xbox Game Bar (Windows 10/11)
* **Version / Date:** Built into Windows 10/11 (Microsoft Support docs, checked 2026) ([Xbox Support](https://support.xbox.com/en-US/help/games-apps/game-setup-and-play/adjust-capture-settings-windows-10)).
* **How you start/stop:** Press `Win + Alt + R` to start/stop immediately, or `Win + G` to open the overlay Capture widget ([Xbox Support](https://support.xbox.com/en-US/help/games-apps/game-setup-and-play/adjust-capture-settings-windows-10)).
* **Region vs window vs full screen:** **Active foreground app/game window only.** Cannot drag a custom region and skips desktop/File Explorer ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)).
* **Audio options:** Mic + system/game audio baked into a single audio track; users complain about no multi-track audio and occasional mic/WASAPI routing bugs ([Reddit r/xbox](https://www.reddit.com/r/xbox/comments/jmvwg9/is_it_possible_to_record_through_multiple_audio/)).
* **Output format:** **MP4** (`Videos\Captures`), 30 fps or 60 fps, up to a 4-hour max clip length ([Xbox Support](https://support.xbox.com/en-US/help/games-apps/game-setup-and-play/adjust-capture-settings-windows-10)).
* **Praise & complaints:** Praised for one-hotkey convenience and tiny game FPS hit; hated for refusing to record desktop/custom regions and merging mic + Discord + game into one track ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/), [Reddit r/xbox](https://www.reddit.com/r/xbox/comments/jmvwg9/is_it_possible_to_record_through_multiple_audio/)).
* **Performance reputation:** Top-tier low FPS penalty in LTT Labs' Aug 2026 testing (-1 fps avg on both RTX 5060 and RX 9060 XT) ([LTT Labs](https://www.lttlabs.com/articles/2026/08/24/your-screen-recorder-wants-to-steal-your-frames), [Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/)).

### 1.4 Loom (Windows, macOS, Browser)
* **Version / Date:** Active cloud SaaS (pricing/features checked 2026; owned by Atlassian) ([Loom Pricing](https://www.loom.com/pricing)).
* **How you start/stop:** Click the desktop widget/tray icon or press a global shortcut; copies a shareable link to your clipboard as soon as you stop ([Loom Pricing](https://www.loom.com/pricing)).
* **Region vs window vs full screen:** Full desktop, single window, or custom region, with optional webcam bubble ([Loom Pricing](https://www.loom.com/pricing)).
* **Audio options:** Mic + system audio, plus background noise suppression ([Loom Pricing](https://www.loom.com/pricing)).
* **Output format:** Cloud link first. Free **Starter** plan caps quality at **720p**, max **5 minutes**, **25 videos**, and **blocks file downloads**; **Business** ($18/user/month monthly) unlocks unlimited length and **MP4** downloads ([Loom Pricing](https://www.loom.com/pricing)).
* **Praise & complaints:** Praised for instant link-on-stop, transcripts, and viewer comments; heavily criticized on Reddit for aggressive paywalls (720p / 5-min / 25-video cap) and surprise team-seat billing ([Reddit r/Software_Finder](https://www.reddit.com/r/Software_Finder/comments/1w27512/loom_price_increase_any_alternatives/)).
* **Performance reputation:** Cloud upload runs alongside or right after capture. Exact CPU/GPU/RAM numbers: **UNVERIFIED**.

### 1.5 CleanShot X (macOS only)
* **Version / Date:** `v5.0.4` (2026-11-24); major Studio Mode editor launched in `v5.0` (2026-09-01). Requires macOS 13.0+. $35 one-time or $10/user/mo annual Pro ([CleanShot Changelog](https://cleanshot.com/changelog), [CleanShot Pricing](https://cleanshot.com/pricing)).
* **How you start/stop:** Menu bar, global hotkey, or floating control ([CleanShot](https://cleanshot.com/)).
* **Region vs window vs full screen:** Custom drag area, window snap, or full screen ([CleanShot](https://cleanshot.com/)).
* **Audio options:** Simultaneous mic + native macOS system audio without third-party virtual drivers ([CleanShot](https://cleanshot.com/)).
* **Output format:** **MP4** (up to 4K) or **GIF**, plus one-click CleanShot Cloud link; `v5.0` adds smart zooms, smooth cursor, click highlights, keystroke display, and webcam bubble ([CleanShot](https://cleanshot.com/), [CleanShot Changelog](https://cleanshot.com/changelog)).
* **Praise & complaints:** Praised as the gold-standard all-in-one Mac capture tool; some Reddit users felt `v5.0` Studio Mode made quick trimming feel heavier than older versions ([Reddit r/SaaS](https://www.reddit.com/r/SaaS/comments/1wb0frt/i_tried_out_the_new_cleanshot_5_can_it_beat/)).
* **Performance reputation:** Uses Mac hardware encoding; heavy 4K exports can still take noticeable render time. Exact CPU/GPU/RAM numbers: **UNVERIFIED**.

### 1.6 Kap (macOS only)
* **Version / Date:** `v3.6.0` (2022-10-27; open-source MIT, Electron + Swift Aperture, requires macOS 12+) ([Kap Releases](https://github.com/wulkano/Kap/releases), [Kap](https://getkap.co/)).
* **How you start/stop:** Open from menu bar, drag/resize crop box, click Record (or hotkey), then stop to open an instant trim/export preview ([Kap](https://getkap.co/)).
* **Region vs window vs full screen:** Free-drag region, window, or full screen ([Kap](https://getkap.co/)).
* **Audio options:** Optional audio toggle ([Kap](https://getkap.co/)).
* **Output format:** **GIF, MP4, WebM, APNG**, plus upload plugins (Giphy, Streamable, etc.) ([Kap](https://getkap.co/)).
* **Praise & complaints:** Praised for clean, zero-bloat UI and MIT license; criticized for being mostly unmaintained since 2022 and feeling sluggish on modern macOS because of its older Electron stack ([Reddit r/MacOS](https://www.reddit.com/r/MacOS/comments/1v09m5f/i_modernized_kap_and_brought_it_back_to_life_for/)).
* **Performance reputation:** Electron overhead and slow startup reported on recent macOS versions ([Reddit r/MacOS](https://www.reddit.com/r/MacOS/comments/1v09m5f/i_modernized_kap_and_brought_it_back_to_life_for/)). Exact CPU/GPU/RAM numbers: **UNVERIFIED**.

### 1.7 ScreenToGif (Windows only)
* **Version / Date:** `v2.43.2` (2026-07-28; open-source, requires .NET 9 Desktop Runtime+) ([ScreenToGif Releases](https://github.com/NickeManarin/ScreenToGif/releases), [ScreenToGif README](https://raw.githubusercontent.com/NickeManarin/ScreenToGif/master/README.md)).
* **How you start/stop:** Position a hollow resizable frame over what you want to record, then use the toolbar or hotkeys (`F7`/`F8` default) to record, pause, and stop ([ScreenToGif README](https://raw.githubusercontent.com/NickeManarin/ScreenToGif/master/README.md)).
* **Region vs window vs full screen:** Custom frame region or snapped to a window/screen.
* **Audio options:** **None**—strictly visual recording, which is the #1 complaint on Reddit ([Reddit r/screentogif](https://www.reddit.com/r/screentogif/comments/11obmaj/record_video_with_sound/)).
* **Output format:** **GIF, APNG, MP4/WebM/MKV (via optional FFmpeg), PSD, PNG sequence**, always opening a frame-by-frame editor first ([ScreenToGif README](https://raw.githubusercontent.com/NickeManarin/ScreenToGif/master/README.md)).
* **Praise & complaints:** Loved for crisp, small GIFs and frame editing; criticized for no audio and huge RAM/disk spikes if you record long clips because raw frames are buffered for editing ([GitHub Issue #983](https://github.com/NickeManarin/ScreenToGif/issues/983)).
* **Performance reputation:** Light while idle, heavy RAM/CPU during long captures and GIF encoding ([GitHub Issue #983](https://github.com/NickeManarin/ScreenToGif/issues/983)). Exact 1080p60 comparative numbers: **UNVERIFIED**.

### 1.8 Bandicam (Windows flagship + macOS)
* **Version / Date:** `Bandicam 2027 v27.0.7.2687` (2026-10-15); major update `v27.0.6` (2026-09-09). Annual $33.26/yr or perpetual license; free tier has a watermark and 5-minute limit ([Bandicam Version History](https://www.bandicam.com/downloads/version_history/), [Bandicam Buy](https://www.bandicam.com/buy/)).
* **How you start/stop:** Hotkeys (`F12` start/stop, `F11` pause), auto-hiding main window, and timer/file-size auto-stop ([Bandicam Version History](https://www.bandicam.com/downloads/version_history/)).
* **Region vs window vs full screen:** Rectangle region, window, full screen, DirectX/OpenGL/Vulkan game hook, and webcam ([Bandicam Version History](https://www.bandicam.com/downloads/version_history/)).
* **Audio options:** Mic + system audio, **app-specific audio capture**, and option to save separate audio tracks (MP3/WAV) ([Bandicam Version History](https://www.bandicam.com/downloads/version_history/)).
* **Output format:** **MP4, AVI** (hardware NVENC/AMD VCE/Intel QuickSync), plus built-in trimming, smart zoom, webcam shapes, and AI transcription added in `v27.0.6` ([Bandicam Version History](https://www.bandicam.com/downloads/version_history/)).
* **Praise & complaints:** Praised on Reddit as one of the lightest recorders on older/weak PCs; disliked for the 5-minute watermarked free limit ([Reddit r/Craptopgamingadvice](https://www.reddit.com/r/Craptopgamingadvice/comments/1rcvzof/if_anyone_is_looking_for_a_lightweight_screen/)).
* **Performance reputation:** Widely trusted for low overhead on low-spec Windows PCs ([Reddit r/Craptopgamingadvice](https://www.reddit.com/r/Craptopgamingadvice/comments/1rcvzof/if_anyone_is_looking_for_a_lightweight_screen/)). Exact 1080p60 lab numbers: **UNVERIFIED**.

### 1.9 NVIDIA ShadowPlay / NVIDIA App (Windows + NVIDIA GPU)
* **Version / Date:** Part of the **NVIDIA App** (AV1 recording added June 2024 beta, actively updated through 2025–2026) ([NVIDIA App](https://www.nvidia.com/en-us/software/nvidia-app/), [NVIDIA AV1 News](https://www.nvidia.com/en-us/geforce/news/nvidia-app-beta-update-av1-performance-tuning/)).
* **How you start/stop:** Press `Alt + Z` for the overlay or use hotkeys for manual record or Instant Replay rolling buffer ([NVIDIA AV1 News](https://www.nvidia.com/en-us/geforce/news/nvidia-app-beta-update-av1-performance-tuning/)).
* **Region vs window vs full screen:** **Full-screen app or entire desktop only.** Does **not** support custom region cropping ([Reddit r/nvidia](https://www.reddit.com/r/nvidia/comments/5amqou/shadowplay_is_it_possible_to_record_only_a/)).
* **Audio options:** Mic + system audio (can split into 2 tracks), though Reddit users report frequent bugs with mic settings resetting and desktop audio leaking Discord/music ([Reddit r/GeForceExperience](https://www.reddit.com/r/GeForceExperience/comments/1ctbcif/nvidia_app_doesnt_save_audio_settings/)).
* **Output format:** **MP4** using **NVENC** (H.264, HEVC, or **AV1** on RTX 40/50 GPUs), up to **120 FPS** and 4K/8K ([NVIDIA AV1 News](https://www.nvidia.com/en-us/geforce/news/nvidia-app-beta-update-av1-performance-tuning/)).
* **Praise & complaints:** Praised for near-zero FPS impact and Instant Replay; criticized for no region capture, NVIDIA-GPU lock-in, and flaky audio settings ([Reddit r/nvidia](https://www.reddit.com/r/nvidia/comments/1ioqcmj/obs_vs_nvidia_app_surprisingly_minimal_recording/), [Reddit r/GeForceExperience](https://www.reddit.com/r/GeForceExperience/comments/1ctbcif/nvidia_app_doesnt_save_audio_settings/)).
* **Performance reputation:** Dedicated NVENC silicon keeps game frame drops tiny (-3 fps avg on RTX 5060 in LTT Labs Aug 2026 testing) ([LTT Labs](https://www.lttlabs.com/articles/2026/08/24/your-screen-recorder-wants-to-steal-your-frames), [Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/)).

### 1.10 Screen Studio (macOS only)
* **Version / Date:** `v4.2.1` (2026-12-01; requires macOS 13.1+; $9/mo billed yearly or $29/mo monthly—no Windows version) ([Screen Studio Changelog](https://screen.studio/changelog), [Screen Studio Pricing](https://screen.studio/pricing)).
* **How you start/stop:** Menu bar or global shortcut (supports pause/resume and timeline flags); stopping opens the automated editor ([Screen Studio Guide](https://screen.studio/guide), [Screen Studio Changelog](https://screen.studio/changelog)).
* **Region vs window vs full screen:** Entire display, single window, or custom area ([Screen Studio Guide](https://screen.studio/guide)).
* **Audio options:** Mic + system audio (192 kbps AAC in `v4.2.1`) + webcam ([Screen Studio Changelog](https://screen.studio/changelog), [Screen Studio Guide](https://screen.studio/guide)).
* **Output format:** **MP4** (up to 4K 60fps) and shareable cloud links ([Screen Studio Pricing](https://screen.studio/pricing)).
* **Praise & complaints:** Praised as unmatched for fast, gorgeous product demos (auto-zoom, cursor smoothing, backgrounds); criticized on Reddit for macOS-only support and shifting from one-time purchase to subscriptions ([Reddit r/macapps](https://www.reddit.com/r/macapps/comments/1ga3o3k/have_any_one_of_you_noticed_the_screen_studio/)).
* **Performance reputation:** Optimized for Apple Silicon, though `v4.2.1` specifically patched export freezes on long recordings ([Screen Studio Changelog](https://screen.studio/changelog)). Exact CPU/GPU/RAM numbers: **UNVERIFIED**.

### 1.11 Cap (macOS, Windows, Linux)
* **Version / Date:** `cap-v0.6.3` (2026-11-11); rebuilt desktop UI from Tauri (`0.6.0`) to GPUI (`0.6.1`, 2026-10-21) ([Cap Releases](https://github.com/CapSoftware/Cap/releases/tag/cap-v0.6.3), [Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).
* **How you start/stop:** Pick **Instant Mode** (streams chunks live while recording, copies share link on stop) or **Studio Mode** (records locally to an editor) via UI or shortcuts ([Cap README](https://raw.githubusercontent.com/CapSoftware/Cap/main/README.md), [Cap](https://cap.so/)).
* **Region vs window vs full screen:** Display, Window, or Area ([Cap](https://cap.so/)).
* **Audio options:** Mic + system audio toggles, plus optional camera bubble ([Cap](https://cap.so/)).
* **Output format:** **MP4** (written as crash-safe segmented `.m4s` fragments during Studio recording, then muxed to MP4) or **GIF**, plus web share links ([Cap Muxer](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/cap-muxer/src/main.rs), [Cap](https://cap.so/)).
* **Praise & complaints:** Praised for open source, self-hosting/S3 ownership, Instant vs Studio modes, and developer speed ([Reddit r/DigitalEscapeTools](https://www.reddit.com/r/DigitalEscapeTools/comments/1tys941/cap_opensource_loom_alternative_selfhost_your/)); criticized for early-stage crashes, multi-monitor glitches, slow pre-0.6.1 Windows exports, and a 5-min free cloud cap ([Product Hunt](https://www.producthunt.com/products/cap-3/reviews), [Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).
* **Performance reputation:** Strong after `v0.6.1` (Oct 2026): dropping Tauri webviews cut editor playback memory from 3,724 MiB to 440 MiB on M4 Max, and fixing a Windows 15.6 ms timer stall cut an 83s 1080p60 export from 99.5s to 20.5s ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).

---

## 2. Deep Dive on Cap (`github.com/CapSoftware/Cap`)

### 2.1 Architecture & Rust Crates
Cap splits its desktop app into a Rust media engine (`crates/*`) and a native UI (`apps/desktop-gpui` since `v0.6.1` in Oct 2026; previously Tauri + SolidJS up to `0.6.0`) ([Cap Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/Cargo.toml), [Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)):

* **Screen & Window Capture:**
  * `scap-targets` + `scap-direct3d` (Windows Graphics Capture / Direct3D 11 via `windows = "0.60.0"` and `windows-capture = "1.5.0"` in `crates/recording`) ([Cap recording Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/recording/Cargo.toml), [Cap scap-direct3d](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/scap-direct3d/Cargo.toml)).
  * `scap-screencapturekit` + `cidre` (Apple ScreenCaptureKit) and `screencapturekit = "0.3.5"` on macOS ([Cap recording Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/recording/Cargo.toml)).
  * `ashpd = "0.11.0"`, `pipewire = "0.10.0"`, `x11rb = "0.13.2"`, `glow`, `khronos-egl` on Linux ([Cap recording Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/recording/Cargo.toml)).
  * `nokhwa` (custom Cap fork) + `cap-camera-*` for webcam capture ([Cap Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/Cargo.toml)).
* **Audio Capture & Processing:**
  * `cpal` (Cap's fork fixing macOS drop release and silent WASAPI loopback buffers) + `scap-cpal` + `cap-audio` + `cap-rnnoise` (noise suppression) + Windows WASAPI / macOS CoreAudio ([Cap Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/Cargo.toml), [Cap audio Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/audio/Cargo.toml)).
* **Video / GIF Encoding:**
  * `cap-enc-mediafoundation` (native Windows Media Foundation + D3D11 hardware encoding) ([Cap enc-mediafoundation](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/enc-mediafoundation/Cargo.toml)).
  * `cap-enc-avfoundation` (`cidre` / VideoToolbox on macOS) ([Cap enc-avfoundation](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/enc-avfoundation/Cargo.toml)).
  * `cap-enc-ffmpeg` (`ffmpeg-next` fork via `CapSoftware/rust-ffmpeg`) for cross-platform fallback and AAC/video encoding ([Cap enc-ffmpeg](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/enc-ffmpeg/Cargo.toml)).
  * `cap-enc-gif` using `gifski = "1.32"` for high-quality GIF export ([Cap enc-gif](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/enc-gif/Cargo.toml)).
* **Muxing:**
  * `cap-muxer` + `cap-muxer-protocol` (a separate worker binary using `ffmpeg-next`) that writes crash-safe DASH fragmented MP4 (`init.mp4` + `.m4s` media segments) and handles disk-full / cancellation cleanly ([Cap muxer Cargo.toml](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/cap-muxer/Cargo.toml), [Cap muxer main.rs](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/cap-muxer/src/main.rs)).

### 2.2 License: Can an MIT App Reuse Cap's Code?
Sky Shot is **MIT-licensed** ([Sky Shot Cargo.toml](../../../src-tauri/Cargo.toml)). Cap uses a **split license** ([Cap LICENSE](https://raw.githubusercontent.com/CapSoftware/Cap/main/LICENSE)):
1. **YES — MIT-reusable:** Only the `cap-camera*` and `scap-*` crate families (`scap-direct3d`, `scap-screencapturekit`, `scap-cpal`, `scap-ffmpeg`, `scap-targets`, `camera*`) are under the **MIT License** ([Cap LICENSE](https://raw.githubusercontent.com/CapSoftware/Cap/main/LICENSE), [Cap scap-direct3d](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/scap-direct3d/Cargo.toml)). Sky Shot can legally reuse these (note: `scap-ffmpeg` pulls in FFmpeg, which carries LGPL/GPL obligations depending on codecs like `libx264`).
2. **NO — AGPL-3.0 copyleft:** Every other crate (`cap-recording`, `cap-muxer`, `cap-enc-mediafoundation`, `cap-enc-avfoundation`, `cap-enc-ffmpeg`, `cap-enc-gif`, `cap-audio`, `cap-rendering`, `apps/desktop-gpui`) is **AGPL-3.0** ([Cap LICENSE](https://raw.githubusercontent.com/CapSoftware/Cap/main/LICENSE)). Copying or linking them into Sky Shot would force Sky Shot to relicense under AGPL-3.0 (unless Cap Software grants a commercial license).

### 2.3 Lessons from Cap for Sky Shot (a Tauri 2 App)
Cap's Oct 21, 2026 post-mortem on leaving Tauri (`0.6.0` -> `0.6.1`) is a direct warning list for Sky Shot ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)):
* **Keep WebView2 windows to a minimum while recording:** Every extra Tauri webview window spawns its own JS runtime and layout engine. Cap's multi-webview Tauri app hit **3,724 MiB RAM** during editor playback vs **440 MiB** in GPUI ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)). Sky Shot should never show a live video preview webview while recording.
* **Watch out for floating Tauri bars & click-through:** Cap had to poll button hit-boxes 20 times per second to toggle a Tauri webview bar between click-through and clickable ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)). Keep the floating stop pill tiny and self-contained (or native).
* **Fix Windows DPI / Text Size scaling on WebView2:** WebView2 inherits Windows' "Text size" accessibility setting and can clip/overflow compact recording bars unless you pin zoom via WebView2 APIs ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).
* **Watch the 15.6 ms Windows timer trap:** Cap's Windows exporter stalled on Windows' default 15.6 ms timer resolution, cutting export speed by nearly 5x until fixed ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).
* **Write crash-safe segments (fragmented MP4 / `.m4s`) or finalize cleanly:** If a laptop crashes or runs out of disk mid-recording, a normal progressive MP4 without a written `moov` atom is unreadable.

---

## 3. Feature Priority: What Belongs in v1 vs Later

The pattern across all 11 tools is clear: **People leave OBS because OBS asks you to configure a broadcast studio before you can record a 30-second bug report.** People leave Snipping Tool / Game Bar / ShadowPlay when they miss one basic need (region crop, pause, or hiding the stop bar). People leave Screen Studio / CleanShot X / Loom when pricing or post-production bloat gets in the way.

### Ranked v1 Feature List (Must-Haves for Day 1)
1. **Region / Window / Full-Screen Picker (Reuse Sky Shot's existing flow):** Snipping Tool beats Game Bar and ShadowPlay purely because it lets you drag a custom rectangle ([Reddit r/screenrecorders](https://www.reddit.com/r/screenrecorders/comments/1qo7v6q/tested_ways_to_screen_record_on_windows_11with/)). Sky Shot already has region/window selection—make "Record" one toggle inside that same instant overlay.
2. **Small Floating Stop Control Excluded from the Recording:** Nothing ruins a quick clip faster than dragging your mouse to stop the recording and capturing your own stop button. On Windows 10 (2004+) / 11, `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` hides your own app's control pill from DWM capture while keeping it visible to you ([Microsoft Learn](https://learn.microsoft.com/nl-nl/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity?view=vs-2017)). *(Note for macOS later: Apple's `NSWindow.SharingType.none` is now documented as a legacy constant macOS no longer uses, so macOS requires ScreenCaptureKit window exclusion filters instead ([Apple Developer](https://developer.apple.com/documentation/appkit/nswindow/sharingtype-swift.enum/none)).)*
3. **Simple Mic + System Audio Toggles (Off/On before and during capture):** Broken or confusing system audio is the #1 Reddit complaint on ShareX, Game Bar, and ScreenToGif ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/14fj5or/how_do_i_record_with_sound/), [Reddit r/screentogif](https://www.reddit.com/r/screentogif/comments/11obmaj/record_video_with_sound/)). Give users two obvious icons: **Mic** and **PC Audio**.
4. **Hardware-Accelerated MP4 (H.264) Default, Zero Live Preview:** Never render a live canvas preview like OBS while recording—encode straight from GPU/OS capture frames to hardware encoders (Media Foundation / NVENC / QSV / AMF on Windows) so heavy background work doesn't stutter.
5. **Instant Copy / Open / Save Card on Stop (Matching Sky Shot's screenshot flow):** CleanShot X, Kap, and Loom win because the result is ready on your clipboard or in a one-click card the second you press Stop ([CleanShot](https://cleanshot.com/), [Kap](https://getkap.co/)). Local file copied to clipboard + quick-save folder beats forcing an editor modal every time.
6. **Pause / Resume:** This is the #1 missing feature users complain about in Windows Snipping Tool ([Microsoft Support](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots)). Letting users pause while switching windows or thinking saves re-recording.
7. **Short Toggleable Countdown (0s / 3s):** ShareX users complain when a 3-second countdown is forced; Snipping Tool feels snappy when it's instant or optional ([Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1m486e3/possible_to_have_sharex_start_screen_recording/)). Default to 0s or 3s with a 1-click skip.

### "Not in v1" List (Save for v1.1 / v2)
1. **Quick Trim After Recording (v1.1):** Very useful (Snipping Tool pushes users out to Clipchamp; Kap and ShareX v22 build it in), but you can ship v1 without an editor timeline if Start/Pause/Stop are fast. Add lossless keyframe/re-encode start-end trim in v1.1.
2. **GIF Export (v1.1):** Great for GitHub PRs and Slack (Kap, CleanShot X, ScreenToGif), and Cap proves `gifski` works cleanly in Rust ([Cap enc-gif](https://raw.githubusercontent.com/CapSoftware/Cap/main/crates/enc-gif/Cargo.toml)), but MP4 plays natively in Discord, Slack, GitHub, and browsers at a fraction of the file size and CPU cost.
3. **Cursor Highlight & Click Rings (v1.2):** Nice for tutorials (CleanShot X, ShareX v22, Kap), but adds overlay/compositing work and global mouse-hook permissions. Skip in v1 to keep recording overhead near zero.
4. **Webcam Bubble (v2):** Even NVIDIA dropped/reworked integrated webcam overlays in the transition to NVIDIA App, and Cap found camera + screen sync is a major source of bugs ([Product Hunt](https://www.producthunt.com/products/cap-3/reviews)). High complexity, low urgency for quick "show someone a bug" recordings.
5. **Auto-Zoom / Studio Editor / Cloud Hosting (Never or separate product):** Screen Studio, CleanShot 5, and Cap Studio Mode need full GPU compositing timelines and video decoders. Building that turns a lightweight screenshot utility into a heavy video editor—and CleanShot 5 users already complain about editor bloat ([Reddit r/SaaS](https://www.reddit.com/r/SaaS/comments/1wb0frt/i_tried_out_the_new_cleanshot_5_can_it_beat/)).

---

## 4. Measured Performance Numbers (1080p60 Comparison)

### What Is Actually Verified by Controlled Lab Benchmarks (2026)
The clearest recent head-to-head lab benchmark found is **LTT Labs** ("Your Screen Recorder Wants to Steal Your Frames!", **2026-08-24**, summarized with charts by **GIGAZINE**, **2026-08-26**) ([LTT Labs](https://www.lttlabs.com/articles/2026/08/24/your-screen-recorder-wants-to-steal-your-frames), [Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/)):
* **Test Rig & Settings:** ASUS Strix X670E-F, AMD Ryzen 7 7800X3D, 32GB DDR5-6000, Windows 11, **H.264 at 6 Mbps** across *Cyberpunk 2077*, *F1 24*, and *Red Dead Redemption 2* ([Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/)).
* **Measured Average FPS Drop (NVIDIA GeForce RTX 5060 8GB):**
  * **Xbox Game Bar:** **-1 fps**
  * **NVIDIA ShadowPlay (NVIDIA App):** **-3 fps**
  * **OBS Studio:** **-5 fps**
  * **Streamlabs:** **-12 fps** ([Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/))
* **Measured Average FPS Drop (AMD Radeon RX 9060 XT 8GB):**
  * **Xbox Game Bar:** **-1 fps**
  * **AMD Software: Adrenalin Edition:** **-5 fps**
  * **OBS Studio:** **-16 fps**
  * **Streamlabs:** **-22 fps** ([Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/))

### Cap's Measured Tauri vs Native Rust/GPUI Numbers (Aug–Oct 2026)
Cap published its own internal benchmarks comparing **Tauri `0.6.0`** vs **GPUI `0.6.1`** on an Apple M4 Max (editor playback workload) and Windows 11 laptop (`i7-12800H` + `RTX 3080 Ti`) ([Cap Blog 2026-10-21](https://cap.so/blog/rebuilding-cap-in-gpui)):
* **M4 Max Editor Playback:** Tauri `0.6.0` used **76.6% CPU / 3,724 MiB RAM** vs GPUI `0.6.1` at **17.5% CPU / 440 MiB RAM** ([Cap Blog 2026-10-21](https://cap.so/blog/rebuilding-cap-in-gpui)).
* **Windows 1080p60 Export (83s clip):** Fixing Windows' 15.6 ms timer wait + threading audio cut export time from **99.5s** (`0.6.0`) to **20.5s** (`0.6.1`) ([Cap Blog 2026-10-21](https://cap.so/blog/rebuilding-cap-in-gpui)).

### What Remains UNVERIFIED at 1080p60
* **Exact comparative CPU %, GPU %, and RAM MB numbers for OBS vs ShadowPlay vs Xbox Game Bar vs ShareX (FFmpeg) recording 1080p60 on identical hardware:** **UNVERIFIED.** LTT Labs' Aug 2026 summary published FPS impact on two GPUs without a CPU%/GPU%/RAM MB table and did not test ShareX ([Gigazine 2026-08-26](https://gigazine.net/gsc_news/en/20260826-pc-screen-recorder/)). Community threads confirm qualitatively that ShadowPlay and Game Bar use minimal CPU via hardware encoders while OBS uses more GPU/RAM for scene compositing and preview rendering, and ShareX FFmpeg `libx264` spikes CPU unless switched to NVENC/QSV/AMF ([Reddit r/nvidia](https://www.reddit.com/r/nvidia/comments/1ioqcmj/obs_vs_nvidia_app_surprisingly_minimal_recording/), [Reddit r/sharex](https://www.reddit.com/r/sharex/comments/1og2b4r/recommended_video_format_for_screen_recordings_to/)), but controlled identical-rig 1080p60 CPU/GPU/RAM percentages across all four tools could not be verified.

---

## 5. The 5 Decisions the Owner Must Make

1. **Pure MIT vs FFmpeg sidecar (Licensing & binary size):**
   * Sky Shot is **MIT** ([Sky Shot Cargo.toml](../../../src-tauri/Cargo.toml)). You **cannot** copy Cap's AGPL-3.0 recording/muxer crates without changing Sky Shot's license ([Cap LICENSE](https://raw.githubusercontent.com/CapSoftware/Cap/main/LICENSE)).
   * **Choice:** Use pure OS-native APIs (Windows Media Foundation + `windows-capture`/D3D11 on Windows, AVFoundation/ScreenCaptureKit on macOS) to stay 100% MIT with a tiny installer, **or** bundle/call an external FFmpeg binary (adds ~50–100 MB or user download, and `libx264` requires GPL compliance while LGPL FFmpeg + hardware encoders stay permissive).
2. **Capture-to-MP4 only vs "Studio tracks" later:**
   * Writing one hardware-encoded MP4 (with optional mixed audio) is fast, tiny, and keeps CPU/RAM near ShadowPlay/Game Bar levels.
   * **Choice:** Commit to **single-file direct MP4** for v1 (like Snipping Tool / ShareX) so you don't build a multi-track editor like Cap Studio Mode, **or** save raw cursor/mic streams separately (much harder, much heavier).
3. **Instant file + clipboard vs Instant cloud link:**
   * Loom and Cap Instant Mode require running/paying for cloud servers and video hosting.
   * **Choice:** Keep Sky Shot **100% local-first** (save MP4 to disk + copy file/path to clipboard + optional drag-to-Discord/Slack card, just like CleanShot's local flow), **or** integrate user-supplied S3 / custom uploaders like ShareX.
4. **How strict the v1 feature fence is (Trim & GIF in v1 vs v1.1):**
   * Shipping Region + Mic/System Audio + Pause + Excluded Stop Pill + Instant Local MP4 is clean and fast. Adding Trim + GIF export (`gifski`) doubles the post-recording UI and testing surface.
   * **Choice:** Ship **MP4-only capture first** to nail stability and low overhead during heavy work, then add Trim and GIF in v1.1.
5. **How the floating Stop bar is built in Tauri 2:**
   * Cap left Tauri partly because WebView2/WebKitGTK/WKWebView floating bars had DPI scaling quirks, click-through polling hacks, and extra RAM per open webview ([Cap Blog](https://cap.so/blog/rebuilding-cap-in-gpui)).
   * **Choice:** Use **one single tiny Tauri webview** for the floating Stop/Pause/Mic pill (with `SetWindowDisplayAffinity` `WDA_EXCLUDEFROMCAPTURE` on Windows and pinned WebView2 zoom, closed immediately on stop), **or** draw a native Win32/AppKit floating pill in Rust so zero browser memory runs during recording.
