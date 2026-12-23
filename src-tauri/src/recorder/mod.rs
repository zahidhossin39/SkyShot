//! Screen recording (experiment, SPEC.md "Screen recording").
//!
//! Adapts to the machine: `probe()` finds the video encoders this PC really has (hardware on
//! NVIDIA / AMD / Intel, or Windows' CPU encoder) and the largest frame each accepts, then
//! `plan()` picks codec, size, frame rate and bitrate for the area being recorded. Native size
//! up to 8K when an encoder takes it; downscaled only when none does.
//!
//! Windows pipeline (win.rs): DXGI Desktop Duplication -> GPU texture -> Media Foundation
//! encoder on the same D3D11 device. Measured on a 15 W laptop: ~4% slowdown of heavy work at
//! 1080p60 vs ~26% for OBS (x264 720p30).

#[cfg(windows)]
mod gpu_cursor;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod dsp;
pub mod mix;
#[cfg(windows)]
pub mod wasapi;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{monitors_now, probe, recover, window_size, Recording, Source, Target};
#[cfg(any(target_os = "linux", test))]
pub mod gst_plan;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{probe, recover, Recording, Source, Target};

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}

impl Codec {
    /// Bits needed relative to H.264 for the same quality.
    fn efficiency(self) -> f64 {
        match self {
            Codec::H264 => 1.0,
            Codec::Hevc => 0.7,
            Codec::Av1 => 0.6,
        }
    }
}

/// One encoder this PC has, and the largest frame it accepted when probed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Encoder {
    pub name: String,
    pub codec: Codec,
    pub hardware: bool,
    pub max_width: u32,
    pub max_height: u32,
}

