//! Drives the recorder engine (src/recorder) from the command line.
//!   rec_engine probe
//!   rec_engine recover <name.part.mp4>   (what a killed recording left)
//!   rec_engine <secs> <out.mp4> [key=value ...]
//! keys: quality=low|standard|high|max  fps=N  codec=h264|hevc|av1  maxh=N  area=x,y,w,h
//!       vfr=1  cpu=1 (only software encoders)  pause=a-b (seconds)  cursor=0 (leave it out)
//!       window=<hwnd> (record one window)  mic=1  sound=1 (PC sound)

#[cfg(windows)]
fn main() -> Result<(), String> {
    use screenshot_app_lib::recorder::*;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut caps = probe()?;
    if args.first().map(String::as_str) == Some("recover") {
        let out = recover(std::path::Path::new(&args[1]))?;
        println!("recovered: {}", out.display());
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("probe") || args.is_empty() {
        for e in &caps.encoders {
            println!("{:<5} {:<4?} max {}x{}  {}", if e.hardware { "GPU" } else { "CPU" }, e.codec, e.max_width, e.max_height, e.name);
        }
        for m in &caps.monitors {
            println!("monitor {}x{} @ {} Hz", m.width, m.height, m.refresh_hz);
        }
        return Ok(());
    }
    let secs: f64 = args[0].parse().map_err(|_| "secs")?;
    let out = std::path::absolute(&args[1]).map_err(|e| e.to_string())?;
    let kv = |k: &str| args[2..].iter().find_map(|a| a.strip_prefix(&format!("{k}=")).map(str::to_string));
    if kv("cpu").is_some() {
        caps.encoders.retain(|e| !e.hardware);
    }
    let mon = *caps.monitors.first().ok_or("no monitor")?;
    let area = kv("area").map(|s| {
        let v: Vec<u32> = s.split(',').map(|n| n.parse().unwrap()).collect();
        (v[0], v[1], v[2], v[3])
    });
    let window = kv("window").map(|v| v.parse::<isize>().unwrap());
    let (w, h) = match window {
        Some(hwnd) => window_size(hwnd)?,
        None => area.map_or((mon.width, mon.height), |a| (a.2, a.3)),
    };
    let req = Request {
        width: w,
        height: h,
        refresh_hz: mon.refresh_hz,
        fps: kv("fps").map(|v| v.parse().unwrap()),
        quality: match kv("quality").as_deref() {
            Some("low") => Quality::Low,
            Some("high") => Quality::High,
            Some("max") => Quality::Max,
            _ => Quality::Standard,
        },
        codec: kv("codec").map(|c| match c.as_str() {
            "hevc" => Codec::Hevc,
            "av1" => Codec::Av1,
            _ => Codec::H264,
        }),
        max_height: kv("maxh").map(|v| v.parse().unwrap()),
    };
    let plan = plan(&caps, &req)?;
    println!("plan: {} {}x{} {} fps {:.1} Mbps ({})", if plan.encoder.hardware { "GPU" } else { "CPU" }, plan.width, plan.height, plan.fps, plan.bitrate as f64 / 1e6, plan.encoder.name);
    // Primary monitor is at (0,0) in desktop coordinates.
    let source = window.map_or(Source::Screen { origin: (0, 0), area }, Source::Window);
    let rec = Recording::start(
        Target { source, cursor: kv("cursor").as_deref() != Some("0") },
        plan,
        Options {
            skip_still: kv("vfr").is_some(),
            mic: kv("mic").is_some(),
            system_audio: kv("sound").is_some(),
            mic_device: kv("mic_device"),
            voice_clarity: kv("clarity").as_deref() != Some("0"),
        },
        &out,
    )?;
    let start = std::time::Instant::now();
    let pause = kv("pause").map(|p| {
        let (a, b) = p.split_once('-').unwrap();
        (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap())
    });
    while start.elapsed().as_secs_f64() < secs {
        let t = start.elapsed().as_secs_f64();
        rec.set_paused(pause.is_some_and(|(a, b)| t >= a && t < b));
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let s = rec.stop()?;
    println!("done: {} fresh, {} repeated, {:.1} s, recovered {}", s.fresh, s.repeated, s.seconds, s.recovered);
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
