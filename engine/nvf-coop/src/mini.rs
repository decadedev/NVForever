//! Profession minigames as pure functions of time and input, shared by the game and the
//! server so they can never disagree.
//!
//! A minigame is a [`Spec`]: a few [`Stage`]s, each one of two mechanics:
//! - **Timing**: a cursor sweeps a bar and the player presses once per round while it is in a
//!   zone (herbalism's precise pick, a smith's hammer strikes, a salvager's notches, a
//!   scavenger's probes of hidden spots).
//! - **Hold**: holding raises a level, letting go lets it fall, and the player keeps it in a band
//!   that may drift (cooking's heat, a fish's tension, watering a crop).
//! - **Pick**: a patch of plants is drawn in a panel and the player picks with the pointer what
//!   ripens, while it is ripe; plants ripen one after another and wilt if left, unripe ones bruise
//!   and thorned ones cut (foraging's harvest).
//!
//! The server sends a [`Start`] (`MINI` 0x8C), the game plays it locally in real time (the world
//! and the other players keep going), then sends [`Done`] with only the player's *inputs*: the
//! press times. The server replays them through [`simulate`] to get the [`Outcome`], so a client
//! cannot claim a score it did not play, and headless tests can play a whole minigame with a
//! list of numbers. Everything random comes from the spec's seed.

use serde::{Deserialize, Serialize};

/// One mechanic of a minigame. Fractions are of the bar (0 to 1); times are milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mech", rename_all = "snake_case")]
pub enum Stage {
    /// Press once per round while the sweeping cursor is in the zone.
    Timing {
        rounds: u8,
        /// One sweep there and back at the first round.
        period_ms: u32,
        /// Width of the zone at the first round.
        zone: f32,
        /// Width of the perfect centre of the zone.
        perfect: f32,
        /// How much narrower the zone is each round (a share of the width).
        #[serde(default)]
        shrink: f32,
        /// How much faster the cursor is each round (a share of the speed).
        #[serde(default)]
        speed_up: f32,
        /// The zone is not drawn: a press probes for it (scavenging).
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        label: String,
    },
    /// Keep a level in a band by holding and releasing.
    Hold {
        duration_ms: u32,
        /// Width of the band.
        band: f32,
        /// Level gained per second held, and lost per second let go.
        rise: f32,
        fall: f32,
        /// How far the band wanders (0: it stays put).
        #[serde(default)]
        drift: f32,
        #[serde(default)]
        label: String,
    },
    /// Pick the ripe plants of a patch with the pointer while they are ripe.
    Pick {
        duration_ms: u32,
        /// Plants in the patch; how many ripen during the stage; how many are thorned.
        plants: u8,
        ripe: u8,
        #[serde(default)]
        thorns: u8,
        /// How long a plant stays ripe before it wilts.
        window_ms: u32,
        #[serde(default)]
        label: String,
    },
}

/// One plant of a pick stage: where it grows in the patch (fractions of its width and height),
/// when it ripens (None: it never does) and whether it is thorned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plant {
    pub at: [f32; 2],
    pub ripe_ms: Option<u32>,
    pub thorn: bool,
}

/// What a plant looks like at an instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    Growing,
    /// Ripe, with this many ms left before it wilts.
    Ripe(u32),
    Wilted,
    Thorned,
}

impl Plant {
    pub fn growth(&self, t_ms: u32, window_ms: u32) -> Growth {
        match self.ripe_ms {
            _ if self.thorn => Growth::Thorned,
            Some(r) if t_ms >= r && t_ms < r + window_ms => Growth::Ripe(r + window_ms - t_ms),
            Some(r) if t_ms >= r + window_ms => Growth::Wilted,
            _ => Growth::Growing,
        }
    }
}