impl Encoder {
    /// The largest frame, turned to match (w, h): probing tries landscape sizes only, and
    /// encoders limit the area and longest side, so a portrait screen takes the same size.
    fn limits(&self, w: u32, h: u32) -> (u32, u32) {
        let (long, short) = (self.max_width.max(self.max_height), self.max_width.min(self.max_height));
        if h > w { (short, long) } else { (long, short) }
    }
    fn fits(&self, w: u32, h: u32) -> bool {
        let (mw, mh) = self.limits(w, h);
        w <= mw && h <= mh
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Monitor {
    /// Top-left on the desktop, physical px (what `Source::Screen` takes).
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

/// What this PC can record with.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Caps {
    /// Probe order: hardware first, then H.264, HEVC, AV1.
    pub encoders: Vec<Encoder>,
    pub monitors: Vec<Monitor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub enum Quality {
    Low,
    #[default]
    Standard,
    High,
    Max,
}

impl Quality {
    /// Bits per pixel per frame for H.264. Standard 1080p60 = ~8.7 Mbps (YouTube asks ~12 for
    /// uploads; screen content compresses far better than camera video).
    fn bits_per_pixel(self) -> f64 {
        match self {
            Quality::Low => 0.04,
            Quality::Standard => 0.07,
            Quality::High => 0.10,
            Quality::Max => 0.15,
        }
    }
}

/// What the user asked for. Everything optional is "auto".
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// The area being recorded, in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Refresh rate of the monitor it's on (0 = unknown): no point recording faster.
    pub refresh_hz: u32,
    pub fps: Option<u32>,
    pub quality: Quality,
    pub codec: Option<Codec>,
    /// Record at most this tall (e.g. 1080 on a 4K screen), aspect kept.
    pub max_height: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub encoder: Encoder,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// Software encoding runs on the CPU the user is working on: keep it to 1080p (1440p at Max).
const SOFTWARE_MAX_HEIGHT: u32 = 1080;
const SOFTWARE_MAX_HEIGHT_AT_MAX: u32 = 1440;
const MIN_BITRATE: f64 = 1_000_000.0;
const MAX_BITRATE: f64 = 200_000_000.0;

/// Scale (w, h) down to fit (max_w, max_h), aspect kept, even numbers (encoders need them).
fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let k = (max_w as f64 / w as f64).min(max_h as f64 / h as f64).min(1.0);
    let even = |v: f64| ((v.floor() as u32) & !1).max(2);
    (even(w as f64 * k), even(h as f64 * k))
}

pub fn plan(caps: &Caps, req: &Request) -> Result<Plan, String> {
    if req.width < 2 || req.height < 2 {
        return Err("The area is too small to record".into());
    }
    let (mut w, mut h) = fit(req.width, req.height, u32::MAX, req.max_height.unwrap_or(u32::MAX));
    let candidates = |hardware: bool| caps.encoders.iter().filter(move |e| e.hardware == hardware && req.codec.is_none_or(|c| e.codec == c));
    // One that takes the full size, else the one allowing the biggest frame (scaled to fit).
    let pick = |hardware| candidates(hardware).find(|e| e.fits(w, h)).or_else(|| candidates(hardware).max_by_key(|e| e.max_width as u64 * e.max_height as u64));
    // Any GPU encoder beats the CPU one, even scaled: the CPU one accepts 8K but would be
    // capped to 1080p30 below, and it slows down the work being recorded.
    let encoder = pick(true)
        .or_else(|| pick(false))
        .ok_or_else(|| match req.codec {
            Some(c) => format!("This PC has no {c:?} encoder"),
            None => "This PC has no video encoder".to_string(),
        })?;
    let (mw, mh) = encoder.limits(w, h);
    (w, h) = fit(w, h, mw, mh);
    if !encoder.hardware {
        // "1080p" is the short side, so a portrait screen is capped by its width.
        let cap = if req.quality == Quality::Max { SOFTWARE_MAX_HEIGHT_AT_MAX } else { SOFTWARE_MAX_HEIGHT };
        (w, h) = if h > w { fit(w, h, cap, u32::MAX) } else { fit(w, h, u32::MAX, cap) };
    }
    let fps = req.fps.unwrap_or(if encoder.hardware { 60 } else { 30 }).clamp(1, 240);
    let fps = if req.refresh_hz > 0 { fps.min(req.refresh_hz) } else { fps };
    let bits = w as f64 * h as f64 * fps as f64 * req.quality.bits_per_pixel() * encoder.codec.efficiency();
    Ok(Plan { encoder: encoder.clone(), width: w, height: h, fps, bitrate: bits.clamp(MIN_BITRATE, MAX_BITRATE) as u32 })
}

/// One active audio capture device (Windows WASAPI endpoint).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Active microphone devices on this PC (empty on non-Windows platforms).
pub fn list_mics() -> Vec<MicDevice> {
    #[cfg(windows)]
    {
        wasapi::list_mics()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Write nothing while the picture doesn't change (variable frame rate, lightest);
    /// otherwise repeat the last frame (constant frame rate, what editors like).
    pub skip_still: bool,
    pub mic: bool,
    /// What plays through the speakers.
    pub system_audio: bool,
    /// Optional microphone endpoint ID (None = system default).
    pub mic_device: Option<String>,
    /// Zero-latency Voice Clarity DSP (85 Hz HPF + gentle speech leveler + -1 dBFS limiter).
    pub voice_clarity: bool,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub fresh: u64,
    pub repeated: u64,
    pub seconds: f64,
    /// Times Windows took the screen away (UAC prompt, lock screen, mode change) and we got it back.
    pub recovered: u32,
}

/// Where a recording to `path` is written while it runs: `name.part.mp4` next to it.
pub fn part_path(path: &std::path::Path) -> std::path::PathBuf {
    path.with_extension("part.mp4")
}

/// The recording's final file for a leftover `name.part.mp4`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn final_path(part: &std::path::Path) -> std::path::PathBuf {
    let name = part.file_name().unwrap_or_default().to_string_lossy();
    part.with_file_name(name.strip_suffix(".part.mp4").map_or_else(|| format!("{name}.mp4"), |s| format!("{s}.mp4")))
}

/// The three pointer formats Windows hands out (DXGI_OUTDUPL_POINTER_SHAPE_TYPE_*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// 1 bpp AND mask over 1 bpp XOR mask (the classic arrow and text I-beam).
    Monochrome,
    /// BGRA with alpha.
    Color,
    /// BGRA where alpha is a mask: 0 = draw the colour, 0xFF = XOR it with the screen.
    MaskedColor,
}

/// A pointer shape ready to draw: `color` is BGRA blended normally (straight alpha);
/// `invert`, when present, is white where the screen under the pointer gets inverted.
#[derive(Debug, PartialEq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub color: Vec<u8>,
    pub invert: Option<Vec<u8>>,
}

