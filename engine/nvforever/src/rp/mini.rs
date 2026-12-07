//! Profession minigames, native: the widget that plays an `nvf_coop::mini` spec in Fallout's
//! colours over the world, which keeps running behind it (nobody is held, no menu opens).
//!
//! The server sends a `MINI` item (`mini::Start`); this plays it: **E** strikes (timing stages)
//! or holds (hold stages), the pointer picks (a pick stage's patch, drawn as a bed of plants
//! whose fruit swells, ripens with a glow and a running-out bar, and wilts), **Esc** walks away. The game's own movement keys are held for it as
//! for the chat line (`TextFieldOpen`), so a press never also works the object or jumps.
//! When the last stage is over the player's inputs go back to the server (`mini::Done`), which
//! replays them through `mini::simulate` for the outcome: this module only presents.
//!
//! Development: the `mini` verb of the dev channel starts a preset locally and presses (or
//! picks plant `n`) for it, so the whole widget can be checked without a server.

use super::ui::RpUiSet;
use crate::coop::Coop;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use nvf_coop::mini::{self, Done, Growth, Outcome, Spec, Stage, Start};
use nvf_coop::rp::{self, kind};
use nvf_play::console::ConsoleCall;
use nvf_play::script::ScriptState;
use std::time::{Duration, Instant};

/// The panel's width in pixels, and how long a result stays up.
const PANEL_W: f32 = 480.0;
const RESULT_SHOWN: Duration = Duration::from_millis(3200);
const AMBER: (f32, f32, f32) = (1.0, 0.76, 0.28);
/// A pick stage's bed, its frame's header, a plant's size and how close a click must land.
const BED_W: f32 = 620.0;
const BED_H: f32 = 330.0;
const BED_PAD: f32 = 44.0;
const HEADER_H: f32 = 74.0;
const PLANT: f32 = 54.0;
const FLOAT_SHOWN: Duration = Duration::from_millis(1100);

/// The bed's top-left corner in a window `w` by `h`.
fn bed_at(w: f32, h: f32) -> Vec2 {
    Vec2::new(((w - BED_W) / 2.0).round(), ((h - BED_H) / 2.0 + HEADER_H / 2.0).round())
}

/// Where plant `at` grows in the window.
fn plant_at(w: f32, h: f32, at: [f32; 2]) -> Vec2 {
    let b = bed_at(w, h);
    Vec2::new(b.x + BED_PAD + at[0] * (BED_W - 2.0 * BED_PAD), b.y + BED_PAD + at[1] * (BED_H - 2.0 * BED_PAD))
}

/// A minigame being played.
pub struct Run {
    pub id: u32,
    /// The node the minigame is played at (the server's key; 0 for a local run).
    pub node: u32,
    pub spec: Spec,
    pub stage: usize,
    stage_start: Instant,
    /// Per stage: press times (timing) or press/release edges (hold), ms from the stage's start.
    pub inputs: Vec<Vec<u32>>,
    held: bool,
    /// Set when the last stage ended: the outcome, and when.
    pub outcome: Option<(Outcome, Instant)>,
    /// What the player just did, for the line over the bar: text, when, score 0-1.
    feedback: Option<(String, Instant, f32)>,
    /// A zone shown after a probe, for a hidden-zone stage: centre, width, when.
    revealed: Option<(f32, f32, Instant)>,
    /// Picks of a pick stage, for the word that rises from the plant: plant, word, when, score.
    picked_fx: Vec<(usize, &'static str, Instant, f32)>,
    /// Played from the development channel: the outcome is kept, not sent.
    local: bool,
}

#[derive(Resource, Default)]
pub struct RpMini {
    pub inbox: Vec<Vec<u8>>,
    pub active: Option<Run>,
    /// The last outcome, for the dev channel.
    pub last: Option<(Outcome, bool)>,
    /// Presses asked for from outside: true down, false up.
    pub injected: Vec<bool>,
    /// Plants picked from outside (a pick stage).
    pub injected_picks: Vec<usize>,
    pub started: u32,
}

impl RpMini {
    /// Start `spec` (a minigame already running is left alone).
    pub fn start(&mut self, id: u32, node: u32, spec: Spec, local: bool) -> bool {
        if self.active.is_some() {
            return false;
        }
        info!("rp: minigame {} ({}): {} stage(s)", spec.kind, spec.title, spec.stages.len());
        let n = spec.stages.len();
        self.active = Some(Run { id, node, spec, stage: 0, stage_start: Instant::now(), inputs: vec![Vec::new(); n], held: false, outcome: None, feedback: None, revealed: None, picked_fx: Vec::new(), local });
        self.started += 1;
        true
    }

