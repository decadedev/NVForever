//! A small reliable, ordered stream inside the co-op session: each side numbers the items
//! it sends, the other says how far it has them all (`ack`: the next number it waits
//! for), and anything not acknowledged after its wait ([`RESEND`] at the least, longer on
//! a slow or uneven round trip) goes again. A packet carries a run of consecutive items; a
//! receiver delivers items once and in order, and holds a run that comes ahead of a gap
//! (a packet overtaken or lost on the way) until the gap fills, as far as [`AHEAD_MAX`].
//! One stream per host-guest pair, both ways ([`crate::net`]).
//!
//! An item is the layer above's own bytes (`crate::repl`) and must fit a packet
//! ([`ITEM_MAX`]). The queue of items waiting for an acknowledgement holds at most
//! [`MAX_UNACKED`]: past that [`Reliable::push`] refuses the item and says so, and the
//! layer above starts over when the stream does (a stream is started again, `epoch` in
//! `net`, when a guest says Hello again, and then the layer above sends its whole state
//! again).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Unacknowledged items go again after this long at the least (a LAN round trip is far
/// shorter; a home connection's is under 100 ms). Once a round trip is measured the wait
/// is the smoothed round trip plus four times its variation, when that is longer
/// [documented: RFC 6298 §2], at most [`RESEND_MAX`].
pub const RESEND: Duration = Duration::from_millis(150);
/// The longest wait before items go again, however slow the round trip or how many times
/// they went [design: a stream stalled this long is a peer the session counts lost anyway].
pub const RESEND_MAX: Duration = Duration::from_secs(2);
/// The most one item takes.
pub const ITEM_MAX: usize = 1100;
/// The most item bytes one packet carries.
pub const PACKET_BUDGET: usize = 1150;
/// An acknowledgement alone goes at most this often when there is nothing to send.
pub const ACK_EVERY: Duration = Duration::from_millis(30);
/// Items waiting for an acknowledgement, at most [design: a join's whole snapshot is a few
/// hundred items; 4096 items of up to [`ITEM_MAX`] bytes bound one stream's queue near
/// 4.5 MB, and a peer that acknowledges nothing for that long is lost anyway]. Past it
/// [`Reliable::push`] refuses.
pub const MAX_UNACKED: usize = 4096;
/// Items a receiver holds that came ahead of one it still waits for, at most [design: a
/// network that reorders packets (most home connections now and then; a 64-player server's
/// many streams more often) would otherwise drop every packet that overtakes another, and
/// the sender would go back and send them all again; 512 items of up to [`ITEM_MAX`] bytes
/// bound it near 560 KB a stream].
pub const AHEAD_MAX: usize = 512;

#[derive(Default)]
pub struct Reliable {
    /// The number of the next item queued.
    next_seq: u32,
    /// Items not yet acknowledged, oldest first: number, bytes, when last sent, and how
    /// many times it went again (no round trip is measured on one that went again: Karn's
    /// rule [documented: RFC 6298 §3]; each time it goes again its wait doubles
    /// [documented: RFC 6298 §5.5], up to [`RESEND_MAX`]).
    unacked: VecDeque<(u32, Vec<u8>, Option<Instant>, u8)>,
    /// The next item number this side waits for.
    expected: u32,
    /// Items that came ahead of `expected`, by number, until the gap before them fills.
    ahead: std::collections::BTreeMap<u32, Vec<u8>>,
    /// Something came since the last acknowledgement went.
    ack_due: bool,
    last_ack: Option<Instant>,
    /// Items sent again, for the perf line.
    pub resent: u64,
    /// The round trip, smoothed (an item sent once, to its acknowledgement), once measured:
    /// the lobby list's ping. It includes the other side's wait before it acknowledges
    /// ([`ACK_EVERY`] at most).
    pub rtt: Option<Duration>,
    /// How much the round trip varies, smoothed [documented: RFC 6298 §2, RTTVAR].
    rttvar: Duration,
}

/// What one packet of the stream carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub ack: u32,
    pub first: u32,
    pub items: Vec<Vec<u8>>,
}

