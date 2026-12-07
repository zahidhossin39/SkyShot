//! The Linux recorder's GStreamer pipeline as text, plus the choices behind it (which encoder,
//! its settings, the crop). Pure logic, so it builds and is tested on every OS; `linux.rs`
//! runs it.
//!
//! Encoders, best first: the graphics chip through VA-API (Intel / AMD; `vah264enc` on
//! GStreamer 1.22+, `vaapih264enc` before), NVIDIA's NVENC, then the CPU (OpenH264, x264).
//! GStreamer registers an encoder only when the hardware and driver can use it, so "the
//! element exists" is the probe. H.264 only: it plays and edits everywhere.

use super::{Codec, Encoder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEnc {
    Va,
    Vaapi,
    Nvenc,
    OpenH264,
    X264,
}

use VideoEnc::*;

const ALL: [VideoEnc; 5] = [Va, Vaapi, Nvenc, OpenH264, X264];

impl VideoEnc {
    pub fn element(self) -> &'static str {
        match self {
            Va => "vah264enc",
            Vaapi => "vaapih264enc",
            Nvenc => "nvh264enc",
            OpenH264 => "openh264enc",
            X264 => "x264enc",
        }
    }

    pub fn hardware(self) -> bool {
        matches!(self, Va | Vaapi | Nvenc)
    }

    /// What Settings shows; also how a plan's encoder maps back here.
    fn label(self) -> &'static str {
        match self {
            Va => "Graphics chip H.264 (VA-API)",
            Vaapi => "Graphics chip H.264 (VA-API, older driver)",
            Nvenc => "NVIDIA H.264 (NVENC)",
            OpenH264 => "OpenH264 (processor)",
            X264 => "x264 (processor)",
        }
    }

    /// shortcut: H.264 level limits, not probed per GPU; probe with a test encode if a GPU
    /// refuses 4K.
    fn max(self) -> (u32, u32) {
        match self {
            Va | Vaapi | Nvenc => (4096, 4096),
            OpenH264 => (4096, 2304),
            X264 => (8192, 4320),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        ALL.into_iter().find(|e| e.label() == name)
    }

    /// Memory and pixel format the encoder takes, and the element that converts to it.
    /// VA-API stays on the graphics chip (no copy back to the processor).
    fn input(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Va => ("vapostproc", "video/x-raw(memory:VAMemory)", "NV12"),
            Vaapi => ("vaapipostproc", "video/x-raw(memory:VASurface)", "NV12"),
            Nvenc => ("videoconvert ! videoscale", "video/x-raw", "NV12"),
            OpenH264 | X264 => ("videoconvert ! videoscale", "video/x-raw", "I420"),
        }
    }

    /// Bitrate and a keyframe every 2 s (what the crash-safe file's 2 s fragments need).
    /// Property names and units differ per encoder: OpenH264 counts bits, the others kbit.
    pub fn props(self, bitrate: u32, fps: u32) -> Vec<(&'static str, String)> {
        let kbit = (bitrate / 1000).max(1).to_string();
        let gop = (fps * 2).to_string();
        match self {
            Va => vec![("bitrate", kbit), ("key-int-max", gop), ("rate-control", "vbr".into())],
            Vaapi => vec![("bitrate", kbit), ("keyframe-period", gop), ("rate-control", "vbr".into())],
            Nvenc => vec![("bitrate", kbit), ("gop-size", gop), ("rc-mode", "vbr".into())],
            OpenH264 => vec![("bitrate", bitrate.to_string()), ("gop-size", gop), ("complexity", "low".into())],
            // Light on the processor the user is working on; no B-frames.
            X264 => vec![("bitrate", kbit), ("key-int-max", gop), ("speed-preset", "veryfast".into()), ("tune", "zerolatency".into())],
        }
    }
}

/// Every encoder this machine has, best first. `have` says whether GStreamer has an element.
pub fn encoders(have: impl Fn(&str) -> bool) -> Vec<Encoder> {
    // Without a parser to the MP4 layout, no encoder can be used.
    if !have("h264parse") {
        return Vec::new();
    }
    ALL.into_iter()
        .filter(|e| have(e.element()))
        .map(|e| Encoder { name: e.label().into(), codec: Codec::H264, hardware: e.hardware(), max_width: e.max().0, max_height: e.max().1 })
        .collect()
}

