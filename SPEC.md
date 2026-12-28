# Shutter — Spec

Single source of truth for this project. Decisions here came from a grilling session on 2026-10-28.
If a decision changes, update this file in the same commit.

## 1. Summary

| | |
|---|---|
| **Outcome** | A Windows screenshot tool better than Lightshot, with blur/redact and text extraction (OCR) built in. |
| **User** | The owner (solo dev, learning as they build), for daily personal use. Maybe public later. |
| **Why now** | Windows ships a free offline OCR engine; Tauri 2 gives a light app with a cross-platform path. |
| **Success** | After 2 weeks of daily use, Lightshot and Snipping Tool are uninstalled and never missed. Hotkey to overlay visible in **< 200 ms**. |
| **Constraint** | Solo learner. v1 must be usable daily within ~1–2 weeks. |
| **Out of scope** | Upload / share links, screen recording / GIF, beautify/mockup, "ask AI anything". |

## 2. Platform & stack

- **Tauri 2**: UI in HTML + TypeScript, a small Rust core for capture, hotkeys, tray and OCR.
  - Why: ~10 MB, fast startup (needed for a hotkey app), and it targets Win/Mac/Linux, plus Android/iOS later.
- **Windows first.** Cross-platform (Mac, Linux, Android, iOS) comes later.
  - Mobile caveat: phones already take screenshots, and iOS forbids capturing other apps. On mobile this app is an **editor** (blur + OCR on images you open), not a capture tool.
  - Design OS-specific pieces (capture, OCR, hotkeys) behind a small interface so each OS can get its own implementation.
- Package manager: `npm`. Shell: PowerShell (Windows).

## 3. Core UX

### Capture flow (Lightshot-style, edit in place)
1. Press hotkey → screen freezes → dim overlay covers **all monitors**. Like Lightshot, the whole screen stays dim until you drag; only the selection is clear. Hovering a window only outlines it.
   - Smooth open/close: Windows' own show/hide animation is off on the overlay (DWM `TRANSITIONS_FORCEDISABLED`). The window is shown only after the frozen frame is painted, then the dim layer fades in (140 ms). On close or finish, the UI fades out (110 ms) and the window hides before it resets, so no black flash. Measured: no black frame either way.
2. Drag a region.
3. A toolbar appears **right next to the selection**. There is no separate editor window.
4. Edit (blur, OCR, etc.).
5. Finish → **ask every time** via toolbar buttons: **Copy / Save / Copy & save**.
   - Save default location: `Pictures\Screenshots\<date-time>.png`. Ctrl+S = save as. Enter = Copy & save.
   - Esc cancels.
   - Every toolbar button has a hover tooltip: name, shortcut key, and one line on what it does. A redaction tool shows a hint pill at the top while it's active.
   - Text reading (OCR) runs only when asked for: the **Text** button or T.

### Displays
- Multi-monitor and mixed DPI scaling (100/125/150 %) must work from v1.
  - Why: this is the #1 cause of blurry or offset captures in screenshot tools, and it's costly to retrofit.

