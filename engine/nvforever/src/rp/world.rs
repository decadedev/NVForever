//! FALLOUT RP: world objects our server owns (`nvf_coop::rp::kind::PLACE`): ore deposits,
//! salvage piles, work stations. The server says what stands where; this game places each
//! as a new reference of its base when the player is in its worldspace or interior, keeps
//! it in line with the server's state (a used-up deposit is disabled until it comes back)
//! and offers its work under the crosshair: the prompt shows the server's verb ("Mine"),
//! and E sends `WORK` to the server, which decides what the work gives
//! (`Action::Work`, nvf-play `activate`). How the work goes (`PROGRESS`) is drawn as a
//! line over the prompt, with the sound the server names.
//!
//! - **Look.** An object may be scaled (`sc`, the game's SetScale: drawn and collision),
//!   and may name a rubble base (`rb`): used up, the object is hidden and its rubble shown
//!   in its place until it comes back. The server may scale it per yield left, so a
//!   deposit shrinks as it is worked.
//! - **Blows.** A melee blow that lands on the world (`nvf_play::combat::WorldStruck`)
//!   near an object with work is a strike too (`WORK` with `how: swing` and the weapon):
//!   the swing, the impact dust and its sound are the game's own.

use crate::coop::Coop;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_coop::rp::{self, kind};
use nvf_play::activate::outcome::Action;
use nvf_play::activate::{Target, Targeted};
use nvf_play::bindings::{Control, ControlInput};
use nvf_play::console::ConsoleCall;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::{Location, PlaySet};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

/// How far the player reaches to work an object, game units.
const REACH: f32 = 230.0;
/// How far from its centre the crosshair may pass and still pick an object, game units.
const RADIUS: f32 = 70.0;
/// The centre is this far above the object's origin (deposits stand on the ground).
const LIFT: f32 = 30.0;
/// The shortest time between two strikes sent (the server keeps its own pace).
const STRIKE_GAP: Duration = Duration::from_millis(350);
/// How long a progress line stays.
const SHOWN: Duration = Duration::from_millis(2600);
/// How far from an object's centre a blow on the world still strikes it, game units.
const BLOW_RADIUS: f32 = 110.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Obj {
    pub key: u32,
    pub base: u32,
    pub world: Option<u32>,
    pub interior: Option<u32>,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub name: String,
    pub verb: Option<String>,
    pub state: u8,
    pub scale: f32,
    pub rubble: Option<u32>,
    /// A work station's kind (`st`): E opens its recipes.
    pub station: Option<String>,
    /// A merchant's id (`shop`): E opens its prices.
    pub shop: Option<String>,
    /// A job board (`bd`, or the verb "Read"): E opens the board.
    pub board: bool,
    /// Player storage (`box`, or the verb "Open"): E opens the stash.
    pub storage: bool,
}

/// What a service object opens instead of being struck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Merchant,
    Station,
    Board,
    Storage,
}

impl Obj {
    /// The window this object opens on E, if it is a service and not something to strike.
    pub fn service(&self) -> Option<Service> {
        if self.shop.is_some() {
            Some(Service::Merchant)
        } else if self.station.is_some() {
            Some(Service::Station)
        } else if self.board {
            Some(Service::Board)
        } else if self.storage {
            Some(Service::Storage)
        } else {
            None
        }
    }
}

#[derive(Resource, Default)]
pub struct RpWorld {
    /// Items for this module, routed by `super::sync`.
    pub inbox: Vec<Vec<u8>>,
    pub objs: BTreeMap<u32, Obj>,
    /// Key → the reference placed for it in this run.
    pub placed: HashMap<u32, u32>,
    by_ref: HashMap<u32, u32>,
    /// Key → its rubble's reference, once placed.
    rubble: HashMap<u32, u32>,
    /// Objects whose state changed: shown or hidden (and their rubble) next pass.
    pending_show: Vec<u32>,
    /// The newest progress line and when it came.
    progress: Option<(String, Instant)>,
    last_strike: Option<Instant>,
    pub strikes_sent: u32,
    /// E on a service object: the window it asks for (taken by `super::ui`).
    pub asked: Option<Service>,
}

impl RpWorld {
    pub fn key_of(&self, reference: u32) -> Option<u32> {
        self.by_ref.get(&reference).copied()
    }
}

#[derive(Component)]
struct ProgressText;

pub struct RpWorldPlugin;