/// The patch of a pick stage, from the seed.
pub fn patch(stage: &Stage, seed: u32, stage_no: usize) -> Vec<Plant> {
    let Stage::Pick { duration_ms, plants, ripe, thorns, window_ms, .. } = stage else { return Vec::new() };
    let n = usize::from(*plants).max(1);
    let cols = ((n as f32 * 1.6).sqrt().ceil() as usize).max(1);
    let rows = n.div_ceil(cols);
    let s = stage_no as u32;
    // The roles go to plants in an order the seed shuffles: thorned first, then the ripening.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| unit(seed, s, 300 + *a as u32).total_cmp(&unit(seed, s, 300 + *b as u32)));
    let thorns = usize::from(*thorns).min(n);
    let ripe = usize::from(*ripe).min(n - thorns);
    let span = duration_ms.saturating_sub(LEAD_IN_MS + window_ms).max(1);
    let mut out: Vec<Plant> = (0..n)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            let jx = unit(seed, s, 100 + i as u32) - 0.5;
            let jy = unit(seed, s, 200 + i as u32) - 0.5;
            let at = [(c as f32 + 0.5 + jx * 0.5) / cols as f32, (r as f32 + 0.5 + jy * 0.5) / rows as f32];
            Plant { at, ripe_ms: None, thorn: false }
        })
        .collect();
    for (k, &i) in order.iter().enumerate() {
        if k < thorns {
            out[i].thorn = true;
        } else if k < thorns + ripe {
            let j = (k - thorns) as f32;
            let jitter = (unit(seed, s, 400 + i as u32) - 0.5) * 0.6;
            let frac = ((j + 0.5 + jitter) / ripe as f32).clamp(0.0, 1.0);
            out[i].ripe_ms = Some(LEAD_IN_MS + (span as f32 * frac) as u32);
        }
    }
    out
}

/// How one pick went: a ripe plant picked early in its window is a perfect pick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picked {
    pub plant: usize,
    pub at_ms: u32,
    /// 1 a clean pick (0.7 late in the window), -0.5 bruised unripe, -0.25 wilted, -1 thorns.
    pub score: f32,
    pub perfect: bool,
}

/// A pick stage replayed from its inputs (`[t, plant, t, plant, ...]`): each pick that counts,
/// in order. A plant is picked once; picks after the stage's end or of no plant do not count.
pub fn picks(stage: &Stage, seed: u32, stage_no: usize, inputs: &[u32]) -> Vec<Picked> {
    let Stage::Pick { duration_ms, window_ms, .. } = stage else { return Vec::new() };
    let field = patch(stage, seed, stage_no);
    let mut out: Vec<Picked> = Vec::new();
    for pair in inputs.chunks_exact(2) {
        let (t, i) = (pair[0], pair[1] as usize);
        if t >= *duration_ms || i >= field.len() || out.iter().any(|p| p.plant == i) {
            continue;
        }
        let (score, perfect) = match field[i].growth(t, *window_ms) {
            Growth::Ripe(left) if left * 10 >= window_ms * 4 => (1.0, left * 10 >= window_ms * 6),
            Growth::Ripe(_) => (0.7, false),
            Growth::Growing => (-0.5, false),
            Growth::Wilted => (-0.25, false),
            Growth::Thorned => (-1.0, false),
        };
        out.push(Picked { plant: i, at_ms: t, score, perfect });
    }
    out
}

fn pick_score(stage: &Stage, seed: u32, stage_no: usize, inputs: &[u32]) -> (f32, u8) {
    let Stage::Pick { ripe, plants, thorns, .. } = stage else { return (0.0, 0) };
    let ripe = (*ripe).min(plants.saturating_sub(*thorns)).max(1);
    let done = picks(stage, seed, stage_no, inputs);
    let sum: f32 = done.iter().map(|p| p.score).sum();
    ((sum / f32::from(ripe)).clamp(0.0, 1.0), done.iter().filter(|p| p.perfect).count() as u8)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    /// The profession it is for ("herbalism", "smithing", ...).
    pub kind: String,
    pub title: String,
    pub seed: u32,
    pub stages: Vec<Stage>,
}

/// Server to client: play this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub id: u32,
    /// The world object it belongs to, if any.
    #[serde(default)]
    pub node: u32,
    pub spec: Spec,
}

