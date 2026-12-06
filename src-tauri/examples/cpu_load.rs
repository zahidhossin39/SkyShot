//! Step 1 spike (throwaway): a fixed heavy job on every logical CPU, timed. Stands in for
//! "Claude Code / builds running in the background". Slower = the recorder stole more CPU.
//!
//!   cargo run --release --example cpu_load -- <work units per thread>

fn main() {
    let units: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(400);
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    let t = std::time::Instant::now();
    let handles: Vec<_> = (0..threads)
        .map(|i| {
            std::thread::spawn(move || {
                let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ i as u64;
                for _ in 0..units * 1_000_000 {
                    // xorshift: pure ALU work, no memory traffic, can't be optimised away
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                }
                x
            })
        })
        .collect();
    let sum: u64 = handles.into_iter().map(|h| h.join().unwrap()).fold(0, |a, b| a ^ b);
    println!("{threads} threads, {units} units: {:.2} s (checksum {sum:x})", t.elapsed().as_secs_f64());
}