pub fn cursor_image(kind: ShapeKind, width: u32, height: u32, pitch: u32, data: &[u8]) -> CursorImage {
    let (w, p) = (width as usize, pitch as usize);
    let h = if kind == ShapeKind::Monochrome { height / 2 } else { height } as usize;
    let mut color = vec![0u8; w * h * 4];
    let mut invert = vec![0u8; w * h * 4];
    let mut inverts = false;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            // XOR with the screen can't be blended exactly; inverting is what it looks like
            // for the pointers that use it (white XOR = invert).
            let (px, inv) = match kind {
                ShapeKind::Monochrome => {
                    let bit = |row: usize| (data[row * p + x / 8] >> (7 - x % 8)) & 1;
                    match (bit(y), bit(y + h)) {
                        (0, 0) => ([0, 0, 0, 255], false),
                        (0, _) => ([255, 255, 255, 255], false),
                        (_, 0) => ([0; 4], false),
                        _ => ([0; 4], true),
                    }
                }
                ShapeKind::Color => {
                    let s = &data[y * p + x * 4..][..4];
                    ([s[0], s[1], s[2], s[3]], false)
                }
                ShapeKind::MaskedColor => {
                    let s = &data[y * p + x * 4..][..4];
                    match (s[3], s[0] | s[1] | s[2]) {
                        (0, _) => ([s[0], s[1], s[2], 255], false),
                        (_, 0) => ([0; 4], false),
                        _ => ([0; 4], true),
                    }
                }
            };
            color[i..i + 4].copy_from_slice(&px);
            if inv {
                invert[i..i + 4].copy_from_slice(&[255; 4]);
                inverts = true;
            }
        }
    }
    CursorImage { width, height: h as u32, color, invert: inverts.then_some(invert) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_pointer_gives_black_white_clear_and_invert() {
        // One 8 px row: AND mask then XOR mask. Pixels: black, white, clear, invert, repeated.
        let img = cursor_image(ShapeKind::Monochrome, 8, 2, 1, &[0b0011_0011, 0b0101_0101]);
        assert_eq!((img.width, img.height), (8, 1));
        let px = |i: usize| &img.color[i * 4..i * 4 + 4];
        assert_eq!((px(0), px(1), px(2), px(3)), (&[0, 0, 0, 255][..], &[255; 4][..], &[0; 4][..], &[0; 4][..]));
        let inv = img.invert.unwrap();
        assert_eq!((inv[3 * 4], inv[2 * 4], inv[7 * 4]), (255, 0, 255), "only AND=1 XOR=1 pixels invert");
    }

    #[test]
    fn colour_pointers_keep_alpha_and_masked_ones_split() {
        let img = cursor_image(ShapeKind::Color, 1, 1, 4, &[10, 20, 30, 128]);
        assert_eq!((img.color, img.invert), (vec![10, 20, 30, 128], None));
        // Pitch wider than the row; pixels: opaque colour, transparent, XOR (inverted).
        let data = [1, 2, 3, 0, 0, 0, 0, 255, 255, 255, 255, 255, 9, 9, 9, 9];
        let img = cursor_image(ShapeKind::MaskedColor, 3, 1, 16, &data);
        assert_eq!(img.color, vec![1, 2, 3, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(img.invert.unwrap()[8..12], [255; 4]);
    }

    fn enc(codec: Codec, hardware: bool, max: (u32, u32)) -> Encoder {
        Encoder { name: format!("{codec:?}"), codec, hardware, max_width: max.0, max_height: max.1 }
    }
    fn req(w: u32, h: u32) -> Request {
        Request { width: w, height: h, refresh_hz: 60, ..Default::default() }
    }
    /// The owner's laptop as probed (Intel UHD 620): Quick Sync H.264 4096x2304, HEVC 4K, and
    /// Windows' CPU encoders (its H.264 accepts 8K).
    fn intel_laptop() -> Caps {
        Caps {
            encoders: vec![
                enc(Codec::H264, true, (4096, 2304)),
                enc(Codec::Hevc, true, (3840, 2160)),
                enc(Codec::H264, false, (8192, 4320)),
                enc(Codec::Hevc, false, (4096, 2304)),
            ],
            monitors: vec![],
        }
    }

    #[test]
    fn a_1080p_screen_records_native_h264_at_60() {
        let p = plan(&intel_laptop(), &req(1920, 1080)).unwrap();
        assert_eq!((p.encoder.codec, p.encoder.hardware, p.width, p.height, p.fps), (Codec::H264, true, 1920, 1080, 60));
        assert_eq!(p.bitrate, 8_709_120, "Standard 1080p60");
    }

    #[test]
    fn eight_k_uses_the_codec_that_takes_it() {
        let caps = Caps {
            encoders: vec![enc(Codec::H264, true, (4096, 4096)), enc(Codec::Hevc, true, (8192, 8192)), enc(Codec::Av1, true, (8192, 8192))],
            monitors: vec![],
        };
        let p = plan(&caps, &req(7680, 4320)).unwrap();
        assert_eq!((p.encoder.codec, p.width, p.height), (Codec::Hevc, 7680, 4320), "native 8K, not scaled");
        assert!(p.bitrate <= 200_000_000);
    }

    #[test]
    fn too_big_for_every_encoder_is_scaled_to_the_largest() {
        let p = plan(&intel_laptop(), &req(7680, 4320)).unwrap();
        assert_eq!((p.width, p.height), (4096, 2304), "16:9 kept");
        assert!(p.encoder.hardware);
    }

    #[test]
    fn portrait_screens_record_native() {
        let p = plan(&intel_laptop(), &req(1440, 2560)).unwrap();
        assert_eq!((p.encoder.hardware, p.width, p.height), (true, 1440, 2560), "not squeezed under 2304 tall");
        let p = plan(&intel_laptop(), &req(2160, 3840)).unwrap();
        assert_eq!((p.encoder.codec, p.width, p.height), (Codec::H264, 2160, 3840), "portrait 4K fits 4096x2304 turned");
        let cpu = Caps { encoders: vec![enc(Codec::H264, false, (8192, 4320))], monitors: vec![] };
        let p = plan(&cpu, &req(1440, 2560)).unwrap();
        assert_eq!((p.width, p.height), (1080, 1920), "CPU cap is on the short side");
    }

    #[test]
    fn no_gpu_encoder_falls_back_to_the_cpu_lightly() {
        let caps = Caps { encoders: vec![enc(Codec::H264, false, (4096, 2304))], monitors: vec![] };
        let p = plan(&caps, &req(3840, 2160)).unwrap();
        assert_eq!((p.encoder.hardware, p.width, p.height, p.fps), (false, 1920, 1080, 30));
        let max = plan(&caps, &Request { quality: Quality::Max, ..req(3840, 2160) }).unwrap();
        assert_eq!(max.height, 1440);
    }

    #[test]
    fn user_choices_are_kept_within_what_the_pc_allows() {
        let caps = intel_laptop();
        let p = plan(&caps, &Request { fps: Some(144), max_height: Some(720), codec: Some(Codec::Hevc), ..req(1920, 1080) }).unwrap();
        assert_eq!((p.encoder.codec, p.width, p.height, p.fps), (Codec::Hevc, 1280, 720, 60), "fps capped at the 60 Hz screen");
        assert_eq!(plan(&caps, &Request { codec: Some(Codec::Av1), ..req(1920, 1080) }).unwrap_err(), "This PC has no Av1 encoder");
    }

    #[test]
    fn odd_areas_become_even_and_tiny_ones_are_refused() {
        let p = plan(&intel_laptop(), &req(1001, 777)).unwrap();
        assert_eq!((p.width, p.height), (1000, 776));
        assert!(plan(&intel_laptop(), &req(1, 500)).is_err());
        assert!(plan(&Caps::default(), &req(800, 600)).is_err(), "no encoders at all");
    }

    #[test]
    fn bitrate_follows_quality_and_codec() {
        let caps = intel_laptop();
        let b = |q, c| plan(&caps, &Request { quality: q, codec: Some(c), ..req(1920, 1080) }).unwrap().bitrate;
        assert!(b(Quality::Low, Codec::H264) < b(Quality::Standard, Codec::H264));
        assert!(b(Quality::High, Codec::H264) < b(Quality::Max, Codec::H264));
        assert!(b(Quality::High, Codec::Hevc) < b(Quality::High, Codec::H264), "HEVC needs fewer bits");
    }
}