/// Client to server: what the player did. `inputs[i]` is stage i's: for a timing stage the press
/// times, for a hold stage the times of pressing and letting go, alternating (ms from the
/// stage's start). `aborted` when the player walked away or pressed cancel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Done {
    pub id: u32,
    pub inputs: Vec<Vec<u32>>,
    #[serde(default)]
    pub aborted: bool,
}

/// What a played minigame earned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// 0 to 100.
    pub score: u8,
    /// Rounds struck dead centre.
    pub perfect: u8,
    /// Each stage's own 0 to 100.
    pub stages: Vec<u8>,
}

/// A lead-in before the first round, and the pause after each press, in ms.
pub const LEAD_IN_MS: u32 = 700;
pub const COOLDOWN_MS: u32 = 450;
/// A round the player lets pass ends after this many sweeps.
pub const TIMEOUT_SWEEPS: f32 = 2.0;

/// Deterministic value in [0, 1) from the seed and two counters.
pub fn unit(seed: u32, a: u32, b: u32) -> f32 {
    let mut x = (u64::from(seed) << 32) ^ (u64::from(a) << 16) ^ u64::from(b) ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// A triangle wave: 0 to 1 and back each unit of `x`.
pub fn tri(x: f32) -> f32 {
    1.0 - (2.0 * x.fract() - 1.0).abs()
}

/// One round of a timing stage: where it starts and what it looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub start_ms: u32,
    pub period_ms: f32,
    pub center: f32,
    pub width: f32,
}

impl Round {
    /// Where the cursor is `t` ms into the round.
    pub fn cursor(&self, t_ms: f32) -> f32 {
        tri(t_ms / self.period_ms)
    }

    pub fn timeout_ms(&self) -> u32 {
        (self.period_ms * TIMEOUT_SWEEPS) as u32
    }
}

fn round_of(stage: &Stage, seed: u32, stage_no: usize, r: usize, start_ms: u32) -> Option<Round> {
    let Stage::Timing { period_ms, zone, perfect, shrink, speed_up, .. } = stage else { return None };
    let period = *period_ms as f32 / (1.0 + speed_up * r as f32);
    let width = (zone * (1.0 - shrink * r as f32)).max(perfect * 1.5);
    let center = 0.2 + 0.6 * unit(seed, stage_no as u32, r as u32);
    Some(Round { start_ms, period_ms: period, center, width })
}

/// How one round of a timing stage went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Struck {
    /// 0 to 1: 1 for dead centre, 0.4 at the zone's edge, 0 outside it or no press.
    pub score: f32,
    pub perfect: bool,
    /// Where the cursor was, and when the round ended.
    pub cursor: f32,
    pub at_ms: u32,
    pub pressed: bool,
}

fn strike(round: &Round, perfect: f32, presses: &[u32]) -> Struck {
    let end = round.start_ms + round.timeout_ms();
    match presses.iter().copied().find(|p| *p >= round.start_ms && *p < end) {
        Some(p) => {
            let cursor = round.cursor((p - round.start_ms) as f32);
            let d = (cursor - round.center).abs();
            let half = round.width / 2.0;
            let is_perfect = d <= perfect / 2.0;
            let score = if is_perfect { 1.0 } else if d <= half { 1.0 - 0.6 * (d / half) } else { 0.0 };
            Struck { score, perfect: is_perfect, cursor, at_ms: p, pressed: true }
        }
        None => Struck { score: 0.0, perfect: false, cursor: 0.0, at_ms: end, pressed: false },
    }
}