    /// A preset for the development channel.
    pub fn dev_start(&mut self, kind: &str, seed: u32) -> Result<(), String> {
        let spec = mini::preset(kind, seed).ok_or_else(|| format!("no minigame {kind:?}; one of {:?}", mini::KINDS))?;
        if self.start(self.started + 1, 0, spec, true) { Ok(()) } else { Err("a minigame is already running".into()) }
    }

    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    /// A pick stage's patch is on screen (played, or showing its result): the pointer is free.
    pub fn picking(&self) -> bool {
        self.active.as_ref().is_some_and(|r| matches!(r.spec.stages.get(r.stage), Some(Stage::Pick { .. })))
    }

    pub fn report(&self) -> serde_json::Value {
        let run = self.active.as_ref().map(|r| {
            let t = r.stage_start.elapsed().as_millis() as u32;
            let view = match r.spec.stages.get(r.stage) {
                Some(st @ Stage::Timing { .. }) => {
                    let (done, cur) = mini::timing_progress(st, r.spec.seed, r.stage, &r.inputs[r.stage], t);
                    serde_json::json!({ "mech": "timing", "rounds_done": done.len(), "scores": done.iter().map(|(_, s)| s.score).collect::<Vec<_>>(), "round_active": cur.is_some() })
                }
                Some(st @ Stage::Hold { .. }) => {
                    let (level, centre) = mini::hold_at(st, r.spec.seed, r.stage, &r.inputs[r.stage], t).unwrap_or_default();
                    serde_json::json!({ "mech": "hold", "level": level, "band_centre": centre, "held": r.held })
                }
                Some(st @ Stage::Pick { window_ms, .. }) => {
                    let field = mini::patch(st, r.spec.seed, r.stage);
                    let ripe: Vec<usize> = field.iter().enumerate().filter(|(_, p)| matches!(p.growth(t, *window_ms), Growth::Ripe(_))).map(|(i, _)| i).collect();
                    let picks = mini::picks(st, r.spec.seed, r.stage, &r.inputs[r.stage]);
                    serde_json::json!({ "mech": "pick", "plants": field.len(), "ripe_now": ripe, "picked": picks.iter().map(|p| serde_json::json!({ "plant": p.plant, "score": p.score })).collect::<Vec<_>>() })
                }
                None => serde_json::json!({}),
            };
            serde_json::json!({ "kind": r.spec.kind, "id": r.id, "node": r.node, "stage": r.stage, "stages": r.spec.stages.len(), "t_ms": t, "view": view, "outcome": r.outcome.as_ref().map(|(o, _)| o) })
        });
        serde_json::json!({ "active": run, "last": self.last.as_ref().map(|(o, local)| serde_json::json!({ "outcome": o, "local": local })), "started": self.started })
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Part {
    Root,
    Zone,
    Perfect,
    Cursor,
}

/// The parts of a pick stage's bed, rebuilt for each pick stage.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Bed {
    Root,
    Frame,
    Soil,
    Clock,
    Title,
    Hint,
    Tally,
    Verdict,
    Plant(usize),
    Leaf(usize),
    Fruit(usize),
    Ripeness(usize),
    Word(usize),
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Label {
    Title,
    Info,
    Feedback,
}

pub struct RpMiniPlugin;

impl Plugin for RpMiniPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpMini>()
            .add_systems(Update, take.in_set(nvf_play::PlaySet::Sync))
            .add_systems(Update, (play, draw, draw_bed).chain().in_set(RpUiSet::Chat));
    }
}

fn sound(script: &mut Option<ResMut<ScriptState>>, name: &str) {
    if let Some(st) = script.as_deref_mut() {
        st.console.push(ConsoleCall { line: format!("playsound {name}"), selected: None, active_quest: None });
    }
}

/// The server's `MINI` items: a minigame to play.
fn take(mut m: ResMut<RpMini>) {
    for item in std::mem::take(&mut m.inbox) {
        let Some((_, text)) = rp::decode_text(&item) else { continue };
        match serde_json::from_str::<Start>(&text) {
            Ok(s) => {
                // A game that is only showing its result is over: the next one starts now (the
                // server does not send another while one is being played).
                if let Some((out, local)) = m.active.as_ref().and_then(|r| r.outcome.as_ref().map(|(o, _)| (o.clone(), r.local))) {
                    m.last = Some((out, local));
                    m.active = None;
                }
                if !m.start(s.id, s.node, s.spec, false) {
                    warn!("rp: minigame {} asked for while one is running", s.id);
                }
            }
            Err(e) => warn!("rp: a minigame could not be read: {e}"),
        }
    }
}

/// Input, the stages' clock, and the result.
fn play(
    mut m: ResMut<RpMini>,
    (keys, mouse, windows): Inputs,
    mut coop: Option<ResMut<Coop>>,
    mut script: Option<ResMut<ScriptState>>,
) {
    let injected = std::mem::take(&mut m.injected);
    let injected_picks = std::mem::take(&mut m.injected_picks);
    let Some(run) = m.active.as_mut() else { return };
    let now = Instant::now();
    // Off the server (disconnected): a server's minigame ends with nothing sent.
    if !run.local && coop.as_deref().is_none_or(|c| c.rp_view().id.is_none()) {
        info!("rp: minigame {} dropped: not connected", run.spec.kind);
        m.active = None;
        return;
    }
    if let Some((out, at)) = run.outcome.clone() {
        // The result stays until its time is up, or a key or click dismisses it.
        let dismissed = at.elapsed() >= Duration::from_millis(400) && (keys.just_pressed(KeyCode::Escape) || keys.just_pressed(KeyCode::KeyE) || mouse.just_pressed(MouseButton::Left));
        if dismissed || at.elapsed() >= RESULT_SHOWN {
            let local = run.local;
            info!("rp: minigame over: score {} ({} perfect)", out.score, out.perfect);
            m.last = Some((out, local));
            m.active = None;
        }
        return;
    }
    let t = run.stage_start.elapsed().as_millis() as u32;
    let stage = run.spec.stages[run.stage].clone();
    let down = keys.just_pressed(KeyCode::KeyE) || injected.iter().any(|d| *d);
    let up = keys.just_released(KeyCode::KeyE) || injected.iter().any(|d| !*d);
    let cancel = keys.just_pressed(KeyCode::Escape);
    let finished_stage = match &stage {
        Stage::Timing { hidden, perfect, .. } => {
            if down {
                run.inputs[run.stage].push(t);
                let (done, _) = mini::timing_progress(&stage, run.spec.seed, run.stage, &run.inputs[run.stage], t + 1);
                if let Some((round, s)) = done.last().filter(|(_, s)| s.pressed && s.at_ms == t) {
                    let text = if s.perfect { "PERFECT" } else if s.score > 0.0 { "Good" } else { "Miss" };
                    run.feedback = Some((text.into(), now, s.score));
                    if *hidden {
                        run.revealed = Some((round.center, round.width, now));
                    }
                    sound(&mut script, if s.score > 0.0 { "UIMenuOK" } else { "UIMenuCancel" });
                    let _ = perfect;
                }
            }
            let (_, cur) = mini::timing_progress(&stage, run.spec.seed, run.stage, &run.inputs[run.stage], t);
            cur.is_none()
        }
        Stage::Hold { duration_ms, .. } => {
            if down && !run.held {
                run.held = true;
                run.inputs[run.stage].push(t);
            }
            if up && run.held {
                run.held = false;
                run.inputs[run.stage].push(t);
            }
            t >= *duration_ms
        }
        Stage::Pick { duration_ms, window_ms, .. } => {
            let field = mini::patch(&stage, run.spec.seed, run.stage);
            let mut clicked: Vec<usize> = injected_picks;
            if mouse.just_pressed(MouseButton::Left) {
                if let Some((win, cursor)) = windows.single().ok().and_then(|w| w.cursor_position().map(|c| (w, c))) {
                    let near = field
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (i, plant_at(win.width(), win.height(), p.at).distance(cursor)))
                        .filter(|(_, d)| *d <= PLANT * 0.6)
                        .min_by(|a, b| a.1.total_cmp(&b.1));
                    clicked.extend(near.map(|(i, _)| i));
                }
            }
            for i in clicked {
                let before = mini::picks(&stage, run.spec.seed, run.stage, &run.inputs[run.stage]).len();
                run.inputs[run.stage].extend([t, i as u32]);
                let after = mini::picks(&stage, run.spec.seed, run.stage, &run.inputs[run.stage]);
                match after.last().filter(|_| after.len() > before) {
                    Some(p) => {
                        let word = match p.score {
                            _ if p.perfect => "Perfect",
                            x if x >= 1.0 => "Clean",
                            x if x > 0.0 => "Late",
                            x if x <= -1.0 => "Thorns!",
                            x if x <= -0.5 => "Bruised",
                            _ => "Wilted",
                        };
                        run.picked_fx.push((i, word, now, p.score));
                        sound(&mut script, if p.score > 0.0 { "UIMenuOK" } else { "UIMenuCancel" });
                    }
                    // Not a pick (picked already): the input is dropped.
                    None => {
                        let n = run.inputs[run.stage].len();
                        run.inputs[run.stage].truncate(n - 2);
                    }
                }
            }
            // Over at its time, or once every plant that ripens is picked or wilted.
            let picked = mini::picks(&stage, run.spec.seed, run.stage, &run.inputs[run.stage]);
            let settled = field.iter().enumerate().filter_map(|(i, p)| p.ripe_ms.map(|r| (i, r))).all(|(i, r)| picked.iter().any(|q| q.plant == i) || t >= r + window_ms);
            t >= *duration_ms || settled
        }
    };
    if cancel {
        info!("rp: minigame {} walked away from", run.spec.kind);
        let done = Done { id: run.id, inputs: run.inputs.clone(), aborted: true };
        let local = run.local;
        m.active = None;
        if !local {
            send(coop.as_deref_mut(), &done);
        }
        return;
    }
    if finished_stage {
        if run.held {
            run.held = false;
            run.inputs[run.stage].push(t);
        }
        run.stage += 1;
        run.stage_start = now;
        if run.stage >= run.spec.stages.len() {
            run.stage = run.spec.stages.len() - 1;
            let out = mini::simulate(&run.spec, &run.inputs);
            run.feedback = Some((if out.score >= 90 { "Masterful".into() } else if out.score >= 60 { "Well done".into() } else if out.score > 0 { "Rough work".into() } else { "Nothing to show".into() }, now, out.score as f32 / 100.0));
            sound(&mut script, if out.score > 0 { "UIMenuOK" } else { "UIMenuCancel" });
            let done = Done { id: run.id, inputs: run.inputs.clone(), aborted: false };
            if !run.local {
                send(coop.as_deref_mut(), &done);
            }
            run.outcome = Some((out, now));
        }
    }
}

