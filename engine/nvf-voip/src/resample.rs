//! A device's samples to mono at [`crate::RATE`]: channels averaged, the rate changed by
//! linear interpolation [design: speech is band-limited by the encoder's own filters; a
//! microphone's 44.1 or 48 kHz needs no better for voice].

/// Interleaved `channels` to mono, by averaging.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    let c = channels.max(1);
    interleaved.chunks_exact(c).map(|f| f.iter().sum::<f32>() / c as f32).collect()
}

/// A running rate change from `from` Hz to `to` Hz, across calls.
pub struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler { step: f64::from(from.max(1)) / f64::from(to.max(1)), pos: 0.0, last: 0.0 }
    }

    /// The samples of `input` at the new rate, continuing from the last call.
    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if (self.step - 1.0).abs() < f64::EPSILON {
            return input.to_vec();
        }
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 2);
        // Position counted from the sample before `input` (the last one kept).
        while self.pos < input.len() as f64 {
            let i = self.pos.floor() as usize;
            let frac = (self.pos - i as f64) as f32;
            let a = if i == 0 { self.last } else { input[i - 1] };
            let b = input[i];
            out.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        self.pos -= input.len() as f64;
        if let Some(&l) = input.last() {
            self.last = l;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_change_with_the_right_count_and_shape() {
        let mut r = Resampler::new(44_100, 48_000);
        let input: Vec<f32> = (0..44_100).map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin()).collect();
        let mut out = Vec::new();
        for c in input.chunks(441) {
            out.extend(r.push(c));
        }
        assert!((out.len() as i64 - 48_000).abs() <= 2, "{}", out.len());
        // Still a 440 Hz sine: compare with the ideal one.
        let err: f32 = out.iter().enumerate().skip(10).take(4000).map(|(i, s)| (s - (2.0 * std::f32::consts::PI * 440.0 * (i as f32 - 1.0) / 48_000.0).sin()).abs()).fold(0.0, f32::max);
        assert!(err < 0.05, "{err}");
        assert_eq!(downmix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(Resampler::new(48_000, 48_000).push(&[1.0, 2.0]), vec![1.0, 2.0]);
    }
}
