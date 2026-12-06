//! Recording spike (throwaway): capture-only cost of DXGI Desktop Duplication (what OBS's
//! display capture uses), to compare with Windows.Graphics.Capture in rec_spike's "off" mode.
//! Frames stay on the GPU: each one is acquired and released, nothing is copied.
//!
//!   cargo run --release --example dxgi_spike -- <seconds> [fps]

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};
    use windows_capture::dxgi_duplication_api::{DxgiDuplicationApi, DxgiDuplicationFormat};
    use windows_capture::monitor::Monitor;

    let a: Vec<String> = std::env::args().collect();
    let secs: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let fps: u64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut dup = DxgiDuplicationApi::new_options(Monitor::primary().unwrap(), &[DxgiDuplicationFormat::Bgra8]).unwrap();
    let tick = Duration::from_micros(1_000_000 / fps);
    let start = Instant::now();
    let (mut frames, mut timeouts) = (0u64, 0u64);
    let mut next = start;
    while start.elapsed().as_secs() < secs {
        match dup.acquire_next_frame(tick.as_millis() as u32) {
            Ok(_frame) => frames += 1, // dropped here = released back to Windows
            Err(_) => timeouts += 1,   // nothing changed on screen within one tick
        }
        // Pace to `fps`: Windows would otherwise hand over every refresh.
        next += tick;
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    let wall = start.elapsed().as_secs_f64();
    println!("dxgi: {frames} frames ({timeouts} timeouts) in {wall:.1} s = {:.1} fps", frames as f64 / wall);
}

#[cfg(not(windows))]
fn main() {}