/// AAC encoders, best first (Linux has no system one; `avenc_aac` is in gst-libav). Opus is
/// the fallback: it plays in browsers and VLC, but some editors refuse Opus in MP4.
const AAC: [&str; 4] = ["avenc_aac", "fdkaacenc", "voaacenc", "faac"];

pub fn audio_encoder(have: impl Fn(&str) -> bool) -> Option<&'static str> {
    AAC.into_iter().chain(["opusenc"]).find(|e| have(e))
}

/// Pixels to cut off each side of the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crop {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
}

/// The selection `area` was drawn on a `frame`-sized picture of the monitor; the portal's
/// stream may be another size (fractional scaling). Maps it, keeping an even width and height
/// (H.264 needs them). `None` = the whole monitor.
pub fn crop(area: (u32, u32, u32, u32), frame: (u32, u32), stream: (u32, u32)) -> Option<Crop> {
    let (x, y, w, h) = area;
    if (x, y, w, h) == (0, 0, frame.0, frame.1) || frame.0 == 0 || frame.1 == 0 {
        return None;
    }
    let map = |v: u32, from: u32, to: u32| ((v as u64 * to as u64 + from as u64 / 2) / from as u64).min(to as u64) as u32;
    let (l, r) = (map(x, frame.0, stream.0), map(x + w, frame.0, stream.0));
    let (t, b) = (map(y, frame.1, stream.1), map(y + h, frame.1, stream.1));
    let (cw, ch) = ((r.saturating_sub(l)) & !1, (b.saturating_sub(t)) & !1);
    if cw < 2 || ch < 2 {
        return None;
    }
    Some(Crop { left: l, top: t, right: stream.0 - l - cw, bottom: stream.1 - t - ch })
}

/// Where the picture comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Src {
    /// X11: this rectangle of the root window (physical px), polled at the frame rate.
    X11 { x: i32, y: i32, w: u32, h: u32, cursor: bool },
    /// Wayland: the ScreenCast portal's PipeWire stream (frames arrive when the screen changes).
    Portal { fd: i32, node: u32, crop: Option<Crop> },
}

/// What the pipeline records. `cfr`: repeat frames so the video has a constant frame rate.
#[derive(Clone, Debug)]
pub struct Spec {
    pub src: Src,
    pub enc: VideoEnc,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub cfr: bool,
    pub system_audio: bool,
    pub mic: bool,
    pub audio_enc: &'static str,
}

/// Element names the code looks up after parsing.
pub const SRC: &str = "src";
pub const SYS: &str = "sys";
pub const MIC: &str = "mic";
pub const ENC: &str = "enc";
pub const RATE: &str = "rate";
pub const SINK: &str = "sink";

/// The pipeline in gst-launch syntax, and every element it needs (to check before parsing,
/// for a clear "install X" message). The file location is set after parsing (no quoting).
/// Audio tracks follow Windows: the mix first (what players play), then the mic, then PC sound.
pub fn describe(s: &Spec) -> (String, Vec<&'static str>) {
    let mut need = vec!["h264parse", "mp4mux", "filesink", "queue", s.enc.element()];
    let (convert, memory, format) = s.enc.input();
    let mut video = match &s.src {
        Src::X11 { x, y, w, h, cursor } => {
            need.push("ximagesrc");
            format!(
                "ximagesrc name={SRC} startx={x} starty={y} endx={} endy={} use-damage=false show-pointer={cursor} ! video/x-raw,framerate={}/1",
                x + *w as i32 - 1,
                y + *h as i32 - 1,
                s.fps
            )
        }
        Src::Portal { fd, node, crop } => {
            need.push("pipewiresrc");
            let mut v = format!("pipewiresrc name={SRC} fd={fd} path={node} do-timestamp=true");
            // Cropping reads the pixels, so a whole monitor skips it (and can stay on the GPU).
            if let Some(c) = crop {
                need.push("videocrop");
                v += &format!(" ! videocrop left={} right={} top={} bottom={}", c.left, c.right, c.top, c.bottom);
            }
            v
        }
    };
    need.extend(convert.split(" ! "));
    video += &format!(" ! {convert} ! {memory},format={format},width={},height={}", s.width, s.height);
    if s.cfr {
        need.push("videorate");
        video += &format!(" ! videorate name={RATE} ! {memory},framerate={}/1", s.fps);
    }
    video += &format!(" ! queue ! {} name={ENC} ! h264parse ! queue ! mux.", s.enc.element());

    let mut parts = vec![format!("mp4mux name=mux fragment-duration=2000 streamable=true ! filesink name={SINK}"), video];
    let raw = "audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2";
    let enc = format!("{} bitrate=160000", s.audio_enc);
    let sources: Vec<(&str, &str)> = [(s.mic, MIC, ""), (s.system_audio, SYS, " device=@DEFAULT_MONITOR@")]
        .into_iter()
        .filter(|(on, ..)| *on)
        .map(|(_, name, dev)| (name, dev))
        .collect();
    if !sources.is_empty() {
        need.extend(["pulsesrc", "audioconvert", "audioresample", s.audio_enc]);
    }
    match sources.as_slice() {
        [(name, dev)] => parts.push(format!("pulsesrc name={name}{dev} ! {raw} ! queue ! {enc} ! queue ! mux.")),
        [(m, mdev), (y, ydev)] => {
            need.extend(["tee", "audiomixer"]);
            parts.push(format!("audiomixer name=amix ! {enc} ! queue ! mux."));
            for (name, dev) in [(m, mdev), (y, ydev)] {
                parts.push(format!("pulsesrc name={name}{dev} ! {raw} ! tee name=t{name} ! queue ! amix."));
            }
            for name in [m, y] {
                parts.push(format!("t{name}. ! queue ! {enc} ! queue ! mux."));
            }
        }
        _ => {}
    }
    need.sort_unstable();
    need.dedup();
    (parts.join("  "), need)
}

