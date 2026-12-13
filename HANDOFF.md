# Handoff (2026-12-13)

Start here, then read `CLAUDE.md` (how to work in this repo) and `SPEC.md` (decisions, roadmap, hand-test list in §11).

## Where things stand

- `main` is clean and in sync with GitHub. Latest release: **1.5.1** (published; `latest.json` serves 1.5.1).
- **1.5.0** added Linux screen recording: xdg-desktop-portal + GStreamer (X11 and Wayland), hardware H.264 when available, three audio tracks (PulseAudio), pause, crash-safe file. Code: `src-tauri/src/recorder/linux.rs`, `gst_plan.rs`, `portal.rs`. Merged via PR zahidhossin39/SkyShot#4.
- **1.5.1** fixed "Start with Windows". The autostart plugin (`tauri-plugin-autostart` / `auto-launch`) wrote the HKCU `Run` entry with an unquoted exe path. With spaces in the path, Windows never started the app at sign-in (the logs showed no start at any boot). Fix: `enable_autostart()` in `src-tauri/src/lib.rs` enables via the plugin, then rewrites the Run value as `"<exe>" --autostart` (`quote_windows_autostart`, test `windows_run_value_quotes_a_path_with_spaces`). All three enable paths (the setting, the default enable, the refresh on start) go through it, so an installed copy repairs its entry the next time it opens.

## Open items

1. **Prove the autostart fix:** update to 1.5.1, open Sky Shot once, restart the PC, and check that the tray icon appears without opening it by hand. Not yet confirmed.
2. **Linux hand-test:** a friend is testing 1.5.0/1.5.1 recording on Linux. Only CI builds it; no real Linux run has been done yet.
3. **Windows recording check:** the owner should record one clip on Windows to confirm the recorder still works after the Linux refactor.

## Gotchas learned this session

- Claude desktop is an MSIX app: its shells see a **virtualized HKCU**, and an old Run entry showed up there. To read the real registry, launch the command outside the package (e.g. `Invoke-CimMethod Win32_Process -MethodName Create`).
- Release: `scripts/release.ps1 -Version x.y.z -Notes "..." -NotesFile <scratch file>`. Run `-DryRun` first, never add `2>&1`, and keep the tree clean. The macOS job sometimes fails with "not acquired by Runner" (GitHub capacity). Fix: `gh run rerun <id> --failed`, then run the script again with `-Resume`.
- CI: Ubuntu needs `libunwind-dev` for the GStreamer headers. Rust 1.98 clippy wants let-chains (`collapsible_if`).
- Always ask the owner before `git push`. Leave out the co-author line. Never start the owner's installed copy from an agent's tools.
