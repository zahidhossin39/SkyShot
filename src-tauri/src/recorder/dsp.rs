//! Zero-latency microphone voice DSP and level metering (pure Rust, runs on all OSes).
//!
//! When Voice Clarity is enabled on a microphone stream:
//! 1. 85 Hz 2nd-order Butterworth high-pass filter removes desk bumps, AC hum, and laptop fan rumble.
//! 2. Speech-gated gentle auto-leveler lifts normal speech cleanly toward -14..-9 dBFS without
//!    pumping quiet room noise between sentences.
//! 3. Peak-coupled soft limiter with a strict -1.0 dBFS ceiling prevents any sudden clap or laugh
//!    from clipping.

use super::mix::RATE;
use serde::Serialize;

/// Strict output ceiling: -1.0 dBFS = 10^(-1/20) ≈ 0.89125.
pub const LIMITER_CEILING: f32 = 0.891_250_9;
/// Soft-knee onset: -2.5 dBFS ≈ 0.74989.
const SOFT_KNEE: f32 = 0.749_894_2;
/// Floor for dB meter readouts.
pub const METER_FLOOR_DB: f32 = -60.0;

/// Live input level snapshot sent to the Settings Recording tab.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicLevel {
    pub rms_db: f32,
    pub peak_db: f32,
    pub clipping: bool,
}

