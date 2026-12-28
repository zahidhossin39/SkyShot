//! Searchable history: every finished capture, saved exactly as exported (redactions burned
//! in, so text you hid is never on disk or in the index), with its OCR text for search.
//!
//! Layout in the app data dir: `history/<id>.png`, `history/<id>.thumb.png`, `history/index.json`.
//! One JSON index is plenty for thousands of shots and needs no database.
//!
//! Recordings are entries too (the Gallery shows both): only their thumbnail lives here, the
//! MP4 stays where it was saved and the entry holds its path.

use crate::{ocr, state::AppState};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
use tauri::{AppHandle, Manager};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    /// Unix time, ms.
    pub created: i64,
    pub width: u32,
    pub height: u32,
    pub text: String,
    pub starred: bool,
    /// A recording: where its MP4 is. None for a screenshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    /// A recording's length.
    pub seconds: f64,
}

/// Index read-modify-write must not interleave (saves run on background threads).
static INDEX: Mutex<()> = Mutex::new(());

fn next_id(now: chrono::DateTime<chrono::Local>) -> String {
    static NEXT_SEQ: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", now.format("%Y%m%d-%H%M%S-%3f"), NEXT_SEQ.fetch_add(1, Ordering::Relaxed))
}

pub fn dir(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().expect("no app data dir").join("history")
}

/// The index, or an error if it exists but can't be read. Never "empty" on a failed read:
/// the next save would write that empty list over every older shot.
fn load(app: &AppHandle) -> Result<Vec<Entry>, String> {
    read_index(fs::read_to_string(dir(app).join("index.json")))
}

fn read_index(read: std::io::Result<String>) -> Result<Vec<Entry>, String> {
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("History index unreadable: {e}")),
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("History index unreadable: {e}")),
    }
}

