//! FALLOUT RP: the Live Mojave Map (PRODUCT R20e). M opens a fullscreen map over the running
//! game (nothing pauses; Auto Move keeps walking); M or Esc puts it away.
//!
//! - **The picture** is the worldspace's own World Map from the player's installation, placed
//!   with the Pip-Boy's projection (`nvf_play::pipboy::data::world_map`, `WorldMap::uv`), so a
//!   point on it is the point the Pip-Boy's World Map shows.
//! - **What is on it** is the server's `/map` reply (server/PROTOCOL.md): the settlements this
//!   character has found, each with its demand and roads, and markers the server builds from
//!   its world and systems (boards, shops, benches, quarries, timber, lots, auctions,
//!   warehouses) and the character's pins. The player's own arrow is the only player shown.
//! - **Working it**: drag to pan, the wheel to zoom, type to search (Enter centres on the
//!   first match), click a category in the legend to hide or show it. A right click pins the
//!   point (`/map pin`) and puts the game's custom marker there, so the native compass points
//!   to it.
//!
//! Presentation is a working draft in the interface colour; Codex owns its final look.

use crate::coop::Coop;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use nvf_assets::GameData;
use nvf_play::console::ConsoleCall;
use nvf_play::interface::{amber, Pictures};
use nvf_play::pipboy::data::WorldMap;
use nvf_play::PlayState;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAP_KEY: KeyCode = KeyCode::KeyM;
/// The window number the map's `/map` asks carry (the RP windows count up from 1).
const RID: u64 = 900_001;
const ZOOM_MIN: f32 = 1.0;
const ZOOM_MAX: f32 = 12.0;

#[derive(Clone, Debug, Default, PartialEq)]
struct Mark {
    cat: String,
    name: String,
    world: String,
    pos: [f32; 2],
    count: u64,
    detail: String,
}

#[derive(Resource, Default)]
pub struct RpMap {
    pub open: bool,
    /// The `map` data pages the chat routed here.
    pub inbox: Vec<Value>,
    marks: Vec<Mark>,
    pending: Vec<Mark>,
    categories: Vec<String>,
    hidden: BTreeSet<String>,
    search: String,
    centre: Option<[f32; 2]>,
    zoom: f32,
    dirty: bool,
}

impl RpMap {
    /// Take one page of the `map` reply: page 1 starts a fresh list, the last page shows it.
    fn take(&mut self, v: &Value) {
        let page = v["page"].as_u64().unwrap_or(1);
        if page == 1 {
            self.pending.clear();
            self.categories = v["head"]["categories"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default();
        }
        for it in v["items"].as_array().into_iter().flatten() {
            self.pending.push(mark(it));
        }
        if page >= v["pages"].as_u64().unwrap_or(1) {
            self.marks = std::mem::take(&mut self.pending);
            self.dirty = true;
        }
    }

    /// The legend's rows: the categories with markers, settlements first, with their counts.
    fn legend(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for m in &self.marks {
            *counts.entry(m.cat.as_str()).or_default() += 1;
        }
        std::iter::once("settlement").chain(self.categories.iter().map(String::as_str)).filter_map(|c| counts.get(c).map(|n| (c.to_string(), *n))).collect()
    }

    /// The marks shown: not hidden, and matching the search.
    fn shown(&self) -> impl Iterator<Item = &Mark> {
        let q = self.search.to_ascii_lowercase();
        self.marks.iter().filter(move |m| !self.hidden.contains(&m.cat) && (q.is_empty() || m.name.to_ascii_lowercase().contains(&q)))
    }
}

/// A marker or settlement entry of the reply, with the line shown beside it.
fn mark(it: &Value) -> Mark {
    let p = it["pos"].as_array().map(|a| [a.first().and_then(Value::as_f64).unwrap_or(0.0) as f32, a.get(1).and_then(Value::as_f64).unwrap_or(0.0) as f32]).unwrap_or_default();
    let cat = it["cat"].as_str().unwrap_or("").to_string();
    let detail = match cat.as_str() {
        "settlement" => {
            let short: Vec<&str> = it["demand"].as_array().into_iter().flatten().filter(|d| d["short"].as_bool() == Some(true)).filter_map(|d| d["category"].as_str()).collect();
            let roads = it["roads"].as_array().map_or(0, Vec::len);
            format!("{roads} roads{}", if short.is_empty() { String::new() } else { format!(", short of {}", short.join(", ")) })
        }
        "property" => format!("{} for sale", it["for_sale"].as_u64().unwrap_or(0)),
        "auction" => format!("{} lots", it["lots"].as_u64().unwrap_or(0)),
        _ if it["skill"].is_string() => format!("{} {}, {} of {} ready", it["skill"].as_str().unwrap_or(""), it["level"].as_u64().unwrap_or(0), it["ready"].as_u64().unwrap_or(0), it["count"].as_u64().unwrap_or(0)),
        _ => String::new(),
    };
    Mark { cat, name: it["name"].as_str().unwrap_or("").to_string(), world: it["world"].as_str().unwrap_or("").to_string(), pos: p, count: it["count"].as_u64().unwrap_or(1), detail }
}

/// The glyph a category is drawn with until Codex's icons replace them.
fn glyph(cat: &str) -> &'static str {
    match cat {
        "settlement" => "@",
        "jobs" => "J",
        "merchant" => "$",
        "workshop" => "W",
        "storage" => "S",
        "guide" => "?",
        "property" => "H",
        "auction" => "A",
        "warehouse" => "#",
        "quarry" => "Q",
        "timber" => "T",
        "foraging" => "F",
        "farm" => "f",
        "hunting" => "h",
        "salvage" => "s",
        "pin" => "+",
        _ => "*",
    }
}

