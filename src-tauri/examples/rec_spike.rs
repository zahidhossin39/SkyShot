//! Step 1 spike (throwaway, not shipped): record the primary monitor through
//! Windows.Graphics.Capture -> GPU surface -> Media Foundation hardware encoder -> MP4.
//!
//!   cargo run --release --example rec_spike -- <seconds> <h264|hevc> <mbps> <out.mp4> [fps]
//!
//! Prints frames received and the time spent handing each frame to the encoder.

#[cfg(windows)]
fn main() {
    use std::time::Instant;
    use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
    use windows_capture::encoder::{
        AudioSettingsBuilder, ContainerSettingsBuilder, VideoEncoder, VideoSettingsBuilder, VideoSettingsSubType,
    };
    use windows_capture::frame::Frame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
        SecondaryWindowSettings, Settings,
    };

    struct Flags {
        secs: u64,
        hevc: bool,
        off: bool,
        mbps: u32,
        out: String,
        size: (u32, u32),
        fps: u32,
    }

    struct Rec {
        encoder: Option<VideoEncoder>,
        start: Option<Instant>,
        secs: u64,
        frames: u64,
        send_us: u128,
        max_send_us: u128,
    }

    impl GraphicsCaptureApiHandler for Rec {
        type Flags = Flags;
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            let f = ctx.flags;
            let codec = if f.hevc { VideoSettingsSubType::HEVC } else { VideoSettingsSubType::H264 };
            // "off": capture only, no encoder (splits capture cost from encode cost).
            let encoder = if f.off { None } else { Some(VideoEncoder::new(
                VideoSettingsBuilder::new(f.size.0, f.size.1).sub_type(codec).bitrate(f.mbps * 1_000_000).frame_rate(f.fps),
                AudioSettingsBuilder::default().disabled(true),
                ContainerSettingsBuilder::default(),
                &f.out,
            )?) };
            Ok(Self { encoder, start: None, secs: f.secs, frames: 0, send_us: 0, max_send_us: 0 })
        }

        fn on_frame_arrived(&mut self, frame: &mut Frame, control: InternalCaptureControl) -> Result<(), Self::Error> {
            let start = *self.start.get_or_insert_with(Instant::now);
            let t = Instant::now();
            if let Some(e) = self.encoder.as_mut() {
                e.send_frame(frame)?;
            }
            let us = t.elapsed().as_micros();
            self.send_us += us;
            self.max_send_us = self.max_send_us.max(us);
            self.frames += 1;
            if start.elapsed().as_secs() >= self.secs {
                let wall = start.elapsed().as_secs_f64();
                let t = Instant::now();
                if let Some(e) = self.encoder.take() {
                    e.finish()?;
                }
                println!(
                    "frames {} in {:.1} s = {:.1} fps; send avg {} us, max {} us; finish {} ms",
                    self.frames,
                    wall,
                    self.frames as f64 / wall,
                    self.send_us / self.frames.max(1) as u128,
                    self.max_send_us,
                    t.elapsed().as_millis()
                );
                control.stop();
            }
            Ok(())
        }
    }

    let a: Vec<String> = std::env::args().collect();
    let secs = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let hevc = a.get(2).is_some_and(|s| s == "hevc");
    let off = a.get(2).is_some_and(|s| s == "off");
    let mbps = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(16);
    let out = a.get(4).cloned().unwrap_or_else(|| "spike.mp4".into());
    let fps: u32 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(60);
    let monitor = Monitor::primary().expect("primary monitor");
    let size = (monitor.width().unwrap(), monitor.height().unwrap());
    println!("recording {}x{} for {secs} s, {} {mbps} Mbps -> {out}", size.0, size.1, if hevc { "HEVC" } else { "H.264" });
    let settings = Settings::new(
        monitor,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        // Ask Windows for at most `fps` frames a second.
        MinimumUpdateIntervalSettings::Custom(std::time::Duration::from_micros(1_000_000 / fps as u64 - 500)),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        Flags { secs, hevc, off, mbps, out, size, fps },
    );
    Rec::start(settings).expect("capture failed");
}

#[cfg(not(windows))]
fn main() {}
