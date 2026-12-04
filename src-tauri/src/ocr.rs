//! Offline OCR. Windows: the engine built into Windows 10/11 (Windows.Media.Ocr).
//! macOS: Apple's Vision framework. Linux: `ocrs` (pure Rust) with bundled models.

/// OCR result: the text in reading order, plus each engine line's word boxes
/// (in the input image's pixels) for Smart Redact.
#[derive(serde::Serialize)]
pub struct Ocr {
    pub text: String,
    pub lines: Vec<Vec<Word>>,
}

impl Ocr {
    fn new(lines: Vec<Vec<Word>>) -> Self {
        let lines = layout(lines);
        let text = lines_text(&lines);
        Ocr { text, lines }
    }
}

const BAND_OVERLAP_PX: u32 = 200;
#[cfg_attr(windows, allow(dead_code))]
const DEFAULT_MAX_OCR_DIM: u32 = 10_000;

/// Recognize text in an RGBA image.
#[cfg(windows)]
pub fn recognize(rgba: &[u8], width: u32, height: u32) -> Result<Ocr, String> {
    init();
    let t = std::time::Instant::now();
    let max_dim = windows::Media::Ocr::OcrEngine::MaxImageDimension().map_err(|e| e.message().to_string())?;
    let mut used_2x = false;
    let ocr = recognize_chunked(rgba, width, height, max_dim, |band, bw, bh| {
        let (lines, band_2x) = read_band_win(band, bw, bh, max_dim)?;
        used_2x |= band_2x;
        Ok(lines)
    })?;
    crate::log!(
        "[ocr] {width}x{height}{}: {} ms",
        if used_2x { " (2x)" } else { "" },
        t.elapsed().as_millis()
    );
    Ok(ocr)
}

#[cfg(windows)]
fn read_band_win(rgba: &[u8], width: u32, height: u32, max_dim: u32) -> Result<(Vec<Vec<Word>>, bool), String> {
    // Small text reads much better at 2x (symbols, punctuation; measured on code and
    // API-key samples), big text slightly worse, and we only learn the size from a pass.
    // So the 2x pass starts right away in parallel and is used only if text is small.
    // Only make the channel when that pass runs: a Sender left alive here made `recv` wait
    // forever on images too big to double (tall scrolling captures).
    let rx = can_upscale(width, height, max_dim).then(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let src = rgba.to_vec();
        std::thread::spawn(move || {
            init();
            let _ = tx.send(read_words(&double(&src, width), width * 2, height * 2));
        });
        rx
    });
    let lines = read_words(rgba, width, height)?;
    if median_height(&lines) < SMALL_TEXT_PX
        && let Some(Ok(big)) = rx.map(|rx| rx.recv())
    {
        let mut big = big?;
        for w in big.iter_mut().flatten() {
            (w.x, w.y, w.w, w.h) = (w.x / 2.0, w.y / 2.0, w.w / 2.0, w.h / 2.0);
        }
        return Ok((big, true));
    }
    Ok((lines, false))
}

/// WinRT needs each calling thread initialized; harmless if it already is.
#[cfg(windows)]
pub(crate) fn init() {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
}

/// One OCR pass: word boxes grouped by the engine's lines.
#[cfg(windows)]
fn read_words(rgba: &[u8], w: u32, h: u32) -> Result<Vec<Vec<Word>>, String> {
    use windows::{
        Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };
    let err = |e: windows::core::Error| e.message().to_string();

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "No OCR language installed. Add one in Windows Settings > Language.".to_string())?;
    let mut bgra = rgba.to_vec();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2); // RGBA -> BGRA
    }
    let writer = DataWriter::new().map_err(err)?;
    writer.WriteBytes(&bgra).map_err(err)?;
    let buffer = writer.DetachBuffer().map_err(err)?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(err)?;
    let result = engine.RecognizeAsync(&bitmap).map_err(err)?.join().map_err(err)?;

    let mut lines = Vec::new();
    for line in result.Lines().map_err(err)? {
        let mut words = Vec::new();
        for word in line.Words().map_err(err)? {
            let r = word.BoundingRect().map_err(err)?;
            words.push(Word {
                x: r.X,
                y: r.Y,
                w: r.Width,
                h: r.Height,
                text: word.Text().map_err(err)?.to_string(),
            });
        }
        if !words.is_empty() {
            lines.push(words);
        }
    }
    Ok(lines)
}