fn store(app: &AppHandle, entries: &[Entry]) -> Result<(), String> {
    let path = dir(app).join("index.json");
    let tmp = path.with_extension("json.tmp");
    // Write then rename, so a crash mid-write can't wipe the index.
    fs::write(&tmp, serde_json::to_string(entries).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Ids come back from the page and become file names, so only allow what `add` makes.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn retention_days(app: &AppHandle) -> u32 {
    app.state::<AppState>().settings.lock().unwrap().history_days
}

/// Ids past retention (`days` 0 = forever). Starred shots are always kept, and so are
/// recordings: retention saves space, and a recording's entry is only a thumbnail (its MP4 would
/// stay on disk anyway, gone from the Gallery).
fn expired(entries: &[Entry], now_ms: i64, days: u32) -> Vec<String> {
    if days == 0 {
        return vec![];
    }
    let cutoff = now_ms - days as i64 * 86_400_000;
    entries.iter().filter(|e| !e.starred && e.video.is_none() && e.created < cutoff).map(|e| e.id.clone()).collect()
}

/// The files history owns. A recording's MP4 isn't one of them: only `delete` touches it.
fn remove_files(app: &AppHandle, id: &str) {
    let d = dir(app);
    let _ = fs::remove_file(d.join(format!("{id}.png")));
    let _ = fs::remove_file(d.join(format!("{id}.thumb.png")));
}

/// Fit in 480x320 for the grid (2x its CSS size, so it stays sharp at 200% scaling).
fn save_thumb(img: &image::ImageBuffer<image::Rgba<u8>, &[u8]>, path: PathBuf) -> Result<(), String> {
    let (width, height) = img.dimensions();
    let k = (480.0 / width as f32).min(320.0 / height as f32).min(1.0);
    image::imageops::thumbnail(img, ((width as f32 * k) as u32).max(1), ((height as f32 * k) as u32).max(1)).save(path).map_err(|e| e.to_string())
}

fn push(app: &AppHandle, entry: Entry) -> Result<(), String> {
    let _lock = INDEX.lock().unwrap();
    let id = entry.id.clone();
    let mut entries = load(app).inspect_err(|_| remove_files(app, &id))?;
    entries.push(entry);
    store(app, &entries)?;
    drop(_lock);
    prune(app);
    Ok(())
}

fn update_text_in(entries: &mut [Entry], id: &str, text: String) -> bool {
    if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
        e.text = text;
        true
    } else {
        false
    }
}

/// Save one capture. Pushes the entry right away so Gallery shows it immediately if the user
/// clicks Open, then fills in OCR text in place so search works once recognition finishes.
pub fn add(app: &AppHandle, rgba: &[u8], width: u32, height: u32, png: &[u8]) -> Result<(), String> {
    let t = std::time::Instant::now();
    let now = chrono::Local::now();
    let id = next_id(now);
    let d = dir(app);
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let img = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(width, height, rgba).ok_or("bad image size")?;
    fs::write(d.join(format!("{id}.png")), png).map_err(|e| e.to_string())?;
    save_thumb(&img, d.join(format!("{id}.thumb.png")))?;
    push(app, Entry { id: id.clone(), created: now.timestamp_millis(), width, height, text: String::new(), ..Default::default() })?;
    crate::gallery_changed(app);
    let text = ocr::recognize(rgba, width, height).map(|o| o.text).unwrap_or_default();
    if !text.is_empty() {
        let updated = {
            let _lock = INDEX.lock().unwrap();
            if let Ok(mut entries) = load(app)
                && update_text_in(&mut entries, &id, text)
            {
                store(app, &entries).is_ok()
            } else {
                false
            }
        };
        if updated {
            crate::gallery_changed(app);
        }
    }
    crate::log!("[history] saved {width}x{height} in {} ms", t.elapsed().as_millis());
    Ok(())
}

/// Add a finished recording. `thumb` is the recorded area as it looked at the end.
#[cfg_attr(target_os = "macos", allow(dead_code))] // no recording on macOS yet
pub fn add_video(app: &AppHandle, path: &std::path::Path, seconds: f64, (width, height): (u32, u32), thumb: Option<&image::RgbaImage>) -> Result<(), String> {
    let now = chrono::Local::now();
    let id = next_id(now);
    let d = dir(app);
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    if let Some(t) = thumb {
        let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(t.width(), t.height(), t.as_raw()).ok_or("bad image size")?;
        save_thumb(&view, d.join(format!("{id}.thumb.png")))?;
    }
    let video = Some(path.display().to_string());
    push(app, Entry { id, created: now.timestamp_millis(), width, height, video, seconds, ..Default::default() })
}

/// Apply the retention setting to everything (also called when the setting changes).
pub fn prune(app: &AppHandle) {
    let _lock = INDEX.lock().unwrap();
    let Ok(mut entries) = load(app) else { return };
    let gone = expired(&entries, chrono::Local::now().timestamp_millis(), retention_days(app));
    if gone.is_empty() {
        return;
    }
    gone.iter().for_each(|id| remove_files(app, id));
    entries.retain(|e| !gone.contains(&e.id));
    let _ = store(app, &entries);
}

/// Newest first. Recordings whose MP4 was moved or deleted outside the app are left out.
pub fn list(app: &AppHandle) -> Vec<Entry> {
    let _lock = INDEX.lock().unwrap();
    let mut entries = load(app).unwrap_or_default();
    entries.retain(|e| e.video.as_ref().is_none_or(|v| std::path::Path::new(v).exists()));
    entries.reverse();
    entries
}

fn entry(app: &AppHandle, id: &str) -> Result<Entry, String> {
    let _lock = INDEX.lock().unwrap();
    load(app)?.into_iter().find(|e| e.id == id).ok_or_else(|| "not found".into())
}

/// A recording's MP4, or None for a screenshot.
pub fn video_path(app: &AppHandle, id: &str) -> Result<Option<PathBuf>, String> {
    Ok(entry(app, id)?.video.map(PathBuf::from))
}

pub fn set_star(app: &AppHandle, id: &str, starred: bool) -> Result<(), String> {
    let _lock = INDEX.lock().unwrap();
    let mut entries = load(app)?;
    let e = entries.iter_mut().find(|e| e.id == id).ok_or("not found")?;
    e.starred = starred;
    store(app, &entries)
}

/// Clean and validate a user-entered video name (without the `.mp4` extension).
pub fn sanitize_video_stem(input: &str) -> Result<String, String> {
    let mut name = input.trim();
    if name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".mp4") {
        name = name[..name.len() - 4].trim();
    }
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() || name == "." || name == ".." {
        return Err("Enter a name for the video.".into());
    }
    if name.chars().count() > 120 {
        return Err("Keep the name under 120 characters.".into());
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
        return Err("Avoid symbols like / \\ : * ? \" < > |".into());
    }
    let upper = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
    {
        return Err("That name is reserved by Windows.".into());
    }
    Ok(name.to_string())
}