fn send(coop: Option<&mut Coop>, done: &Done) {
    let Some(coop) = coop else { return };
    if let Ok(text) = serde_json::to_string(done) {
        if !coop.rp_send(rp::encode_text(kind::MINI, &text)) {
            warn!("rp: the minigame's result was not sent (no stream)");
        }
    }
}

fn colour(a: f32) -> Color {
    Color::srgba(AMBER.0, AMBER.1, AMBER.2, a)
}

/// The panel: a title, the bar with its zone and cursor (a hold stage's level is the cursor, its
/// band the zone), a line for what just happened, and the controls.
fn draw(
    mut commands: Commands,
    m: Res<RpMini>,
    mut parts: Query<(&Part, &mut Node, &mut BackgroundColor)>,
    mut labels: Query<(&Label, &mut Text, &mut TextColor)>,
    mut spawned: Local<bool>,
) {
    if !*spawned {
        *spawned = true;
        commands
            .spawn((
                Part::Root,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    bottom: Val::Percent(17.0),
                    width: Val::Px(PANEL_W),
                    margin: UiRect::left(Val::Px(-PANEL_W / 2.0)),
                    padding: UiRect::all(Val::Px(12.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    display: Display::None,
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.04, 0.04, 0.03, 0.74)),
            ))
            .with_children(|p| {
                let text = |l: Label, size: f32| (l, Text::new(""), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(colour(1.0)), TextShadow::default());
                p.spawn(text(Label::Title, 22.0));
                p.spawn(text(Label::Feedback, 24.0));
                p.spawn((Node { width: Val::Percent(100.0), height: Val::Px(26.0), ..default() }, BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.10)))).with_children(|t| {
                    let abs = |l: f32, w: f32| Node { position_type: PositionType::Absolute, left: Val::Percent(l), width: Val::Percent(w), top: Val::Px(0.0), bottom: Val::Px(0.0), ..default() };
                    t.spawn((Part::Zone, abs(40.0, 20.0), BackgroundColor(Color::srgba(AMBER.0, AMBER.1, AMBER.2, 0.35))));
                    t.spawn((Part::Perfect, abs(47.0, 6.0), BackgroundColor(Color::srgba(1.0, 0.95, 0.75, 0.85))));
                    t.spawn((Part::Cursor, Node { position_type: PositionType::Absolute, left: Val::Percent(0.0), width: Val::Px(5.0), top: Val::Px(-4.0), bottom: Val::Px(-4.0), margin: UiRect::left(Val::Px(-2.5)), ..default() }, BackgroundColor(Color::srgb(1.0, 1.0, 0.94))));
                });
                p.spawn(text(Label::Info, 15.0));
            });
        return;
    }
    let Some(run) = m.active.as_ref() else {
        for (part, mut node, _) in &mut parts {
            if *part == Part::Root && node.display != Display::None {
                node.display = Display::None;
            }
        }
        return;
    };
    let stage = &run.spec.stages[run.stage];
    let t = run.stage_start.elapsed().as_millis() as u32;
    // The bar for this instant: (cursor, zone centre, zone width, perfect width, zone visible, info).
    let (cursor, centre, width, perfect, zone_alpha, info) = match stage {
        Stage::Timing { rounds, perfect, hidden, label, .. } => {
            let (done, cur) = mini::timing_progress(stage, run.spec.seed, run.stage, &run.inputs[run.stage], t);
            let n = done.len().min(*rounds as usize);
            match cur {
                Some(r) => {
                    let live = t >= r.start_ms;
                    let reveal = run.revealed.filter(|(_, _, at)| at.elapsed() < Duration::from_millis(700));
                    let (c, w, a) = match (*hidden, reveal) {
                        (true, Some((c, w, _))) => (c, w, 0.5),
                        (true, None) => (r.center, r.width, 0.0),
                        (false, _) => (r.center, r.width, if live { 0.5 } else { 0.2 }),
                    };
                    let p = if *hidden && reveal.is_none() { 0.0 } else { *perfect };
                    (if live { r.cursor((t - r.start_ms) as f32) } else { 0.0 }, c, w, p, a, format!("{label}  {}/{}    [E] strike   [Esc] walk away", n + 1, rounds))
                }
                None => {
                    let last = done.last().map(|(r, _)| *r);
                    (0.0, last.map_or(0.5, |r| r.center), last.map_or(0.2, |r| r.width), 0.0, 0.0, format!("{label}  {rounds}/{rounds}"))
                }
            }
        }
        Stage::Hold { band, label, duration_ms, .. } => {
            let (level, centre) = mini::hold_at(stage, run.spec.seed, run.stage, &run.inputs[run.stage], t).unwrap_or((0.0, 0.5));
            let left = duration_ms.saturating_sub(t) as f32 / 1000.0;
            (level, centre, *band, 0.0, 0.5, format!("{label}  hold [E] to raise, let go to lower: keep it in the band   {left:.0}s"))
        }
        Stage::Pick { .. } => (0.0, 0.5, 0.0, 0.0, 0.0, String::new()),
    };
    let bar = !matches!(stage, Stage::Pick { .. });
    let stages = run.spec.stages.len();
    let title = if stages > 1 { format!("{}  ({}/{})", run.spec.title, run.stage + 1, stages) } else { run.spec.title.clone() };
    for (part, mut node, mut bg) in &mut parts {
        match part {
            Part::Root => node.display = if bar { Display::Flex } else { Display::None },
            Part::Zone => {
                node.left = Val::Percent(((centre - width / 2.0) * 100.0).max(0.0));
                node.width = Val::Percent(width * 100.0);
                bg.0 = Color::srgba(AMBER.0, AMBER.1, AMBER.2, zone_alpha * 0.78);
            }
            Part::Perfect => {
                node.left = Val::Percent(((centre - perfect / 2.0) * 100.0).max(0.0));
                node.width = Val::Percent(perfect * 100.0);
                bg.0 = Color::srgba(1.0, 0.95, 0.75, if zone_alpha > 0.0 { 0.85 } else { 0.0 });
            }
            Part::Cursor => node.left = Val::Percent(cursor * 100.0),
        }
    }
    for (label, mut text, mut tc) in &mut labels {
        match label {
            Label::Title => text.0 = title.clone(),
            Label::Info => {
                text.0 = match &run.outcome {
                    Some((o, _)) => format!("Score {}   {} perfect", o.score, o.perfect),
                    None => info.clone(),
                }
            }
            Label::Feedback => {
                let fade = run.feedback.as_ref().map_or(0.0, |(_, at, _)| (1.0 - (at.elapsed().as_secs_f32() - 1.4) / 0.6).clamp(0.0, 1.0));
                text.0 = run.feedback.as_ref().map(|(s, _, _)| s.clone()).unwrap_or_default();
                let good = run.feedback.as_ref().map_or(0.0, |(_, _, s)| *s);
                tc.0 = if good >= 0.95 { Color::srgba(1.0, 0.92, 0.45, fade) } else if good > 0.0 { colour(fade) } else { Color::srgba(0.9, 0.35, 0.3, fade) };
            }
        }
    }
}

