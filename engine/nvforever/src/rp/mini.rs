//! Profession minigames, native: the widget that plays an `nvf_coop::mini` spec in Fallout's
//! colours over the world, which keeps running behind it (nobody is held, no menu opens).
//!
//! The server sends a `MINI` item (`mini::Start`); this plays it: **E** strikes (timing stages)
//! or holds (hold stages), **Esc** walks away. The game's own movement keys are held for it as
//! for the chat line (`TextFieldOpen`), so a press never also works the object or jumps.
//! When the last stage is over the player's inputs go back to the server (`mini::Done`), which
//! replays them through `mini::simulate` for the outcome: this module only presents.
//!
//! Development: the `mini` verb of the dev channel starts a preset locally and presses for it,
//! so the whole widget can be checked without a server.

use super::ui::RpUiSet;
use crate::coop::Coop;
use bevy::prelude::*;
use nvf_coop::mini::{self, Done, Outcome, Spec, Stage, Start};
use nvf_coop::rp::{self, kind};
use nvf_play::console::ConsoleCall;
use nvf_play::script::ScriptState;
use std::time::{Duration, Instant};

/// The panel's width in pixels, and how long a result stays up.
const PANEL_W: f32 = 480.0;
const RESULT_SHOWN: Duration = Duration::from_millis(3200);
const AMBER: (f32, f32, f32) = (1.0, 0.76, 0.28);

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
        self.active = Some(Run { id, node, spec, stage: 0, stage_start: Instant::now(), inputs: vec![Vec::new(); n], held: false, outcome: None, feedback: None, revealed: None, local });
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
            .add_systems(Update, (play, draw).chain().in_set(RpUiSet::Chat));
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
fn play(mut m: ResMut<RpMini>, keys: Res<ButtonInput<KeyCode>>, mut coop: Option<ResMut<Coop>>, mut script: Option<ResMut<ScriptState>>) {
    let injected = std::mem::take(&mut m.injected);
    let Some(run) = m.active.as_mut() else { return };
    let now = Instant::now();
    if let Some((out, at)) = run.outcome.clone() {
        if at.elapsed() >= RESULT_SHOWN {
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
    };
    let stages = run.spec.stages.len();
    let title = if stages > 1 { format!("{}  ({}/{})", run.spec.title, run.stage + 1, stages) } else { run.spec.title.clone() };
    for (part, mut node, mut bg) in &mut parts {
        match part {
            Part::Root => node.display = Display::Flex,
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