#[cfg(windows)]
/// 2x upscale by pixel doubling. Reads as well as a smooth resize on the samples and is
/// ~30x faster than `image::imageops::resize`.
fn double(rgba: &[u8], width: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() * 4);
    for row in rgba.chunks_exact(width as usize * 4) {
        let start = out.len();
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(px);
            out.extend_from_slice(px);
        }
        out.extend_from_within(start..);
    }
    out
}

#[cfg(windows)]
/// Word-box height (px) below which text counts as "small". Picked from the samples:
/// code at 14px gained a lot from 2x, normal UI text at 17px got slightly worse.
const SMALL_TEXT_PX: f32 = 16.0;

#[cfg(windows)]
fn median_height(lines: &[Vec<Word>]) -> f32 {
    let mut hs: Vec<f32> = lines.iter().flatten().map(|w| w.h).collect();
    if hs.is_empty() {
        return 0.0; // nothing found: tiny text is a likely reason, so try upscaled
    }
    hs.sort_by(f32::total_cmp);
    hs[hs.len() / 2]
}

/// macOS: Vision reads small text well on its own, so one pass (no 2x trick).
#[cfg(target_os = "macos")]
pub fn recognize(rgba: &[u8], width: u32, height: u32) -> Result<Ocr, String> {
    let t = std::time::Instant::now();
    let ocr = recognize_chunked(rgba, width, height, DEFAULT_MAX_OCR_DIM, |band, bw, bh| {
        vision::read_words(band, bw, bh)
    })?;
    crate::log!("[ocr] {width}x{height}: {} ms", t.elapsed().as_millis());
    Ok(ocr)
}

#[cfg(target_os = "macos")]
mod vision {
    use super::Word;
    use objc2::{rc::Retained, AnyThread};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSRange, NSString};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
    };

    pub fn read_words(rgba: &[u8], w: u32, h: u32) -> Result<Vec<Vec<Word>>, String> {
        use image::ImageEncoder;
        // Vision takes encoded images; a PNG of a selection takes a few ms.
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut png,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::NoFilter,
        )
        .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;

        let (fw, fh) = (w as f64, h as f64);
        let mut lines = Vec::new();
        unsafe {
            let data = NSData::with_bytes(&png);
            let handler =
                VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &NSDictionary::new());
            let request = VNRecognizeTextRequest::new();
            request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            request.setUsesLanguageCorrection(true);
            let as_request: Retained<VNRequest> = Retained::into_super(Retained::into_super(request.clone()));
            handler
                .performRequests_error(&NSArray::from_retained_slice(&[as_request]))
                .map_err(|e| e.localizedDescription().to_string())?;
            let Some(results) = request.results() else { return Ok(lines) };
            for obs in results.iter() {
                let Some(best) = obs.topCandidates(1).firstObject() else { continue };
                let text: Retained<NSString> = best.string();
                let line = text.to_string();
                // Vision boxes whole lines; ask it for each word's box by its UTF-16 range.
                let mut words = Vec::new();
                let mut at = 0usize; // UTF-16 offset of `part`
                for part in line.split(' ') {
                    let len = part.encode_utf16().count();
                    if len > 0
                        && let Ok(r) = best.boundingBoxForRange_error(NSRange::new(at, len))
                    {
                        // Normalized, origin bottom-left -> image pixels, origin top-left.
                        let b = r.boundingBox();
                        words.push(Word {
                            x: (b.origin.x * fw) as f32,
                            y: ((1.0 - b.origin.y - b.size.height) * fh) as f32,
                            w: (b.size.width * fw) as f32,
                            h: (b.size.height * fh) as f32,
                            text: part.to_string(),
                        });
                    }
                    at += len + 1;
                }
                if !words.is_empty() {
                    lines.push(words);
                }
            }
        }
        Ok(lines)
    }
}

/// Linux: where the bundled models live (set once at startup from the resource dir).
#[cfg(target_os = "linux")]
static MODEL_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
pub fn set_model_dir(dir: std::path::PathBuf) {
    let _ = MODEL_DIR.set(dir);
}

#[cfg(target_os = "linux")]
pub fn recognize(rgba: &[u8], width: u32, height: u32) -> Result<Ocr, String> {
    let t = std::time::Instant::now();
    let engine = linux_engine()?;
    let ocr = recognize_chunked(rgba, width, height, DEFAULT_MAX_OCR_DIM, |band, bw, bh| {
        linux_read_words(engine, band, bw, bh)
    })?;
    crate::log!("[ocr] {width}x{height}: {} ms", t.elapsed().as_millis());
    Ok(ocr)
}