pub struct RpMapPlugin;

impl Plugin for RpMapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpMap>().add_systems(Update, (keys, draw).chain().after(super::ui::RpUiSet::Chat));
    }
}

#[derive(Component)]
struct MapRoot;

/// The world being played, where in it, and the player.
type Here<'w> = (Option<Res<'w, nvf_play::PlayWorld>>, Option<Res<'w, nvf_play::Location>>, Option<Res<'w, nvf_play::player::Player>>);

/// Where the legend's rows are drawn: a click on one hides or shows its category.
const LEGEND_X: f32 = 24.0;
const LEGEND_TOP: f32 = 90.0;
const LEGEND_ROW: f32 = 22.0;
const LEGEND_W: f32 = 220.0;

#[allow(clippy::too_many_arguments)]
fn keys(
    mut map: ResMut<RpMap>,
    mut typed: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<State<PlayState>>,
    chat: Option<Res<super::chat::RpChat>>,
    ui: Res<super::ui::RpUi>,
    console: Option<Res<nvf_play::console::Console>>,
    coop: Option<Res<Coop>>,
    world: Here,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut cache: Local<BTreeMap<u32, Option<WorldMap>>>,
) {
    let typed: Vec<KeyboardInput> = typed.read().filter(|k| k.state.is_pressed()).cloned().collect();
    for v in std::mem::take(&mut map.inbox) {
        map.take(&v);
    }
    let rp = coop.as_deref().is_some_and(|c| c.rp_view().id.is_some());
    if !map.open {
        let free = *state.get() == PlayState::Playing && rp && !ui.busy() && chat.as_deref().is_none_or(|c| !c.open) && console.as_deref().is_none_or(|c| !c.open);
        if free && keys.just_pressed(MAP_KEY) {
            map.open = true;
            map.zoom = 3.0;
            map.centre = None;
            map.search.clear();
            map.dirty = true;
            super::chat::send_with_id(coop.as_deref(), "/map", Some(RID));
            info!("rp: map open");
        }
        return;
    }
    if *state.get() != PlayState::Playing || !rp {
        map.open = false;
        map.dirty = true;
        return;
    }
    for k in &typed {
        match &k.logical_key {
            Key::Escape => map.open = false,
            Key::Backspace => {
                map.search.pop();
            }
            Key::Enter => {
                let first = map.shown().find(|m| !map.search.is_empty() && m.cat != "pin").map(|m| (m.world.clone(), m.pos));
                if let Some((w, p)) = first {
                    if let Some(wm) = u32::from_str_radix(&w, 16).ok().and_then(|w| world_map(&mut cache, world.0.as_deref(), w)) {
                        map.centre = Some(wm.uv(p[0], p[1]));
                    }
                }
            }
            _ if k.key_code == MAP_KEY && map.search.is_empty() => map.open = false,
            _ => {
                if let Some(t) = k.text.as_deref().filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control())) {
                    if map.search.chars().count() < 32 {
                        map.search.push_str(t);
                    }
                }
            }
        }
        map.dirty = true;
    }
    if !map.open {
        map.dirty = true;
        info!("rp: map closed");
        return;
    }
    let Ok(win) = windows.single() else { return };
    let mut on_legend = false;
    if let Some(at) = win.cursor_position().filter(|a| a.x >= LEGEND_X && a.x <= LEGEND_X + LEGEND_W && a.y >= LEGEND_TOP) {
        let row = ((at.y - LEGEND_TOP) / LEGEND_ROW) as usize;
        if let Some((cat, _)) = map.legend().get(row).cloned() {
            on_legend = true;
            if mouse.just_pressed(MouseButton::Left) {
                if !map.hidden.remove(&cat) {
                    map.hidden.insert(cat);
                }
                map.dirty = true;
            }
        }
    }
    let (Some(loc), Some(player)) = (world.1.as_deref(), world.2.as_deref()) else { return };
    let Some(wm) = world_map(&mut cache, world.0.as_deref(), loc.world) else { return };
    let size = picture_size(win, map.zoom);
    let centre = *map.centre.get_or_insert_with(|| wm.uv(player.feet[0], player.feet[1]));
    if scroll.delta.y != 0.0 {
        map.zoom = (map.zoom * 1.25f32.powf(scroll.delta.y.signum())).clamp(ZOOM_MIN, ZOOM_MAX);
        map.dirty = true;
    }
    if mouse.pressed(MouseButton::Left) && !on_legend && motion.delta != Vec2::ZERO {
        map.centre = Some([(centre[0] - motion.delta.x / size.x).clamp(0.0, 1.0), (centre[1] - motion.delta.y / size.y).clamp(0.0, 1.0)]);
        map.dirty = true;
    }
    if mouse.just_pressed(MouseButton::Right) {
        if let Some(at) = win.cursor_position() {
            let mid = Vec2::new(win.width(), win.height()) / 2.0;
            let uv = [centre[0] + (at.x - mid.x) / size.x, centre[1] + (at.y - mid.y) / size.y];
            let p = wm.position(uv);
            super::chat::send_with_id(coop.as_deref(), &format!("/map pin {:.0} {:.0}", p[0], p[1]), None);
            super::chat::send_with_id(coop.as_deref(), "/map", Some(RID));
            if let Some(st) = script.as_mut() {
                st.console.push(ConsoleCall { line: format!("setcustommapmarker {:.0} {:.0} {:.0}", p[0], p[1], player.feet[2]), selected: None, active_quest: None });
            }
            info!("rp: map pin at {:.0} {:.0}", p[0], p[1]);
        }
    }
}

