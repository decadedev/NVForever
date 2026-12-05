//! Interest management (FALLOUT RP, A13): which players' states a host passes on to
//! each guest, so a dedicated server with many players sends each one only the players
//! near it.
//!
//! With no [`Interest`] set (a co-op lobby of a few players) the host passes every state
//! on to every guest, as before. With one ([`crate::net::Session::set_interest`]) the host
//! judges each pair, a guest (the viewer) and another player (the subject), by where the
//! two last said they were ([`crate::net::PlayerState::place`] and its feet):
//!
//! - in the same interior: [`Tier::Near`] (an interior is one space);
//! - in the same worldspace, by exterior cells ([`CELL`] units a side): within
//!   [`Interest::near`] cells of each other (the larger of the two axes' distances),
//!   [`Tier::Near`]; within [`Interest::far`], [`Tier::Far`];
//! - anywhere else, or a viewer that has not said where it is yet: [`Tier::Out`].
//!
//! A near subject's every state goes to the viewer, a far one's one in
//! [`Interest::far_every`]. In a crowd (more near players than [`Interest::crowd`]) only
//! the nearest [`Interest::crowd`] come at the full rate and the rest as far ones, so a
//! whole server gathered in one square costs each player a bounded rate. A subject the viewer already has in view keeps it until it is
//! one cell further than [`Interest::far`] (so a player walking along a cell border does
//! not come and go). When a subject leaves a viewer's view the host tells that viewer
//! ([`crate::net::Msg::Away`]) so its game takes the puppet away at once rather than
//! showing it frozen; when it comes back the host sends its look and name before its
//! state [design].

use crate::net::{Place, PlayerId, PlayerState};

/// An exterior cell's side, game units: the same as `fnv_world::CELL_SIZE` (this crate
/// does not depend on it).
pub const CELL: f32 = 4096.0;

/// How the host judges which players a guest hears (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interest {
    /// Cells around a viewer within which every state of another player comes.
    pub near: u8,
    /// Cells around a viewer within which some states come ([`Self::far_every`]); at
    /// least [`Self::near`].
    pub far: u8,
    /// One far state in this many goes (each player's states are numbered one by one), at
    /// least 1.
    pub far_every: u32,
    /// Near players a viewer hears at the full rate at most, the nearest ones; 0: no
    /// limit.
    pub crowd: u8,
}

impl Interest {
    /// FALLOUT RP's: a player hears everyone within the 3 x 3 cells around it at the full
    /// rate, and everyone within the 7 x 7 at a fifth of it, enough to see them coming; in
    /// a crowd, its 24 nearest at the full rate [design].
    pub const RP: Interest = Interest { near: 1, far: 3, far_every: 5, crowd: 24 };

    /// The same with its bounds kept: `far` at least `near`, `far_every` at least 1.
    pub fn sane(self) -> Self {
        Interest { far: self.far.max(self.near), far_every: self.far_every.max(1), ..self }
    }

