//! Puts audio from several sources on the recording's timeline and mixes it.
//!
//! Each source's packets carry the time they were captured (same clock as the video), so a
//! packet is placed where it belongs: gaps become silence, a late or overlapping packet is
//! trimmed. That keeps every track locked to the video for hours (no drift from counting
//! samples) and survives loopback sending nothing while no app plays sound.

use std::collections::VecDeque;

pub const RATE: u64 = 48_000;
/// Stereo, interleaved f32.
const CH: usize = 2;
/// Packets this close to where they "should" be are appended as is (timing jitter).
const JITTER: i64 = 480; // 10 ms

/// One source's samples not yet handed to the encoder, starting at timeline frame `start`.
#[derive(Debug, Default)]
pub struct Lane {
    start: u64,
    pending: VecDeque<f32>,
}

impl Lane {
    /// Timeline frame just after the last sample held.
    pub fn end(&self) -> u64 {
        self.start + (self.pending.len() / CH) as u64
    }

    fn pad(&mut self, frames: u64) {
        self.pending.extend(std::iter::repeat_n(0.0, frames as usize * CH));
    }

    /// Places a packet captured at timeline frame `at` (negative = before the recording).
    pub fn place(&mut self, at: i64, data: &[f32]) {
        let end = self.end() as i64;
        let at = if (at - end).abs() <= JITTER { end } else { at };
        if at > end {
            self.pad((at - end) as u64);
        }
        // Anything before what we already hold is dropped (it overlaps or was already emitted).
        let skip = ((end - at).max(0) as usize * CH).min(data.len());
        self.pending.extend(&data[skip..]);
    }

    /// Silence up to `frame` (a source that sends nothing, e.g. loopback with no sound playing).
    pub fn fill_to(&mut self, frame: u64) {
        let end = self.end();
        if frame > end {
            self.pad(frame - end);
        }
    }
}

/// A run of audio ready to encode: one interleaved stereo buffer per output track.
#[derive(Debug, PartialEq)]
pub struct Block {
    pub start: u64,
    pub frames: usize,
    pub tracks: Vec<Vec<f32>>,
}

/// Lanes in, tracks out. One source: one track. Several: the mix first, then each source on
/// its own track (so an editor can rebalance the mic against PC sound).
#[derive(Debug)]
pub struct Mixer {
    pub lanes: Vec<Lane>,
}

impl Mixer {
    pub fn new(sources: usize) -> Self {
        Self { lanes: (0..sources).map(|_| Lane::default()).collect() }
    }

    pub fn tracks(sources: usize) -> usize {
        if sources > 1 { sources + 1 } else { sources }
    }

    /// Everything every lane has up to the same frame.
    pub fn take(&mut self) -> Option<Block> {
        let start = self.lanes.first()?.start;
        let frames = self.lanes.iter().map(|l| l.end() - l.start).min()? as usize;
        if frames == 0 {
            return None;
        }
        let parts: Vec<Vec<f32>> = self
            .lanes
            .iter_mut()
            .map(|l| {
                l.start += frames as u64;
                l.pending.drain(..frames * CH).collect()
            })
            .collect();
        let tracks = if parts.len() > 1 {
            let mix = (0..frames * CH).map(|i| parts.iter().map(|p| p[i]).sum::<f32>().clamp(-1.0, 1.0)).collect();
            std::iter::once(mix).chain(parts).collect()
        } else {
            parts
        };
        Some(Block { start, frames, tracks })
    }
}

/// f32 samples to the 16-bit PCM the AAC encoder takes.
pub fn to_pcm16(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, v: f32) -> Vec<f32> {
        vec![v; frames * CH]
    }

    #[test]
    fn packets_land_where_they_were_captured() {
        let mut l = Lane::default();
        l.place(0, &tone(100, 0.5));
        l.place(1100, &tone(100, 0.5)); // 1000-frame gap (~21 ms): silence
        assert_eq!(l.end(), 1200);
        assert_eq!(l.pending[100 * CH], 0.0);
        l.place(1250, &tone(10, 0.5)); // within jitter: appended right after
        assert_eq!(l.end(), 1210);
        l.place(600, &tone(1000, 0.25)); // overlaps up to 1210: only the new tail is kept
        assert_eq!(l.end(), 1600);
        assert_eq!(*l.pending.back().unwrap(), 0.25);
        l.place(-5000, &tone(100, 1.0)); // before the recording started: dropped
        assert_eq!(l.end(), 1600);
    }

    #[test]
    fn silent_sources_are_filled_and_mixed_on_three_tracks() {
        let mut m = Mixer::new(2);
        m.lanes[0].place(0, &tone(480, 0.5)); // PC sound
        assert_eq!(m.take(), None, "mic has nothing yet");
        m.lanes[1].fill_to(480); // mic silent
        let b = m.take().unwrap();
        assert_eq!((b.start, b.frames, b.tracks.len()), (0, 480, 3));
        assert_eq!((b.tracks[0][0], b.tracks[1][0], b.tracks[2][0]), (0.5, 0.5, 0.0));
        m.lanes[0].place(480, &tone(10, 0.8));
        m.lanes[1].place(480, &tone(10, 0.8));
        assert_eq!(m.take().unwrap().tracks[0][0], 1.0, "the mix is clipped, not wrapped");
        assert_eq!(Mixer::tracks(1), 1);
        assert_eq!(Mixer::tracks(2), 3);
    }

    #[test]
    fn pcm16_conversion_clamps() {
        assert_eq!(to_pcm16(&[0.0, 1.0, -1.0, 2.0]), [0, 0, 0xff, 0x7f, 0x01, 0x80, 0xff, 0x7f]);
    }
}
