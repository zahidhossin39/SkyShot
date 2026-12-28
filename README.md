<div align="center">
  <img src=".github/assets/banner.png" alt="Sky Shot — Do More." width="100%" />

  <h1>Sky Shot</h1>

  <p><strong>Fast, private, cross-platform screenshot capture, screen recording, redaction, and offline OCR.</strong><br /><sub>Formerly Shutter — built with Tauri 2, Rust, and TypeScript.</sub></p>

  <p>
    <a href="https://zaidhossain.com/skyshot/">
      <img src="https://img.shields.io/badge/website-zaidhossain.com%2Fskyshot-00677f?style=flat-square" alt="Website" />
    </a>
    <a href="https://github.com/zahidhossin39/SkyShot/releases/latest">
      <img src="https://img.shields.io/github/v/release/zahidhossin39/SkyShot?style=flat-square&color=00677f" alt="Latest Release" />
    </a>
    <a href="https://github.com/zahidhossin39/SkyShot/actions/workflows/check.yml">
      <img src="https://github.com/zahidhossin39/SkyShot/actions/workflows/check.yml/badge.svg" alt="CI Status" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/license-MIT-4c626b?style=flat-square" alt="MIT License" />
    </a>
    <img src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-585b7c?style=flat-square" alt="Platforms: Windows, macOS, Linux" />
    <img src="https://img.shields.io/badge/stack-Tauri%202%20%C2%B7%20Rust%20%C2%B7%20TypeScript-355f6e?style=flat-square" alt="Stack: Tauri 2, Rust, TypeScript" />
  </p>

  <p>
    <a href="https://zaidhossain.com/skyshot/">Website</a> ·
    <a href="#install">Install</a> ·
    <a href="#features">Features</a> ·
    <a href="#preview">Preview</a> ·
    <a href="#shortcuts">Shortcuts</a> ·
    <a href="#run-from-source">Run from Source</a> ·
    <a href="#credits">Credits</a>
  </p>
</div>

---

## Install