/// The GStreamer package that has an element, to tell the user what to install
/// (Debian/Ubuntu names; Fedora and Arch use similar ones).
pub fn package_of(element: &str) -> &'static str {
    match element {
        "pipewiresrc" => "gstreamer1.0-pipewire",
        "vaapih264enc" | "vaapipostproc" => "gstreamer1.0-vaapi",
        "x264enc" => "gstreamer1.0-plugins-ugly",
        "avenc_aac" => "gstreamer1.0-libav",
        "h264parse" | "vah264enc" | "vapostproc" | "nvh264enc" | "openh264enc" | "fdkaacenc" | "voaacenc" | "faac" => "gstreamer1.0-plugins-bad",
        "ximagesrc" | "videocrop" | "mp4mux" | "pulsesrc" => "gstreamer1.0-plugins-good",
        "filesink" | "queue" | "tee" => "libgstreamer1.0-0",
        _ => "gstreamer1.0-plugins-base",
    }
}

/// "Recording needs gstreamer1.0-pipewire (pipewiresrc) ..." for whatever is missing.
pub fn missing_message(missing: &[&str]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let mut pkgs: Vec<&str> = missing.iter().map(|e| package_of(e)).collect();
    pkgs.sort_unstable();
    pkgs.dedup();
    Some(format!("Recording needs more of GStreamer: install {} (missing {}).", pkgs.join(", "), missing.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(src: Src, enc: VideoEnc) -> Spec {
        Spec { src, enc, width: 1920, height: 1080, fps: 60, cfr: true, system_audio: false, mic: false, audio_enc: "avenc_aac" }
    }

    #[test]
    fn encoders_come_best_first_and_need_the_parser() {
        let have = |e: &str| ["h264parse", "x264enc", "vah264enc", "openh264enc"].contains(&e);
        let list = encoders(have);
        let names: Vec<_> = list.iter().map(|e| VideoEnc::from_name(&e.name).unwrap()).collect();
        assert_eq!(names, [Va, OpenH264, X264]);
        assert!(list[0].hardware && !list[1].hardware);
        assert!(encoders(|e| e == "x264enc").is_empty(), "no h264parse, no recording");
    }

    #[test]
    fn aac_is_preferred_and_opus_is_the_fallback() {
        assert_eq!(audio_encoder(|e| e == "voaacenc" || e == "opusenc"), Some("voaacenc"));
        assert_eq!(audio_encoder(|e| e == "opusenc"), Some("opusenc"));
        assert_eq!(audio_encoder(|_| false), None);
    }

    #[test]
    fn encoder_settings_use_each_encoders_units() {
        let get = |e: VideoEnc, k: &str| e.props(8_000_000, 60).into_iter().find(|(n, _)| *n == k).map(|(_, v)| v);
        assert_eq!(get(Va, "bitrate").as_deref(), Some("8000"));
        assert_eq!(get(OpenH264, "bitrate").as_deref(), Some("8000000"));
        assert_eq!(get(Nvenc, "gop-size").as_deref(), Some("120"), "keyframe every 2 s");
    }

    #[test]
    fn crop_maps_to_the_stream_and_stays_even() {
        // Same size: plain offsets; odd width rounded down to even.
        assert_eq!(crop((10, 20, 101, 50), (1920, 1080), (1920, 1080)), Some(Crop { left: 10, top: 20, right: 1920 - 10 - 100, bottom: 1080 - 20 - 50 }));
        // Stream at half size (fractional scaling): everything halves.
        let c = crop((100, 100, 800, 600), (1920, 1080), (960, 540)).unwrap();
        assert_eq!((c.left, c.top, 960 - c.left - c.right, 540 - c.top - c.bottom), (50, 50, 400, 300));
        assert_eq!(crop((0, 0, 1920, 1080), (1920, 1080), (3840, 2160)), None, "whole monitor");
        assert_eq!(crop((5, 5, 1, 1), (1920, 1080), (1920, 1080)), None, "too small");
    }

    #[test]
    fn x11_area_records_that_rectangle_at_a_fixed_rate() {
        let (desc, need) = describe(&spec(Src::X11 { x: 1920, y: 0, w: 800, h: 600, cursor: true }, X264));
        assert!(desc.contains("ximagesrc name=src startx=1920 starty=0 endx=2719 endy=599 use-damage=false show-pointer=true"), "{desc}");
        assert!(desc.contains("videoconvert ! videoscale ! video/x-raw,format=I420,width=1920,height=1080 ! videorate name=rate ! video/x-raw,framerate=60/1"), "{desc}");
        assert!(desc.contains("x264enc name=enc ! h264parse"));
        assert!(need.contains(&"ximagesrc") && need.contains(&"videoscale") && !need.contains(&"pulsesrc"));
    }

    #[test]
    fn wayland_whole_screen_stays_on_the_gpu() {
        let (desc, need) = describe(&spec(Src::Portal { fd: 42, node: 7, crop: None }, Va));
        assert!(desc.contains("pipewiresrc name=src fd=42 path=7 do-timestamp=true ! vapostproc ! video/x-raw(memory:VAMemory),format=NV12"), "{desc}");
        assert!(desc.contains("videorate name=rate ! video/x-raw(memory:VAMemory),framerate=60/1"), "{desc}");
        assert!(!desc.contains("videocrop") && !need.contains(&"videocrop"));
        let (desc, _) = describe(&Spec { cfr: false, ..spec(Src::Portal { fd: 1, node: 2, crop: Some(Crop { left: 2, right: 4, top: 6, bottom: 8 }) }, Va) });
        assert!(desc.contains("videocrop left=2 right=4 top=6 bottom=8 ! vapostproc"), "{desc}");
        assert!(!desc.contains("videorate"), "variable frame rate when asked");
    }

    #[test]
    fn audio_gets_the_mix_then_mic_then_pc_sound() {
        let one = Spec { mic: true, ..spec(Src::X11 { x: 0, y: 0, w: 2, h: 2, cursor: false }, X264) };
        let (desc, need) = describe(&one);
        assert!(desc.contains("pulsesrc name=mic ! audioconvert"), "{desc}");
        assert!(!desc.contains("audiomixer") && need.contains(&"avenc_aac"));
        let (desc, need) = describe(&Spec { system_audio: true, ..one });
        let mix = desc.find("audiomixer name=amix").unwrap();
        let mic = desc.find("tmic. ! queue ! avenc_aac").unwrap();
        let sys = desc.find("tsys. ! queue ! avenc_aac").unwrap();
        assert!(mix < mic && mic < sys, "{desc}");
        assert!(desc.contains("pulsesrc name=sys device=@DEFAULT_MONITOR@"));
        assert!(need.contains(&"audiomixer") && need.contains(&"tee"));
    }

    #[test]
    fn missing_elements_name_the_packages() {
        assert_eq!(missing_message(&[]), None);
        let m = missing_message(&["pipewiresrc", "h264parse", "vapostproc"]).unwrap();
        assert!(m.contains("gstreamer1.0-pipewire") && m.contains("gstreamer1.0-plugins-bad"), "{m}");
        assert_eq!(m.matches("plugins-bad").count(), 1, "each package once");
    }
}