/// 2nd-order Butterworth high-pass biquad (Direct Form II Transposed, f64 state for precision
/// at low cutoff / sample-rate ratios like 85 Hz / 48 kHz).
#[derive(Clone, Debug)]
struct BiquadHpf {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl BiquadHpf {
    fn new(cutoff_hz: f64, sample_rate: f64) -> Self {
        let w0 = std::f64::consts::TAU * cutoff_hz / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        // Butterworth Q = 1 / sqrt(2): maximally flat passband, -3 dB at cutoff.
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let alpha = sin_w0 / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w0) * 0.5) / a0,
            b1: -(1.0 + cos_w0) / a0,
            b2: ((1.0 + cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[inline]
    fn process_sample(&mut self, ch: usize, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y as f32
    }
}

/// Zero-latency Voice Clarity processor for interleaved stereo f32 at 48 kHz.
#[derive(Clone, Debug)]
pub struct VoiceClarity {
    hpf: BiquadHpf,
    /// Running mean-square envelope of speech energy.
    rms_sq: f32,
    /// Smoothed auto-leveler gain (linear).
    gain: f32,
    /// Smoothed peak-limiter gain reduction (linear, <= 1.0).
    lim_gain: f32,
    rms_alpha: f32,
    gain_attack: f32,
    gain_release: f32,
    gain_idle_relax: f32,
    lim_release: f32,
}

impl Default for VoiceClarity {
    fn default() -> Self {
        Self::new(RATE as f64)
    }
}

impl VoiceClarity {
    pub fn new(sample_rate: f64) -> Self {
        let coeff = |ms: f64| 1.0 - (-1.0 / (sample_rate * (ms / 1000.0))).exp() as f32;
        Self {
            hpf: BiquadHpf::new(85.0, sample_rate),
            rms_sq: 0.0,
            gain: 1.0,
            lim_gain: 1.0,
            rms_alpha: coeff(120.0),       // ~120 ms speech energy tracker
            gain_attack: coeff(20.0),      // fast pull-down when voice gets louder
            gain_release: coeff(350.0),    // smooth boost for quiet speech
            gain_idle_relax: coeff(1800.0), // slowly drift toward unity in silence (no noise pumping)
            lim_release: coeff(60.0),      // quick transparent limiter recovery
        }
    }

    /// Process an interleaved stereo f32 buffer `[L0, R0, L1, R1, ...]` in place.
    pub fn process_stereo(&mut self, samples: &mut [f32]) {
        // Target speech RMS: -14 dBFS ≈ 0.1995 (normal conversational speech peaks land ~-9 dBFS).
        const TARGET_RMS: f32 = 0.20;
        // Speech activity threshold: -42 dBFS ≈ 0.00794. Below this, don't boost room hiss.
        const SPEECH_GATE_RMS: f32 = 0.007_943;
        const MIN_GAIN: f32 = 0.5;  // -6 dB max cut from leveler
        const MAX_GAIN: f32 = 6.3;  // +16 dB max boost for quiet laptop/headset mics
        const HEADROOM: f32 = LIMITER_CEILING - SOFT_KNEE;

        for frame in samples.as_chunks_mut::<2>().0 {
            // Guard against non-finite driver glitch samples (NaN/Inf) so one bad sample can
            // never permanently poison the biquad filter or RMS envelope.
            let l_in = if frame[0].is_finite() { frame[0] } else { 0.0 };
            let r_in = if frame[1].is_finite() { frame[1] } else { 0.0 };
            let l = self.hpf.process_sample(0, l_in);
            let r = self.hpf.process_sample(1, r_in);

            // Update speech RMS envelope using stereo energy.
            let sq = 0.5 * (l * l + r * r);
            self.rms_sq += self.rms_alpha * (sq - self.rms_sq);
            let rms = self.rms_sq.sqrt();

            // Speech-gated leveler: boost only when real voice is present.
            if rms > SPEECH_GATE_RMS {
                let desired = (TARGET_RMS / rms).clamp(MIN_GAIN, MAX_GAIN);
                let rate = if desired < self.gain { self.gain_attack } else { self.gain_release };
                self.gain += rate * (desired - self.gain);
            } else {
                // Gently relax back toward unity in long silence so room floor never pumps up.
                self.gain += self.gain_idle_relax * (1.0 - self.gain);
            }

            let gl = l * self.gain;
            let gr = r * self.gain;

            // Stereo-linked peak limiter (instant attack, smooth 60 ms release).
            let peak = gl.abs().max(gr.abs());
            let target_lim = if peak > SOFT_KNEE { (SOFT_KNEE / peak).min(1.0) } else { 1.0 };
            if target_lim < self.lim_gain {
                self.lim_gain = target_lim;
            } else {
                self.lim_gain += self.lim_release * (target_lim - self.lim_gain);
            }

            // Apply limiter gain + smooth hyperbolic-tangent safety ceiling at -1.0 dBFS.
            frame[0] = soft_ceiling(gl * self.lim_gain, SOFT_KNEE, HEADROOM);
            frame[1] = soft_ceiling(gr * self.lim_gain, SOFT_KNEE, HEADROOM);
        }
    }
}

#[inline]
fn soft_ceiling(x: f32, knee: f32, headroom: f32) -> f32 {
    let ax = x.abs();
    if ax <= knee {
        x
    } else {
        let limited = knee + headroom * ((ax - knee) / headroom).tanh();
        limited.copysign(x)
    }
}

/// Ensures mono-wired mics never end up left-channel-only (or right-channel-only):
/// - If a 2-channel mic packet has active signal on one side (`> 1e-4`) and strict digital
///   silence (`< 1e-6`) on the other side (e.g. a 2-in USB interface with one XLR mic),
///   mirrors the active side onto both L and R for balanced center sound.
/// - True stereo mics (room floor > -120 dB on both sides) pass through untouched.
pub fn ensure_balanced_stereo(samples: &mut [f32]) {
    let (mut peak_l, mut peak_r) = (0.0f32, 0.0f32);
    for frame in samples.as_chunks::<2>().0 {
        peak_l = peak_l.max(frame[0].abs());
        peak_r = peak_r.max(frame[1].abs());
    }
    if peak_l > 1e-4 && peak_r < 1e-6 {
        for frame in samples.as_chunks_mut::<2>().0 {
            frame[1] = frame[0];
        }
    } else if peak_r > 1e-4 && peak_l < 1e-6 {
        for frame in samples.as_chunks_mut::<2>().0 {
            frame[0] = frame[1];
        }
    }
}

/// Expands mono f32 samples into balanced interleaved stereo `[s, s, ...]`.
pub fn mono_to_stereo(mono: &[f32], out: &mut Vec<f32>) {
    out.clear();
    out.reserve(mono.len() * 2);
    for &s in mono {
        out.push(s);
        out.push(s);
    }
}

/// Computes RMS and peak dBFS for an interleaved stereo buffer.
pub fn measure_level(samples: &[f32]) -> MicLevel {
    if samples.is_empty() {
        return MicLevel { rms_db: METER_FLOOR_DB, peak_db: METER_FLOOR_DB, clipping: false };
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    for &s in samples {
        if !s.is_finite() {
            continue;
        }
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        sum_sq += (s as f64) * (s as f64);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    let to_db = |v: f32| {
        if v <= 1e-6 {
            METER_FLOOR_DB
        } else {
            (20.0 * v.log10()).clamp(METER_FLOOR_DB, 0.0)
        }
    };
    let peak_db = to_db(peak);
    MicLevel {
        rms_db: to_db(rms),
        peak_db,
        clipping: peak_db >= -1.2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_stereo(freq_hz: f64, amp: f32, seconds: f64) -> Vec<f32> {
        let frames = (RATE as f64 * seconds) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = ((i as f64 * freq_hz * std::f64::consts::TAU / RATE as f64).sin() as f32) * amp;
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn butterworth_85hz_hpf_cuts_rumble_and_keeps_voice() {
        let mut hpf = BiquadHpf::new(85.0, RATE as f64);
        let gain_db = |freq: f64| {
            let mut f = BiquadHpf::new(85.0, RATE as f64);
            let mut buf = sine_stereo(freq, 0.5, 0.5);
            for frame in buf.as_chunks_mut::<2>().0 {
                frame[0] = f.process_sample(0, frame[0]);
                frame[1] = f.process_sample(1, frame[1]);
            }
            // Measure steady-state second half.
            let tail = &buf[buf.len() / 2..];
            let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            20.0 * (peak / 0.5).log10()
        };
        let _ = hpf.process_sample(0, 0.0);
        let db_20 = gain_db(20.0);
        let db_85 = gain_db(85.0);
        let db_1k = gain_db(1000.0);
        assert!(db_20 < -22.0, "20 Hz rumble should be heavily attenuated, got {db_20:.1} dB");
        assert!((db_85 - (-3.01)).abs() < 0.4, "85 Hz Butterworth cutoff should be -3 dB, got {db_85:.2} dB");
        assert!(db_1k.abs() < 0.15, "1 kHz voice band should be unity, got {db_1k:.2} dB");
    }

    #[test]
    fn voice_clarity_boosts_quiet_speech_without_pumping_noise_or_clipping() {
        let mut dsp = VoiceClarity::default();
        // 1. Quiet speech (-26 dBFS peak = 0.05) should lift into the -14..-9 dBFS zone.
        let mut quiet = sine_stereo(350.0, 0.05, 1.5);
        dsp.process_stereo(&mut quiet);
        let lvl = measure_level(&quiet[quiet.len() * 3 / 4..]);
        assert!(lvl.rms_db >= -16.0 && lvl.rms_db <= -10.0, "quiet speech RMS should sit near -14 dBFS, got {:.1} dB", lvl.rms_db);
        assert!(lvl.peak_db >= -13.0 && lvl.peak_db <= -6.0, "quiet speech peak should sit near -11 dBFS, got {:.1} dB", lvl.peak_db);

        // 2. Very quiet room noise (-55 dBFS) on a fresh chain must NOT be boosted.
        let mut dsp_noise = VoiceClarity::default();
        let mut noise = sine_stereo(500.0, 0.0018, 1.0);
        dsp_noise.process_stereo(&mut noise);
        let noise_lvl = measure_level(&noise[noise.len() / 2..]);
        assert!(noise_lvl.peak_db < -50.0, "room noise should stay quiet, got {:.1} dB", noise_lvl.peak_db);

        // 3. Sudden loud shout / clap (1.8 linear) must never exceed -1.0 dBFS ceiling.
        let mut shout = sine_stereo(440.0, 1.8, 0.25);
        dsp.process_stereo(&mut shout);
        let max_sample = shout.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(max_sample.is_finite() && max_sample <= LIMITER_CEILING + 1e-4, "limiter ceiling violated: {max_sample}");
    }

    #[test]
    fn mono_and_one_sided_mic_buffers_center_cleanly() {
        let mut stereo = Vec::new();
        mono_to_stereo(&[0.25, -0.5], &mut stereo);
        assert_eq!(stereo, vec![0.25, 0.25, -0.5, -0.5]);

        let mut left_only = vec![0.4, 0.0, -0.3, 0.0];
        ensure_balanced_stereo(&mut left_only);
        assert_eq!(left_only, vec![0.4, 0.4, -0.3, -0.3]);

        let mut real_stereo = vec![0.4, 0.1, -0.3, -0.2];
        ensure_balanced_stereo(&mut real_stereo);
        assert_eq!(real_stereo, vec![0.4, 0.1, -0.3, -0.2], "true stereo stays untouched");
    }

    #[test]
    fn level_meter_reports_expected_dbfs() {
        let silent = measure_level(&[0.0; 128]);
        assert_eq!(silent.rms_db, METER_FLOOR_DB);
        assert!(!silent.clipping);

        let tone = sine_stereo(1000.0, 0.25, 0.05); // -12.04 dB peak, -15.05 dB RMS
        let lvl = measure_level(&tone);
        assert!((lvl.peak_db - (-12.04)).abs() < 0.2, "got {}", lvl.peak_db);
        assert!((lvl.rms_db - (-15.05)).abs() < 0.2, "got {}", lvl.rms_db);
        assert!(!lvl.clipping);

        let hot = sine_stereo(1000.0, 0.95, 0.05);
        assert!(measure_level(&hot).clipping);
    }

    #[test]
    fn voice_clarity_recovers_from_nan_and_inf_samples() {
        let mut dsp = VoiceClarity::default();
        let mut glitch = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.1];
        dsp.process_stereo(&mut glitch);
        assert!(glitch.iter().all(|s| s.is_finite()), "glitch output must be finite: {glitch:?}");

        let mut speech = sine_stereo(440.0, 0.2, 0.2);
        dsp.process_stereo(&mut speech);
        assert!(speech.iter().all(|s| s.is_finite()), "subsequent speech must stay finite");
        let lvl = measure_level(&speech[speech.len() / 2..]);
        assert!(lvl.rms_db > -25.0, "speech should still come through cleanly after a NaN glitch, got {:.1} dB", lvl.rms_db);
    }
}