| System | One-step install |
|---|---|
| **Windows 10 / 11** | Download `Sky.Shot_x.y.z_x64-setup.exe` from [Releases](https://github.com/zahidhossin39/SkyShot/releases/latest) and run it |
| **macOS 10.15+** *(Apple Silicon & Intel)* | `brew install --cask zahidhossin39/tap/skyshot` |
| **macOS or Linux** | `curl -fsSL https://raw.githubusercontent.com/zahidhossin39/SkyShot/main/install.sh \| sh` |

The install script automatically picks the right package for your distro: `.deb` on Debian, Ubuntu, Mint, and Pop!_OS; `.rpm` on Fedora and openSUSE; and the self-updating AppImage everywhere else (Arch, immutable distros). All installers and archives are also available on the [Releases](https://github.com/zahidhossin39/SkyShot/releases/latest) page.

Sky Shot updates itself on Windows, macOS, and AppImage via **Settings → Check for updates**. For `.deb` or `.rpm` installs, re-run the install script to upgrade.

**Code signing policy:** free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org). Team roles and privacy: [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md).

<details>
<summary><strong>macOS & Linux setup notes</strong></summary>

- **macOS:** Your first capture prompts for **Screen Recording** permission (**System Settings → Privacy & Security**). Sky Shot isn't notarized yet: if you open the `.dmg` manually, macOS blocks it once — go to **Privacy & Security** and click **Open Anyway**. Homebrew and `install.sh` skip that step.
- **Linux:** The CLI command is `skyshot`. On Wayland, apps cannot register global hotkeys directly — add a shortcut in your desktop's keyboard settings that runs `skyshot --capture`. GNOME prompts once for screenshot permission, and its tray icon requires the **AppIndicator** extension.

</details>

---

## Features

- **Capture & Window Snap** — Press the capture shortcut (`PrtSc` or `Ctrl+PrtSc` on Windows, `Option+S` on Mac) or double-tap a single modifier key to freeze all monitors cleanly (multi-monitor & mixed-DPI aware). Hover any window to snap to it on Windows/macOS, or drag any region.
- **Hardware-Accelerated Screen Recording** — Record a region, a single window, or the full screen (`Ctrl+Alt+R` on Windows/Linux, or `M` from the capture toolbar) using your GPU encoder at up to 60–144 fps. Includes raw microphone capture with device picker, live dB input meter, zero-latency **Voice Clarity** DSP (85 Hz high-pass filter, leveler, and soft limiter), PC audio capture (3 separate audio tracks for video editors), Pause/Resume (`Ctrl+Alt+P`), and inline video renaming right on the completion popup.
- **Blur & Smart Redact** — Drag Blur (`B`), Pixelate (`P`), or Solid Black Box (`R`) over sensitive content; redactions are permanently burned into exported pixels. **Smart Redact** (`S`) uses on-device OCR to flag emails, phone numbers, card numbers, IP addresses, and API tokens for one-click review.
- **Offline OCR & Live Text** — Press the text shortcut (`Ctrl+PrtSc` or `Ctrl+Shift+PrtSc` on Windows, `Option+T` on Mac) for instant text grab or `T` in capture to read text locally (Windows OCR, Apple Vision, or `ocrs` on Linux). Select words directly on the image via **Live Text**, trigger one-click URL/email/phone chips, or optionally use **AI re-read** with your own Claude or Gemini API key for handwriting and blurry text.
- **Annotations & Smart Pen** — Smooth freehand ink (`D`) with tablet pressure sensitivity, hold-to-snap shapes, and smart curve/polyline **Auto-clean** (with `Ctrl+Z` snap-back), plus straight/curved/elbow/auto-bend arrows (`A`), boxes (`O`), multiply-blend highlighter (`H`), editable text notes (`W`), numbered steps (`N`), 12 preset colours + custom picker, and thickness/opacity controls.
- **Scrolling Capture & Actionable Popups** — Press `L` to auto-scroll and stitch long web pages, chats, and documents into one tall image while ignoring sticky footers and composers. Finished capture popups show a preview with one-click **Copy**, **Save** (for scrolling captures), **Rename** (for videos), and **Open** to jump straight into the Gallery.
- **Pinning Shelf** — Toggle **Pinning** (`F` or tray menu) to dock every finished shot onto a compact screen-edge shelf, ready to drag directly into any app.
- **Zoom Loupe & Colour Picker** — Toggle an 8× magnifier (`Z`) and eyedropper (`I`) showing pixel coordinates and copyable hex colours (`C`).
- **Searchable Gallery & Viewer** — Browse every screenshot and screen recording in one unified Gallery with OCR text search, type filters, starring, inline video renaming, and an interactive viewer with up to 800% zoom & pan.
- **Material Design 3 UI** — Clean, minimal Light, Dark, and System themes with tray integration, global hotkey rebinding, autostart, and built-in signed updates.

---

## Preview

<table>
  <tr>
    <td align="center" width="50%">
      <img src=".github/assets/preview-settings-light.png" alt="Sky Shot Shortcuts & Settings — Light Mode" width="100%" /><br />
      <sub><strong>Shortcuts & Double-Tap</strong> — Light Mode (Material Design 3)</sub>
    </td>
    <td align="center" width="50%">
      <img src=".github/assets/preview-settings-dark.png" alt="Sky Shot Recording Settings — Dark Mode" width="100%" /><br />
      <sub><strong>Screen Recording & Voice Clarity</strong> — Dark Mode (Material Design 3)</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src=".github/assets/preview-history-light.png" alt="Sky Shot Gallery — Light Mode" width="100%" /><br />
      <sub><strong>Unified Gallery</strong> — Screenshots, Videos & OCR Search</sub>
    </td>
    <td align="center" width="50%">
      <img src=".github/assets/preview-overlay-dark.png" alt="Sky Shot Capture Overlay — Dark Toolbar" width="100%" /><br />
      <sub><strong>Capture Overlay</strong> — In-Place Edit, Redact & Record Toolbar</sub>
    </td>
  </tr>
</table>

---

## Shortcuts

<details>
<summary><strong>Quick reference — global hotkeys and capture screen keys</strong></summary>

### Global hotkeys *(rebindable in Settings)*

| Shortcut | Action |
|---|---|
| `PrtSc` (Windows, when Snipping Tool isn't using it; else `Ctrl+PrtSc`) · `Option+S` (Mac) · `Ctrl+PrtSc` (Linux) | Capture an area |
| `Ctrl+PrtSc` (Windows; else `Ctrl+Shift+PrtSc`) · `Option+T` (Mac) · `Ctrl+Shift+PrtSc` (Linux) | Grab text only (instant OCR to clipboard) |
| `Ctrl+Alt+R` (Windows / Linux) · `Ctrl+Alt+P` to pause/resume | Record the screen |
| Double-tap `Right Ctrl`, `Right Alt`/`Option`, `Right Shift` or `Right Cmd` (Mac) — turn on in Settings → Shortcuts; not on Wayland | Capture an area, with one key |

### In the capture screen

| Key | Action | Key | Action |
|---|---|---|---|
| `I` / `Z` | Colour picker / Zoom loupe | `B` | Blur |
| `V` | Select, move, edit marks | `P` | Pixelate |
| `D` / `[` `]` | Draw pen & thickness | `R` | Black box |
| `A` | Arrow (straight, curved, elbow) | `S` | Smart redact |
| `O` | Box outline | `T` | Read the text (OCR & Live Text) |
| `H` | Highlighter | `F` | Pinning on/off (send shots to shelf) |
| `W` | Text note | `L` | Scrolling capture |
| `N` | Numbered steps | `M` | Record selection as video |
| `C` | Cycle colour / Copy hex | `Enter` / `Ctrl+S` | Save & copy / Save as… |

</details>

---

## Run from Source

Prerequisites: [Node.js](https://nodejs.org) (24+), [Rust](https://rustup.rs) (stable), and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS. On Linux, fetch the offline OCR models once before building: `sh scripts/get-ocr-models.sh`.

```powershell
npm install
npm run tauri dev
```

- **Build installer:** `npm run tauri build`
- **Run tests:** `npm test` (TypeScript) and `cargo test` inside `src-tauri`
- **Full check:** `npm run check` (`tsc`, JS tests, `cargo clippy`, and Rust unit tests)

See [SPEC.md](SPEC.md) for architecture & design decisions, [CONTRIBUTING.md](CONTRIBUTING.md) for contributor guidelines, [CHANGELOG.md](CHANGELOG.md) for release history, and [SECURITY.md](SECURITY.md) for privacy & security details.

---

## Credits

| Collaborator | Role & Contributions | Links |
|---|---|---|
| **Zaid Hossain** | Owner. Product ideation, core engineering & desktop architecture, project rights & license holder | [ZaidHossain.Com](https://zaidhossain.com) · [@zahidhossin39](https://github.com/zahidhossin39) |
| **Masum Khan** | Naming, core feature design, UI/UX direction, visual creatives & brand logo | [TheMasum.Com](https://themasum.com) · [@8Masum](https://github.com/8Masum) |

> **Ownership & Rights:** Project rights, copyright, and license are held by **Zaid Hossain ([ZaidHossain.Com](https://zaidhossain.com))**, released under the MIT License.

---

## License

[MIT License](LICENSE) — Copyright (c) 2026 Zaid Hossain (ZaidHossain.Com)
