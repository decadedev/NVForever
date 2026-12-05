//! Players' voices for FALLOUT RP's dedicated server: what a game does with its own
//! microphone and with the frames the server relays to it.
//!
//! - **Out**: the microphone ([`mic::Mic`], feature `mic`) gives mono samples at
//!   [`RATE`]; [`Encoder`] turns them into Opus frames of [`FRAME`] samples (20 ms),
//!   numbered, for `nvf_coop`'s `Msg::Voice` while push to talk is held.
//! - **In**: [`Voices`] takes each relayed frame (speaker, number, the server's gain, near
//!   or radio) into that speaker's [`jitter::Jitter`] buffer, and two never-ending
//!   [`MixStream`]s (one for voices near by, one for the radio) decode, conceal lost
//!   frames, apply the gain and place each voice left or right (near) or through a radio's
//!   band (radio). The game plays the near stream as Voice and the radio one as Radio, so
//!   the player's own volume settings apply.
//!
//! The server decides who hears whom and how loud (its `voice.rs`); a game never relays
//! and never picks its listeners [design: MafiaHub's and Fallout MP's pattern of a relay
//! that does not decode, re-made from their public descriptions only; docs/research in the
//! FALLOUT RP repository].
//!
//! Opus is `opus-pure` (BSD-3-Clause, pure Rust: no C library to build on Windows).

pub mod jitter;
#[cfg(feature = "mic")]
pub mod mic;
mod radio;
pub mod resample;

