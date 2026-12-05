//! A voice through a radio: the telephone band (300 Hz to 3.2 kHz), a little drive and a
//! faint hiss. Standard second-order filters (the audio-EQ cookbook's band edges).

use crate::RATE;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    /// A high-pass (`high`) or low-pass at `freq` Hz, Q 0.707.
    fn new(freq: f32, high: bool) -> Biquad {
        let w = 2.0 * std::f32::consts::PI * freq / RATE as f32;
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2));
        let a0 = 1.0 + alpha;
        let b = if high { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] } else { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] };
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], x: [0.0; 2], y: [0.0; 2] }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

pub(crate) struct Radio {
    low_cut: Biquad,
    high_cut: Biquad,
    noise: u32,
}

impl Radio {
    pub(crate) fn new(seed: u16) -> Radio {
        Radio { low_cut: Biquad::new(300.0, true), high_cut: Biquad::new(3200.0, false), noise: 0x9E37_79B9 ^ u32::from(seed) }
    }

    pub(crate) fn process(&mut self, x: f32) -> f32 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        let hiss = (self.noise as f32 / u32::MAX as f32 - 0.5) * 0.004;
        let band = self.high_cut.run(self.low_cut.run(x));
        // Driven a little, then soft-limited, as a small speaker does.
        let driven = (band * 2.2).tanh() / 2.2f32.tanh();
        driven * 0.8 + hiss
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_rms(freq: f32) -> f32 {
        let mut r = Radio::new(0);
        let n = RATE as usize / 4;
        let out: Vec<f32> = (0..n).map(|i| r.process((2.0 * std::f32::consts::PI * freq * i as f32 / RATE as f32).sin() * 0.3)).collect();
        (out[n / 2..].iter().map(|x| x * x).sum::<f32>() / (n / 2) as f32).sqrt()
    }

    #[test]
    fn the_band_passes_speech_and_cuts_rumble_and_air() {
        let (rumble, speech, air) = (tone_rms(60.0), tone_rms(1000.0), tone_rms(12_000.0));
        assert!(speech > 0.2, "{speech}");
        assert!(rumble < speech * 0.15, "{rumble} vs {speech}");
        assert!(air < speech * 0.1, "{air} vs {speech}");
    }
}