impl Plugin for RpWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpWorld>()
            .add_systems(Update, (take, place).chain().in_set(PlaySet::Sync))
            .add_systems(Update, (target, work).chain().in_set(PlaySet::Activation).after(nvf_play::activate::Targeting).before(nvf_play::activate::Activating))
            .add_systems(Update, draw.in_set(PlaySet::Ui))
            .add_systems(Update, blows.in_set(PlaySet::Sync));
    }
}

fn parse_obj(v: &Value) -> Option<Obj> {
    let f3 = |k: &str| -> Option<[f32; 3]> {
        let a = v.get(k)?.as_array()?;
        (a.len() == 3).then(|| [a[0].as_f64().unwrap_or(0.0) as f32, a[1].as_f64().unwrap_or(0.0) as f32, a[2].as_f64().unwrap_or(0.0) as f32])
    };
    let u = |k: &str| v.get(k).and_then(Value::as_u64).map(|x| x as u32);
    Some(Obj {
        key: u("k")?,
        base: u("b")?,
        world: u("w"),
        interior: u("i"),
        pos: f3("p")?,
        rot: f3("r").unwrap_or([0.0; 3]),
        name: v.get("n").and_then(Value::as_str).unwrap_or("").to_string(),
        verb: v.get("v").and_then(Value::as_str).map(str::to_string),
        state: u("s").unwrap_or(0) as u8,
        scale: v.get("sc").and_then(Value::as_f64).map_or(1.0, |s| s as f32),
        rubble: u("rb"),
        station: v.get("st").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
        shop: v.get("shop").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
        board: v.get("bd").and_then(Value::as_bool).unwrap_or(false) || v.get("v").and_then(Value::as_str) == Some("Read"),
        storage: v.get("box").and_then(Value::as_bool).unwrap_or(false) || v.get("v").and_then(Value::as_str) == Some("Open"),
    })
}

fn run(st: &mut ScriptState, reference: Option<u32>, line: String) {
    st.console.push(ConsoleCall { line, selected: reference, active_quest: None });
}