use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Samples a second, everywhere in this crate (Opus's own rate).
pub const RATE: u32 = 48_000;
/// Samples in one frame: 20 ms, Opus's usual voice frame.
pub const FRAME: usize = RATE as usize / 50;
/// The encoder's bit rate: clear speech, about 60 bytes a frame [design: wideband voice;
/// 24 kbit/s each way per speaker keeps a crowd of 8 voices under 200 kbit/s].
pub const BITRATE: i32 = 24_000;
/// A speaker counts as speaking (the HUD's mark) this long after its last frame.
pub const SPEAKING_FOR: Duration = Duration::from_millis(300);

/// The microphone's samples to numbered Opus frames.
pub struct Encoder {
    opus: OpusEncoder,
    pending: Vec<f32>,
    seq: u16,
    packet: Vec<u8>,
}

impl Encoder {
    pub fn new() -> Result<Encoder, String> {
        let mut opus = OpusEncoder::new(RATE as i32, 1, Application::Voip).map_err(|e| e.to_string())?;
        opus.bitrate_bps = BITRATE;
        // A copy of each frame at a low rate inside the next, so a single lost frame is
        // rebuilt from the following one ([`jitter::Jitter`]).
        opus.use_inband_fec = true;
        opus.packet_loss_perc = 10;
        Ok(Encoder { opus, pending: Vec::with_capacity(FRAME * 2), seq: 0, packet: vec![0; MAX_PACKET_BYTES] })
    }

    /// Mono samples at [`RATE`] in; each whole frame out as (number, packet).
    pub fn push(&mut self, pcm: &[f32]) -> Vec<(u16, Vec<u8>)> {
        self.pending.extend_from_slice(pcm);
        let mut out = Vec::new();
        while self.pending.len() >= FRAME {
            let frame: Vec<f32> = self.pending.drain(..FRAME).collect();
            if let Some(p) = self.encode(&frame) {
                out.push(p);
            }
        }
        out
    }

    /// The talk is over (push to talk let go): the part frame, padded with silence, so the
    /// last word is not cut. None when nothing was waiting.
    pub fn finish(&mut self) -> Option<(u16, Vec<u8>)> {
        if self.pending.is_empty() {
            return None;
        }
        let mut frame = std::mem::take(&mut self.pending);
        frame.resize(FRAME, 0.0);
        self.encode(&frame)
    }

    /// Drop what waits (the microphone's samples from before the key went down).
    pub fn clear(&mut self) {
        self.pending.clear();
    }

    fn encode(&mut self, frame: &[f32]) -> Option<(u16, Vec<u8>)> {
        match self.opus.encode(frame, FRAME, &mut self.packet) {
            Ok(n) if n > 0 => {
                self.seq = self.seq.wrapping_add(1);
                Some((self.seq, self.packet[..n].to_vec()))
            }
            Ok(_) => None,
            Err(e) => {
                log::warn!("voice: a frame did not encode: {e}");
                None
            }
        }
    }
}

/// One speaker heard one way (near, or on the radio): its buffer and its levels.
struct Lane {
    jitter: jitter::Jitter,
    /// The server's gain for the newest frame, 0 to 1, and the one applied now (eased
    /// over a frame so a step makes no click).
    gain: f32,
    applied: f32,
    radio: radio::Radio,
    heard: Instant,
}

#[derive(Default)]
struct Inner {
    lanes: HashMap<(u16, bool), Lane>,
    /// Where each speaker is, left (-1) to right (1) of this player's view.
    pans: HashMap<u16, f32>,
}

/// The voices this game hears, shared between the game (frames in, places) and the audio
/// thread (the [`MixStream`]s).
#[derive(Clone, Default)]
pub struct Voices {
    inner: Arc<Mutex<Inner>>,
    closed: Arc<AtomicBool>,
}

impl Voices {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A frame the server relayed: speaker `id`'s number `seq`, at the server's `gain`
    /// (0-255), near or on the `radio`.
    pub fn push(&self, id: u16, seq: u16, gain: u8, radio: bool, frame: &[u8], now: Instant) {
        let mut inner = self.lock();
        let lane = match inner.lanes.entry((id, radio)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => match jitter::Jitter::new() {
                Ok(j) => e.insert(Lane { jitter: j, gain: 0.0, applied: 0.0, radio: radio::Radio::new(id), heard: now }),
                Err(err) => {
                    log::warn!("voice: no decoder for player {id}: {err}");
                    return;
                }
            },
        };
        lane.gain = f32::from(gain) / 255.0;
        lane.heard = now;
        lane.jitter.push(seq, frame, now);
    }

    /// Where speaker `id` is: -1 left of this player's view, 1 right, 0 ahead or behind.
    pub fn set_pan(&self, id: u16, pan: f32) {
        self.lock().pans.insert(id, if pan.is_finite() { pan.clamp(-1.0, 1.0) } else { 0.0 });
    }

    /// Player `id` left: its buffers go.
    pub fn forget(&self, id: u16) {
        let mut inner = self.lock();
        inner.lanes.retain(|(i, _), _| *i != id);
        inner.pans.remove(&id);
    }

    /// Everyone heard: all buffers go (the link ended).
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.lanes.clear();
        inner.pans.clear();
    }

    /// The speakers heard in the last [`SPEAKING_FOR`], each once, with whether it was on
    /// the radio.
    pub fn speaking(&self, now: Instant) -> Vec<(u16, bool)> {
        let inner = self.lock();
        let mut v: Vec<(u16, bool)> = inner.lanes.iter().filter(|(_, l)| now.saturating_duration_since(l.heard) < SPEAKING_FOR).map(|(k, _)| *k).collect();
        v.sort();
        v
    }

    /// The never-ending stereo stream of the voices near by (`radio` false) or on the
    /// radio, interleaved at [`RATE`]; it ends once [`Voices::close`] is called.
    pub fn stream(&self, radio: bool) -> MixStream {
        MixStream { voices: self.clone(), radio, buf: Vec::with_capacity(FRAME * 2), at: 0 }
    }

    /// End the streams (the game is leaving the server).
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    /// The next 20 ms of one stream, stereo interleaved.
    fn mix(&self, radio: bool, now: Instant, out: &mut Vec<f32>) {
        out.clear();
        out.resize(FRAME * 2, 0.0);
        let mut inner = self.lock();
        let Inner { lanes, pans } = &mut *inner;
        for ((id, r), lane) in lanes.iter_mut().filter(|((_, r), _)| *r == radio) {
            let Some(pcm) = lane.jitter.pull(now) else { continue };
            let (from, to) = (lane.applied, lane.gain);
            lane.applied = to;
            // Equal-power placement: a voice ahead is in both ears at 0.71.
            let pan = if *r { 0.0 } else { pans.get(id).copied().unwrap_or(0.0) };
            let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let (left, right) = (angle.cos(), angle.sin());
            for (i, s) in pcm.iter().enumerate() {
                let g = from + (to - from) * (i as f32 / FRAME as f32);
                let s = if *r { lane.radio.process(*s) } else { *s } * g;
                out[2 * i] += s * left;
                out[2 * i + 1] += s * right;
            }
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// One of [`Voices`]' two streams: stereo, [`RATE`], interleaved, never ending until
/// closed (silence when nobody speaks).
pub struct MixStream {
    voices: Voices,
    radio: bool,
    buf: Vec<f32>,
    at: usize,
}

impl MixStream {
    pub const CHANNELS: u16 = 2;
}

impl Iterator for MixStream {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at >= self.buf.len() {
            if self.voices.closed.load(Ordering::Relaxed) {
                return None;
            }
            self.voices.mix(self.radio, Instant::now(), &mut self.buf);
            self.at = 0;
        }
        let s = self.buf[self.at];
        self.at += 1;
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice-like test signal: a 140 Hz buzz with its harmonics, rising and falling.
    pub(crate) fn speech(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let env = (t * 3.0 * std::f32::consts::PI).sin().abs();
                (1..8).map(|h| (2.0 * std::f32::consts::PI * 140.0 * h as f32 * t).sin() / h as f32).sum::<f32>() * 0.25 * env
            })
            .collect()
    }

    /// Frames relayed as on the wire, 20 ms apart, with the stream played as they come:
    /// what came out.
    fn play(voices: &Voices, id: u16, gain: u8, radio: bool, frames: &[(u16, Vec<u8>)]) -> (Vec<f32>, Vec<f32>) {
        let (mut near, mut air) = (voices.stream(false), voices.stream(true));
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let now = Instant::now();
        for (seq, p) in frames {
            voices.push(id, *seq, gain, radio, p, now);
            a.extend((&mut near).take(FRAME * 2));
            b.extend((&mut air).take(FRAME * 2));
        }
        (a, b)
    }

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
    }

    #[test]
    fn frames_are_numbered_small_and_the_last_part_is_kept() {
        let mut e = Encoder::new().unwrap();
        let pcm = speech(FRAME * 10 + 300);
        let frames = e.push(&pcm);
        assert_eq!(frames.len(), 10);
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), (1..=10).collect::<Vec<u16>>());
        assert!(frames.iter().all(|(_, p)| p.len() <= 200), "{:?}", frames.iter().map(|f| f.1.len()).collect::<Vec<_>>());
        let (seq, _) = e.finish().unwrap();
        assert_eq!(seq, 11);
        assert!(e.finish().is_none());
    }

    #[test]
    fn a_relayed_voice_comes_out_loud_where_it_is_and_quiet_when_turned_down() {
        let mut e = Encoder::new().unwrap();
        let frames = e.push(&speech(FRAME * 40));
        let voices = Voices::default();
        voices.set_pan(3, 1.0);
        let (out, quiet) = play(&voices, 3, 255, false, &frames);
        let (left, right): (Vec<f32>, Vec<f32>) = out.chunks(2).map(|c| (c[0], c[1])).unzip();
        assert!(rms(&right) > 0.03, "right {}", rms(&right));
        assert!(rms(&left) < rms(&right) * 0.01, "left {} right {}", rms(&left), rms(&right));
        assert_eq!(rms(&quiet), 0.0, "nothing came on the radio");
        // The same voice at a third of the gain, ahead.
        let voices = Voices::default();
        let (soft, _) = play(&voices, 4, 85, false, &frames);
        let r = rms(&soft) / rms(&out);
        assert!((0.15..0.35).contains(&r), "ratio {r}");
        assert_eq!(voices.speaking(Instant::now()), vec![(4, false)]);
        assert!(voices.speaking(Instant::now() + SPEAKING_FOR).is_empty());
        voices.close();
        assert!(voices.stream(false).next().is_none());
    }

    #[test]
    fn the_radio_lane_is_band_limited_and_centred() {
        let mut e = Encoder::new().unwrap();
        let frames = e.push(&speech(FRAME * 30));
        let voices = Voices::default();
        voices.set_pan(5, -1.0);
        let (near, out) = play(&voices, 5, 255, true, &frames);
        assert_eq!(rms(&near), 0.0);
        let (left, right): (Vec<f32>, Vec<f32>) = out.chunks(2).map(|c| (c[0], c[1])).unzip();
        assert!(rms(&left) > 0.02);
        assert!((rms(&left) - rms(&right)).abs() < 1e-4, "a radio is not placed");
    }
}