/// A timing stage replayed from its presses: each finished round, and the round now under way
/// at `now_ms` (None once all are done).
pub fn timing_progress(stage: &Stage, seed: u32, stage_no: usize, presses: &[u32], now_ms: u32) -> (Vec<(Round, Struck)>, Option<Round>) {
    let Stage::Timing { rounds, perfect, .. } = stage else { return (Vec::new(), None) };
    let mut done = Vec::new();
    let mut start = LEAD_IN_MS;
    for r in 0..*rounds as usize {
        let Some(round) = round_of(stage, seed, stage_no, r, start) else { break };
        let s = strike(&round, *perfect, presses);
        // A round is over at its press or its timeout; later than `now` it is still running.
        if s.at_ms >= now_ms && !(s.pressed && s.at_ms < now_ms) {
            return (done, Some(round));
        }
        start = s.at_ms + COOLDOWN_MS;
        done.push((round, s));
    }
    (done, None)
}

/// The level and band centre of a hold stage at `t_ms`, replayed from its press/release times.
pub fn hold_at(stage: &Stage, seed: u32, stage_no: usize, edges: &[u32], t_ms: u32) -> Option<(f32, f32)> {
    let Stage::Hold { rise, fall, drift, .. } = stage else { return None };
    let phase = std::f32::consts::TAU * unit(seed, stage_no as u32, 99);
    let centre = |t: u32| 0.6 + drift * 0.22 * (t as f32 / 1800.0 + phase).sin();
    let step = 20u32;
    let mut level = 0.2f32;
    let mut t = 0u32;
    while t < t_ms {
        // Held when an odd number of edges have passed: down, up, down, up...
        let held = edges.iter().filter(|e| **e <= t).count() % 2 == 1;
        let dt = step as f32 / 1000.0;
        level = (level + if held { rise * dt } else { -fall * dt }).clamp(0.0, 1.0);
        t += step;
    }
    Some((level, centre(t_ms)))
}

fn hold_score(stage: &Stage, seed: u32, stage_no: usize, edges: &[u32]) -> f32 {
    let Stage::Hold { duration_ms, band, rise, fall, drift, .. } = stage else { return 0.0 };
    let phase = std::f32::consts::TAU * unit(seed, stage_no as u32, 99);
    let step = 20u32;
    let (mut level, mut t, mut inside, mut total) = (0.2f32, 0u32, 0u32, 0u32);
    while t < *duration_ms {
        let held = edges.iter().filter(|e| **e <= t).count() % 2 == 1;
        let dt = step as f32 / 1000.0;
        level = (level + if held { rise * dt } else { -fall * dt }).clamp(0.0, 1.0);
        let centre = 0.6 + drift * 0.22 * (t as f32 / 1800.0 + phase).sin();
        if (level - centre).abs() <= band / 2.0 {
            inside += 1;
        }
        total += 1;
        t += step;
    }
    inside as f32 / total.max(1) as f32
}

/// Total length of a stage if played to the end, ms (a timing stage's is the worst case).
pub fn stage_len_ms(stage: &Stage, seed: u32, stage_no: usize) -> u32 {
    match stage {
        Stage::Hold { duration_ms, .. } | Stage::Pick { duration_ms, .. } => *duration_ms,
        Stage::Timing { rounds, .. } => {
            let mut t = LEAD_IN_MS;
            for r in 0..*rounds as usize {
                if let Some(round) = round_of(stage, seed, stage_no, r, t) {
                    t += round.timeout_ms() + COOLDOWN_MS;
                }
            }
            t
        }
    }
}

/// Replay `inputs` against `spec`.
pub fn simulate(spec: &Spec, inputs: &[Vec<u32>]) -> Outcome {
    let mut out = Outcome::default();
    let mut total = 0.0;
    for (i, stage) in spec.stages.iter().enumerate() {
        let mine: &[u32] = inputs.get(i).map_or(&[], |v| v.as_slice());
        let share = match stage {
            Stage::Timing { rounds, .. } => {
                let (done, _) = timing_progress(stage, spec.seed, i, mine, u32::MAX);
                out.perfect = out.perfect.saturating_add(done.iter().filter(|(_, s)| s.perfect).count() as u8);
                done.iter().map(|(_, s)| s.score).sum::<f32>() / f32::from((*rounds).max(1))
            }
            Stage::Hold { .. } => hold_score(stage, spec.seed, i, mine),
            Stage::Pick { .. } => {
                let (share, perfect) = pick_score(stage, spec.seed, i, mine);
                out.perfect = out.perfect.saturating_add(perfect);
                share
            }
        };
        out.stages.push((share * 100.0).round() as u8);
        total += share;
    }
    out.score = (total / spec.stages.len().max(1) as f32 * 100.0).round() as u8;
    out
}