/// The server's items: objects to place, their states, progress lines.
fn take(mut w: ResMut<RpWorld>, mut script: Option<ResMut<ScriptState>>) {
    for item in std::mem::take(&mut w.inbox) {
        let Some((k, text)) = rp::decode_text(&item) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        match k {
            kind::PLACE => {
                for o in v.get("objs").and_then(Value::as_array).into_iter().flatten() {
                    if o.get("del").and_then(Value::as_bool) == Some(true) {
                        let Some(key) = o.get("k").and_then(Value::as_u64).map(|k| k as u32) else { continue };
                        w.objs.remove(&key);
                        if let (Some(r), Some(st)) = (w.placed.remove(&key), script.as_deref_mut()) {
                            w.by_ref.remove(&r);
                            run(st, Some(r), "disable".into());
                        }
                        continue;
                    }
                    let Some(obj) = parse_obj(o) else { continue };
                    let old = w.objs.insert(obj.key, obj.clone());
                    let (Some(r), Some(st)) = (w.placed.get(&obj.key).copied(), script.as_deref_mut()) else { continue };
                    let Some(old) = old else { continue };
                    if old.pos != obj.pos || old.rot != obj.rot {
                        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                            run(st, Some(r), format!("SetPos {axis} {}", obj.pos[i]));
                        }
                        run(st, Some(r), format!("SetAngle Z {}", obj.rot[2].to_degrees()));
                    }
                    if old.scale != obj.scale {
                        run(st, Some(r), format!("SetScale {}", obj.scale));
                    }
                    if old.state != obj.state {
                        w.pending_show.push(obj.key);
                    }
                }
            }
            kind::OBJ => {
                let (Some(key), Some(s)) = (v.get("k").and_then(Value::as_u64), v.get("s").and_then(Value::as_u64)) else { continue };
                let key = key as u32;
                let sc = v.get("sc").and_then(Value::as_f64).map(|x| x as f32);
                let Some(o) = w.objs.get_mut(&key) else { continue };
                let scaled = sc.filter(|x| (*x - o.scale).abs() > 1e-3);
                if let Some(x) = scaled {
                    o.scale = x;
                }
                let changed = o.state != s as u8;
                o.state = s as u8;
                if let (Some(x), Some(r), Some(st)) = (scaled, w.placed.get(&key).copied().filter(|r| *r != 0), script.as_deref_mut()) {
                    run(st, Some(r), format!("SetScale {x}"));
                }
                if changed {
                    info!("rp: object {key} is now {}", if s == 1 { "used up" } else { "back" });
                    w.pending_show.push(key);
                }
            }
            kind::PROGRESS => {
                let text = v.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                let (step, of) = (v.get("step").and_then(Value::as_u64).unwrap_or(0), v.get("of").and_then(Value::as_u64).unwrap_or(0));
                let bar = if of > 0 { format!("  [{}{}]", "#".repeat(step.min(of) as usize), "-".repeat(of.saturating_sub(step) as usize)) } else { String::new() };
                info!("rp: work: {text}{bar}");
                w.progress = Some((format!("{text}{bar}"), Instant::now()));
                // Server-chosen effects: only a sound or the player's own idle.
                if let (Some(line), Some(st)) = (v.get("con").and_then(Value::as_str), script.as_deref_mut()) {
                    let lower = line.to_ascii_lowercase();
                    if lower.starts_with("playsound ") || lower.starts_with("player.playidle ") || lower.starts_with("player.pms ") || lower.starts_with("player.sms ") {
                        run(st, None, line.to_string());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Bring objects whose state changed in line: used up, the object hidden and its rubble
/// (placed the first time) shown; back, the other way round.
fn show(w: &mut RpWorld, sim: &mut SimState, st: &mut ScriptState) {
    for key in std::mem::take(&mut w.pending_show) {
        let (Some(o), Some(&r)) = (w.objs.get(&key).cloned(), w.placed.get(&key)) else { continue };
        if r == 0 {
            continue;
        }
        let spent = o.state == 1;
        run(st, Some(r), if spent { "disable".into() } else { "enable".into() });
        let Some(base) = o.rubble else { continue };
        let rubble = match w.rubble.get(&key) {
            Some(&rr) => Some(rr),
            None if spent => {
                let cell = sim.world.peek(FormId(r)).and_then(|s| s.cell);
                match sim.world.place(FormId(base), cell, o.pos, o.rot, 1) {
                    Ok(id) => {
                        if let Some(rt) = st.rt.as_mut() {
                            rt.game.emit(fnv_game::trace::EventKind::Placed { reference: id, base: FormId(base), cell, pos: o.pos });
                        }
                        info!("rp: rubble for object {key} placed as {id}");
                        w.rubble.insert(key, id.0);
                        if (o.scale - 1.0).abs() > 1e-3 {
                            run(st, Some(id.0), format!("SetScale {}", o.scale));
                        }
                    }
                    Err(e) => warn!("rp: rubble for object {key} cannot be placed: {e}"),
                }
                None
            }
            None => None,
        };
        if let Some(rr) = rubble {
            run(st, Some(rr), if spent { "enable".into() } else { "disable".into() });
        }
    }
}

/// Place each object not yet placed whose worldspace or interior the player is in.
fn place(mut w: ResMut<RpWorld>, loc: Option<Res<Location>>, mut sim: Option<ResMut<SimState>>, mut script: Option<ResMut<ScriptState>>, loading: Option<Res<nvf_play::loading::Loading>>) {
    let (Some(loc), Some(sim), Some(st)) = (loc.as_deref(), sim.as_deref_mut(), script.as_deref_mut()) else { return };
    if st.rt.is_none() || loading.as_deref().is_some_and(|l| l.active()) || w.objs.is_empty() {
        return;
    }
    show(&mut w, sim, st);
    let here: Vec<Obj> = w
        .objs
        .values()
        .filter(|o| !w.placed.contains_key(&o.key))
        .filter(|o| match (o.interior, loc.interior) {
            (Some(i), Some(l)) => i == l,
            (None, None) => o.world == Some(loc.world),
            _ => false,
        })
        .cloned()
        .collect();
    if here.is_empty() {
        return;
    }
    let player_cell = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
    for o in here {
        let cell = match o.interior {
            Some(i) => Some(FormId(i)),
            None => player_cell.map(|c| sim.world.placed.exterior_cell_at(c, o.pos).unwrap_or(c)),
        };
        match sim.world.place(FormId(o.base), cell, o.pos, o.rot, 1) {
            Ok(id) => {
                if let Some(rt) = st.rt.as_mut() {
                    rt.game.emit(fnv_game::trace::EventKind::Placed { reference: id, base: FormId(o.base), cell, pos: o.pos });
                }
                info!("rp: placed object {} ({}) as {id} at ({:.0}, {:.0}, {:.0})", o.key, o.name, o.pos[0], o.pos[1], o.pos[2]);
                w.placed.insert(o.key, id.0);
                w.by_ref.insert(id.0, o.key);
                if (o.scale - 1.0).abs() > 1e-3 {
                    run(st, Some(id.0), format!("SetScale {}", o.scale));
                }
                if o.state == 1 {
                    w.pending_show.push(o.key);
                }
            }
            Err(e) => {
                warn!("rp: object {} ({}) cannot be placed: {e}", o.key, o.name);
                // Not again this run.
                w.placed.insert(o.key, 0);
            }
        }
    }
}

/// Distance along the ray (eye, unit dir) to the point nearest `at`, when it passes within `radius`.
fn ray_near(eye: [f32; 3], dir: [f32; 3], at: [f32; 3], radius: f32, reach: f32) -> Option<f32> {
    let rel = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
    let t = rel[0] * dir[0] + rel[1] * dir[1] + rel[2] * dir[2];
    if t < 0.0 || t > reach {
        return None;
    }
    let off = [rel[0] - dir[0] * t, rel[1] - dir[1] * t, rel[2] - dir[2] * t];
    ((off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt() <= radius).then_some(t)
}

/// The crosshair on an object with work: it takes the world's target.
fn target(w: Res<RpWorld>, player: Option<Res<Player>>, control: Res<nvf_play::control::PlayerControl>, mut phys: Option<ResMut<nvf_play::phys::PhysState>>, sim: Option<Res<SimState>>, mut found: ResMut<Target>) {
    let (Some(player), Some(sim)) = (player, sim) else { return };
    if w.placed.is_empty() {
        return;
    }
    let (eye, dir) = nvf_play::control::Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
    let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-6);
    let dir = [dir[0] / n, dir[1] / n, dir[2] / n];
    let hit = phys.as_deref_mut().and_then(|p| {
        let mut f = fnv_phys::Filter::default();
        f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        p.ray(eye, dir, REACH + RADIUS, f)
    });
    let direct = hit.as_ref().and_then(|h| match h.owner {
        fnv_phys::Owner::Ref { form_id, .. } => w.key_of(form_id).map(|k| (h.distance, k, form_id)),
        _ => None,
    });
    let wall = hit.as_ref().map(|h| h.distance);
    let near = || {
        w.placed
            .iter()
            .filter(|(_, r)| **r != 0 && sim.present(**r))
            .filter_map(|(k, r)| {
                let o = w.objs.get(k)?;
                let at = [o.pos[0], o.pos[1], o.pos[2] + LIFT * o.scale];
                ray_near(eye, dir, at, RADIUS * o.scale.clamp(0.5, 3.0), REACH).filter(|d| wall.is_none_or(|wd| *d <= wd + RADIUS)).map(|d| (d, *k, *r))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let Some((d, key, reference)) = direct.filter(|(d, _, _)| *d <= REACH).or_else(near) else { return };
    let Some(o) = w.objs.get(&key) else { return };
    let (Some(verb), 0) = (o.verb.clone(), o.state) else { return };
    let t = Targeted { form_id: reference, name: o.name.clone(), action: Action::Work { verb }, distance: d, source: nvf_play::activate::pick::Source::Collision, crime: false, empty: false, through: None };
    if found.0.as_ref() != Some(&t) {
        found.0 = Some(t);
    }
}

/// E on an object with work: one strike, sent to the server; on a service (a merchant, a
/// work station, a job board, storage) its window instead.
fn work(mut w: ResMut<RpWorld>, found: Res<Target>, input: ControlInput, coop: Option<Res<Coop>>) {
    let Some(t) = found.0.as_ref().filter(|t| matches!(t.action, Action::Work { .. })) else { return };
    if !input.just_pressed(Control::Activate) {
        return;
    }
    let Some(key) = w.key_of(t.form_id) else { return };
    if let Some(s) = w.objs.get(&key).and_then(Obj::service) {
        info!("rp: E on {key}: opens {s:?}");
        w.asked = Some(s);
        return;
    }
    if w.last_strike.is_some_and(|s| s.elapsed() < STRIKE_GAP) {
        return;
    }
    send_work(&mut w, coop.as_deref(), key);
}

/// A melee blow on the world near an object with work: a strike with that weapon.
fn blows(mut w: ResMut<RpWorld>, mut struck: MessageReader<nvf_play::combat::WorldStruck>, coop: Option<Res<Coop>>) {
    for b in struck.read() {
        // A blow on a counter or a bench is not work: services open by E only.
        let by_ref = b.reference.and_then(|r| w.key_of(r)).filter(|k| w.objs.get(k).is_none_or(|o| o.service().is_none()));
        let near = || {
            w.placed
                .iter()
                .filter(|(_, r)| **r != 0)
                .filter_map(|(k, _)| w.objs.get(k))
                .filter(|o| o.verb.is_some() && o.state == 0 && o.service().is_none())
                .map(|o| {
                    let d = [o.pos[0] - b.point[0], o.pos[1] - b.point[1], o.pos[2] + LIFT * o.scale - b.point[2]];
                    ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(), o.key, o.scale)
                })
                .filter(|(d, _, sc)| *d <= BLOW_RADIUS * sc.max(0.5))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, k, _)| k)
        };
        if let Some(key) = by_ref.or_else(near) {
            info!("rp: a blow with {} lands on object {key}", b.weapon);
            send(&mut w, coop.as_deref(), key, Some(b.weapon.0));
        }
    }
}

/// Send one strike on object `key` (also the development channel's `work`).
pub fn send_work(w: &mut RpWorld, coop: Option<&Coop>, key: u32) -> bool {
    send(w, coop, key, None)
}

fn send(w: &mut RpWorld, coop: Option<&Coop>, key: u32, swing: Option<u32>) -> bool {
    let Some(coop) = coop else { return false };
    let v = match swing {
        Some(weapon) => serde_json::json!({ "k": key, "how": "swing", "weapon": weapon }),
        None => serde_json::json!({ "k": key }),
    };
    let ok = coop.rp_send(rp::encode_text(kind::WORK, &v.to_string()));
    if ok {
        w.last_strike = Some(Instant::now());
        w.strikes_sent += 1;
        info!("rp: work on object {key}");
    }
    ok
}

/// The progress line over the prompt.
fn draw(mut commands: Commands, w: Res<RpWorld>, mut texts: Query<(&mut Text, &mut Visibility), With<ProgressText>>, mut spawned: Local<bool>) {
    if !*spawned {
        *spawned = true;
        commands
            .spawn(Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), top: Val::Percent(60.0), justify_content: JustifyContent::Center, ..default() })
            .with_children(|p| {
                p.spawn((
                    ProgressText,
                    Text::new(""),
                    TextFont { font_size: FontSize::Px(22.0), ..default() },
                    TextColor(Color::srgb(1.0, 0.76, 0.28)),
                    TextShadow::default(),
                    Visibility::Hidden,
                ));
            });
        return;
    }
    let shown = w.progress.as_ref().filter(|(_, at)| at.elapsed() < SHOWN).map(|(t, _)| t.as_str());
    for (mut text, mut vis) in &mut texts {
        let want = if shown.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        if let Some(s) = shown {
            if text.0 != s {
                text.0 = s.to_string();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_parse_and_rays_pick_near_ones() {
        let v: Value = serde_json::from_str(r#"{"k":7,"b":4096,"w":3502,"p":[1,2,3],"n":"Copper Deposit","v":"Mine","sc":2.5,"rb":4097}"#).unwrap();
        let o = parse_obj(&v).unwrap();
        assert_eq!((o.scale, o.rubble), (2.5, Some(4097)));
        assert_eq!((o.key, o.base, o.world, o.interior, o.state), (7, 4096, Some(3502), None, 0));
        assert_eq!(o.verb.as_deref(), Some("Mine"));
        assert_eq!(ray_near([0.0; 3], [1.0, 0.0, 0.0], [100.0, 20.0, 0.0], 70.0, 230.0), Some(100.0));
        assert_eq!(ray_near([0.0; 3], [1.0, 0.0, 0.0], [100.0, 90.0, 0.0], 70.0, 230.0), None);
        assert_eq!(ray_near([0.0; 3], [1.0, 0.0, 0.0], [-100.0, 0.0, 0.0], 70.0, 230.0), None);
        assert_eq!(o.service(), None);
    }

    #[test]
    fn services_open_their_window_instead_of_being_struck() {
        let obj = |j: &str| parse_obj(&serde_json::from_str::<Value>(j).unwrap()).unwrap();
        assert_eq!(obj(r#"{"k":1,"b":1,"p":[0,0,0],"n":"Trudy","v":"Trade","shop":"prospector"}"#).service(), Some(Service::Merchant));
        assert_eq!(obj(r#"{"k":2,"b":1,"p":[0,0,0],"n":"Forge","v":"Use","st":"forge"}"#).service(), Some(Service::Station));
        assert_eq!(obj(r#"{"k":3,"b":1,"p":[0,0,0],"n":"Job Board","v":"Read"}"#).service(), Some(Service::Board));
        assert_eq!(obj(r#"{"k":4,"b":1,"p":[0,0,0],"n":"Footlocker","v":"Open"}"#).service(), Some(Service::Storage));
        assert_eq!(obj(r#"{"k":5,"b":1,"p":[0,0,0],"n":"Crate","v":"Use","box":true}"#).service(), Some(Service::Storage));
        assert_eq!(obj(r#"{"k":6,"b":1,"p":[0,0,0],"n":"Board","v":"Check","bd":true}"#).service(), Some(Service::Board));
    }
}