/// Rename a video MP4 on disk within the same folder without overwriting another file.
pub fn rename_video_file(old_path: &std::path::Path, new_name: &str) -> Result<PathBuf, String> {
    let stem = sanitize_video_stem(new_name)?;
    let parent = old_path.parent().ok_or("Invalid video folder")?;
    let new_path = parent.join(format!("{stem}.mp4"));
    if new_path == old_path {
        return Ok(new_path);
    }
    let same_ci = cfg!(any(windows, target_os = "macos"))
        && old_path.to_string_lossy().eq_ignore_ascii_case(&new_path.to_string_lossy());
    if !same_ci && new_path.exists() {
        return Err("A video with that name already exists.".into());
    }
    fs::rename(old_path, &new_path).map_err(|e| format!("Couldn't rename video: {e}"))?;
    Ok(new_path)
}

/// Rename a recording in place and update its Gallery entry. Returns `(old_path, new_path)`.
pub fn rename_video(app: &AppHandle, id: &str, new_name: &str) -> Result<(PathBuf, PathBuf), String> {
    if !valid_id(id) {
        return Err("bad id".into());
    }
    let _lock = INDEX.lock().unwrap();
    let mut entries = load(app)?;
    let e = entries.iter_mut().find(|e| e.id == id).ok_or("not found")?;
    let old_path = PathBuf::from(e.video.as_deref().ok_or("not a recording")?);
    if !old_path.exists() {
        return Err("Video file is missing.".into());
    }
    let new_path = rename_video_file(&old_path, new_name)?;
    e.video = Some(new_path.display().to_string());
    store(app, &entries)?;
    Ok((old_path, new_path))
}

/// Update the Gallery entry pointing at `old_path` after a rename initiated outside the Gallery.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn update_video_path(app: &AppHandle, old_path: &std::path::Path, new_path: &std::path::Path) {
    let _lock = INDEX.lock().unwrap();
    let Ok(mut entries) = load(app) else { return };
    let old_str = old_path.display().to_string();
    if let Some(e) = entries.iter_mut().find(|e| e.video.as_deref() == Some(old_str.as_str())) {
        e.video = Some(new_path.display().to_string());
        let _ = store(app, &entries);
    }
}

pub fn delete(app: &AppHandle, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("bad id".into());
    }
    // A recording's MP4 goes to the Recycle Bin first; if that fails, nothing is removed.
    // Outside the index lock: Windows may ask first (a file it can't recycle), and saves wait on that lock.
    if let Some(v) = video_path(app, id)?.filter(|v| v.exists()) {
        crate::os::trash(&v)?;
    }
    let _lock = INDEX.lock().unwrap();
    let mut entries = load(app)?;
    entries.retain(|e| e.id != id);
    remove_files(app, id);
    store(app, &entries)
}

/// Full-size image path for an entry (checked, so it can't point outside the history dir).
pub fn image_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("bad id".into());
    }
    let p = dir(app).join(format!("{id}.png"));
    p.exists().then_some(p).ok_or_else(|| "file missing".into())
}

/// A file the Gallery may load: `<id>.png`, `<id>.thumb.png`, or `<id>.mp4` (a recording,
/// wherever it was saved), nothing else.
pub fn file_for(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    if let Some(id) = name.strip_suffix(".mp4").filter(|id| valid_id(id)) {
        return video_path(app, id)?.ok_or_else(|| "not a recording".into());
    }
    image_name_ok(name).then(|| dir(app).join(name)).ok_or_else(|| "not a history image".into())
}