/// The standard minigame for a profession, seeded (the server may change any number: these are
/// starting points for its content).
pub fn preset(kind: &str, seed: u32) -> Option<Spec> {
    let timing = |rounds, period_ms, zone, perfect, shrink, speed_up, hidden, label: &str| Stage::Timing { rounds, period_ms, zone, perfect, shrink, speed_up, hidden, label: label.into() };
    let hold = |duration_ms, band, rise, fall, drift, label: &str| Stage::Hold { duration_ms, band, rise, fall, drift, label: label.into() };
    let (title, stages) = match kind {
        "herbalism" => ("Precision harvest", vec![timing(3, 1400, 0.24, 0.07, 0.15, 0.15, false, "Cut")]),
        "harvest" => ("Harvest", vec![Stage::Pick { duration_ms: 10_000, plants: 12, ripe: 5, thorns: 3, window_ms: 2000, label: "Pick what is ripe".into() }]),
        "scavenging" => ("Search", vec![timing(4, 1300, 0.16, 0.05, 0.0, 0.05, true, "Probe")]),
        "salvaging" => ("Salvage", vec![timing(4, 1700, 0.2, 0.06, 0.05, 0.0, false, "Loosen")]),
        "smithing" => ("Forge", vec![timing(5, 1100, 0.17, 0.05, 0.08, 0.12, false, "Strike")]),
        "cooking" => ("Cooking", vec![hold(9000, 0.26, 0.55, 0.35, 0.6, "Heat")]),
        "fishing" => ("Fishing", vec![hold(8000, 0.3, 0.7, 0.5, 1.0, "Tension")]),
        "farming" => ("Farming", vec![timing(2, 1500, 0.26, 0.08, 0.1, 0.1, false, "Plant"), hold(5000, 0.32, 0.5, 0.3, 0.0, "Water"), timing(2, 1300, 0.22, 0.07, 0.1, 0.1, false, "Harvest")]),
        _ => return None,
    };
    Some(Spec { kind: kind.into(), title: title.into(), seed, stages })
}