/// The picture's size on screen at `zoom`: the window's height at 1, square texels.
fn picture_size(win: &Window, zoom: f32) -> Vec2 {
    Vec2::splat(win.height().max(1.0) * zoom)
}

fn world_map(cache: &mut BTreeMap<u32, Option<WorldMap>>, w: Option<&nvf_play::PlayWorld>, world: u32) -> Option<WorldMap> {
    if let std::collections::btree_map::Entry::Vacant(e) = cache.entry(world) {
        let w = w?;
        e.insert(nvf_play::pipboy::data::read_world_map(w.0.lo, w.0.schema, world));
    }
    cache.get(&world).cloned().flatten()
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    mut map: ResMut<RpMap>,
    roots: Query<Entity, With<MapRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    world: Here,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<bevy::image::CompressedImageFormatSupport>>,
    mut pictures: Local<Pictures>,
    mut cache: Local<BTreeMap<u32, Option<WorldMap>>>,
) {
    if !map.dirty {
        return;
    }
    map.dirty = false;
    for e in &roots {
        commands.entity(e).despawn();
    }
    if !map.open {
        return;
    }
    let (Some(loc), Some(player), Ok(win)) = (world.1.as_deref(), world.2.as_deref(), windows.single()) else { return };
    let wm = world_map(&mut cache, world.0.as_deref(), loc.world);
    let size = picture_size(win, map.zoom);
    let mid = Vec2::new(win.width(), win.height()) / 2.0;
    let centre = map.centre.unwrap_or([0.5, 0.5]);
    let to_screen = |uv: [f32; 2]| Vec2::new(mid.x + (uv[0] - centre[0]) * size.x, mid.y + (uv[1] - centre[1]) * size.y);
    let ink = amber(220.0);
    let dim = amber(140.0);
    let text = |s: &str, px: f32, c: Color| (Text::new(s), TextFont { font_size: FontSize::Px(px), ..default() }, TextColor(c), TextShadow { offset: Vec2::splat(1.0), color: Color::srgba(0.0, 0.0, 0.0, 0.9) });
    let abs = |x: f32, y: f32| Node { position_type: PositionType::Absolute, left: Val::Px(x), top: Val::Px(y), ..default() };
    let picture = wm.as_ref().and_then(|m| data.as_deref().and_then(|d| pictures.file(&format!("textures\\{}", m.texture), d, &mut images, nvf_play::interface::bc_supported(formats.as_deref()))));
    let here = format!("{:08X}", loc.world);
    let marks: Vec<(Mark, Vec2)> = wm.as_ref().map_or_else(Vec::new, |m| map.shown().filter(|k| k.world.eq_ignore_ascii_case(&here)).map(|k| (k.clone(), to_screen(m.uv(k.pos[0], k.pos[1])))).collect());
    let cats = map.legend();
    let me = wm.as_ref().map(|m| to_screen(m.uv(player.feet[0], player.feet[1])));
    commands
        .spawn((MapRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), overflow: Overflow::clip(), ..default() }, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.92)), GlobalZIndex(30)))
        .with_children(|p| {
            if let Some((handle, _)) = picture {
                let tl = to_screen([0.0, 0.0]);
                p.spawn((Node { position_type: PositionType::Absolute, left: Val::Px(tl.x), top: Val::Px(tl.y), width: Val::Px(size.x), height: Val::Px(size.y), ..default() }, ImageNode { image_mode: NodeImageMode::Stretch, color: Color::srgba(1.0, 0.85, 0.55, 0.9), ..ImageNode::new(handle) }));
            } else {
                p.spawn((abs(mid.x - 160.0, mid.y), text("The map picture could not be read from the game data.", 16.0, ink)));
            }
            for (m, at) in &marks {
                let big = m.cat == "settlement" || m.cat == "pin";
                p.spawn((abs(at.x - 6.0, at.y - 9.0), text(glyph(&m.cat), if big { 20.0 } else { 15.0 }, ink)));
                if big || map.zoom >= 4.0 || !map.search.is_empty() {
                    let label = if m.detail.is_empty() || map.zoom < 6.0 { m.name.clone() } else { format!("{} ({})", m.name, m.detail) };
                    p.spawn((abs(at.x + 10.0, at.y - 8.0), text(&label, if big { 16.0 } else { 13.0 }, if big { ink } else { dim })));
                }
            }
            if let Some(at) = me {
                p.spawn((abs(at.x - 7.0, at.y - 11.0), text("^", 22.0, Color::srgb(1.0, 1.0, 1.0)), UiTransform::from_rotation(Rot2::radians(player.heading))));
            }
            // The legend: a row per category with markers, a click hides or shows it.
            p.spawn((abs(LEGEND_X, LEGEND_TOP - 26.0), text("LEGEND", 16.0, ink)));
            for (i, (c, n)) in cats.iter().enumerate() {
                let off = map.hidden.contains(c);
                p.spawn((abs(LEGEND_X, LEGEND_TOP + LEGEND_ROW * i as f32), text(&format!("{} {c} ({n})", glyph(c)), 14.0, if off { amber(70.0) } else { ink })));
            }
            let search = if map.search.is_empty() { "Type to search".to_string() } else { format!("Search: {}_", map.search) };
            p.spawn((abs(24.0, 24.0), text(&search, 18.0, ink)));
            p.spawn((abs(24.0, win.height() - 36.0), text("Drag to pan, wheel to zoom, right click to pin a waypoint, M or Esc to close", 14.0, dim)));
            if map.marks.is_empty() {
                p.spawn((abs(mid.x - 170.0, 64.0), text("Find a settlement's job board to start your map.", 16.0, ink)));
            }
        });
}
