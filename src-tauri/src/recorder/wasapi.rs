//! Audio capture through WASAPI: PC sound (loopback of the default output) and the default
//! microphone, both converted by Windows to 48 kHz stereo f32.

use super::mix::RATE;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Result;

pub struct Source {
    mic: bool,
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

impl Source {
    /// The default microphone, or (mic = false) whatever plays through the default speakers.
    pub fn open(mic: bool) -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                nChannels: 2,
                nSamplesPerSec: RATE as u32,
                nAvgBytesPerSec: RATE as u32 * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // Windows converts whatever the device runs at (44.1 kHz, mono mic, 5.1...) to ours.
            let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if !mic {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000 /* 200 ms buffer */, 0, &format, None)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Self { mic, client, capture })
        }
    }

    /// Reopens on the current default device (after it was unplugged or switched).
    pub fn reopen(&mut self) -> Result<()> {
        *self = Self::open(self.mic)?;
        Ok(())
    }

    /// Hands every waiting packet to `f(captured_at, samples)`; captured_at is in 100 ns units
    /// of the performance counter (the clock video frames use too).
    pub fn read(&self, f: &mut dyn FnMut(u64, &[f32])) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                let n = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    // Must not read the buffer: it's "silence", whatever it holds.
                    f(qpc, &vec![0.0; n]);
                } else {
                    f(qpc, std::slice::from_raw_parts(data as *const f32, n));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
            Ok(())
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}
