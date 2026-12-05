//! One speaker's frames in arrival order out, in their own order, at the audio thread's
//! pace: a short wait before a talk starts (so a late frame is not a gap), lost frames
//! rebuilt from the next frame's copy or concealed, late ones dropped, and a talk that
//! runs too far behind caught up.

use crate::FRAME;
use opus_pure::OpusDecoder;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Frames waited for before a talk starts playing: 60 ms [design: covers the usual spread
/// of arrival times on a home connection without a delay a listener notices].
pub const START_FRAMES: usize = 3;
/// A shorter talk starts anyway once its newest frame is this old.
pub const START_WAIT: Duration = Duration::from_millis(60);
/// More than this many frames waiting (the sender's clock runs fast, or a burst came
/// after a stall): skip to [`START_FRAMES`] behind the newest.
pub const MAX_LAG: usize = 10;
/// Frames concealed in a row with nothing waiting before the talk counts as over.
pub const END_MISSES: u32 = 3;

pub struct Jitter {
    dec: OpusDecoder,
    /// Frames waiting, by their number unwrapped past 65535.
    queue: BTreeMap<u64, Vec<u8>>,
    /// The newest number heard, unwrapped.
    top: Option<u64>,
    /// The next number to play; None between talks.
    next: Option<u64>,
    misses: u32,
    last_push: Option<Instant>,
    pcm: Vec<f32>,
}

impl Jitter {
    pub fn new() -> Result<Jitter, String> {
        Ok(Jitter { dec: OpusDecoder::new(crate::RATE as i32, 1).map_err(|e| e.to_string())?, queue: BTreeMap::new(), top: None, next: None, misses: 0, last_push: None, pcm: vec![0.0; FRAME] })
    }

    /// The 16-bit number as the nearest unwrapped one to the newest heard.
    fn unwrap(&mut self, seq: u16) -> u64 {
        let Some(top) = self.top else {
            // Room below for frames that come out of order at the start.
            let u = (1u64 << 20) + u64::from(seq);
            self.top = Some(u);
            return u;
        };
        let base = top & !0xFFFF;
        let candidates = [base.wrapping_sub(0x1_0000), base, base + 0x1_0000].map(|b| b + u64::from(seq));
        let u = candidates.into_iter().min_by_key(|c| c.abs_diff(top)).unwrap_or(top);
        if u > top {
            self.top = Some(u);
        }
        u
    }

    pub fn push(&mut self, seq: u16, frame: &[u8], now: Instant) {
        let u = self.unwrap(seq);
        if self.next.is_some_and(|n| u < n) {
            return;
        }
        self.queue.insert(u, frame.to_vec());
        self.last_push = Some(now);
        while self.queue.len() > MAX_LAG * 4 {
            self.queue.pop_first();
        }
    }

    /// Frames waiting.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// The next 20 ms of this speaker, or None when it is not talking.
    pub fn pull(&mut self, now: Instant) -> Option<&[f32]> {
        if self.next.is_none() {
            let ready = self.queue.len() >= START_FRAMES || (!self.queue.is_empty() && self.last_push.is_some_and(|t| now.saturating_duration_since(t) >= START_WAIT));
            if !ready {
                return None;
            }
            self.next = self.queue.keys().next().copied();
            self.misses = 0;
        }
        if self.queue.len() > MAX_LAG {
            if let Some(&newest) = self.queue.keys().next_back() {
                let keep_from = newest + 1 - START_FRAMES as u64;
                self.queue.retain(|k, _| *k >= keep_from);
                self.next = Some(keep_from);
            }
        }
        let n = self.next?;
        let ok = if let Some(frame) = self.queue.remove(&n) {
            self.misses = 0;
            self.dec.decode(&frame, FRAME, &mut self.pcm).is_ok()
        } else if let Some(after) = self.queue.get(&(n + 1)) {
            // Lost, and the next is here: its copy of this one.
            self.misses = 0;
            self.dec.decode_fec(after, FRAME, &mut self.pcm).is_ok()
        } else {
            if self.queue.is_empty() {
                self.misses += 1;
                if self.misses > END_MISSES {
                    self.next = None;
                    self.misses = 0;
                    return None;
                }
            }
            self.dec.decode(&[], FRAME, &mut self.pcm).is_ok()
        };
        if !ok {
            self.pcm.iter_mut().for_each(|s| *s = 0.0);
        }
        self.next = Some(n + 1);
        Some(&self.pcm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Encoder;

    fn frames(n: usize) -> Vec<(u16, Vec<u8>)> {
        let mut e = Encoder::new().unwrap();
        e.push(&crate::tests::speech(FRAME * n))
    }

    fn energy(s: &[f32]) -> f32 {
        s.iter().map(|x| x * x).sum()
    }

    #[test]
    fn a_talk_waits_for_three_frames_then_plays_in_order_then_ends() {
        let f = frames(8);
        let mut j = Jitter::new().unwrap();
        let t = Instant::now();
        // Out of order.
        for i in [1, 0] {
            j.push(f[i].0, &f[i].1, t);
        }
        assert!(j.pull(t).is_none(), "two frames: still waiting");
        for (s, p) in &f[2..] {
            j.push(*s, p, t);
        }
        for _ in 0..8 {
            assert!(j.pull(t).is_some());
        }
        assert_eq!(j.waiting(), 0);
        // Concealed for a while, then over.
        for _ in 0..END_MISSES {
            assert!(j.pull(t).is_some());
        }
        assert!(j.pull(t).is_none());
        // While a talk plays, a frame from before the one last played is dropped.
        let g = frames(12);
        let mut j = Jitter::new().unwrap();
        for (s, p) in &g[..6] {
            j.push(*s, p, t);
        }
        j.pull(t);
        j.pull(t);
        j.push(g[0].0, &g[0].1, t);
        assert_eq!(j.waiting(), 4);
    }

    #[test]
    fn a_short_talk_starts_after_the_wait() {
        let f = frames(1);
        let mut j = Jitter::new().unwrap();
        let t = Instant::now();
        j.push(f[0].0, &f[0].1, t);
        assert!(j.pull(t + Duration::from_millis(10)).is_none());
        assert!(j.pull(t + START_WAIT).is_some());
    }

    #[test]
    fn a_lost_frame_is_rebuilt_and_numbers_wrap() {
        let mut e = Encoder::new().unwrap();
        // Numbers that cross 65535.
        let pcm = crate::tests::speech(FRAME * 12);
        e.seq = 65_530;
        let f = e.push(&pcm[..FRAME * 12]);
        assert!(f.iter().any(|(s, _)| *s < 10) && f.iter().any(|(s, _)| *s > 65_000));
        let mut j = Jitter::new().unwrap();
        let t = Instant::now();
        // As they come on the wire: a frame, then 20 ms played; the sixth is lost.
        let mut out = Vec::new();
        for (i, (s, p)) in f.iter().enumerate() {
            if i != 5 {
                j.push(*s, p, t);
            }
            if i >= START_FRAMES - 1 {
                out.push(energy(j.pull(t).expect("plays through the loss and the wrap")));
            }
        }
        assert_eq!(out.len(), f.len() - (START_FRAMES - 1));
        assert!(out[5] > 0.0, "the lost frame was rebuilt, not silent");
    }

    #[test]
    fn a_talk_too_far_behind_catches_up() {
        let f = frames(30);
        let mut j = Jitter::new().unwrap();
        let t = Instant::now();
        for (s, p) in &f {
            j.push(*s, p, t);
        }
        j.pull(t);
        assert_eq!(j.waiting(), START_FRAMES - 1);
    }
}