    /// Of the players `others` (id, state), those `viewer` hears at the full rate: all its
    /// near ones, or in a crowd the [`Self::crowd`] nearest of them ([`ALL`] when no
    /// crowd limits it).
    pub fn close<'a>(&self, viewer: &PlayerState, others: impl Iterator<Item = (PlayerId, &'a PlayerState)>) -> Players {
        if self.crowd == 0 {
            return ALL;
        }
        let mut near: Vec<(f32, PlayerId)> = others.filter(|(_, s)| self.tier(Some(viewer), s, false) == Tier::Near).map(|(id, s)| (distance2(viewer.feet, s.feet), id)).collect();
        if near.len() <= usize::from(self.crowd) {
            return ALL;
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.iter().take(usize::from(self.crowd)).fold(Players::NONE, |set, (_, id)| set.with(*id))
    }

    /// How `viewer` hears a member of its party: [`Tier::Near`] in the same interior or the
    /// same worldspace at any distance, else [`Tier::Out`] (its game cannot show it there).
    pub fn mate_tier(&self, viewer: Option<&PlayerState>, subject: &PlayerState) -> Tier {
        match (viewer.map(|v| v.place), subject.place) {
            (Some(Place::Interior(a)), Place::Interior(b)) | (Some(Place::Exterior(a)), Place::Exterior(b)) if a == b => Tier::Near,
            _ => Tier::Out,
        }
    }

    /// How `viewer` hears `subject` ([`Tier`]); `held`: the viewer has it in view now.
    pub fn tier(&self, viewer: Option<&PlayerState>, subject: &PlayerState, held: bool) -> Tier {
        let Some(viewer) = viewer else { return Tier::Out };
        match (viewer.place, subject.place) {
            (Place::Interior(a), Place::Interior(b)) if a == b => Tier::Near,
            (Place::Exterior(a), Place::Exterior(b)) if a == b => {
                let d = ring(viewer.feet, subject.feet);
                let far = u32::from(self.far) + u32::from(held);
                if d <= u32::from(self.near) {
                    Tier::Near
                } else if d <= far {
                    Tier::Far
                } else {
                    Tier::Out
                }
            }
            _ => Tier::Out,
        }
    }

    /// Whether a subject heard at `tier` has its state numbered `seq` sent.
    pub fn sends(&self, tier: Tier, seq: u32) -> bool {
        match tier {
            Tier::Near => true,
            Tier::Far => seq.is_multiple_of(self.far_every.max(1)),
            Tier::Out => false,
        }
    }
}

/// How a viewer hears a subject (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Near,
    Far,
    Out,
}

/// The exterior cell `feet` stand in.
pub fn cell_of(feet: [f32; 3]) -> (i32, i32) {
    ((feet[0] / CELL).floor() as i32, (feet[1] / CELL).floor() as i32)
}

/// How many cells apart two spots are: the larger of the two axes' distances.
pub fn ring(a: [f32; 3], b: [f32; 3]) -> u32 {
    let (a, b) = (cell_of(a), cell_of(b));
    a.0.abs_diff(b.0).max(a.1.abs_diff(b.1))
}

/// Every player ([`Interest::close`] with no crowd).
pub const ALL: Players = Players::ALL;

fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    x * x + y * y + z * z
}

/// A set of players by id, ids 0 to [`SET_IDS`] - 1 [design: a fixed 512 bytes a guest,
/// no allocation, so the host's checks per state stay a few instructions at any count; an
/// id past it is in no set].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Players([u64; SET_IDS / 64]);

/// The ids a [`Players`] holds: every player id up to [`crate::net::MAX_PEERS`].
pub const SET_IDS: usize = 4096;

impl Default for Players {
    fn default() -> Self {
        Players::NONE
    }
}

impl Players {
    pub const NONE: Players = Players([0; SET_IDS / 64]);
    pub const ALL: Players = Players([u64::MAX; SET_IDS / 64]);

    pub fn has(&self, id: PlayerId) -> bool {
        self.0.get(usize::from(id >> 6)).is_some_and(|w| w & (1 << (id & 63)) != 0)
    }

    pub fn add(&mut self, id: PlayerId) {
        if let Some(w) = self.0.get_mut(usize::from(id >> 6)) {
            *w |= 1 << (id & 63);
        }
    }

    pub fn remove(&mut self, id: PlayerId) {
        if let Some(w) = self.0.get_mut(usize::from(id >> 6)) {
            *w &= !(1 << (id & 63));
        }
    }