#[cfg(target_os = "linux")]
fn linux_read_words(engine: &ocrs::OcrEngine, rgba: &[u8], width: u32, height: u32) -> Result<Vec<Vec<Word>>, String> {
    use ocrs::{ImageSource, TextItem};
    let src = ImageSource::from_bytes(rgba, (width, height)).map_err(|e| e.to_string())?;
    let input = engine.prepare_input(src).map_err(|e| e.to_string())?;
    let words = engine.detect_words(&input).map_err(|e| e.to_string())?;
    let rows = engine.find_text_lines(&input, &words);
    let mut lines = Vec::new();
    for line in engine.recognize_text(&input, &rows).map_err(|e| e.to_string())?.into_iter().flatten() {
        let ws: Vec<Word> = line
            .words()
            .map(|w| {
                let r = w.bounding_rect();
                Word { x: r.left() as f32, y: r.top() as f32, w: r.width() as f32, h: r.height() as f32, text: w.to_string() }
            })
            .collect();
        if !ws.is_empty() {
            lines.push(ws);
        }
    }
    Ok(lines)
}

/// Loaded once (~100 ms), then shared.
#[cfg(target_os = "linux")]
fn linux_engine() -> Result<&'static ocrs::OcrEngine, String> {
    static ENGINE: std::sync::OnceLock<Result<ocrs::OcrEngine, String>> = std::sync::OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let dir = MODEL_DIR.get().ok_or("OCR models not found")?;
            let load = |name: &str| {
                rten::Model::load_file(dir.join(name)).map_err(|e| format!("Couldn't load OCR model {name}: {e}"))
            };
            ocrs::OcrEngine::new(ocrs::OcrEngineParams {
                detection_model: Some(load("text-detection.onnx")?),
                recognition_model: Some(load("text-recognition.onnx")?),
                ..Default::default()
            })
            .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| e.clone())
}