pub const KINDS: [&str; 8] = ["herbalism", "harvest", "scavenging", "salvaging", "smithing", "cooking", "fishing", "farming"];

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses that land every round dead centre: replay the spec to find the moments.
    fn perfect_presses(spec: &Spec) -> Vec<Vec<u32>> {
        spec.stages
            .iter()
            .enumerate()
            .map(|(i, st)| match st {
                Stage::Timing { rounds, perfect, .. } => {
                    let mut presses = Vec::new();
                    let mut start = LEAD_IN_MS;
                    for r in 0..*rounds as usize {
                        let round = round_of(st, spec.seed, i, r, start).unwrap();
                        // Search the round's first sweep for the instant the cursor is on the centre.
                        let t = (0..round.timeout_ms()).find(|t| (round.cursor(*t as f32) - round.center).abs() <= perfect / 4.0).unwrap();
                        presses.push(start + t);
                        start += t + COOLDOWN_MS;
                    }
                    presses
                }
                // Each ripe plant the moment it ripens.
                Stage::Pick { .. } => {
                    let mut field: Vec<(u32, usize)> = patch(st, spec.seed, i).iter().enumerate().filter_map(|(n, p)| p.ripe_ms.map(|r| (r, n))).collect();
                    field.sort();
                    field.into_iter().flat_map(|(r, n)| [r, n as u32]).collect()
                }
                Stage::Hold { .. } => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn picking_ripe_plants_scores_and_thorns_and_unripe_cost() {
        let spec = preset("harvest", 9).unwrap();
        let st = &spec.stages[0];
        let field = patch(st, 9, 0);
        assert_eq!(field.len(), 12);
        assert_eq!(field.iter().filter(|p| p.thorn).count(), 3);
        assert_eq!(field.iter().filter(|p| p.ripe_ms.is_some()).count(), 5);
        assert!(field.iter().all(|p| (0.0..=1.0).contains(&p.at[0]) && (0.0..=1.0).contains(&p.at[1])));
        let clean = perfect_presses(&spec);
        let o = simulate(&spec, &clean);
        assert_eq!((o.score, o.perfect), (100, 5));
        // The thorned plants instead: nothing.
        let thorny: Vec<u32> = field.iter().enumerate().filter(|(_, p)| p.thorn).flat_map(|(i, _)| [800, i as u32]).collect();
        assert_eq!(simulate(&spec, &[thorny]).score, 0);
        // Picking one plant twice counts once; picks after the end count for nothing.
        let mut twice = clean[0].clone();
        twice.extend_from_slice(&clean[0][..2]);
        assert_eq!(simulate(&spec, &[twice]).score, 100);
        assert_eq!(simulate(&spec, &[vec![20_000, 0]]).score, 0);
    }

    #[test]
    fn dead_centre_presses_are_perfect_and_no_presses_score_nothing() {
        for kind in ["herbalism", "scavenging", "salvaging", "smithing"] {
            let spec = preset(kind, 7).unwrap();
            let o = simulate(&spec, &perfect_presses(&spec));
            assert_eq!(o.score, 100, "{kind}");
            assert!(o.perfect >= 3, "{kind}: {}", o.perfect);
            assert_eq!(simulate(&spec, &[]).score, 0, "{kind}");
        }
    }

    #[test]
    fn presses_outside_the_zone_or_before_the_round_do_not_count() {
        let spec = preset("herbalism", 3).unwrap();
        // Before the lead-in ends nothing counts.
        assert_eq!(simulate(&spec, &[vec![100, 200, 300]]).score, 0);
        // Mashing: the first press of each round counts, wherever the cursor is.
        let mash: Vec<u32> = (0..60).map(|i| 800 + i * 100).collect();
        assert!(simulate(&spec, &[mash]).score < 100);
    }

    #[test]
    fn holding_to_keep_the_band_beats_never_pressing() {
        let spec = preset("cooking", 11).unwrap();
        let idle = simulate(&spec, &[vec![]]).score;
        // Pulse: hold 600 ms, release 600 ms, over and over.
        let edges: Vec<u32> = (0..8).flat_map(|i| [i * 1200 + 400, i * 1200 + 1000]).collect();
        let pulsed = simulate(&spec, &[edges]).score;
        assert!(pulsed > idle, "{pulsed} vs {idle}");
        let (level, _) = hold_at(&spec.stages[0], spec.seed, 0, &[], 0).unwrap();
        assert!((level - 0.2).abs() < 1e-6);
    }

    #[test]
    fn farming_chains_its_stages_and_the_spec_survives_json() {
        let spec = preset("farming", 5).unwrap();
        assert_eq!(spec.stages.len(), 3);
        let start = Start { id: 9, node: 20042, spec: spec.clone() };
        let text = serde_json::to_string(&start).unwrap();
        let back: Start = serde_json::from_str(&text).unwrap();
        assert_eq!(back, start);
        assert_eq!(simulate(&spec, &[]).stages.len(), 3);
        assert!(preset("juggling", 1).is_none());
        assert!(KINDS.iter().all(|k| preset(k, 1).is_some()));
    }

    #[test]
    fn the_same_seed_always_plays_the_same() {
        let a = preset("smithing", 42).unwrap();
        let b = preset("smithing", 42).unwrap();
        assert_eq!(a, b);
        let ra = round_of(&a.stages[0], 42, 0, 2, 0).unwrap();
        let rb = round_of(&b.stages[0], 42, 0, 2, 0).unwrap();
        assert_eq!(ra, rb);
        assert_ne!(round_of(&a.stages[0], 43, 0, 2, 0).unwrap().center, ra.center);
    }
}