fn image_name_ok(name: &str) -> bool {
    name.strip_suffix(".thumb.png").or_else(|| name.strip_suffix(".png")).is_some_and(valid_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_protocol_serves_only_history_images() {
        assert!(image_name_ok("20261121-011732-321.png"));
        assert!(image_name_ok("20261121-011732-321.thumb.png"));
        for bad in ["index.json", "../settings.json", r"..\settings.png", "a/b.png", "C:x.png", ".png", "x.txt"] {
            assert!(!image_name_ok(bad), "{bad}");
        }
    }

    fn entry(id: &str, days_old: i64, starred: bool) -> Entry {
        Entry { id: id.into(), created: 100 * 86_400_000 - days_old * 86_400_000, width: 1, height: 1, starred, ..Default::default() }
    }

    #[test]
    fn retention_drops_old_unstarred_only() {
        let now = 100 * 86_400_000;
        let es = [entry("new", 1, false), entry("old", 40, false), entry("old-star", 40, true)];
        assert_eq!(expired(&es, now, 30), vec!["old".to_string()]);
        assert!(expired(&es, now, 0).is_empty(), "0 = keep forever");
        assert_eq!(expired(&es, now, 1).len(), 1, "exactly 1 day old is kept");
        let video = Entry { video: Some("C:/v.mp4".into()), ..entry("old-video", 40, false) };
        assert!(expired(&[video], now, 30).is_empty(), "recordings are never expired");
    }

    #[test]
    fn ids_cannot_escape_the_folder() {
        assert!(valid_id("20261029-143005-123"));
        assert!(valid_id("20261029-143005-123-0"));
        for bad in ["", "..\\settings", "../x", "a/b", "C:x", "a.png"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn next_id_is_unique_within_same_millisecond() {
        let now = chrono::Local::now();
        let a = next_id(now);
        let b = next_id(now);
        assert_ne!(a, b);
        assert!(valid_id(&a));
        assert!(image_name_ok(&format!("{a}.png")));
        assert!(image_name_ok(&format!("{b}.thumb.png")));
    }

    #[test]
    fn unreadable_index_is_an_error_not_an_empty_list() {
        use std::io::{Error, ErrorKind};
        assert_eq!(read_index(Err(Error::from(ErrorKind::NotFound))), Ok(vec![]), "first run");
        assert!(read_index(Err(Error::from(ErrorKind::PermissionDenied))).is_err(), "locked by antivirus");
        assert!(read_index(Ok("[{\"id\":\"a\",".into())).is_err(), "cut off");
        assert_eq!(read_index(Ok("[]".into())), Ok(vec![]));
    }

    #[test]
    fn entry_deserializes_with_defaults_for_missing_fields() {
        let partial = r#"[{"id":"20261201-010203-004","created":1700000000000}]"#;
        let parsed: Vec<Entry> = serde_json::from_str(partial).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "20261201-010203-004");
        assert_eq!(parsed[0].width, 0);
        assert_eq!(parsed[0].text, "");
        assert!(!parsed[0].starred);
    }

    #[test]
    fn video_stem_sanitizes_and_rejects_bad_names() {
        assert_eq!(sanitize_video_stem("  My Tutorial.mp4 ").unwrap(), "My Tutorial");
        assert_eq!(sanitize_video_stem("Demo Clip").unwrap(), "Demo Clip");
        assert_eq!(sanitize_video_stem("part.1.MP4").unwrap(), "part.1");
        assert_eq!(sanitize_video_stem("trailing... ").unwrap(), "trailing");
        assert_eq!(sanitize_video_stem("日本語").unwrap(), "日本語");
        assert_eq!(sanitize_video_stem("é123").unwrap(), "é123");
        assert_eq!(sanitize_video_stem("🎉a").unwrap(), "🎉a");
        assert_eq!(sanitize_video_stem("日本語.Mp4").unwrap(), "日本語");
        for bad in ["", "   ", ".mp4", ".", "..", "a/b", r"a\b", "a:b", "a*b", "a?b", "CON", "nul.txt", "COM1"] {
            assert!(sanitize_video_stem(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rename_video_file_keeps_folder_and_avoids_overwrite() {
        let dir = std::env::temp_dir().join(format!("skyshot-rename-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("old.mp4");
        let b = dir.join("taken.mp4");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();

        assert!(rename_video_file(&a, "taken").is_err(), "must not overwrite");
        let renamed = rename_video_file(&a, "My Demo.mp4").unwrap();
        assert_eq!(renamed, dir.join("My Demo.mp4"));
        assert!(!a.exists() && renamed.exists());
        assert_eq!(fs::read(&b).unwrap(), b"b");
        assert_eq!(rename_video_file(&renamed, "My Demo").unwrap(), renamed, "same name is a no-op");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn post_ocr_text_update_skips_deleted_entry() {
        let mut entries = vec![entry("keep", 0, false)];
        assert!(update_text_in(&mut entries, "keep", "invoice 123".into()));
        assert_eq!(entries[0].text, "invoice 123");
        assert!(!update_text_in(&mut entries, "already-deleted", "ghost".into()));
        assert_eq!(entries.len(), 1, "deleted entry must never be resurrected");
    }
}