impl Reliable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue an item (cut to [`ITEM_MAX`]: the layer above keeps under it). False, and
    /// nothing queued, when [`MAX_UNACKED`] items already wait: the other side is not
    /// acknowledging, and the layer above holds what it meant to send until the stream
    /// starts again.
    #[must_use = "a full stream refuses the item"]
    pub fn push(&mut self, mut item: Vec<u8>) -> bool {
        if self.unacked.len() >= MAX_UNACKED {
            return false;
        }
        item.truncate(ITEM_MAX);
        self.unacked.push_back((self.next_seq, item, None, 0));
        self.next_seq = self.next_seq.wrapping_add(1);
        true
    }

    /// Nothing has gone either way yet: no item acknowledged, none received.
    pub fn untouched(&self) -> bool {
        self.expected == 0
            && self.ahead.is_empty()
            && self.unacked.front().map_or(self.next_seq, |u| u.0) == 0
    }

    /// How many items wait for an acknowledgement.
    pub fn pending(&self) -> usize {
        self.unacked.len()
    }

    /// The other side has every item before `ack`.
    pub fn acked(&mut self, ack: u32) {
        self.acked_at(ack, None);
    }

    /// As [`Reliable::acked`], at `now`: the newest item acknowledged that went once gives
    /// a round trip.
    fn acked_at(&mut self, ack: u32, now: Option<Instant>) {
        // An acknowledgement of items never sent is from an older stream: ignored.
        let ahead = ack.wrapping_sub(self.unacked.front().map_or(self.next_seq, |u| u.0));
        if ahead > self.unacked.len() as u32 {
            return;
        }
        let mut sample = None;
        while self.unacked.front().is_some_and(|u| u.0.wrapping_sub(ack) > u32::MAX / 2) {
            if let Some((_, _, Some(sent), 0)) = self.unacked.pop_front() {
                sample = now.map(|n| n.saturating_duration_since(sent));
            }
        }
        if let Some(s) = sample {
            // Each new sample counts for an eighth, and its distance from the smoothed
            // round trip for a quarter of the variation [documented: RFC 6298 §2, alpha =
            // 1/8, beta = 1/4].
            match self.rtt {
                Some(r) => {
                    let off = s.abs_diff(r);
                    self.rttvar = (self.rttvar * 3 + off) / 4;
                    self.rtt = Some((r * 7 + s) / 8);
                }
                None => {
                    self.rttvar = s / 2;
                    self.rtt = Some(s);
                }
            }
        }
    }

    /// A frame came: its acknowledgement, and the items new to this side, in order.
    pub fn receive(&mut self, frame: Frame) -> Vec<Vec<u8>> {
        self.take(frame, None)
    }

    /// As [`Reliable::receive`], at `now`, measuring the round trip ([`Reliable::rtt`]).
    pub fn receive_at(&mut self, frame: Frame, now: Instant) -> Vec<Vec<u8>> {
        self.take(frame, Some(now))
    }

    fn take(&mut self, frame: Frame, now: Option<Instant>) -> Vec<Vec<u8>> {
        self.acked_at(frame.ack, now);
        if frame.items.is_empty() {
            return Vec::new();
        }
        self.ack_due = true;
        let skip = self.expected.wrapping_sub(frame.first);
        if skip > u32::MAX / 2 {
            // A run starting after the one awaited (one before it late or lost on the
            // way): held until the gap fills, as far as [`AHEAD_MAX`] allows.
            let gap = frame.first.wrapping_sub(self.expected);
            for (n, item) in frame.items.into_iter().enumerate() {
                let seq = frame.first.wrapping_add(n as u32);
                let at = gap.saturating_add(n as u32);
                if (at as usize) < AHEAD_MAX * 2
                    && (self.ahead.len() < AHEAD_MAX || self.ahead.contains_key(&seq))
                {
                    self.ahead.entry(seq).or_insert(item);
                }
            }
            return Vec::new();
        }
        if skip as usize >= frame.items.len() {
            return Vec::new();
        }
        let mut new: Vec<Vec<u8>> = frame.items.into_iter().skip(skip as usize).collect();
        self.expected = self.expected.wrapping_add(new.len() as u32);
        // What was held for the gap just filled, and older copies of what just came.
        if !self.ahead.is_empty() {
            let expected = self.expected;
            self.ahead
                .retain(|seq, _| seq.wrapping_sub(expected) <= u32::MAX / 2);
            while let Some(item) = self.ahead.remove(&self.expected) {
                new.push(item);
                self.expected = self.expected.wrapping_add(1);
            }
        }
        new
    }

    /// How long an item that went `again` times waits for its acknowledgement before it
    /// goes again.
    fn wait(&self, again: u8) -> Duration {
        let base = match self.rtt {
            Some(r) => (r + self.rttvar * 4).max(RESEND),
            None => RESEND,
        };
        (base * (1u32 << again.min(4))).min(RESEND_MAX)
    }

    /// The frames to send now: items never sent, or not acknowledged after their wait
    /// ([`RESEND`], longer on a slow round trip and each time an item goes again), as runs
    /// of at most [`PACKET_BUDGET`] bytes (at most `max_packets`); or an acknowledgement
    /// alone when one is due. Only items due go: one sent a moment ago behind a lost one
    /// waits its own turn [design: the receiver holds runs that come ahead of a gap].
    pub fn frames(&mut self, now: Instant, max_packets: usize) -> Vec<Frame> {
        let mut out = Vec::new();
        let waits: [Duration; 5] = std::array::from_fn(|k| self.wait(k as u8));
        let due = |sent: Option<Instant>, again: u8| {
            sent.is_none_or(|t| now.saturating_duration_since(t) >= waits[again.min(4) as usize])
        };
        let mut i = 0;
        while i < self.unacked.len() && out.len() < max_packets {
            if !due(self.unacked[i].2, self.unacked[i].3) {
                i += 1;
                continue;
            }
            let first = self.unacked[i].0;
            let mut items = Vec::new();
            let mut bytes = 0;
            while i < self.unacked.len()
                && due(self.unacked[i].2, self.unacked[i].3)
                && (items.is_empty() || bytes + self.unacked[i].1.len() + 2 <= PACKET_BUDGET)
            {
                let (_, item, sent, again) = &mut self.unacked[i];
                if sent.is_some() {
                    self.resent += 1;
                    *again = again.saturating_add(1);
                }
                *sent = Some(now);
                bytes += item.len() + 2;
                items.push(item.clone());
                i += 1;
            }
            out.push(Frame {
                ack: self.expected,
                first,
                items,
            });
        }
        if out.is_empty()
            && self.ack_due
            && self
                .last_ack
                .is_none_or(|t| now.duration_since(t) >= ACK_EVERY)
        {
            out.push(Frame {
                ack: self.expected,
                first: self.next_seq,
                items: Vec::new(),
            });
        }
        if !out.is_empty() {
            self.ack_due = false;
            self.last_ack = Some(now);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The round trip: an item sent once and acknowledged 40 ms later measures 40 ms; one
    /// sent again measures nothing.
    #[test]
    fn a_round_trip_is_measured_on_items_sent_once() {
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        let t = Instant::now();
        assert!(a.push(vec![1]));
        let f = a.frames(t, 8);
        b.receive_at(f[0].clone(), t);
        let ack = b.frames(t, 8);
        a.receive_at(ack[0].clone(), t + Duration::from_millis(40));
        assert_eq!(a.rtt, Some(Duration::from_millis(40)));
        assert!(a.push(vec![2]));
        a.frames(t, 8);
        a.frames(t + RESEND, 8);
        a.receive_at(Frame { ack: 2, first: 1, items: Vec::new() }, t + Duration::from_secs(1));
        assert_eq!(a.rtt, Some(Duration::from_millis(40)), "resent: no sample");
    }

    /// Run two streams against each other through `wire`, which may drop or reorder.
    fn exchange(a: &mut Reliable, b: &mut Reliable, now: Instant, mut wire: impl FnMut(usize, Frame) -> Option<Frame>) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (mut at_a, mut at_b) = (Vec::new(), Vec::new());
        for (n, f) in a.frames(now, 8).into_iter().enumerate() {
            if let Some(f) = wire(n, f) {
                at_b.extend(b.receive(f));
            }
        }
        for (n, f) in b.frames(now, 8).into_iter().enumerate() {
            if let Some(f) = wire(100 + n, f) {
                at_a.extend(a.receive(f));
            }
        }
        (at_a, at_b)
    }

    #[test]
    fn items_arrive_once_and_in_order_through_loss() {
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        for i in 0..300u32 {
            assert!(a.push(i.to_le_bytes().repeat(40)));
        }
        let mut got = Vec::new();
        let mut now = Instant::now();
        let mut round = 0usize;
        // Every third packet each way is lost.
        while got.len() < 300 && round < 200 {
            let (_, at_b) = exchange(&mut a, &mut b, now, |n, f| (!(n + round).is_multiple_of(3)).then_some(f));
            got.extend(at_b);
            now += RESEND;
            round += 1;
        }
        assert_eq!(got.len(), 300, "after {round} rounds");
        for (i, item) in got.iter().enumerate() {
            assert_eq!(&item[..4], &(i as u32).to_le_bytes());
        }
        // Once all is acknowledged nothing waits.
        for _ in 0..4 {
            exchange(&mut a, &mut b, now, |_, f| Some(f));
            now += RESEND;
        }
        assert_eq!(a.pending(), 0);
        assert!(a.resent > 0);
    }

    #[test]
    fn a_late_or_doubled_frame_changes_nothing() {
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        assert!(a.push(vec![1]));
        assert!(a.push(vec![2]));
        let now = Instant::now();
        let frames = a.frames(now, 8);
        assert_eq!(frames.len(), 1);
        assert_eq!(b.receive(frames[0].clone()), vec![vec![1], vec![2]]);
        assert!(b.receive(frames[0].clone()).is_empty());
        assert!(a.push(vec![3]));
        let later = a.frames(now, 8);
        // Only the new item goes (the first two are not due again yet).
        assert_eq!(later[0].first, 2);
        assert_eq!(b.receive(later[0].clone()), vec![vec![3]]);
        // An acknowledgement from another stream (beyond what was sent) is ignored.
        a.acked(1000);
        assert_eq!(a.pending(), 3);
        let ack = b.frames(now, 8);
        a.receive(ack[0].clone());
        assert_eq!(a.pending(), 0);
    }

    #[test]
    fn nothing_goes_when_nothing_is_due() {
        let mut a = Reliable::new();
        assert!(a.frames(Instant::now(), 8).is_empty());
        assert!(a.push(vec![9; 600]));
        assert!(a.push(vec![9; 600]));
        // Two big items do not fit one packet.
        let f = a.frames(Instant::now(), 8);
        assert_eq!(f.len(), 2);
        assert!(a.frames(Instant::now(), 8).is_empty());
    }

    /// Packets that overtake one another: nothing is dropped and delivered twice, and once
    /// the late one comes everything goes up in order, with nothing sent again.
    #[test]
    fn a_reordered_stream_is_held_and_delivered_in_order() {
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        for i in 0..60u32 {
            assert!(a.push(i.to_le_bytes().repeat(100)));
        }
        let now = Instant::now();
        let frames = a.frames(now, 64);
        assert!(frames.len() > 4);
        let mut got = Vec::new();
        // Every packet but the first comes before it, last first.
        for f in frames.iter().skip(1).rev() {
            got.extend(b.receive(f.clone()));
        }
        assert!(got.is_empty(), "held until the gap fills");
        got.extend(b.receive(frames[0].clone()));
        assert_eq!(got.len(), 60);
        for (i, item) in got.iter().enumerate() {
            assert_eq!(&item[..4], &(i as u32).to_le_bytes());
        }
        // A doubled packet afterwards changes nothing.
        assert!(b.receive(frames[2].clone()).is_empty());
        for f in b.frames(now, 8) {
            a.receive(f);
        }
        assert_eq!(a.pending(), 0);
        assert_eq!(a.resent, 0);
    }

    /// Behind a lost packet, only what is due goes again: items sent a moment ago wait
    /// their own turn rather than going back with the lost one.
    #[test]
    fn only_items_due_go_again() {
        let mut a = Reliable::new();
        let t = Instant::now();
        assert!(a.push(vec![1; 800]));
        let first = a.frames(t, 8);
        assert_eq!(first.len(), 1);
        assert!(a.push(vec![2; 800]));
        let later = t + RESEND / 2;
        assert_eq!(a.frames(later, 8)[0].first, 1);
        // At RESEND only item 0 is due.
        let again = a.frames(t + RESEND, 8);
        assert_eq!(again.len(), 1);
        assert_eq!((again[0].first, again[0].items.len()), (0, 1));
        // It waits twice as long before going a third time.
        assert!(a
            .frames(t + RESEND + RESEND / 2, 8)
            .iter()
            .all(|f| f.first != 0));
        assert!(a.frames(t + RESEND * 3, 8).iter().any(|f| f.first == 0));
    }

    /// A slow, uneven round trip lengthens the wait before items go again, so a peer
    /// 200 ms away is not sent everything twice; the wait never passes [`RESEND_MAX`].
    #[test]
    fn the_wait_follows_the_round_trip() {
        let mut a = Reliable::new();
        assert_eq!(a.wait(0), RESEND);
        let mut t = Instant::now();
        for (n, ms) in [200u64, 260, 180, 240, 220].into_iter().enumerate() {
            assert!(a.push(vec![n as u8]));
            a.frames(t, 8);
            a.receive_at(
                Frame {
                    ack: n as u32 + 1,
                    first: 0,
                    items: Vec::new(),
                },
                t + Duration::from_millis(ms),
            );
            t += Duration::from_secs(1);
        }
        let rtt = a.rtt.unwrap();
        assert!(
            rtt > Duration::from_millis(180) && rtt < Duration::from_millis(260),
            "{rtt:?}"
        );
        assert!(a.wait(0) > rtt, "{:?}", a.wait(0));
        assert_eq!(a.wait(9), RESEND_MAX);
    }

    /// A peer that acknowledges nothing cannot grow the queue past [`MAX_UNACKED`]: the
    /// next item is refused, and once acknowledgements come the stream takes items again.
    #[test]
    fn a_full_queue_refuses_until_acknowledged() {
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        for i in 0..MAX_UNACKED {
            assert!(a.push((i as u32).to_le_bytes().to_vec()), "item {i}");
        }
        assert!(!a.push(vec![1]));
        assert_eq!(a.pending(), MAX_UNACKED);
        // The other side takes the first run and acknowledges it.
        let now = Instant::now();
        for f in a.frames(now, 1) {
            b.receive(f);
        }
        for f in b.frames(now, 1) {
            a.receive(f);
        }
        assert!(a.pending() < MAX_UNACKED);
        assert!(a.push(vec![1]));
    }
}
