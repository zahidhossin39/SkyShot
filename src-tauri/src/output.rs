//! Where a finished capture goes: clipboard, disk, or both.

use crate::{settings, state::AppState};
use std::{borrow::Cow, path::PathBuf, sync::Arc};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

#[cfg(target_os = "linux")]
static LINUX_CLIPBOARD: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
fn with_clipboard<T>(mut f: impl FnMut(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let mut guard = LINUX_CLIPBOARD.lock().unwrap();
    if let Some(cb) = guard.as_mut() {
        if let Ok(v) = f(cb) {
            return Ok(v);
        }
        *guard = None;
    }
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("Clipboard error: {e}"))?;
    let res = f(&mut cb).map_err(|e| format!("Clipboard error: {e}"))?;
    *guard = Some(cb);
    Ok(res)
}

#[cfg(not(target_os = "linux"))]
fn with_clipboard<T>(mut f: impl FnMut(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("Clipboard error: {e}"))?;
    f(&mut cb).map_err(|e| format!("Clipboard error: {e}"))
}

/// Copies files (a recording): paste into a file manager, a chat, an upload page.
pub fn copy_files(paths: &[&std::path::Path]) -> Result<(), String> {
    with_clipboard(|c| c.set().file_list(paths))
}

pub fn copy_image(rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
    with_clipboard(|c| {
        c.set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: Cow::Borrowed(rgba),
        })
    })
}

pub fn copy_text(text: &str) -> Result<(), String> {
    with_clipboard(|c| c.set_text(text))
}

pub struct Finished {
    pub path: Option<String>,
    pub png: Option<Vec<u8>>,
}

pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let expected = crate::rgba_byte_len(width, height)?;
    if rgba.len() != expected {
        return Err("image size does not match".into());
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("Could not encode PNG: {e}"))?;
    Ok(png)
}

fn save_png_bytes(path: &PathBuf, png: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, png).map_err(|e| format!("Could not save: {e}"))
}

fn file_name() -> String {
    chrono::Local::now()
        .format("Screenshot %Y-%m-%d %H%M%S.png")
        .to_string()
}

/// Unique path in the save folder (adds " (2)" etc. if two shots land in the same second).
fn default_path(app: &AppHandle) -> PathBuf {
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    let dir = settings::save_dir(app, &s);
    let base = file_name();
    let mut path = dir.join(&base);
    let mut n = 2;
    while path.exists() {
        path = dir.join(base.replace(".png", &format!(" ({n}).png")));
        n += 1;
    }
    path
}

/// Save PNG to the user's configured Screenshots folder with a unique timestamped name.
/// Reuses `existing_png` if already encoded. Returns `(path, png_bytes)`.
pub fn save_default_png(
    app: &AppHandle,
    rgba: &[u8],
    width: u32,
    height: u32,
    existing_png: Option<&[u8]>,
) -> Result<(PathBuf, Vec<u8>), String> {
    let path = default_path(app);
    let png = match existing_png {
        Some(bytes) => bytes.to_vec(),
        None => encode_png(rgba, width, height)?,
    };
    save_png_bytes(&path, &png)?;
    Ok((path, png))
}

/// Every app message goes to Sky Shot's own card (see toast.rs), not the OS notification.
pub fn notify(app: &AppHandle, title: &str, body: &str) {
    crate::toast::info(app, title, body);
}

/// action: "copy" (clipboard only) | "save" / "saveas" (save, and copy too: one click does both)
/// | "both" (older name for save). Returns the saved path and encoded PNG bytes, if saved.
pub fn finish(
    app: &AppHandle,
    action: &str,
    rgba: &Arc<Vec<u8>>,
    width: u32,
    height: u32,
) -> Result<Finished, String> {
    let path = match action {
        "save" | "both" => Some(default_path(app)),
        "saveas" => {
            let default = default_path(app);
            let picked = app
                .dialog()
                .file()
                .add_filter("PNG image", &["png"])
                .set_directory(default.parent().unwrap_or(&default))
                .set_file_name(default.file_name().unwrap().to_string_lossy())
                .blocking_save_file();
            match picked.and_then(|p| p.into_path().ok()) {
                Some(p) => Some(p),
                None => return Ok(Finished { path: None, png: None }), // cancelled
            }
        }
        _ => None,
    };
    // The file first: a clipboard another app is holding must not cost the screenshot.
    // (Save as copies only once a file was picked, so a cancelled dialog changes nothing.)
    let Some(p) = &path else {
        copy_image(rgba, width, height).map_err(|e| format!("{e}. The screenshot is in Gallery."))?;
        return Ok(Finished { path: None, png: None });
    };
    let png = encode_png(rgba, width, height)?;
    save_png_bytes(p, &png)?;
    crate::toast::set_last_image(Arc::clone(rgba), width, height, Some(png.clone()));
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string());
    let (title, body) = match copy_image(rgba, width, height) {
        Ok(()) => ("Saved and copied".to_string(), format!("{name} · in Gallery")),
        Err(e) => ("Saved, but not copied".to_string(), format!("{name} ({e})")),
    };
    crate::toast::show(
        app,
        crate::toast::Toast {
            kind: "done",
            title,
            body,
            thumb: crate::toast::thumb(rgba, width, height),
            can_copy: true,
            ..Default::default()
        },
    );
    Ok(Finished { path: Some(p.display().to_string()), png: Some(png) })
}
