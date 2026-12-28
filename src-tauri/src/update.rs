// Updates from GitHub Releases (tauri-plugin-updater). The app reads `latest.json` from the
// newest release; the installer it points to must be signed with our key (pubkey in
// tauri.conf.json), so a tampered download is refused.

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    version: String,
    notes: Option<String>,
    /// Installed by a package manager (.deb/.rpm): link to the download page instead.
    manual: bool,
}

/// Where a manual update comes from.
pub const RELEASES: &str = "https://github.com/zahidhossin39/SkyShot/releases/latest";

/// On Linux only the AppImage can replace itself; .deb/.rpm installs belong to the package
/// manager. On Windows Microsoft Store (MSIX) builds, the Store manages all updates.
fn self_updating() -> bool {
    if crate::os::is_msix_packaged() {
        return false;
    }
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

/// The newer version, or None if this one is the latest (or managed by Microsoft Store).
pub async fn check(app: &AppHandle) -> Result<Option<Available>, String> {
    if crate::os::is_msix_packaged() {
        return Ok(None);
    }
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| Available { version: u.version, notes: u.body, manual: !self_updating() }))
}

#[tauri::command]
pub async fn check_update(app: AppHandle, window: tauri::WebviewWindow) -> Result<Option<Available>, String> {
    crate::require_window(&window, &[crate::WindowRole::Settings])?;
    check(&app).await
}

/// Download progress for the Settings button ("update:progress"), at most once per percent.
#[derive(Clone, Serialize)]
struct Progress {
    done: u64,
    total: Option<u64>,
}

/// Downloads and runs the new installer, then restarts into the new version. Settings gets
/// "update:progress" while it downloads and "update:installing" once the installer starts.
#[tauri::command]
pub async fn install_update(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    crate::require_window(&window, &[crate::WindowRole::Settings])?;
    if crate::os::is_msix_packaged() {
        return Err("Updates are managed automatically by Microsoft Store.".into());
    }
    if !self_updating() {
        return crate::os::open(RELEASES);
    }
    // The installer ends this process without the normal exit, which would cut the video.
    if crate::record::active() {
        return Err("Stop the recording first, then update".into());
    }
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let Some(update) = update else { return Err("Already up to date".into()) };
    let (mut done, mut last_pct) = (0u64, u64::MAX);
    let (a, b) = (app.clone(), app.clone());
    update
        .download_and_install(
            move |chunk, total| {
                done += chunk as u64;
                let pct = total.map_or(done >> 20, |t| done * 100 / t.max(1)); // per MB if no size
                if pct != last_pct {
                    last_pct = pct;
                    let _ = a.emit_to("settings", "update:progress", Progress { done, total });
                }
            },
            move || {
                let _ = b.emit_to("settings", "update:installing", ());
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    // (Windows quits for the installer before this.) Let the button show "Restarting".
    let _ = app.emit_to("settings", "update:done", ());
    let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_millis(900))).await;
    app.restart();
}

/// Quiet check a little after start; a notification only when there is something new.
pub fn check_on_start(app: &AppHandle) {
    if crate::os::is_msix_packaged() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep().await;
        let found = check(&app).await;
        crate::log!("[update] start check: {:?}", found.as_ref().map(|u| u.as_ref().map(|u| &u.version)));
        if let Ok(Some(u)) = found {
            crate::output::notify(
                &app,
                &format!("Sky Shot {} is available", u.version),
                if u.manual {
                    "Download it from the Sky Shot releases page (Settings → Settings has the link)."
                } else {
                    "Open Settings (tray icon) → Settings to update."
                },
            );
        }
    });
}

async fn tokio_sleep() {
    // Off the startup path: hotkeys and the overlay warm-up come first.
    let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_secs(3))).await;
}