    /// This set with `id` in it.
    pub fn with(mut self, id: PlayerId) -> Players {
        self.add(id);
        self
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        *self == Players::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(place: Place, x: f32, y: f32) -> PlayerState {
        PlayerState::at(place, [x, y, 0.0], 0.0)
    }

    const WASTE: Place = Place::Exterior(0xDA726);

    #[test]
    fn cells_are_counted_on_both_axes() {
        assert_eq!(cell_of([0.0, 0.0, 0.0]), (0, 0));
        assert_eq!(cell_of([4095.9, -0.1, 0.0]), (0, -1));
        assert_eq!(ring([0.0, 0.0, 0.0], [CELL * 2.5, -CELL * 0.5, 0.0]), 2);
        assert_eq!(ring([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]), 1, "across the border is the next cell");
    }

    #[test]
    fn tiers_by_place_and_distance() {
        let i = Interest::RP;
        let me = at(WASTE, 100.0, 100.0);
        assert_eq!(i.tier(Some(&me), &at(WASTE, CELL * 1.5, 0.0), false), Tier::Near);
        assert_eq!(i.tier(Some(&me), &at(WASTE, CELL * 3.5, 0.0), false), Tier::Far);
        assert_eq!(i.tier(Some(&me), &at(WASTE, CELL * 4.5, 0.0), false), Tier::Out);
        // One cell more while it is in view: no coming and going on a border.
        assert_eq!(i.tier(Some(&me), &at(WASTE, CELL * 4.5, 0.0), true), Tier::Far);
        assert_eq!(i.tier(Some(&me), &at(WASTE, CELL * 5.5, 0.0), true), Tier::Out);
        // Another worldspace, an interior, or a viewer not yet anywhere.
        assert_eq!(i.tier(Some(&me), &at(Place::Exterior(1), 100.0, 100.0), true), Tier::Out);
        assert_eq!(i.tier(Some(&me), &at(Place::Interior(0xA002), 100.0, 100.0), true), Tier::Out);
        assert_eq!(i.tier(None, &me, true), Tier::Out);
        // An interior is one space, its coordinates aside.
        let inside = at(Place::Interior(0xA002), 0.0, 0.0);
        assert_eq!(i.tier(Some(&inside), &at(Place::Interior(0xA002), CELL * 40.0, 0.0), false), Tier::Near);
        assert_eq!(i.tier(Some(&inside), &at(Place::Interior(0xA003), 0.0, 0.0), false), Tier::Out);
    }

    #[test]
    fn far_states_are_thinned() {
        let i = Interest::RP;
        let sent = (0..100).filter(|s| i.sends(Tier::Far, *s)).count();
        assert_eq!(sent, 20);
        assert!((0..100).all(|s| i.sends(Tier::Near, s)));
        assert!(!(0..100).any(|s| i.sends(Tier::Out, s)));
        let bad = Interest { near: 4, far: 1, far_every: 0, crowd: 3 }.sane();
        assert_eq!((bad.far, bad.far_every, bad.crowd), (4, 1, 3));
    }

    #[test]
    fn in_a_crowd_only_the_nearest_come_at_the_full_rate() {
        let i = Interest { crowd: 3, ..Interest::RP };
        let me = at(WASTE, 0.0, 0.0);
        let others: Vec<(PlayerId, PlayerState)> = (1..=6u16).map(|id| (id, at(WASTE, f32::from(id) * 100.0, 0.0))).chain([(9, at(WASTE, CELL * 3.0, 0.0))]).collect();
        let close = i.close(&me, others.iter().map(|(id, s)| (*id, s)));
        assert_eq!(close, Players::NONE.with(1).with(2).with(3));
        // Few enough near ones (the far one does not count): all.
        assert_eq!(i.close(&me, others.iter().take(3).chain(others.iter().skip(6)).map(|(id, s)| (*id, s))), ALL);
        assert_eq!(Interest { crowd: 0, ..i }.close(&me, others.iter().map(|(id, s)| (*id, s))), ALL);
    }

    #[test]
    fn player_sets_hold_every_id() {
        let mut s = Players::NONE;
        for id in [0u16, 63, 64, 127, 128, 200, 254, 255, 1000, 4095] {
            assert!(!s.has(id));
            s.add(id);
            assert!(s.has(id));
        }
        assert_eq!(s.len(), 10);
        // Past the set's ids: in no set, and adding one changes nothing.
        s.add(4096);
        assert!(!s.has(4096) && !ALL.has(u16::MAX));
        assert_eq!(s.len(), 10);
        s.remove(200);
        assert!(!s.has(200) && s.has(254));
        assert!((0..SET_IDS as u16).all(|id| ALL.has(id)));
        assert!(Players::NONE.is_empty());
    }
}