### Hotkeys
- All defaults are **2-key** and **fully rebindable in settings (v1)**.
- Windows defaults:
  - **Defaults are as short as each OS allows (owner, 2026-12-01; `settings::default_hotkeys`):**
    - Windows: `PrtSc` alone for capture and `Ctrl+PrtSc` for text, when Windows 11's "Use the Print screen key to open screen capture" is off. It is on by default there (no registry value = on), and then PrtSc would open Snipping Tool too, so the defaults stay `Ctrl+PrtSc` / `Ctrl+Shift+PrtSc`. Settings shows "Use PrtSc alone" (switches both and opens that Windows setting) and warns while Snipping Tool still owns PrtSc. We never change the Windows setting ourselves. A running Lightshot also holds PrtSc; Settings then shows "Not active".
    - macOS: `Option+S` / `Option+T`. No PrtSc key and no spare single key (F-keys need fn); Cmd+letter would steal an app shortcut everywhere, Option+S/T only type ß and †.
    - Linux: `Ctrl+PrtSc` / `Ctrl+Shift+PrtSc` (the desktop's screenshot tool owns PrtSc).
  - Older notes, Windows: `Ctrl+PrtSc`: region capture
  - `Ctrl+Shift+PrtSc`: instant text grab (drag region → text to clipboard, no image). This is the one 3-key default, because every free 2-key PrtSc combo is taken: Lightshot owns PrtSc and Shift+PrtSc, Windows owns Alt and Win+PrtSc, and capture uses Ctrl+PrtSc. "Add Shift for text" is easy to remember.
- Leave Windows' own `PrtSc`, `Win+PrtSc`, `Alt+PrtSc` alone.
- Settings must **warn when a combo is already taken**. Windows `RegisterHotKey` fails if another app owns it, so it can be detected.
- Each OS gets its own defaults (above). `Cmd+Shift+3/4/5` are macOS's own.
- **Double-tap to capture (owner, 2026-12-02; `tap_key.rs`).** A real single-key trigger: tap Right Ctrl / Right Alt (Option) / Right Shift / Right Cmd (Mac only; a Win tap opens Start) twice within 400 ms, each tap under 300 ms, no other key in between. Settings → Shortcuts, **off by default** (on a Mac it asks for Input Monitoring). Capture only; text grab keeps its hotkey.
  - How: a thread reads key state every 15 ms (Windows `GetAsyncKeyState`, X11 `QueryKeymap`, macOS `CGEventSourceFlagsState` device bits) into a unit-tested `Detector`. Why not a keyboard hook: Windows drops slow hooks, Silent Voice's hook missed keys, and polling needs no event plumbing. Idle cost: nothing while off (250 ms sleep), one cheap call per 15 ms while on.
  - macOS: modifier flags work without permission; "another key is down" needs Input Monitoring (`IOHIDRequestAccess`), so without it Right Option+letter twice could also fire. Settings says so.
  - Wayland: not available (apps can't read keys); the menu is disabled with a note. Paused while the Settings recorder listens.

## 4. Feature: Blur / redact

- Drag a box over any area. Everything under it gets hidden.
- **Three modes, user picks per use:** Blur, Pixelate, Solid box.
  - Show a hint that **blurred or pixelated text can sometimes be reversed by deblur tools. Use Solid box for passwords and keys.**
- Redaction is burned into the exported image (pixels destroyed), not a layer on top.

### Smart Redact (v2)
- OCR finds sensitive text: emails, phone numbers, card numbers, API keys/tokens, IP addresses.
- Draws **dashed suggestion boxes** over each one. Nothing is blurred until the user confirms.
- One click "Redact all", or untick individual ones.
- **Click any word** to redact just that word.
- Not fully automatic. Why: auto-hiding can remove things you meant to show, and you may not notice.
- **Built (experiment/v2 branch):** toolbar shield button or `S`. Red dashed boxes = will be hidden; click a box to keep it, click any other word to add it; `Enter` redact, `Esc` back. Uses Black box unless Blur/Pixelate is the active tool. The whole batch is one undo step.
- Detection is regex on each OCR line (`src/detect.ts`, tests in `detect.test.ts`, run `npm test`): email, IPv4 (port included), card (Luhn check), phone (9–15 digits, 8 if it starts with `+`), key/token (any 20+ char letters+digits token, plus an `sk-`/`ghp_`-style prefix word because OCR splits it). Known false positive: a plain 10-digit number reads as a phone. Accepted since every box is reviewed.

## 5. Feature: Text extraction (OCR)

### Engines
- **Default: offline, on-device**: Windows built-in OCR (`Windows.Media.Ocr`). Free, instant, private.
- **AI fallback (v3)**: "Re-read with AI" button for blurry text, handwriting or odd fonts.
  - **Bring your own API key** (Claude or Gemini) pasted in settings. No server.
  - Only the image the user clicks AI on gets sent.
  - **Scope: better OCR only.** No translate or Q&A for now (easy to add later).
  - **Built (experiment/v2):** "Re-read with AI" button in the Text panel replaces the panel text with the AI's transcription. Settings → AI re-read: pick Claude or Gemini, paste key; the key is stored in Windows Credential Manager (never in settings.json, never sent to the page, shown as "…ab12").
  - Claude: Messages API, `claude-opus-5-5`, effort medium, `fallbacks: "default"` (safety decline re-runs on Anthropic's fallback model). Gemini: `v1beta` generateContent, `gemini-2.5-flash` (key in `x-goog-api-key` header). HTTPS via Windows' own `Windows.Web.Http`, no new crate.
  - The image sent is the cropped, already-redacted selection, so hidden text never leaves the PC.
  - Tested: request/response parsing unit tests; a real round trip to both APIs with a fake key (gets their "bad key" errors back as plain messages, set `AI_NET_TEST=1`); Credential Manager save/replace/remove. Not tested: a real transcription (needs the owner's key).

### OCR UX (all four wanted; staged across versions)
| Mode | What it does | Version |
|---|---|---|
| Copy-all | Click OCR → popup with all text, editable → copy | v1 |
| Instant text hotkey | `Ctrl+Shift+PrtSc` → drag → text straight to clipboard, no image | v1 |
| Live Text | Text in the captured image becomes selectable like a web page; highlight words and copy | v2 |
| Smart actions | Detect links / emails / phones / code → one click opens a URL, copies code as a block, etc. | v2 |

**Built (experiment/v2):** Live Text and Smart actions both hang off the **Text** button (`T`). One OCR pass fills the panel, the live layer and the chips.
- Live Text: invisible OCR words laid over the selection (like a PDF text layer). Drag to highlight, `Ctrl+C` copies the selected words (whole words, one line per OCR line) instead of the image. `Esc` closes the panel and the layer. Picking a redaction tool also closes it, since the layer would catch the drag.
- Smart actions: up to 3 chips in the panel: "Open <link>", "Copy <email>", "Copy <phone>". Links open in the default browser and close the overlay. Rust only opens `http(s)://` links with no spaces or quotes (`is_web_link`), because the text comes from a screenshot.
- Not done: "copy code as a block". The panel's Copy all already keeps line breaks.

## 6. Other features

| Feature | Notes | Version |
|---|---|---|
| Annotations | Pen (freehand, snaps to shapes), arrows, boxes, text, highlighter, numbered step badges (1, 2, 3). Editable after placing. | v2 |
| Searchable history | Every capture saved with OCR text indexed; search "invoice" to find it. | v3 |
| Pinning + shelf | Replaced "Pin to screen" (floating windows) in 0.3. See "Pinning and the shelf". | v3 |
| Smart snap + magnifier | While dragging: snap to windows/UI elements, zoom loupe, pixel color with copyable hex. | v3 |
| AI re-read | See §5. | v3 |
| Scrolling capture | Auto-scroll and stitch long pages/chats. Hard. | v3 |

### Annotations (built on experiment/v2)
- Tools: Arrow `A`, Box outline `O`, Highlighter `H` (rectangle, multiply blend so text stays crisp), Text note `W`, Steps `N` (numbered badges that renumber when one is deleted). Colour `C` cycles red / yellow / green / blue / black.
- Editable after placing: with Select (`V`), click a mark to pick it (dashed outline), drag to move, `Del` deletes it, `C` recolours it, double-click a text note to edit it. Text: `Enter` done, `Shift+Enter` new line, `Esc` discard, clicking away also finishes it.
- Annotations always sit above redactions: a blur drawn over an arrow never smears the arrow. Why: the redacted image is kept as a separate base canvas, and notes are redrawn on top. That also makes moving a note cheap, with no re-blur.
- Undo is a snapshot history of redactions and notes, so `Ctrl+Z` also reverts moves, edits, recolours and deletes.
- Not done (skipped on purpose): resizing a placed mark (redraw it instead), font size picker. The toolbar is ~830 CSS px wide now, which fits 1366×768 at 125%.

### Pen / Draw (added 2026-11-18, owner asked for "one of the best drawing options, but minimal")
- `D` or the pencil button. Built from a research pass (tldraw, Excalidraw, Apple Markup, Procreate QuickShape, FigJam, CleanShot X):
  - Strokes use `perfect-freehand` (MIT, ~3 kB, the algorithm behind tldraw and Excalidraw): a filled outline, smoothed and streamlined. Pen tablets use real pressure; a mouse gets pressure from speed (fast = thinner), which is what makes it feel like ink.
  - Pointer events with coalesced samples, so fast strokes stay curves; one redraw per frame. `touch-action: none` so a pen stroke isn't taken as a Windows pan gesture.
  - **Hold to snap:** hold still ~0.5 s before letting go and a rough line, circle/ellipse or box becomes a clean one; keep dragging to resize it (a line's end follows, a box/ellipse scales about its centre). Lines within 5° of level/upright are straightened. Recognition (`ink.ts`, unit-tested): line if the ends are ≥92% as far apart as the path is long (path measured on thinned points, since hand jitter added 20–30% to a straight stroke's length); closed shapes are a box if the path passes near all 4 bounding-box corners, an ellipse if not; scribbles and open curves stay ink.
  - `Shift` draws a straight line at 45° steps.
  - **Thickness (1–30 px) and Opacity (10–100%) sliders** in a small panel attached to the toolbar by the Draw button (shown for the pen or a picked stroke; placed on the side away from the selection). `[` `]` step the thickness. A slider drag on a picked stroke is one undo step. The toolbar itself didn't grow (it's ~950 CSS px).
  - **Cursor = Windows' crosshair + a size ring drawn in the canvas.** A custom dot cursor looked off from where ink landed at 150% scaling (owner report); measured on the real overlay, ink lands within 1 px of the pointer, so the fix was the cursor, not the drawing. The ring uses the same pixels as the ink.
  - Strokes are ordinary marks: pick with Select, move, recolour, resize, delete, undo.
- Skipped on purpose (no clutter): a separate eraser (Select + `Del` and `Ctrl+Z` cover it), a freehand highlighter (the box highlighter fits screenshots of text better), a colour picker beyond the 5 presets, low-latency `desynchronized` canvas (the screenshot canvas has toolbars over it, which defeats it).

### Pinning and the shelf (replaces "Pin to screen", owner decision 2026-11-24)
The old Pin action (floating always-on-top window per shot: `pin.rs`, `pin.html`, `pin_*` commands, `AppState.pins`) is gone.
- **Pinning toggle**, on/off, default off, saved in settings (`pinning`). It is a pressed/unpressed toolbar button where Pin was (key `F`, tooltip like the others) and a check item in the tray menu ("Pin shots to shelf"). Both stay in sync: Rust owns the value and emits `pinning:changed` to every overlay.
- **When on, every finished shot goes on the shelf as well**: Copy, Save, Save as (not cancelled), and a scrolling capture. Hook is `remember()` in `lib.rs`, next to the History save. When off nothing is added; shots already on the shelf stay.
- **Shelf** (`shelf.rs`, `shelf.html`, `src/shelf.ts`): one small frameless, transparent, always-on-top, skip-taskbar, non-focusable window (so it never takes focus from the app being typed in). Thumbnails ~144 px wide, aspect kept (tall shots capped at 200 px high), newest on top, vertically centred on the edge of the monitor's work area, scrolls when long. Hidden when empty. Created on the first shot (from an async task).
- **Side:** default left. Drag the grip bar at the top; 250 ms after the last move it snaps to whichever edge its centre is nearer, and that side is saved (`shelfSide`). Pure helpers `snap_side` / `dock_pos` are unit-tested.
- **Drag out:** pressing a thumbnail and moving 5 px starts a native OS drag of its real PNG (`tauri-plugin-drag` 2.1.1 + `@crabnebula/tauri-plugin-drag`, copy mode, thumbnail as the drag icon). Works in anything that accepts a dropped image file. **Dropped removes it** from the shelf; cancelled keeps it. Hover × removes one; "Clear" in the grip bar removes all.
- **Files:** pixels are PNGs in `<app cache dir>/pins/<id>.png` plus `<id>.thumb.png` (2x the shown size), served to the page by the `shelf://` protocol (ids validated, like `shot://`). The folder is wiped on start. A dropped shot's files are deleted 3 minutes later, not at once, because the target app may still be reading the file. Memory stays flat: Rust keeps only ids and sizes.
- The shelf window has its own capability (`capabilities/shelf.json`: `drag:default`, start-dragging).
- Not done: macOS needs `macos-private-api` for the transparent window (port work); shelf only docks left/right, not top/bottom.

### Zoom loupe, colour picker, window snap (built on experiment/v2)
- Loupe: OFF by default (owner found the always-on magnifier annoying); press `Z` to toggle it per capture. When on, while choosing an area (before selecting, while dragging a new one, or while resizing an edge), a 120 px magnifier follows the cursor. It shows 15×15 pixels at 8×, the centre pixel outlined, its hex and its x,y. It flips sides near screen edges.
- `C` (while the loupe shows) copies the hex, e.g. `#1E40AF`. The colour comes from the original screenshot, not from our marks.
- Window snap: before selecting, the window under the cursor is outlined (screen stays dim); a click (no drag) selects exactly that window. Rust lists windows after the frames are sent (xcap, z-order, own windows and windows under 40 px dropped, clipped per monitor). That took ~3 ms in testing, off the hotkey path (hotkey to visible unchanged at ~170 ms). Rects matched DPI-aware Win32 rects exactly.
- Not done: snapping to UI elements inside a window (buttons, panels). That needs UI Automation, so it's a later maybe.
- **Colour picker (`I`, toolbar eyedropper button, 2026-11-30):** works before or after selecting. The loupe follows the cursor everywhere; a click copies the pixel's colour (from the original screenshot) and the overlay stays open. Each pick lands in a strip at the bottom (last 8, a repeat of the last one is skipped; click a swatch to copy it again). `Tab` (or the format chip) cycles HEX / RGB / HSL / OKLCH, remembered per overlay window (localStorage). With two or more picks the strip shows the WCAG contrast of the last two and its grade (AAA ≥ 7, AA ≥ 4.5, AA large ≥ 3). `Esc` or another tool leaves the picker. Maths in `src/color.ts` (tested). The strip moves to the top if the toolbar sits where it would be.

### Scrolling capture (built on experiment/v2)
- Toolbar button or `L`: the overlay closes, the selected area is scrolled with the mouse wheel and grabbed after each step, and frames are stitched by matching pixel rows (top/bottom 10% ignored so sticky headers don't break it). Stops when the page hasn't moved for 4 steps in a row, or after 150 steps / 20,000 px. Fewer than 4 cut off a pinned section, where the page holds still while you scroll. Result is copied, saved to History, and a notification shows its size. Cursor is put back afterwards.
- **Fixed bars are added once.** Rows at the bottom that stay put while the page scrolls (a chat app's message box, a sticky footer, a cookie bar) used to be stitched in on every step, so the Claude app's composer repeated down the image. Now each step stitches from just above them and they're added once at the end. Found per strip (a spinner in the message box only breaks its own strip) and only when a non-blank row anchors it (plain margins prove nothing). Counting too many rows is harmless: the page rows held back come in from the next frame. Same idea as ShareX's "ignore bottom edge" and Stackshot's insert-before-footer.
- **No "hands off" notification at the start.** It slid into the captured corner and got stitched in (grey boxes down the image), and its slide-in looked like movement and appended the composer again. The hint lives in the button's tooltip now; Windows offers no supported way to hide other apps' toasts, and our own window could only be hidden with `WDA_EXCLUDEFROMCAPTURE`. (2026-12-06: that is now done; see the notification card below.)
- Marks drawn in the overlay are not included (it captures the live window).
- The cursor is parked over the area once. **Moving the mouse or pressing Esc stops it** and keeps what's stitched so far. Steps grow to ~1/3 of the area after the first one (sized from the largest distance a notch has moved). Half the area left too little overlap on animated sites. New captures are ignored while it runs.
- Matching (fixed on zaidhossain.com, which stopped after one frame at first):
  - The frame is split into 8 vertical strips. Each strip lists every shift it fits, and the shift the most strips accept wins (at least 2), so an animated card only spoils its own strips. One vote per strip failed on repeating lines (Notepad): every text strip fit any multiple of the line height and outvoted the line-number strip. A lone strip never decides. On a tie, movement beats "didn't move", because a sticky column stays put.
  - Rows match on a tolerant signature (average colour), because browsers re-render text slightly after a scroll.
  - Only 60% of overlapping rows must agree, because scroll effects (text recolouring, images fading in) change about a third of them. Among the near-best shifts, the closest fit wins.
  - When the strips can't agree (a mostly blank overlap, a section that expands as you scroll, a pinned section), it guesses the step: median px per notch so far × notches. The guess is refined by a whole-frame fit that includes blank rows, so section edges pin it down. The refined value is used if at least 80% of rows fit (right ones scored 0.98+); otherwise the plain step is used (refined values at 0.64–0.71 doubled text). At most 10 guesses in a row (a pinned section took 4+). A frame that didn't change at all counts as "didn't move", so a blank end still stops.
  - After each scroll it grabs every ~40 ms until two grabs in a row are alike (a caret or small spinner doesn't count) and the area has moved away from the last frame, up to 700 ms. A fixed 700 ms made every step slow; static pages settle in ~100 ms. "Moved away" stops a scroll that hasn't started yet from passing as the end. (At 350 ms fixed, images were caught half faded in.)
- Known limits: sticky columns repeat down the image, text-reveal animations can be caught mid-way, horizontal carousels come out doubled, the scrollbar thumb shows as marks down the right edge, and scroll-jacked sections (the page holds still, then animates a whole block at once, like the "How I work" timeline on zaidhossain.com) depend on timing: clean in one run, one block doubled in another. Every external stitching tool (ShareX, Snagit, Shottr, CleanShot X…) fails on scroll-driven animation; only in-browser capture avoids it.
- Retested 2026-11-18 on real Chrome windows: a chat page with a fixed composer + spinner + sticky header, 60 messages, 7720 px in 11.7 s, OCR found every message exactly once, composer once at the bottom; 300 near-identical lines, 10854 px in 15.5 s, all 300 once; zaidhossain.com top to bottom in 55–65 s (was ~106 s).
- Tested on a real Notepad with 300 lines: scrolled top to bottom on its own, 700×7398 in ~39 s, slices checked by eye with no seams or doubled lines. Stitch logic has unit tests (sticky header, blank areas, full page).

### History rules (v3)
- **Retention is user-configurable in settings**: number of days (e.g. 1–365) or "forever". Default 30.
  - Changing the value applies to existing shots too (shorten → older ones get deleted).
- **Star** a shot to keep it forever, regardless of retention.
- **Stores the redacted version only.** Text under redacted areas is **never indexed**.
  - Why: a password you hid should never be findable by search or sit on disk.

### Searchable history (built on experiment/v2)
- **What's saved:** every finished capture (Copy, Save, Copy & save, Save as when not cancelled), in the background after the overlay closes. It is saved exactly as exported, so redactions and annotations are burned in and OCR runs on that image. Instant text grab is not saved, since it has no image.
- **Storage:** app data dir `history/`, holding `<id>.png`, `<id>.thumb.png` (fits 480×320) and `index.json` (id, time, size, OCR text, starred). One JSON index, no database. The index is written to a temp file and renamed, so a crash can't wipe it. A 600×400 shot took ~60 ms to save, OCR included.
- **Gallery (2026-12-06, replaced the History window, owner's call):** its own page in the Settings sidebar (tray → Gallery…, a screenshot's done card), so shots and videos open right there instead of in a second window. The sidebar order is now Shortcuts, Recording, Gallery, Saving, History, AI re-read, Settings: recording comes before saving. Saving holds both folders (Screenshots, Videos), and the Recording page keeps only how videos are recorded. Filter chips: All / Screenshots / Videos / Starred.
  - **Recordings are entries too.** The index holds the MP4's path and length, plus a thumbnail of the recorded area at Stop. The MP4 stays where it was saved. It plays in the viewer through `shot://<id>.mp4` with Range replies (4 MB max each) so seeking works.
  - **Deleting a video** in the Gallery moves the MP4 to the Recycle Bin (`os::trash`, owner's call). Retention skips recordings (an entry is only a thumbnail, and the MP4 would stay anyway). A video whose file was moved or deleted outside the app drops out of the list.
- **Grid** (was the History window): search box (every word must appear, any order and case, matched words shown in a snippet), a Starred filter, and a newest-first grid. Click a thumbnail or Copy to copy it. Show in folder. Star to keep forever. Delete takes two clicks ("Sure?"). `Ctrl+F` or `/` focuses search.
- **Retention:** Settings → History, 1 / 7 / 30 / 90 / 365 days or Forever (default 30). It applies on change (asks first when shortening), after each save, and at startup.
- **Safety:** ids from the page are checked before they become file names, so they can't escape the folder. Thumbnails load through Tauri's asset protocol, scoped to `$APPDATA/history/**` only.
- Tested in the real app with a temporary hook: save + OCR + files + index, thumbnail loads in the real window, search hit/miss with snippet, star saved to disk, copy, two-click delete removes the files.

## 7. Roadmap

### v1: core loop (target ~1–2 weeks)
- Tray app, starts with Windows (optional).
- Global hotkeys (2-key defaults) + settings screen to rebind them, with conflict warning.
- In-place region capture across all monitors, DPI-correct.
- Blur / Pixelate / Solid box.
- Offline OCR: copy-all popup + instant text hotkey.
- Finish prompt: Copy / Save / Copy & save.

### v2: differentiators
- Live Text, Smart actions, Smart Redact, annotation tools.

### v3: power features
- Searchable history, pinning shelf, smart snap + magnifier/color picker, AI re-read (BYO key), scrolling capture.

### Later / maybe
- Mac, Linux, then mobile (editor-only).

## 8. Build order for v1 (de-risk first)

1. **Spike: Windows OCR quality.** Run `Windows.Media.Ocr` on ~10 real screenshots. If quality is bad, rethink the engine (e.g. Tesseract, PaddleOCR) before building UI.
2. **Spike: overlay speed.** Tauri transparent overlay across all monitors, measure hotkey→visible. Must be < 200 ms. If not, consider a pre-created hidden window kept warm.
3. Scaffold the Tauri 2 app (tray, single instance).
4. Global hotkeys + settings persistence.
5. Region selection overlay, multi-monitor + DPI.
6. Toolbar + blur/pixelate/box.
7. OCR copy-all + instant text grab.
8. Copy / Save / Both.
9. Use it daily; fix friction.

## 9. Assumptions to validate

| Assumption | Cheapest test | Kills / changes the plan if… |
|---|---|---|
| Windows OCR is good enough on real screenshots | Spike #1 above | Poor accuracy → swap engine |
| Tauri overlay can appear in < 200 ms on multiple monitors | Spike #2 above | Too slow → keep a warm hidden window, or reconsider stack |
| Blur/pixelate is acceptable for most redaction | Use it daily | Solid box already covers secrets |

### Spike results (2026-10-28)

- **OCR:** Windows OCR in Rust gets ~100% on prose, UI text, URLs, and keys. Small text needs upscaling. Rule: a 2× pass runs in parallel with the native pass, and its result is used only if the median word height is under 16 px. Upscaling everything hurt normal text, so the threshold stays.
  - The 2× upscale is plain pixel doubling. It reads as well as a smooth resize and costs 12 ms instead of 600+ ms on a 1200×800 area.
  - Timing (dev build): 7–34 ms for typical selections. The worst case is a 1200×800 area of small text at ~430 ms, which used to take ~4 s.
  - The dev profile builds our own crate with `opt-level = 1`, because generic image code compiled unoptimized was ~20× slower.
- **Overlay speed (debug build, 1 monitor, warm hidden window):** hotkey→visible is **95–111 ms** when the machine is idle and ~170–200 ms under load. Sending the 8 MB frame through Tauri IPC took 88–124 ms. The fix is to post it as WebView2 shared memory (`PostSharedBufferToScript`), which takes 14–35 ms. Fast PNG was tried and was slower: encoding plus decoding cost more than the transfer it saved.
- **Hotkey conflict:** running Lightshot owns `Shift+PrtSc`. That left the text grab dead, so the default moved to `Ctrl+Shift+PrtSc`.
- v1 selection is per monitor; it can't span monitors.
- CLI flags `--capture` / `--text` / `--close` trigger or end a capture through the running instance, which is handy for testing and shortcuts.

## 10. Not doing (and why)

- **Upload / share links.** Lightshot's public, guessable URLs have leaked people's data. Local only: clipboard, save, drag-drop.
- **Screen recording / GIF.** It's basically a second app.
- **Beautify / mockup.** Nice to have, not the owner's pain.
- **Ask-AI-anything / translate.** Not wanted now; trivial to add once the AI hookup exists.
- **Fully automatic redaction.** Too easy to silently hide the wrong thing.

## 11. Status and open items

Released: v0.2.1 on GitHub (installer + auto-update). Every feature in §6 is built and unit- or mock-tested.

Never hand-tested in the real app (the owner's list; tick off here, nowhere else):
- Draw (pen), scrolling capture on a real page, Live Text link chips opening the browser
- Moving, resizing and deleting a blur, the History viewer, the colour palette and custom picker, the light/dark theme
- Save as, Ctrl+Shift+PrtSc text grab, hotkey rebinding, autostart
- Multi-monitor, 125% / 150% display scaling
- AI re-read with a real key
- Pinning shelf: toggle (button, `F`, tray tick), shelf appears left without stealing focus, drag it to the right edge and it stays there after restart, drag a thumbnail into Chrome, Discord/Slack, Explorer and an editor (removed after the drop, kept on Esc), × and Clear

Naming: the visible name is **Shutter** (2026-11-12). The bundle id, exe name and AI-key vault name stay `screenshot-app`, so settings, History and a saved key survive.

## Updates (v0.2.0)
- Auto-update from GitHub Releases: a quiet check 3 s after start, notification if newer; Settings → General has Check / Update (downloads, installs passively, restarts).
- The Update button animates each step (2026-12-02, owner asked for it): spinner while checking (shown at least 0.7 s), bobbing arrow and halo when a version is ready, a bar filling with the real download (`update:progress` events from `install_update`), shimmer while installing, a drawn tick before the restart (0.9 s pause on macOS/Linux; Windows quits for the installer), a shake on errors. Reduced motion is respected. Browser mock: `dev/mock-settings.html`.
- Updates are signed (minisign key); unsigned or tampered installers are refused. Why: an updater is a remote code path, signing is the trust anchor.
- Done in Rust commands, not the JS plugin API, to keep the "everything goes through app commands" rule.

## Owner fixes (2026-11-20)
- Settings always opens on Shortcuts (the first page), not the last page you visited. Owner's call.
- History: click a thumbnail to view the full image in the window (← → step, Ctrl+C / Copy, Esc or click outside closes). Copy stays on the Copy button.
- Redactions (blur, pixelate, black box) can be picked with Select (V): drag to move, Del to delete, Ctrl+Z undoes. Notes stay on top and win a click. Moving re-renders from the original, so the old spot is clean; a redaction stays inside the selection.

## Owner fixes (2026-11-21)
- History images load through the app's own `shot://` protocol (plain file reads, ids checked), not Tauri's asset protocol, which compares canonical paths and refused files Windows had stored elsewhere (virtualized AppData). The asset protocol is now off.
- Finish buttons: **Copy** copies only; **Save** (Enter, primary) saves and copies; Save as also copies once a file is picked. The "Copy & save" button is gone.
- A picked blur / pixelate / black box shows 8 resize handles; edges stop 4 px short of each other so a box never flips; stays inside the selection.
- Colour: 12 swatches (round the wheel, then white, grey, black, brown) plus Custom (the system colour picker), from the Colour button; C still steps through the palette. Step badges pick dark text on light colours.
- Settings: the "General" page is now **Settings** (gear icon) with a Theme row: System / Light / Dark, stored in localStorage `shutter-theme`, applied live to Settings and History.


## macOS and Linux (started 2026-11-24)
Goal: the same app on every Mac (Apple Silicon + Intel) and as many Linux distros as possible, installed with one command. Research summary and decisions:
- **Phases.** 1) code port (done, CI green on all three; not yet run on a real Mac/Linux box); 2) release CI (built 2026-11-26: `release.yml`, tag-triggered) with `tauri-action` building Windows, one universal macOS app and Linux on ubuntu-22.04 (oldest glibc) into a draft release with one combined `latest.json`; 3) install channels: own Homebrew tap (`brew install --cask zahidhossin39/tap/shutter`), `install.sh` one-liner (deb on Debian/Ubuntu, rpm on Fedora/openSUSE, AppImage elsewhere), AUR `shutter-bin`, winget; Flathub last.
- **Per-OS pieces.** Overlay frame: WebView2 shared memory on Windows, `frame://` protocol elsewhere (raw RGBA, keyed by the asking webview). OCR: Windows.Media.Ocr / Apple Vision / `ocrs` with its ONNX models bundled as Linux resources (`scripts/get-ocr-models.sh`). AI re-read: WinRT HTTP + Credential Manager on Windows, `ureq` + `keyring` (Keychain / Secret Service) elsewhere. Scroll input: SendInput on Windows, `enigo` elsewhere (macOS needs Accessibility; Wayland can't send input, so scrolling capture is X11/macOS only).
- **macOS hotkeys (fixed 1.1.1, owner's friend report 2026-12-01).** Macs have no PrtSc key, so the PrtSc defaults registered ("Active") but could never be pressed. Mac defaults are now Option+S (capture) / Option+T (text) (`settings::default_hotkeys`); saved PrtSc hotkeys move to them on start (`fix_for_mac`). The recorder (`src/hotkey-record.ts`, tested) keeps listening on fn/globe, Caps Lock or a key without a modifier, instead of saving it and failing with "Add a modifier key". Labels say Cmd / Option / Control on a Mac. Silent Voice worked on the same Mac because its defaults only use keys every keyboard has.
- **macOS audit (2026-12-01).** Also fixed: (1) Screen Recording is checked before each capture (`os::mac::screen_access`: CGPreflight/CGRequestScreenCaptureAccess); without it macOS returns only wallpaper + menu bar, so we notify and open the Privacy pane instead. (2) Scrolling capture checks Accessibility first (`AXIsProcessTrusted`), else it stopped after one frame. Both grants reset on every update of the unsigned app; the $99 Developer ID is the real fix (owner's call). (3) Cmd, not Ctrl, for copy / undo / save as in the overlay, and copy / find in History; labels follow. (4) Settings wording: "Start when you sign in", Keychain instead of Credential Manager, "your computer's light or dark setting". Still to hand-test on a real Mac: window snap (menu bar / Dock windows may outline), the menu-bar icon is not a template image (doesn't adapt to dark/light), Segoe/Cascadia fonts fall back to the Mac's own.
- **macOS.** Overlay at screen-saver level on all Spaces, placed in points (xcap reports monitors in points, images in pixels). Accessory activation policy: no Dock icon. Screen Recording permission prompt on first capture. Unsigned for now: users click Privacy & Security > Open Anyway once, and must re-allow Screen Recording after each update (TCC ties grants to the signature). A $99 Developer ID fixes both; owner decides before the Mac release.
- **Linux.** Own capture in `screens.rs`, not xcap: xcap 0.9 links PipeWire bindings that need newer headers than Ubuntu 22.04 / Debian 12 (CI failed on them). X11 reads the root window (x11rb); Wayland takes one screenshot through the xdg-desktop-portal (GNOME asks once) and the overlay goes fullscreen, since Wayland ignores window positions. Snap-to-window outlines are off on Linux for now. Global hotkeys on Wayland go through the xdg GlobalShortcuts portal (`portal_keys.rs`; KDE Plasma 6, GNOME 48+, Hyprland): the desktop asks once to confirm the keys and owns them after that (changed in its own shortcut settings). The X11 grab is skipped there: through XWayland it "registered" but only fired while an X11 window had focus, so Settings said Active and nothing happened (CachyOS + KDE report, 2026-11-30). Without the portal, Settings says to bind `skyshot --capture` in the desktop's keyboard settings. Programs we open (xdg-open for Show logs, folders, links) get the AppImage's `$APPDIR` paths stripped from their env (`os::appimage_env_fixes`): its bundled Ubuntu 22.04 libraries broke kde-open on newer distros, and failures are now logged. Only the AppImage self-updates; deb/rpm installs (no `APPIMAGE` env) get "Download x.y.z", which opens the releases page. Tray needs AppIndicator (GNOME needs the extension).
- **Testing.** `check.yml` lints and tests on Windows, macOS and Ubuntu. Nobody here can run the Mac or Linux app; both need a hand-test by a real user before release.
- **Linux name.** Debian/Ubuntu already ship an unrelated screenshot app as package `shutter` (/usr/bin/shutter, version 0.99+). Tauri names the deb/rpm after productName, so ours would be "upgraded" into that one. Linux builds use productName "Shutter App", package and command `shutter-app` (tauri.linux.conf.json). Windows/macOS stay "Shutter".
- **Install.** `install.sh` (repo root): `curl -fsSL https://raw.githubusercontent.com/zahidhossin39/shutter/main/install.sh | sh`. macOS: the universal .app.tar.gz (same file the updater uses) into /Applications (curl sets no quarantine flag, so no Open Anyway step). Links come from latest.json, not the GitHub API (60 requests/hour per network). Linux: deb / rpm by distro, else AppImage in ~/.local/bin with a menu entry (runs unpacked without FUSE 2). Homebrew: own tap `zahidhossin39/homebrew-tap`, cask written by release.ps1 after each release.
- **Released v0.3.0 (2026-11-26)**: first release from CI. A draft's latest.json has API asset urls; release.ps1 rewrites them to /releases/download/<tag>/ links before publishing (`-Resume` continues a stopped run).

## Renamed to Sky Shot (2026-11-27, v0.4.0)
Owner's call. Repo `zahidhossin39/SkyShot` (GitHub redirects `shutter` links, so old copies still find latest.json). productName "Sky Shot" everywhere; the app id `com.zaid-hossain.screenshot-app` stays, so settings, History and the saved AI key carry over. Internal names stay too (`shutter-theme` key, `shutter.log`, keyring "Shutter AI key", the signing key file).
- Windows: NSIS keys installs by product name, so an update would install Sky Shot next to Shutter. `src-tauri/windows/hooks.nsh` (post-install) deletes the old program folder, shortcuts and Installed-apps entry, and moves the "start with Windows" value to the new name.
- Linux: package and command `skyshot`; the deb/rpm replace/obsolete `shutter-app`. The `shutter-app` naming workaround is gone.
- macOS: `Sky Shot.app`. The in-app updater replaces the bundle in place, so an updated copy keeps the folder name Shutter.app; install.sh and the new `skyshot` cask install `Sky Shot.app` and remove an old Shutter.app.

## Branding and Material Design 3 UI (2026-11-27)
- **App icon:** `src-tauri/icons/app-icon.png` (1024×1024, sky-to-amber gradient with 5 white stars, replacing `app-icon.svg`) generates all desktop/store icons via `npm run tauri icon src-tauri/icons/app-icon.png`. `src/assets/logo.png` provides the Settings brand mark.
- **Hidden tray icon (`src-tauri/icons/tray.png`):** the 5 gradient stars alone on transparency (64×64 PNG cropped tight to the stars for crisp HiDPI scaling), embedded in `tray.rs` via `tauri::include_image!("icons/tray.png")`. Taskbar/Start/installer keep the sky-gradient app icon. `src-tauri/build.rs` emits `cargo:rerun-if-changed=icons` so icon updates re-embed automatically.
- **UI refresh (Material Design 3):** Settings, History, Shelf, and Overlay updated to minimal Material Design 3 tokens (`src/theme.css`: semantic colour roles, tonal surfaces, typography/shape scales, state layers) across light and dark themes.

## Contributor PRs merged (2026-12-04, MJ-Polok #1–#3)
- **Linux / Wayland (#1).** GlobalShortcuts portal: reuses shortcuts the desktop already stored (ListShortcuts), follows `ShortcutsChanged`, ignores presses from old sessions, and times out (10 s / 60 s) instead of waiting forever. A cancelled prompt is remembered (`wayland_shortcuts_declined`) and asked again only after changing or resetting a shortcut in Settings. Settings and the tray show the trigger the desktop actually bound. Clipboard keeps one arboard handle alive on Linux (Wayland drops the content when it closes; `wayland-data-control` feature). Wayland capture goes fullscreen on its own monitor, and the portal screenshot is cropped per monitor scale (mixed DPI, vertical stacks). Scrolling capture is hidden on Wayland (apps can't send input there). AppImage autostart points at the real AppImage and adds `APPIMAGE_EXTRACT_AND_RUN=1` without FUSE 2. The Linux `productName` is `skyshot` (package and AppImage names follow; old `sky-shot` / `shutter-app` packages are replaced). install.sh: doas/su without sudo, glibc check, AppImage on immutable distros, icon.
  - Fixed on merge: changing a shortcut on Wayland froze the app (settings locked twice in one statement).
- **Security (#3).** Every command checks which window called it (`require_window`: overlay / settings / history / shelf). Production CSP (no inline scripts or styles; the theme script moved to `public/theme-init.js`). The `frame` protocol answers CORS only for the app's own origin. Image sizes from the page are overflow-checked (`rgba_byte_len`). Blur checks that canvas `filter` really blurs, else uses a JS blur (`src/blur.ts`), so older WKWebView / WebKitGTK can never export readable "blurred" text.
  - Dropped on merge: a version rollback to 1.1.0 and Windows timestamp-signing settings (no certificate yet).
- **OCR, AI, overlay (#2).** Tall images are read in overlapping 10,000 px bands and merged without duplicate lines. AI re-read: 45 s timeout; images shrunk to ≤2560 px and ≤3.5 MB. Each finished shot is PNG-encoded once and reused for history and shelf. History IDs get a sequence number (two shots in one millisecond no longer collide). Overlay: labels and pop-ups avoid each other, stale OCR / AI answers are ignored, a 5 s frame timeout, a highlighter line drag becomes a readable band, colour-picker close button. Settings: error banner; PrtSc combos record reliably.
  - Changed on merge (owner, 2026-12-04): starting a new selection keeps blurs and marks; the PR cleared them with no undo.

## Windows code signing via SignPath Foundation (decided 2026-12-05)

- Problem: Panda Dome quarantined the unsigned 1.1.1 and 1.2.0 installs on a friend's PC ("screenshot-app.exe (Virus)"), so the app vanished from search. VirusTotal: 0 vendors flagged the 1.2.0 installer. Silent Voice ships the same unsigned way without this, likely because Sky Shot's mix (screen capture + simulated input + start with Windows + hidden full-screen windows) matches a spyware heuristic. Unproven: no detection name yet.
- Owner's call: no paid certificate. Apply to SignPath Foundation (free for OSS; publisher shows as "SignPath Foundation"; every release approved by hand; all committers need GitHub MFA).
- Done in the repo: `CODE_SIGNING_POLICY.md` (roles, privacy), README link, `release.ps1` appends the policy line to every release page.
- Still to do after approval: workflow signs the inner exe and the NSIS installer through `signpath/github-action-submit-signing-request` (needs `SIGNPATH_API_TOKEN` secret and org id). Signing doesn't skip SmartScreen at first; reputation builds over downloads.
- **Rejected 2026-12-05:** not enough public visibility (0 stars, no outside articles or discussions). Reapply once that changes.
- **Microsoft Store MSIX packaging (added 2026-12-28):** Windows 11 Smart App Control hard-blocks unsigned web-downloaded `.exe` installers with no "Run anyway" button. Added MSIX Store packaging (`src-tauri/msix/AppxManifest.xml.template`, `scripts/build-msix.ps1`, `.github/workflows/release.yml`, `docs/microsoft-store.md`) plus runtime MSIX detection (`os::is_msix_packaged()` via `GetCurrentPackageFullName`): Store installs automatically disable the GitHub self-updater (Store Policy 10.2.7) and use WinRT `StartupTask` (`SkyShotStartup`) instead of `HKCU\...\Run`. Individual Microsoft Store developer accounts are free ($0); once `MS_STORE_IDENTITY_NAME`, `MS_STORE_PUBLISHER`, and `MS_STORE_PUBLISHER_DISPLAY_NAME` secrets are set, every release auto-builds `Sky.Shot_X.Y.Z_x64.msix`.

### Later: grow visibility (owner, 2026-12-06)

Parked, to deep-dive later. Goal: enough public signal to reapply to SignPath, and a much broader audience overall.
- Research first: where screenshot / productivity tools find users (Reddit r/software, r/opensource, r/Windows; Hacker News "Show HN"; Product Hunt; YouTube reviewers; alternativeto.net; awesome-lists), what launch posts work, and what a good README / demo video / GitHub topics add.
- Then: a launch plan, asking users for stars, and tracking stars, forks, downloads and outside mentions.
- Reapply to SignPath (signpath.org/apply) when the repo shows real adoption.

## Scrolling capture: a resting hand no longer stops it (2026-12-06)

- Bug: in Gmail the capture saved one frame; the log said "stopped by the user". The take-over check fired when the cursor moved more than 4 px from where it was parked, so a hand resting on the mouse stopped it before the first scroll.
- Fix: only a move of more than 60 px (or Esc) stops it, and the cursor is put back on the area before every scroll. Proven on a real Chrome page with `real_scroll_capture`: a 6 px nudge stopped it before the fix; 6 px and 40 px nudges now give the full 19,167-row stitch.

## Scrolling capture keeps going, and Sky Shot's own notification card (2026-12-06)

Owner's report on 1.2.0 + the first fix: the Gmail capture still ended early, nothing showed it was working, and the result appeared as a "Windows PowerShell" notification.
- **The mouse never stops a capture** (owner's call). Only Esc or the card's Stop button do. Each step moves the cursor onto the area just long enough for the wheel to land (30 ms), then puts it back where the user has it. Esc is polled every 15 ms on its own thread while a capture runs: checking between steps missed quick taps.
- **No shadow lines.** Gmail's Reply bar casts a soft shadow onto the page; those rows change with the page, so they weren't counted as fixed and every step stitched a faint grey line in. 16 rows above a detected fixed bar are held back too (`SHADOW_ROWS`).
- **Notification card** (`toast.rs`, `toast.html`): bottom-right of the work area, app-styled (logo, "Sky Shot", M3 tokens, light/dark). States: *progress* (spinning ring around the logo, sliding bar, Stop), *done* (thumbnail of the shot + green tick, Open → History, click anywhere opens it), *info*, *error*. Auto-hides (5 s done, 4.5 s info, 8 s error; paused on hover). `output::notify` now goes here, so every app message uses it; the OS notification is only a fallback if the window failed to build.
- The card window is `content_protected`: Windows excludes it from capture (`WDA_EXCLUDEFROMCAPTURE`, verified affinity 0x11), macOS sets sharingType none. So it never appears in screenshots or stitches, even over the captured area. Linux has no such flag, so there the live progress is skipped during the capture (Stitching and the result still show).
- Names: **Scrolling capture** while frames are taken ("Frame N · Esc or Stop to finish"), **Stitching** while the frames are joined, **Long screenshot copied** when done.
- Verified on a real Gmail thread through the dev app (capture → drag → L): full 1421 × 1434 with the mouse wiggled the whole time, no card in the stitch; Esc after 1.5 s stopped at 1091 px and kept it. Card states checked in `dev/mock-toast.html`.

## Starts quietly, opens in one click, Silent Voice-style footer (2026-12-06)

Owner's list after the scrolling-capture fix.
- **Sign-in start is quiet.** The Run-key entry carries `--autostart` (`AUTOSTART_ARG`); launched with it, the app starts in the tray and opens no window. Any other launch (Start menu, desktop shortcut, a second click while running) opens Settings at once, so one click is enough. "Start when you sign in" is now on by default for fresh installs (first run only; turning it off sticks). Idle cost measured: 0 CPU over 10 s, ~200 MB private memory in total, mostly WebView2 for the pre-created overlay/toast windows (main exe ~9 MB).
- Dev builds (`\target\debug\`, `\target\release\`) never register autostart, so the startup entry can't point at a dev exe. An installed copy rewrites the entry with its own path the next time it starts.
- **Settings window** is resizable and maximizable (min 720 × 520); the page centres and widens to 760 px on big windows.
- **Footer like Silent Voice:** a three-way theme switch (System / Light / Dark icons, sliding thumb, arrow keys) and the version (`v1.2.0`) at the bottom of the sidebar. The Theme row left the Settings page.
- **Update button in the sidebar:** Settings checks for an update 0.4 s after it opens; if one exists, "Update to vX" appears above the footer (fill shows download %, then Installing / Restarting; × hides it for this session). It drives the same install as the General page button.
- **Info buttons (ⓘ)** next to features that need explaining: capture shortcut, text shortcut, double-tap key, keep shots, AI re-read, start at sign-in, pinning shelf. Clicking opens a short panel; it never flips the switch next to it.

## Screen recording (experiment branch `experiment/screen-recording`, started 2026-12-06)

Goal (owner): a recorder lighter than OBS while heavy work runs in the background (Claude Code, Antigravity, builds), simple, and top quality. Main use: YouTube tutorials (screen share, websites, games being made), edited afterwards. Research (Gemini, sources inside): `docs/research/recording/` (video pipeline, audio and file, product).

**Why OBS feels heavy and how we beat it.** OBS runs a live scene compositor and preview, and many setups encode on the CPU (x264). In LTT Labs' 2026 test (H.264 6 Mbps), Game Bar cost about 1 fps and ShadowPlay about 3, OBS 5 to 16. The light recorders capture on the GPU and hand frames straight to the GPU's video encoder, with no preview and no CPU copy. We do the same.

Decisions (owner, 2026-12-06):
- **Windows first.** macOS (ScreenCaptureKit + VideoToolbox) and Linux (portal + PipeWire + GStreamer/VA-API) come after it is solid.
- **Hardware encoder when there is one, CPU only as a last resort.** Even without a graphics card, Intel/AMD processors' built-in graphics have a video encoder (owner's PC: Intel UHD 620 = Quick Sync, H.264 + HEVC). Order: NVIDIA / AMD / Intel hardware encoder through Media Foundation, else Windows' own CPU H.264 encoder.
- **Start:** its own rebindable hotkey (default to pick in step 4; not Alt+PrtSc, which Windows uses for the active window) opens the same area picker (area / window / whole screen); also a Record button in the capture toolbar and the tray.
- **v1 = core only:** area / window / full screen, mic and PC-sound toggles, pause/resume, a small Stop/Pause bar hidden from the recording (`WDA_EXCLUDEFROMCAPTURE`, like the notification card), MP4 saved to Videos\Sky Shot and copied, with a done card. Trim, GIF, click highlights, webcam: later.
- **Long recordings are normal:** crash-safe from day one (fragmented MP4 while recording, finalized to a normal MP4 on stop; recovery on next start).
- **Edited afterwards:** audio tracks = 1 mixed (plays everywhere) + mic + PC sound, so the voice can be fixed in the editor. Constant frame rate (editors such as Premiere and Resolve drift on variable frame rate).
- **Format:** H.264 in MP4 (plays and edits everywhere); AAC 48 kHz audio.
- **Licence:** stay MIT, no bundled FFmpeg or x264. Cap's recording engine is AGPL, so it is reference only; its `scap-*` crates and `windows-capture` (both MIT) may be used.

Pipeline (Windows; capture method changed by the step 1b measurements below): DXGI Desktop Duplication (WGC only for single-window capture) -> D3D11 texture -> crop on the GPU, BGRA to NV12 with the D3D11 video processor -> Media Foundation hardware H.264 encoder sharing the same D3D11 device (`IMFDXGIDeviceManager`, zero copy) -> fragmented MP4. Audio: WASAPI loopback (PC sound) + mic (`wasapi` crate, same `windows` 0.62), stamped with the same clock as video (QPC), silence filled when nothing plays, AAC through Media Foundation. A frame pacer repeats the last frame when the screen is still, so the frame rate stays constant.

Quality defaults: native resolution, 60 fps (30 selectable), quality-based rate control tuned for sharp text, B-frames 2, no lookahead; even width/height.

Steps (one at a time, each tested before the next):
1. **Spike (go/no-go):** 30 s whole-screen recording on the owner's PC through WGC -> Quick Sync -> MP4. Measure CPU and dropped frames while a heavy load runs, against OBS on the same clip. Check the yellow border on this Windows build. Decide `windows-capture` crate vs our own small module.
2. **Video engine:** area and window capture, GPU crop, constant frame rate, encoder detection and CPU fallback, quality settings.
3. **Audio:** PC sound + mic, sync, silence, device unplugged mid-recording, 3 tracks.
4. **File safety:** fragmented MP4, finalize on stop, recover after a crash.
5. **UI:** hotkey, Record in the overlay and tray, the floating Stop/Pause/Mic bar with timer, done card (thumbnail, Open, Show in folder), Settings section (fps, quality, mic, PC sound, folder).
6. **Owner test:** a real tutorial session with Claude Code and Antigravity running, compared with OBS.

Risks to check early: the yellow border may stay on for an unpackaged app on some Windows 11 builds; Windows 11 24H2+ caps capture at 60 Hz unless `MinUpdateInterval` is set; HDR screens need tone mapping; mixed-DPI area coordinates; per-app audio needs Windows 10 build 20348+ (not in v1).

### Step 1 results: spike (2026-12-06, owner's laptop: i7-8650U 4c/8t, Intel UHD 620, 15 W, Windows build 26300)

Tools (throwaway, `src-tauri/examples/`): `rec_spike` records the primary monitor (`windows-capture` 2.0.1: WGC -> GPU surface -> WinRT MediaTranscoder with hardware on -> MP4); `cpu_load` is a fixed job on all 8 threads, timed, standing in for heavy background work. `dev/motion.html` keeps the screen changing (scrolling code, moving box, frame counter). Measurement scripts sample the GPU engines and per-process CPU; Intel Quick Sync encodes on the engine Windows labels "VideoDecode" (there is no "VideoEncode" engine on this chip).

- **Works:** 1920x1080 H.264 Main, constant 60 fps (padded), 14 Mbps at a 16 Mbps target, sharp text, cursor in, no border inside the video. Handing a frame to the encoder takes ~13 us. The encode runs on Quick Sync (video engine 17% busy at 30 fps, 35% at 60 fps).
- **Owner's OBS on this PC:** x264 is its only video encoder (no Quick Sync in OBS here), set to 1280x720 30 fps "Stream" quality. That is why OBS loads the CPU.
- **Cost (heavy job time, alone = 25-31 s, drifts with laptop heat):**

  | While | Job | CPU clock | Notes |
  |---|---|---|---|
  | nothing | 25-31 s | ~150% | |
  | owner's OBS, x264 720p30 | 29.8 s | 146% | obs64 7% CPU, kernel 0.6% |
  | spike, capture only, 30 fps | 29.6 s | ~138% | recorder 0.1%, GPU 3D 15 -> 24% |
  | spike, Quick Sync 1080p30 | 32-32.4 s | ~137% | recorder 2%, kernel ~3% |
  | spike, Quick Sync 1080p60 | 37-41 s | ~135% | recorder 4-5%, kernel 5-7%, dwm +2-3% |

- **Why:** CPU and graphics share one 15 W budget; graphics work lowers the CPU clock (154% -> 136%), so the job slows even though the recorder itself uses 2-5% CPU. Most of the cost is the capture (WGC + compositor), then the encode; it roughly doubles from 30 to 60 fps.
- **Verdict: go, with work to do.** The pipeline is proven (hardware encode, sharp 1080p, far better quality than the owner's OBS), but this first version is not yet lighter than OBS on a 15 W laptop: 1080p30 slows heavy work ~24% vs OBS ~5-15% (OBS records 720p at about a third of the bitrate). Next experiments, measured the same way: DXGI Desktop Duplication instead of WGC (OBS's display capture), our own Media Foundation sink writer (fewer copies, Intel low-power encode), skip encoding while the screen is still, and 30 fps as the default for tutorials.

### Step 1b results: a pipeline lighter than OBS (2026-12-06)

New spike `src-tauri/examples/mf_spike.rs`: DXGI Desktop Duplication -> copy into a ring of 8 GPU textures -> Media Foundation sink writer with hardware transforms, sharing ONE D3D11 device (`IMFDXGIDeviceManager`), H.264 High profile. `dxgi_spike.rs` measures capture alone. (The three spikes were deleted once the real engine replaced them; they're in git history before the step 6 audit.) OBS was started fresh for each of its runs (`--startrecording --minimize-to-tray`) and its file checked to be growing.

Capture alone (30 fps, constantly moving screen): WGC lowered the CPU clock and slowed the job ~15%; **DXGI barely registered** (clock stayed ~154%). So DXGI replaces WGC for screen and area capture.

Head-to-head, heavy job time (two rounds each, same session):

| Screen | Alone | Owner's OBS (x264 720p30) | Ours 1080p30 | Ours 1080p60 | Ours 1080p60, still frames skipped |
|---|---|---|---|---|---|
| constantly moving (worst case) | 25.1-25.8 s | 31.3-31.4 s (+23%) | 27.0-27.3 s (+7%) | 28.5-31.7 s (+12-24%) | - |
| typing, mostly still (tutorial) | 21.7-22.3 s | 26.7-28.5 s (+26%) | - | 24.3-24.8 s (+12%) | **22.6-23.1 s (+4%)** |

- Our recorder process uses 1-2% CPU; the rest of the cost is the shared 15 W budget (GPU work lowers the CPU clock).
- Scaling to 720p on the GPU cost more than encoding 1080p as is (28.4-29.2 s): always record at native size.
- Encoder speed settings (`CODECAPI_AVEncCommonQualityVsSpeed` 0, no B-frames, low latency) changed nothing measurable.
- Skipping unchanged frames also halves the file (9 vs 16 Mbps for the same 70 s).

Still to solve (in the build steps):
- **Cursor:** DXGI frames have no cursor; draw it ourselves from `DXGI_OUTDUPL_FRAME_INFO` pointer shape/position (GPU blit).
- **Frame rate vs editors:** skipping still frames gives a variable frame rate. Players and Premiere are fine; DaVinci Resolve drifts on VFR (research). Decide in step 5: light default + an "editor-friendly constant frame rate" setting (+~8% cost), or another way.
- Teardown: release every Media Foundation object before `MFShutdown` (the spike crashed on exit until it skipped the call).
- Media Foundation doesn't report the hardware encoder's name through the MFT attributes; the GPU video engine load is the proof it runs on Quick Sync.

**Verdict:** the target is met on the owner's laptop. 1080p60 with still frames skipped slows heavy work ~4% vs ~26% for OBS at 720p30, at much higher quality. Next: step 2, the real video engine (area/window, cursor, frame pacing, encoder fallback) built on this pipeline.

### Step 2: adaptive video engine (2026-12-06)

Code: `src-tauri/src/recorder/` (`mod.rs` pure planning + tests, `win.rs` Windows engine); `examples/rec_engine.rs` drives it (`rec_engine probe`, `rec_engine <secs> <out> key=value...`).

- **Probe** (`probe()`): every H.264 / HEVC / AV1 encoder Media Foundation lists, hardware (NVIDIA / AMD / Intel) then CPU, and the largest frame each accepts (tries 8K down to 1080p). Monitors with physical size and refresh rate. This laptop: Quick Sync H.264 4096x2304, Intel HEVC 3840x2160, CPU H.264 8192x4320, CPU HEVC 4096x2304; 1920x1080 @ 60 Hz.
- **Plan** (`plan()`): native size whenever an encoder takes it (up to 8K, picking the codec that can); a GPU encoder always beats the CPU one, even scaled (the CPU one takes 8K but would slow the user's work). No GPU encoder: CPU at <=1080p30 (1440p at Max quality). FPS: 60 on GPU, 30 on CPU, never above the monitor's refresh. Bitrate = pixels x fps x quality (Low/Standard/High/Max = 0.04/0.07/0.10/0.15 bits per pixel) x codec efficiency (HEVC 0.7, AV1 0.6), 1-200 Mbps. User picks (fps, quality, codec, max height) are kept within what the PC allows; step 5's Settings choices come from the probe.
- **Recording**: monitor found by desktop position; area cropped on the GPU (`CopySubresourceRegion`); pause leaves the paused time out; constant or variable frame rate; Windows taking the screen away (UAC, lock, mode change) is recovered by re-duplicating while the last frame repeats; exact per-frame timestamps (60/1, no drift). An area outside the screen is refused, not clamped.
- Verified on this laptop with ffprobe: full screen, odd area (1001x777 -> 1000x776, pixel-identical to a crop of the full frame), VFR, pause (6 s with 2 s paused -> 4.05 s), HEVC, scaled 720p, CPU-only fallback (1080p30), AV1 refused with a clear error.
- Not yet tested: access-lost recovery (needs a UAC prompt or lock screen mid-recording), multiple monitors, non-Intel GPUs.

### Step 2b: pointer and single window (2026-12-06)

- **Pointer** (`recorder/gpu_cursor.rs`): DXGI frames have no pointer, so we draw it: the shape from `GetFramePointerShape` (monochrome, colour, masked colour; pure conversion `cursor_image()` unit-tested) becomes a small texture, blended as one quad per frame by a tiny shader, plus an invert pass for pointers that XOR the screen (text I-beam). Each written frame = a copy of the clean picture + pointer, so pointer-only moves need no new screen capture; with still frames skipped, moving the mouse alone still makes frames. Verified: the arrow tip lands on the exact pixel set with SetCursorPos. Optional (`Target.cursor`).
- **One window** (`Source::Window(hwnd)`): Windows.Graphics.Capture on the same D3D11 device (no CPU copies), recorded even while covered (verified with a window behind the Claude app), no yellow border, pointer drawn by Windows, updates throttled to the recording fps where Windows supports it. Size fixed at the start (`window_size()` for planning, visible frame without the invisible resize border); if the window grows, its top-left part is kept; if it shrinks, the rest is black. Area and full-screen stay on DXGI, which is far lighter.

### Step 3: audio (2026-12-06)

- **Capture** (`recorder/wasapi.rs`, plain `windows` calls, no new crate): PC sound = loopback of the default output, mic = default input; Windows converts both to 48 kHz stereo float. An unplugged or switched device is reopened every 0.5 s on the new default; silence fills the gap.
- **Timeline** (`recorder/mix.rs`, pure + unit-tested): every packet carries its capture time on the performance counter, the clock video frames use too, so it's placed where it belongs; gaps (loopback sends nothing while no app plays sound) become silence, overlaps are trimmed. No drift from counting samples. Paused time is taken out of both.
- **Tracks:** mic + PC sound gives three AAC-LC 192 kbps tracks: 1 = the mix (what every player plays), 2 = mic, 3 = PC sound (rebalance in an editor). One source gives one track. The audio thread hands mixed blocks to the video thread, which alone writes the file.
- **Measured** (flash a window white + start a 1 kHz beep at the same instant, 3 times): all tracks as long as the video (9.02 s); the beep lands 50 ms after the white frame (cold first play 103 ms), which includes the test player's own output latency (winmm); step 6 compares with OBS on the same test. Pause 2 s of 9: video 7.03 s, audio 7.06 s, the paused flash and beep gone from both, sync after the pause 23 ms.
- Not tested: device unplugged mid-recording (no second device here); the laptop mic didn't pick up the speaker beep, so mic sync was checked only by construction (same code path as PC sound).

### Step 4: crash-safe file (2026-12-06)

- While recording, the file is `name.part.mp4`, a fragmented MP4 (Media Foundation's FMPEG4 container, all four streams in one file). The encoder makes a keyframe every 2 s, fragments close at keyframes, so a crash, kill or power cut loses about the last 2 s.
- On stop, the part is remuxed (streams copied, not re-encoded) into a normal MP4 at the final name and deleted: editors and players get a plain MP4 (OBS's reason to avoid raw fMP4). If the remux fails, the part is renamed to the final name; fragmented MP4 still plays.
- `recover(part)` does the same for a leftover part after a crash, stopping cleanly at the torn last fragment. Step 5 offers it at launch.
- Verified: normal stop gives one MP4 with no fragment boxes, video + 3 AAC tracks, keyframes at 0/2/4/6 s, zero decode errors. Recorder killed ~6.5 s into a recording: the part had 18 fragments, `recover` gave a clean 4.8 s MP4 with all four streams and zero decode errors.

### Step 5: recording in the app (2026-12-06)

- **Start:** the record hotkey (default Ctrl+Alt+R, Option+R on a Mac; not Ctrl+Shift+R, which a global hotkey would steal from browsers' hard reload, nor Win+Alt+R, Game Bar's) opens the capture screen in record mode: drag an area, click a window, or Enter for the whole screen, and recording starts. Also: Record button (M) in the capture toolbar for the current selection, "Record screen" in the tray, `--record` on the command line. The same hotkey / tray item / `--record` stops it.
- **A clicked window** (the selection is exactly a window's rect) is recorded as that window (WGC), so it stays in the video when covered; any other selection records the area (DXGI).
- **Nothing stays on screen while recording** (owner, 2026-12-06, picked "tray only" from three prototypes: tray only, edge notch, floating bubble). The always-up bar couldn't be moved or hidden and blocked clicks where it sat.
  - The Pause / Stop card is the notification card (`toast.rs`, kind "recording", excluded from capture: affinity 0x11). It shows for 3.5 s at the start and whenever the tray icon is left-clicked, and stays while hovered. Timer ticks only update a card that's showing.
  - The tray icon gets a red dot (amber when paused), its tooltip shows the timer, and its menu gets Pause/Resume recording.
  - Ctrl+Alt+P (Option+P) pauses and resumes. It's registered only while recording and isn't a setting yet. The record shortcut stops.
  - An area recording gets click-through red corners just outside the area (`recframe.html`, excluded from capture). A whole screen or a window gets none: there the outline adds nothing, and a screen-sized topmost window could cost games their fullscreen fast path.
- **Done:** saved to Videos\Sky Shot (`Sky Shot <date time>.mp4`, folder changeable), copied to the clipboard as a file (paste into Explorer, a chat, an upload page), added to Gallery, card with a thumbnail of the area; clicking Open (or the card) opens the app's Gallery, and Copy re-copies the file. Right after Stop finishes saving, the done card stays open (no auto-hide) with an inline name box + Save button pre-filled with the default name (Enter/Save renames and re-copies; closing or Esc keeps the already-saved default name). Video cards and the video viewer in the Gallery also show the filename and a Rename button. No mic (none, or blocked in privacy settings): records without it and says so on the bar. Quitting mid-recording finishes the file first; a crash leaves a part that is recovered (added to Gallery, with a card) at the next start. Screenshot done cards (scrolling capture and saved screenshots) also show a thumbnail, Copy (plus Save to the Screenshots folder for scrolling capture), and Open to jump straight into Gallery.
- **Settings → Recording:** what this PC records with (encoder, GPU or CPU, largest size), Resolution (Native + smaller steps the encoder allows), Frame rate (Auto, 30, 60, plus 120/144 only with a GPU encoder and a fast enough screen), Quality, Microphone, PC sound, Mouse pointer, "For video editors" (constant frame rate, on by default), "Show Sky Shot in recordings" (off by default; disables `content_protected` live on `toast` and `recframe` and includes Sky Shot's own user windows in snap-to-window and window recording while keeping helper windows excluded and skipping live scroll progress toast), folder; a line shows what the main screen records at (size, fps, Mbps, MB a minute). Recording is Windows-only for now; the row, key and page say so elsewhere.
- Verified in the dev app (temporary CLI hooks, removed): full-screen recording with a 2 s pause of 8 s gave a 5.9 s 1920x1080 60 fps MP4 with 3 audio tracks, no part left, file on the clipboard, card shown and hidden from capture. Overlay record mode, window click, Enter and the M button checked in `dev/mock-overlay.html?mode=record`; the card in `dev/mock-toast.html`; the Settings page in `dev/mock-settings.html`. The real overlay (record mode by hand) needs the owner's hand test (computer use can't drive the dev build).

### Step 6: full engine vs OBS (2026-12-06, Claude's self-test)

Same heavy job as step 1b, `dev/motion.html` animating at 61 fps, the full engine (pointer, mic + PC sound, fragmented MP4, remux) via `rec_engine`, OBS started fresh each run and its file checked afterwards.

| Run (job time, CPU clock) | Alone | OBS x264 720p30 | Ours 1080p60 CFR | Ours 1080p60 VFR | Ours 720p30 |
|---|---|---|---|---|---|
| round 1, cool | 30.4 s, 144% | 32.9 s, 142% (+8%) | 32.3 s, 143% (+6%) | 33.0 s, 142% (+9%) | |
| round 2, hot | 33.9 s, 134% | 36.7 s, 125% | 40.9 s, 122% | 35.1 s, 131% | |
| same size, alternating | 26.6-31.2 s, 141-151% | 30.2 / 34.2 s | | | 33.9 / 35.3 s |

- **Recorder's own CPU:** ours 1.9-3.0%, OBS 7.2-7.6%, while ours records 2.25x the pixels at twice the frame rate (GPU video engine 28-32% at 1080p60, 8% at 720p30).
- **Heavy job slowdown:** within the noise. "Alone" alone ranged 26.6-33.9 s in one session as the laptop heated (clock 122-151%), larger than any recorder's effect. In the one cool, stable round, ours at 1080p60 cost about the same as OBS at 720p30. Ours lowers the CPU clock a little (the GPU shares the 15 W budget); OBS uses more CPU time instead.
- 720p30 is not lighter for us: scaling on the GPU costs about what it saves (as in step 1b). Native size stays the default.
- **Verdict:** on par with OBS for background work on this 15 W laptop, at far higher quality (1080p60, 3 audio tracks, crash-safe), with a third of OBS's CPU. Not the clear win step 1b's spike suggested; the step 1b numbers came from a different moving test screen. The owner's real tutorial session is the final judge.

## Linux recording (branch `linux-recording`, started 2026-12-07)
Owner chose engine **A: portal + GStreamer + PulseAudio** over direct Rust (PipeWire + VA-API), bundling FFmpeg, or driving GNOME/KDE's own recorders. Research: `docs/research/recording/linux.md` (how OBS does it, every engine compared).
- **Why GStreamer.** Tauri's Linux webview (WebKitGTK) already depends on it, so its core is on every machine that runs Sky Shot; it does Wayland (PipeWire) and X11, hardware H.264 on Intel/AMD (VA-API) and NVIDIA (NVENC), and builds against Ubuntu 22.04's 1.20. OBS can't be reused (GPL-2) and is heavy because of its live compositor, not its capture method (the same portal + PipeWire). GNOME's built-in recorder has no audio and a private API; KDE Spectacle is KDE-only.
- **Code.** `recorder/gst_plan.rs` turns the choices into gst-launch text (pure, tested on every OS); `recorder/linux.rs` runs it, and asks the ScreenCast portal for a monitor on Wayland (`portal.rs` holds the portal request helper shared with `portal_keys.rs`). `record.rs` drives Windows and Linux the same way.
- **Picture.** X11: `ximagesrc` on the area of the root window. Wayland: the portal shares one monitor (asked once; `rec_portal_token` keeps the desktop's restore token so later recordings skip its dialog; if the remembered screen isn't the selected one, it asks again); an area is cropped from the stream (`videocrop`), a whole screen goes straight to the encoder (can stay on the GPU).
- **Encoders, best first:** `vah264enc` (VA-API, GStreamer 1.22+), `vaapih264enc` (older), `nvh264enc`, then the CPU: `openh264enc`, `x264enc`. An element only exists when the hardware can use it, so its presence is the probe. H.264 only. Missing pieces give "install gstreamer1.0-…" errors.
- **Audio:** `pulsesrc` (works on PulseAudio and PipeWire): mic, and PC sound from `@DEFAULT_MONITOR@`; same three tracks as Windows. AAC from `avenc_aac` / `fdkaacenc` / `voaacenc` / `faac`, else Opus (plays in browsers and VLC; some editors refuse it in MP4).
- **File, pause, crash safety:** as Windows. Fragmented MP4 (`mp4mux fragment-duration=2000`) while recording, remuxed to a normal MP4 on stop and on recovery. Pause drops buffers at the sources and shifts later timestamps back, so the file has no gap. `videorate` repeats frames for constant frame rate.
- **Linux can't hide our windows from a recording** (no exclude-from-capture). So the Pause/Stop card doesn't pop up at the start there (the tray icon has Pause/Stop and its dot); clicking the tray icon still shows it. Wayland gets no corner frame (it ignores window positions).
- **Packages.** deb depends on gstreamer1.0-plugins-good/-bad and recommends -pipewire, -libav, -vaapi, -ugly; rpm recommends the Fedora equivalents. CI installs libgstreamer1.0-dev.
- **Not yet:** the record and pause hotkeys on Wayland (the GlobalShortcuts portal binds only capture/text; use the tray), refresh rates above 60 Hz (GDK doesn't report them), the AppImage's bundled GStreamer vs the system's plugins (check on a built AppImage). Nobody here runs Linux: compiled by CI only, needs a hand-test on real Linux.

## Smart drawing & auto-bend arrows (2026-12-20)
- **Built now:**
  - **Pen:** sub-pixel input + One Euro Filter stabilization, `Ink` vs `Steady` presets, direct `Path2D` rendering, offscreen `committed` layer + ephemeral `getPredictedEvents()` tip, and **Auto-clean on release** (toggleable in `.pen-opts`, on by default) that instantly snaps rough circles, ovals, squares, rectangles, lines, **silky smooth curves** (closed-form quadratic Bézier fit), and crisp sharp-corner multi-bend paths — and polishes every other freehand stroke (waves, S-curves, swoops, closed loops) with a hook-trimming, corner-preserving Centripetal Catmull-Rom spline. One `Ctrl+Z` reverts just the auto-clean snap back to the raw stroke; a second `Ctrl+Z` deletes it.
  - **Options bar help `(i)`:** Pen and Arrow options bars use a clickable `(i)` info icon instead of hover tooltips so hovering to toggle Auto-clean or switch styles never covers the buttons, and main toolbar hover tips stay clear of open options bars.
  - **Arrows:** 3 modes in `.arrow-opts` — **`Auto`** (default: live freehand auto-bend while dragging + final clean pass on release: drag down → left → down → right and each turn locks crisp and straight with rounded corners and an auto-aligned arrowhead), **`Curved`** (3-handle quadratic Bézier bend), and **`Elbow`** (single 2-point rounded 90° bend).
- **Saved for later (owner's backlog):**
  1. Smooth ~120 ms morph animation when a rough drawing snaps into a clean geometric shape (like Microsoft Whiteboard / GoodNotes).
  2. Compound Line + Arch beautifier (e.g. straight line → smooth circular arch over an object → straight line, in one stroke).
  3. Auto-detect hand-drawn arrowheads in Pen mode (sketch a line/path + `>` tip and convert to a clean vector arrow).
  4. Extra smart shapes: Triangles, Stars, Checkmarks (`✓`), and Crosses (`✕`) auto-recognized from sketches.
  5. Smart Callout / Speech Bubble or Spotlight (dim everything except what you circle).

## Windows microphone upgrade & Gallery zoom (2026-12-23)
- **Gallery viewer zoom & pan** (`settings.html`, `src/gallery.ts`, `src/gallery.css`): added `−` / `Fit` / `+` toolbar buttons (hidden for videos), cursor-anchored mouse-wheel zoom up to 800%, click-and-drag panning, double-click / `Fit` toggle that jumps tall scrolling captures to readable width at the top of the page, and keyboard shortcuts (`+`, `-`, `0`, `↑`/`↓`).
- **RAW WASAPI microphone capture** (`src-tauri/src/recorder/wasapi.rs`): activates `IAudioClient2` for microphone endpoints and calls `SetClientProperties` with `AudioCategory_Media` + `AUDCLNT_STREAMOPTIONS_RAW` before `Initialize` to bypass Windows/OEM voice-call muffling, with automatic logged fallback if a driver returns `AUDCLNT_E_RAW_MODE_UNSUPPORTED` (on either `SetClientProperties` or `Initialize`). Keeps `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`, initializes true mono mics as 1-channel float and duplicates to balanced L+R center, and auto-centers one-sided 2-channel mic interfaces (`ensure_balanced_stereo`).
- **Microphone device picker & live input meter** (`wasapi.rs`, `record.rs`, `lib.rs`, `settings.html`, `src/settings.ts`, `src/settings.css`): enumerates active Windows capture endpoints (`EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)`), persists `recMicDevice` (empty = Windows default; gracefully falls back to default if saved mic is disconnected), and runs a lightweight ~20 Hz live RMS/peak dBFS meter (`mic:level` / `mic:error` events) only while Settings → Recording is open and Microphone is on (stopped on tab change, toggle off, recording start, Settings close, and exit).
- **Voice Clarity DSP** (`src-tauri/src/recorder/dsp.rs`, `recVoiceClarity` default `true`): zero-latency stereo mic processor running before AAC encoding (and reflected in the live Settings meter): 85 Hz 2nd-order Butterworth high-pass filter (f64 state) to cut desk/fan rumble, speech-gated gentle auto-leveler (active above `-42 dBFS`, targeting `-14` to `-9 dBFS` without boosting room silence), and a stereo-linked soft limiter with a strict `-1.0 dBFS` ceiling.
- **AAC bitrate:** both Windows (`win.rs`, `24_000` B/s) and Linux (`gst_plan.rs`, `bitrate=192000`) encode audio at `192 kbps`, `48 kHz` stereo.
- **Saved for later (recording backlog):**
  1. Auto-ducking PC sound by ~6–8 dB on Track 1 (Mix) whenever you speak (while keeping isolated Mic & PC tracks untouched).
  2. Optional pre-recording 3-2-1 countdown before capture starts.
  3. Tutorial click highlight ring + optional keystroke overlay badge.
  4. Live mic mute hotkey during recording (e.g. `Ctrl+Alt+M`) without pausing video.
  5. Optional lightweight offline neural noise suppression (`nnnoiseless` / RNNoise) for noisy rooms and keyboard clicks.
  6. Instant lossless start/end quick-trim inside the Gallery video viewer.