/// The minigame's keys, mouse and window.
type Inputs<'w, 's> = (Res<'w, ButtonInput<KeyCode>>, Res<'w, ButtonInput<MouseButton>>, Query<'w, 's, &'static Window, With<PrimaryWindow>>);

/// A bed part and what of it is drawn.
type BedParts = (&'static Bed, &'static mut Node, Option<&'static mut BackgroundColor>, Option<&'static mut BorderColor>, Option<&'static mut Text>, Option<&'static mut TextColor>, Option<&'static mut UiTransform>);

/// The parts of a bed: absolutely placed, ignoring the pointer.
fn at(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node { position_type: PositionType::Absolute, left: Val::Px(x), top: Val::Px(y), width: Val::Px(w), height: Val::Px(h), ..default() }
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color::srgba(r, g, b, a)
}

fn mix(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// A pick stage: a framed bed of plants over the world. Each plant is leaves round a bush with a
/// fruit that swells as it nears ripeness, glows and pulses while ripe (a bar under it runs out
/// before it wilts), browns and droops wilted; thorned plants are edged in red. The plant under
/// the pointer is lit; a pick pops the plant and a word rises from where it grew.
fn draw_bed(mut commands: Commands, m: Res<RpMini>, windows: Query<&Window, With<PrimaryWindow>>, roots: Query<(Entity, &Bed)>, mut parts: Query<BedParts>, mut built: Local<Option<(u32, usize)>>) {
    let pick = m.active.as_ref().filter(|r| matches!(r.spec.stages.get(r.stage), Some(Stage::Pick { .. })));
    let want = pick.map(|r| (r.id, r.stage));
    if *built != want {
        for (e, b) in &roots {
            if *b == Bed::Root {
                commands.entity(e).despawn();
            }
        }
        *built = want;
        let Some(run) = pick else { return };
        let stage = &run.spec.stages[run.stage];
        let field = mini::patch(stage, run.spec.seed, run.stage);
        let text = |b: Bed, s: &str, px: f32, c: Color| (b, Node { position_type: PositionType::Absolute, ..default() }, Text::new(s), TextFont { font_size: FontSize::Px(px), ..default() }, TextColor(c), TextShadow { offset: Vec2::splat(1.5), color: rgba(0.0, 0.0, 0.0, 0.9) }, Pickable::IGNORE);
        let label = match stage {
            Stage::Pick { label, .. } => label.clone(),
            _ => String::new(),
        };
        commands
            .spawn((Bed::Root, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(rgba(0.0, 0.0, 0.0, 0.28)), GlobalZIndex(28), Pickable::IGNORE))
            .with_children(|p| {
                p.spawn((Bed::Frame, at(0.0, 0.0, BED_W + 32.0, BED_H + HEADER_H + 52.0), BackgroundColor(rgba(0.05, 0.045, 0.035, 0.94)), BorderColor::all(colour(0.55)), Pickable::IGNORE)).insert(Node {
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(8.0)),
                    ..at(0.0, 0.0, BED_W + 32.0, BED_H + HEADER_H + 52.0)
                });
                p.spawn(text(Bed::Title, &run.spec.title, 26.0, colour(1.0)));
                p.spawn(text(Bed::Hint, &format!("{label}. Mind the thorns.   [Esc] leave"), 14.0, colour(0.7)));
                p.spawn((Bed::Clock, at(0.0, 0.0, BED_W, 6.0), BackgroundColor(colour(0.85)), Pickable::IGNORE));
                p.spawn((Bed::Soil, Node { border: UiRect::all(Val::Px(1.0)), border_radius: BorderRadius::all(Val::Px(4.0)), ..at(0.0, 0.0, BED_W, BED_H) }, BackgroundColor(rgba(0.17, 0.115, 0.07, 1.0)), BorderColor::all(rgba(0.45, 0.32, 0.16, 0.8)), Pickable::IGNORE))
                    .with_children(|soil| {
                        // Furrows across the bed.
                        for r in 0..5 {
                            let y = BED_PAD * 0.6 + r as f32 * (BED_H - BED_PAD * 1.2) / 4.0;
                            soil.spawn((BackgroundColor(rgba(0.11, 0.07, 0.04, 0.9)), Node { border_radius: BorderRadius::all(Val::Px(3.0)), ..at(10.0, y, BED_W - 20.0, 5.0) }, Pickable::IGNORE));
                        }
                    });
                for (i, plant) in field.iter().enumerate() {
                    // Leaves round the bush, turned a little differently for each plant.
                    let turn = plant.at[0] * 90.0 + plant.at[1] * 40.0;
                    for (k, deg) in [-30.0f32, 30.0, 90.0, 150.0, 210.0].iter().enumerate() {
                        let (w, h) = (PLANT * 0.62, PLANT * 0.24);
                        p.spawn((
                            Bed::Leaf(i),
                            Node { border_radius: BorderRadius::all(Val::Px(h / 2.0)), ..at(0.0, 0.0, w, h) },
                            BackgroundColor(rgba(0.24, 0.33, 0.14, 1.0)),
                            UiTransform::from_rotation(Rot2::degrees(deg + turn + k as f32 * 7.0)),
                            Pickable::IGNORE,
                        ));
                    }
                    p.spawn((Bed::Plant(i), Node { border: UiRect::all(Val::Px(2.0)), border_radius: BorderRadius::all(Val::Percent(50.0)), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..at(0.0, 0.0, PLANT, PLANT) }, BackgroundColor(rgba(0.3, 0.42, 0.18, 1.0)), BorderColor::all(rgba(0.0, 0.0, 0.0, 0.0)), UiTransform::default(), Pickable::IGNORE))
                        .with_children(|b| {
                            b.spawn((Bed::Fruit(i), Node { border_radius: BorderRadius::all(Val::Percent(50.0)), ..default() }, BackgroundColor(rgba(0.5, 0.6, 0.2, 1.0)), Pickable::IGNORE));
                        });
                    p.spawn((Bed::Ripeness(i), Node { border_radius: BorderRadius::all(Val::Px(2.0)), ..at(0.0, 0.0, PLANT, 4.0) }, BackgroundColor(rgba(1.0, 0.8, 0.35, 0.0)), Pickable::IGNORE));
                    p.spawn(text(Bed::Word(i), "", 20.0, colour(0.0)));
                }
                p.spawn(text(Bed::Tally, "", 16.0, colour(0.9)));
                p.spawn(text(Bed::Verdict, "", 40.0, colour(0.0)));
            });
        return;
    }
    let (Some(run), Ok(win)) = (pick, windows.single()) else { return };
    let Stage::Pick { duration_ms, window_ms, ripe, .. } = &run.spec.stages[run.stage] else { return };
    let stage = &run.spec.stages[run.stage];
    let t = run.stage_start.elapsed().as_millis() as u32;
    // Once over, the bed stands still at its last instant behind the verdict.
    let t = if run.outcome.is_some() { t.min(*duration_ms) } else { t };
    let (w, h) = (win.width(), win.height());
    let bed = bed_at(w, h);
    let field = mini::patch(stage, run.spec.seed, run.stage);
    let picks = mini::picks(stage, run.spec.seed, run.stage, &run.inputs[run.stage]);
    let cursor = win.cursor_position();
    let hover = cursor.and_then(|c| {
        field
            .iter()
            .enumerate()
            .filter(|(i, _)| !picks.iter().any(|p| p.plant == *i))
            .map(|(i, p)| (i, plant_at(w, h, p.at).distance(c)))
            .filter(|(_, d)| *d <= PLANT * 0.6)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    let pulse = (t as f32 * 0.011).sin() * 0.5 + 0.5;
    let good = picks.iter().filter(|p| p.score > 0.0).count();
    for (part, mut node, bg, border, text, tc, xf) in &mut parts {
        match *part {
            Bed::Root => {}
            Bed::Frame => {
                node.left = Val::Px(bed.x - 16.0);
                node.top = Val::Px(bed.y - HEADER_H);
            }
            Bed::Title => {
                node.left = Val::Px(bed.x);
                node.top = Val::Px(bed.y - HEADER_H + 10.0);
            }
            Bed::Hint => {
                node.left = Val::Px(bed.x);
                node.top = Val::Px(bed.y - HEADER_H + 44.0);
            }
            Bed::Clock => {
                node.left = Val::Px(bed.x);
                node.top = Val::Px(bed.y - 12.0);
                let left = 1.0 - (t as f32 / *duration_ms as f32).clamp(0.0, 1.0);
                node.width = Val::Px(BED_W * left);
                if let Some(mut bg) = bg {
                    bg.0 = if left < 0.2 { rgba(0.95, 0.4, 0.25, 0.6 + 0.4 * pulse) } else { colour(0.85) };
                }
            }
            Bed::Soil => {
                node.left = Val::Px(bed.x);
                node.top = Val::Px(bed.y);
            }
            Bed::Tally => {
                node.left = Val::Px(bed.x);
                node.top = Val::Px(bed.y + BED_H + 10.0);
                if let Some(mut text) = text {
                    text.0 = format!("Picked {good} of {ripe}");
                }
            }
            Bed::Verdict => {
                if let (Some(mut text), Some(mut tc)) = (text, tc) {
                    match &run.outcome {
                        Some((o, at)) => {
                            let word = if o.score >= 90 { "Masterful harvest" } else if o.score >= 60 { "A good harvest" } else if o.score > 0 { "A poor harvest" } else { "Nothing worth keeping" };
                            text.0 = format!("{word}\n{} / 100", o.score);
                            let a = (at.elapsed().as_secs_f32() * 3.0).min(1.0);
                            tc.0 = if o.score >= 90 { rgba(1.0, 0.92, 0.45, a) } else if o.score > 0 { colour(a) } else { rgba(0.9, 0.35, 0.3, a) };
                            node.left = Val::Px(bed.x + BED_W / 2.0 - 170.0);
                            node.top = Val::Px(bed.y + BED_H / 2.0 - 40.0);
                        }
                        None => text.0.clear(),
                    }
                }
            }
            Bed::Plant(i) | Bed::Leaf(i) | Bed::Fruit(i) | Bed::Ripeness(i) | Bed::Word(i) => {
                let plant = &field[i];
                let c = plant_at(w, h, plant.at);
                let taken = picks.iter().find(|p| p.plant == i);
                let growth = plant.growth(t, *window_ms);
                let wilt = matches!(growth, Growth::Wilted);
                let lit = hover == Some(i) && run.outcome.is_none();
                // A picked plant pops off the bed.
                let pop = taken.map_or(1.0, |p| 1.0 - ((t.saturating_sub(p.at_ms)) as f32 / 180.0).min(1.0));
                let size = PLANT * if wilt { 0.82 } else { 1.0 } * if lit { 1.08 } else { 1.0 } * pop;
                let body = match growth {
                    Growth::Thorned => (0.2, 0.28, 0.15),
                    Growth::Wilted => (0.34, 0.27, 0.17),
                    _ if plant.ripe_ms.is_none() => (0.25, 0.33, 0.15),
                    _ => (0.3, 0.43, 0.18),
                };
                match *part {
                    Bed::Plant(_) => {
                        node.display = if pop > 0.0 { Display::Flex } else { Display::None };
                        node.width = Val::Px(size);
                        node.height = Val::Px(size);
                        node.left = Val::Px(c.x - size / 2.0);
                        node.top = Val::Px(c.y - size / 2.0);
                        if let Some(mut bg) = bg {
                            bg.0 = rgba(body.0, body.1, body.2, 1.0);
                        }
                        if let Some(mut b) = border {
                            *b = BorderColor::all(match growth {
                                _ if lit => rgba(1.0, 0.97, 0.85, 0.95),
                                Growth::Thorned => rgba(0.78, 0.16, 0.12, 1.0),
                                Growth::Ripe(_) => rgba(1.0, 0.78, 0.3, 0.35 + 0.55 * pulse),
                                _ => rgba(0.08, 0.1, 0.04, 0.7),
                            });
                        }
                        node.border = UiRect::all(Val::Px(if matches!(growth, Growth::Thorned | Growth::Ripe(_)) || lit { 3.0 } else { 2.0 }));
                    }
                    Bed::Leaf(_) => {
                        let lw = PLANT * 0.62 * size / PLANT;
                        let lh = PLANT * 0.24 * size / PLANT;
                        node.display = if pop > 0.0 { Display::Flex } else { Display::None };
                        node.width = Val::Px(lw);
                        node.height = Val::Px(lh);
                        // Centred on the bush; the turn spreads them round it.
                        node.left = Val::Px(c.x - lw * 0.1);
                        node.top = Val::Px(c.y - lh / 2.0);
                        if let Some(mut bg) = bg {
                            let leaf = match growth {
                                Growth::Thorned => (0.36, 0.2, 0.14),
                                Growth::Wilted => (0.3, 0.24, 0.14),
                                _ => (body.0 * 0.85, body.1 * 0.92, body.2 * 0.8),
                            };
                            bg.0 = rgba(leaf.0, leaf.1, leaf.2, 1.0);
                        }
                        if let Some(mut xf) = xf {
                            // Wilted leaves droop.
                            let r = xf.rotation;
                            if wilt && r.as_radians().abs() < 3.0 {
                                xf.rotation = Rot2::radians(r.as_radians() * 0.995 + 0.004);
                            }
                        }
                    }
                    Bed::Fruit(_) => {
                        let (fs, col) = match (growth, plant.ripe_ms) {
                            (Growth::Thorned, _) | (_, None) => (0.0, (0.0, 0.0, 0.0)),
                            (Growth::Ripe(_), _) => (PLANT * (0.46 + 0.05 * pulse), (1.0, 0.5 + 0.08 * pulse, 0.16)),
                            (Growth::Wilted, _) => (PLANT * 0.22, (0.36, 0.2, 0.12)),
                            (Growth::Growing, Some(r)) => {
                                let k = (t as f32 / r as f32).clamp(0.0, 1.0);
                                (PLANT * (0.1 + 0.26 * k), mix((0.55, 0.62, 0.25), (0.95, 0.62, 0.22), k * k))
                            }
                        };
                        let fs = fs * pop;
                        node.width = Val::Px(fs);
                        node.height = Val::Px(fs);
                        if let Some(mut bg) = bg {
                            bg.0 = rgba(col.0, col.1, col.2, if fs > 0.0 { 1.0 } else { 0.0 });
                        }
                    }
                    Bed::Ripeness(_) => {
                        let left = match growth {
                            Growth::Ripe(l) if taken.is_none() => l as f32 / *window_ms as f32,
                            _ => 0.0,
                        };
                        node.left = Val::Px(c.x - PLANT / 2.0);
                        node.top = Val::Px(c.y + PLANT / 2.0 + 6.0);
                        node.width = Val::Px(PLANT * left);
                        if let Some(mut bg) = bg {
                            bg.0 = if left < 0.35 { rgba(0.95, 0.42, 0.25, 0.95) } else { rgba(1.0, 0.85, 0.4, 0.95) };
                        }
                    }
                    Bed::Word(_) => {
                        let fx = run.picked_fx.iter().rev().find(|(p, ..)| *p == i).filter(|(_, _, at, _)| at.elapsed() < FLOAT_SHOWN);
                        if let (Some(mut text), Some(mut tc)) = (text, tc) {
                            match fx {
                                Some((_, word, at, score)) => {
                                    let k = at.elapsed().as_secs_f32() / FLOAT_SHOWN.as_secs_f32();
                                    text.0 = (*word).to_string();
                                    let a = 1.0 - k * k;
                                    tc.0 = if *score >= 1.0 { rgba(1.0, 0.92, 0.45, a) } else if *score > 0.0 { colour(a) } else { rgba(0.95, 0.38, 0.3, a) };
                                    node.left = Val::Px(c.x - 30.0);
                                    node.top = Val::Px(c.y - PLANT / 2.0 - 18.0 - 36.0 * k);
                                }
                                None => text.0.clear(),
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