#[cfg(windows)]
/// Stay under the engine's size limit, and cap pixels so big selections stay fast.
fn can_upscale(width: u32, height: u32, max_dim: u32) -> bool {
    width.saturating_mul(2) <= max_dim
        && height.saturating_mul(2) <= max_dim
        && (width as u64 * height as u64) <= 2_500_000
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Word {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: String,
}

/// Split an image height into overlapping `(y_start, band_height)` bands <= `max_h`.
fn vertical_bands(height: u32, max_h: u32, overlap: u32) -> Vec<(u32, u32)> {
    if height == 0 {
        return Vec::new();
    }
    if max_h == 0 || height <= max_h {
        return vec![(0, height)];
    }
    let ov = overlap.min(max_h / 2);
    let step = (max_h - ov).max(1);
    let mut bands = Vec::new();
    let mut y = 0;
    loop {
        let bh = (height - y).min(max_h);
        bands.push((y, bh));
        if y + bh >= height {
            break;
        }
        y += step;
    }
    bands
}

fn words_overlap(a: &Word, b: &Word) -> bool {
    let ix = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let iy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if ix <= 0.0 || iy <= 0.0 {
        return false;
    }
    let inter = ix * iy;
    let min_area = (a.w * a.h).min(b.w * b.h).max(1.0);
    inter / min_area >= 0.3
}

/// Merge OCR output from overlapping vertical bands back into global coordinates without
/// duplicating lines at the seams.
fn merge_band_lines(bands: Vec<(u32, u32, Vec<Vec<Word>>)>, overlap: u32) -> Vec<Vec<Word>> {
    let tol = (overlap as f32 * 0.25).max(8.0).min(overlap as f32 * 0.45);
    let mut accepted: Vec<Vec<Word>> = Vec::new();
    let mut prev_seam_words: Vec<Word> = Vec::new();

    for k in 0..bands.len() {
        let (y_start, band_h, _) = &bands[k];
        let y_start = *y_start;
        let band_end = y_start + *band_h;
        let prev_seam = (k > 0).then(|| (y_start + bands[k - 1].0 + bands[k - 1].1) as f32 * 0.5);
        let next_seam = (k + 1 < bands.len()).then(|| (bands[k + 1].0 + band_end) as f32 * 0.5);

        let mut rows = layout(bands[k].2.clone());
        let mut next_seam_words: Vec<Word> = Vec::new();

        for row in &mut rows {
            for w in row.iter_mut() {
                w.y += y_start as f32;
            }
        }

        for row in rows {
            if row.is_empty() {
                continue;
            }
            let row_top = row.iter().map(|w| w.y).fold(f32::MAX, f32::min);
            let row_bottom = row.iter().map(|w| w.y + w.h).fold(f32::MIN, f32::max);
            let row_cy = (row_top + row_bottom) * 0.5;

            if prev_seam.is_some_and(|s| row_cy < s - tol) {
                continue;
            }
            if next_seam.is_some_and(|s| row_cy >= s + tol) {
                continue;
            }

            let deduped: Vec<Word> = if prev_seam.is_some_and(|s| row_top <= s + tol) {
                row.into_iter()
                    .filter(|w| !prev_seam_words.iter().any(|p| words_overlap(w, p)))
                    .collect()
            } else {
                row
            };
            if deduped.is_empty() {
                continue;
            }
            if let Some(ns) = next_seam {
                for w in &deduped {
                    if w.y + w.h >= ns - tol && w.y <= ns + tol {
                        next_seam_words.push(w.clone());
                    }
                }
            }
            accepted.push(deduped);
        }

        prev_seam_words = next_seam_words;
    }

    layout(accepted)
}

fn recognize_chunked(
    rgba: &[u8],
    width: u32,
    height: u32,
    max_dim: u32,
    mut read_band: impl FnMut(&[u8], u32, u32) -> Result<Vec<Vec<Word>>, String>,
) -> Result<Ocr, String> {
    let expected = crate::rgba_byte_len(width, height)?;
    if rgba.len() != expected {
        return Err("image size does not match".into());
    }
    let bands = vertical_bands(height, max_dim, BAND_OVERLAP_PX);
    if bands.len() <= 1 {
        return Ok(Ocr::new(read_band(rgba, width, height)?));
    }
    let row_bytes = width as usize * 4;
    let mut band_results = Vec::with_capacity(bands.len());
    for (y, bh) in bands {
        let start = y as usize * row_bytes;
        let end = (y + bh) as usize * row_bytes;
        let lines = read_band(&rgba[start..end], width, bh)?;
        band_results.push((y, bh, lines));
    }
    Ok(Ocr::new(merge_band_lines(band_results, BAND_OVERLAP_PX)))
}

fn lines_text(lines: &[Vec<Word>]) -> String {
    lines
        .iter()
        .map(|ws| ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rebuild reading order from word boxes. Engines sometimes split one visual line
/// into several out-of-order lines (common with code), so we merge lines that sit on
/// the same row and are close horizontally, then sort words left to right.
/// Far-apart blocks on the same row (columns) stay separate.
fn layout(lines: Vec<Vec<Word>>) -> Vec<Vec<Word>> {
    struct Row {
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
        words: Vec<Word>,
    }
    let bbox = |ws: &[Word]| {
        let top = ws.iter().map(|w| w.y).fold(f32::MAX, f32::min);
        let bottom = ws.iter().map(|w| w.y + w.h).fold(f32::MIN, f32::max);
        let left = ws.iter().map(|w| w.x).fold(f32::MAX, f32::min);
        let right = ws.iter().map(|w| w.x + w.w).fold(f32::MIN, f32::max);
        (top, bottom, left, right)
    };
    let same_row = |a: &Row, top: f32, bottom: f32, left: f32, right: f32| {
        let overlap = a.bottom.min(bottom) - a.top.max(top);
        let min_h = (a.bottom - a.top).min(bottom - top);
        let gap = (left - a.right).max(a.left - right);
        min_h > 0.0 && overlap >= 0.5 * min_h && gap < 3.0 * min_h
    };

    let mut rows: Vec<Row> = Vec::new();
    for words in lines {
        if words.is_empty() {
            continue;
        }
        let (top, bottom, left, right) = bbox(&words);
        match rows.iter_mut().find(|r| same_row(r, top, bottom, left, right)) {
            Some(r) => {
                r.top = r.top.min(top);
                r.bottom = r.bottom.max(bottom);
                r.left = r.left.min(left);
                r.right = r.right.max(right);
                r.words.extend(words);
            }
            None => rows.push(Row { top, bottom, left, right, words }),
        }
    }

    rows.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    let mut merged: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows {
        if let Some(prev) = merged.iter_mut().rev().find(|p| same_row(p, r.top, r.bottom, r.left, r.right)) {
            prev.top = prev.top.min(r.top);
            prev.bottom = prev.bottom.max(r.bottom);
            prev.left = prev.left.min(r.left);
            prev.right = prev.right.max(r.right);
            prev.words.extend(r.words);
        } else {
            merged.push(r);
        }
    }

    merged.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    merged
        .into_iter()
        .map(|mut r| {
            r.words.sort_by(|a, b| a.x.total_cmp(&b.x));
            r.words
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs OCR on the spike images. Set OCR_SAMPLES to a folder of <name>.png files.
    #[cfg(windows)]
    #[test]
    fn ocr_samples() {
        let Ok(dir) = std::env::var("OCR_SAMPLES") else { return };
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "png") {
                let img = image::open(&path).unwrap().to_rgba8();
                let t = std::time::Instant::now();
                let text = recognize(img.as_raw(), img.width(), img.height()).unwrap().text;
                println!(
                    "{:<10} {:>4}ms  {}",
                    path.file_stem().unwrap().to_string_lossy(),
                    t.elapsed().as_millis(),
                    text.replace('\n', " | ")
                );
            }
        }
    }

    /// A realistic selection: all samples tiled into one ~1200x800 image.
    #[cfg(windows)]
    #[test]
    fn ocr_big_selection() {
        let Ok(dir) = std::env::var("OCR_SAMPLES") else { return };
        let mut big = image::RgbaImage::from_pixel(1200, 800, image::Rgba([255, 255, 255, 255]));
        let mut y = 0;
        // Small-text samples only, repeated: the worst case (forces the 2x pass).
        let small: Vec<_> = ["code", "dark", "small"]
            .iter()
            .map(|n| image::open(format!("{dir}/{n}.png")).unwrap().to_rgba8())
            .collect();
        'fill: loop {
            for img in &small {
                if y + img.height() > 800 { break 'fill; }
                image::imageops::overlay(&mut big, img, 0, y as i64);
                image::imageops::overlay(&mut big, img, 650, y as i64);
                y += img.height();
            }
        }
        let t = std::time::Instant::now();
        let text = recognize(big.as_raw(), 1200, 800).unwrap().text;
        println!("big {} ms, {} lines", t.elapsed().as_millis(), text.lines().count());
    }

    /// Boxes from the 2x pass are halved back; they must land where the native pass put
    /// the same word. Also writes <name>.json next to each sample for the JS detector.
    #[cfg(windows)]
    #[test]
    fn ocr_boxes_match_native_pass() {
        let Ok(dir) = std::env::var("OCR_SAMPLES") else { return };
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if !path.extension().is_some_and(|e| e == "png") { continue; }
            let img = image::open(&path).unwrap().to_rgba8();
            let (w, h) = img.dimensions();
            let native: Vec<Word> = read_words(img.as_raw(), w, h).unwrap().into_iter().flatten().collect();
            let ocr = recognize(img.as_raw(), w, h).unwrap();
            let mut matched = 0;
            for word in ocr.lines.iter().flatten() {
                if let Some(n) = native.iter().find(|n| n.text == word.text) {
                    assert!((n.x - word.x).abs() < 4.0 && (n.y - word.y).abs() < 4.0, "{:?}: '{}' moved", path, word.text);
                    matched += 1;
                }
            }
            assert!(matched > 0 || native.is_empty(), "{path:?}: no words in common");
            std::fs::write(path.with_extension("json"), serde_json::to_string(&ocr).unwrap()).unwrap();
        }
    }

    /// Regression: a selection too tall for the 2x pass (scrolling captures) with small text
    /// used to wait forever for that pass, so the shot never reached history.
    #[cfg(windows)]
    #[test]
    fn tall_small_text_finishes() {
        let Ok(dir) = std::env::var("OCR_SAMPLES") else { return };
        let small = image::open(format!("{dir}/small.png")).unwrap().to_rgba8();
        let mut tall = image::RgbaImage::from_pixel(small.width(), 6000, image::Rgba([255, 255, 255, 255]));
        let mut y = 0;
        while y + small.height() <= 6000 {
            image::imageops::overlay(&mut tall, &small, 0, y as i64);
            y += small.height() + 10;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(recognize(tall.as_raw(), tall.width(), 6000).map(|o| o.text.len())));
        let got = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("OCR hung on a tall image");
        assert!(got.unwrap() > 0);
    }

    #[cfg(windows)]
    #[test]
    fn double_repeats_each_pixel_2x2() {
        // 2x1 image: red, blue
        let src = [255, 0, 0, 255, 0, 0, 255, 255];
        let r = [255, 0, 0, 255];
        let b = [0, 0, 255, 255];
        let row = [r, r, b, b].concat();
        assert_eq!(double(&src, 2), [row.clone(), row].concat());
    }

    #[test]
    fn layout_merges_split_lines_and_sorts_words() {
        let w = |x: f32, text: &str| Word { x, y: 10.0, w: 30.0, h: 12.0, text: text.into() };
        // Engine returned the right half of a row before the left half, plus a middle gap piece.
        let lines = vec![
            vec![w(110.0, "c")],
            vec![w(0.0, "const"), w(40.0, "a")],
            vec![w(75.0, "b")],
            vec![],
        ];
        let ocr = Ocr::new(lines);
        assert_eq!(ocr.text, "const a b c");
        assert_eq!(ocr.lines.len(), 1);
        let words: Vec<&str> = ocr.lines[0].iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, vec!["const", "a", "b", "c"]);
    }

    #[test]
    fn layout_keeps_far_columns_and_rows_apart() {
        let word = |x: f32, y: f32, text: &str| Word { x, y, w: 30.0, h: 12.0, text: text.into() };
        let lines = vec![
            vec![word(0.0, 40.0, "second")],
            vec![word(0.0, 10.0, "left")],
            vec![word(600.0, 10.0, "right")],
        ];
        let ocr = Ocr::new(lines);
        assert_eq!(ocr.text, "left\nright\nsecond");
        assert_eq!(
            ocr.lines.iter().map(|r| r[0].text.as_str()).collect::<Vec<_>>(),
            vec!["left", "right", "second"]
        );
    }

    #[test]
    fn vertical_bands_cover_tall_images_with_overlap() {
        assert_eq!(vertical_bands(500, 1000, 200), vec![(0, 500)]);
        assert_eq!(vertical_bands(1000, 1000, 200), vec![(0, 1000)]);
        assert_eq!(vertical_bands(1001, 1000, 200), vec![(0, 1000), (800, 201)]);
        assert_eq!(vertical_bands(2300, 1000, 200), vec![(0, 1000), (800, 1000), (1600, 700)]);
    }

    #[test]
    fn chunked_ocr_deduplicates_seam_and_offsets_coordinates() {
        let w = 20u32;
        let h = 2500u32;
        let rgba = vec![255u8; w as usize * h as usize * 4];
        // Synthetic lines at y=100, y=900 (right on band 0/1 seam midpoint), y=1700 (band 1/2 seam), y=2400.
        let doc_lines = [
            (100.0, "top line"),
            (900.0, "seam one"),
            (1700.0, "seam two"),
            (2400.0, "bottom line"),
        ];
        let mut seen_bands = Vec::new();
        let ocr = recognize_chunked(&rgba, w, h, 1000, |band, bw, bh| {
            assert_eq!(bw, w);
            assert_eq!(band.len(), bw as usize * bh as usize * 4);
            let y_start = (seen_bands.len() as u32) * 800; // bands are (0,1000), (800,1000), (1600,900)
            seen_bands.push(bh);
            let mut out = Vec::new();
            for (y, txt) in doc_lines {
                if y >= y_start as f32 && y + 12.0 <= (y_start + bh) as f32 {
                    let mut x = 0.0;
                    let row = txt
                        .split(' ')
                        .map(|part| {
                            let word = Word { x, y: y - y_start as f32, w: 30.0, h: 12.0, text: part.into() };
                            x += 40.0;
                            word
                        })
                        .collect();
                    out.push(row);
                }
            }
            Ok(out)
        })
        .unwrap();
        assert_eq!(seen_bands, vec![1000, 1000, 900]);
        assert_eq!(ocr.text, "top line\nseam one\nseam two\nbottom line");
        let ys: Vec<f32> = ocr.lines.iter().map(|r| r[0].y).collect();
        assert_eq!(ys, vec![100.0, 900.0, 1700.0, 2400.0]);
    }
}
