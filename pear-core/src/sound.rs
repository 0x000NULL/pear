//! Sound channel status (GBATEK "DS Sound Channels 0..15"). No audio until M6: this only models
//! when a one-shot channel's Start/Busy bit (SOUNDxCNT.31) clears, which games poll to wait for
//! a sound effect or voice to finish.
//!
//! A one-shot sound plays PNT+LEN words: 4 samples per word for PCM8, 2 for PCM16, 8*(N-1) for
//! IMA-ADPCM (the first word is the header). A sample lasts (10000h - SOUNDxTMR) ticks of
//! 33513982 Hz / 2, ie. 2 ARM7 cycles per tick. PNT+LEN below 4 words hangs the channel (busy
//! forever), as do Loop Infinite, Manual and PSG/noise.

/// Per channel: the ARM7 cycle at which a started one-shot channel stops, if it ever does.
#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Sound {
    end: [Option<u64>; 16],
}

impl Sound {
    /// Channel `n` was started (SOUNDxCNT.31 went 0 -> 1) at ARM7 cycle `now`.
    pub fn start(&mut self, n: usize, cnt: u32, tmr: u16, pnt: u16, len: u32, now: u64) {
        self.end[n] = None;
        let repeat = (cnt >> 27) & 3;
        let format = (cnt >> 29) & 3;
        let words = pnt as u64 + (len & 0x3F_FFFF) as u64;
        if repeat != 2 || format == 3 || words < 4 {
            return;
        }
        let samples = match format {
            0 => 4 * words,
            1 => 2 * words,
            _ => 8 * (words - 1),
        };
        let period = 0x1_0000 - tmr as u64;
        self.end[n] = Some(now + samples * period * 2);
    }

    /// Channel `n` was stopped by a write.
    pub fn stop(&mut self, n: usize) {
        self.end[n] = None;
    }

    /// Whether a started channel `n` has played to its end by `now`.
    pub fn finished(&self, n: usize, now: u64) -> bool {
        self.end[n].is_some_and(|e| now >= e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_SHOT: u32 = 2 << 27;

    #[test]
    fn one_shot_pcm8_ends_after_its_samples() {
        let mut s = Sound::default();
        // 4+4 words of PCM8 = 32 samples at timer -100h: 32 * 100h * 2 cycles.
        s.start(0, ONE_SHOT, 0xFF00, 4, 4, 1000);
        assert!(!s.finished(0, 1000 + 32 * 0x100 * 2 - 1));
        assert!(s.finished(0, 1000 + 32 * 0x100 * 2));
    }

    #[test]
    fn formats_count_samples_per_word() {
        let mut s = Sound::default();
        s.start(1, ONE_SHOT | 1 << 29, 0xFFFF, 0, 8, 0); // PCM16: 16 samples
        assert!(s.finished(1, 32) && !s.finished(1, 31));
        s.start(2, ONE_SHOT | 2 << 29, 0xFFFF, 0, 8, 0); // ADPCM: 8*7 samples
        assert!(s.finished(2, 112) && !s.finished(2, 111));
    }

    #[test]
    fn loops_psg_and_short_lengths_never_end() {
        let mut s = Sound::default();
        s.start(0, 1 << 27, 0xFFFF, 4, 4, 0);
        s.start(1, 0, 0xFFFF, 4, 4, 0);
        s.start(8, ONE_SHOT | 3 << 29, 0xFFFF, 4, 4, 0);
        s.start(3, ONE_SHOT, 0xFFFF, 1, 2, 0);
        for n in [0, 1, 8, 3] {
            assert!(!s.finished(n, u64::MAX));
        }
    }
}
