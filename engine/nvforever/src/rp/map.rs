//! FALLOUT RP: the Live Mojave Map (PRODUCT R20e). M opens a fullscreen map over the running
//! game (nothing pauses; Auto Move keeps walking); M or Esc puts it away.
//!
//! - **The picture** is the worldspace's own World Map from the player's installation, placed
//!   with the Pip-Boy's projection (`nvf_play::pipboy::data::world_map`, `WorldMap::uv`), so a
//!   point on it is the point the Pip-Boy's World Map shows.
//! - **What is on it** is what the character knows, as a traveller's map shows it: the
//!   settlements found, the character's own pins and the contracts it has taken on
//!   (objectives). Nothing else is marked: no deposit, no count, no level. A click on a
//!   settlement opens its card, the word around town: what it offers, what it is short of, its
//!   roads, and what lies round it in rough terms ("workable stone to the east"), from the
//!   server's `/map` reply (server/PROTOCOL.md). Finding the place itself is the player's.
//!   The player's own arrow is the only player shown.
//! - **Working it**: drag to pan, the wheel to zoom, type to search (Enter centres on the
//!   first match). A right click pins the point (`/map pin`) and puts the game's custom marker
//!   there, so the native compass points to it.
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
    /// The settlement it belongs to (a settlement's own id).
    settlement: String,
    /// A settlement's shortages and the settlements its roads lead to.
    short: Vec<String>,
    roads: Vec<String>,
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
    /// The settlement whose card is open.
    selected: Option<String>,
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

    /// The marks drawn: settlements, pins and objectives, matching the search.
    fn shown(&self) -> impl Iterator<Item = &Mark> {
        let q = self.search.to_ascii_lowercase();
        self.marks.iter().filter(move |m| ON_MAP.contains(&m.cat.as_str()) && !self.hidden.contains(&m.cat) && (q.is_empty() || m.name.to_ascii_lowercase().contains(&q)))
    }

    /// A settlement's card: its name, then lines under headings.
    fn card(&self, sid: &str) -> Option<(String, Vec<CardLine>)> {
        let town = self.marks.iter().find(|m| m.cat == "settlement" && m.settlement == sid)?;
        let here: Vec<&Mark> = self.marks.iter().filter(|m| m.settlement == sid && m.cat != "settlement").collect();
        let mut services: Vec<String> = Vec::new();
        for m in here.iter().filter(|m| SERVICES.contains(&m.cat.as_str())) {
            let line = match m.cat.as_str() {
                "jobs" => "Job board".to_string(),
                "property" => "Lots for sale or rent".to_string(),
                "auction" => "Auction house".to_string(),
                "warehouse" => "Settlement warehouse".to_string(),
                "guide" => "Someone who helps newcomers".to_string(),
                _ => m.name.clone(),
            };
            if !services.contains(&line) {
                services.push(line);
            }
        }
        let mut around: Vec<String> = Vec::new();
        for m in here.iter().filter(|m| m.cat.as_str() != "objective" && !SERVICES.contains(&m.cat.as_str()) && m.cat != "pin") {
            let (dx, dy) = (m.pos[0] - town.pos[0], m.pos[1] - town.pos[1]);
            let what = match m.cat.as_str() {
                "quarry" => "Workable stone",
                "timber" => "Deadwood",
                "foraging" => "Wild plants",
                "hunting" => "Game",
                "salvage" => "Junk worth picking over",
                "farm" => "Farmland",
                _ => continue,
            };
            let far = if (dx * dx + dy * dy).sqrt() < 1500.0 { "close by" } else { "a walk out" };
            let line = format!("{what}, {}, {far}", bearing(dx, dy));
            if !around.contains(&line) {
                around.push(line);
            }
        }
        let name_of = |id: &String| self.marks.iter().find(|m| m.cat == "settlement" && &m.settlement == id).map_or_else(|| pretty(id), |m| m.name.clone());
        let mut lines = vec![("Here", services)];
        if !town.short.is_empty() {
            lines.push(("Short of", vec![town.short.join(", ")]));
        }
        if !town.roads.is_empty() {
            lines.push(("Roads to", vec![town.roads.iter().map(name_of).collect::<Vec<_>>().join(", ")]));
        }
        if !around.is_empty() {
            lines.push(("Round about", around));
        }
        let jobs: Vec<String> = here.iter().filter(|m| m.cat == "objective").map(|m| m.name.clone()).collect();
        if !jobs.is_empty() {
            lines.push(("Your business here", jobs));
        }
        Some((town.name.clone(), lines))
    }
}

/// A heading of a settlement's card and its rows.
type CardLine = (&'static str, Vec<String>);

/// What the map marks; services (`SERVICES`) and the land's resources go on a settlement's card.
const ON_MAP: [&str; 3] = ["settlement", "objective", "pin"];
const SERVICES: [&str; 8] = ["jobs", "merchant", "workshop", "storage", "guide", "property", "auction", "warehouse"];

/// "north-east" for a direction in world units (north is +y).
fn bearing(dx: f32, dy: f32) -> &'static str {
    const EIGHT: [&str; 8] = ["east", "north-east", "north", "north-west", "west", "south-west", "south", "south-east"];
    let a = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    EIGHT[(((a + 22.5) / 45.0) as usize) % 8]
}

/// "trading_post_188" as "Trading Post 188".
fn pretty(id: &str) -> String {
    id.split('_').map(|w| {
        let mut c = w.chars();
        c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    }).collect::<Vec<_>>().join(" ")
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
    let short = it["demand"].as_array().into_iter().flatten().filter(|d| d["short"].as_bool() == Some(true)).filter_map(|d| d["category"].as_str().map(str::to_string)).collect();
    let roads = it["roads"].as_array().into_iter().flatten().filter_map(|r| r["to"].as_str().map(str::to_string)).collect();
    let settlement = it["settlement"].as_str().unwrap_or("").to_string();
    Mark { cat, name: it["name"].as_str().unwrap_or("").to_string(), world: it["world"].as_str().unwrap_or("").to_string(), pos: p, count: it["count"].as_u64().unwrap_or(1), detail, settlement, short, roads }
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

/// How close a click must land to a settlement's mark to open its card, and the card's width.
const PICK_RADIUS: f32 = 18.0;
const CARD_W: f32 = 340.0;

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
                let first = map.shown().find(|_| !map.search.is_empty()).map(|m| (m.world.clone(), m.pos));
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
    let (Some(loc), Some(player)) = (world.1.as_deref(), world.2.as_deref()) else { return };
    let Some(wm) = world_map(&mut cache, world.0.as_deref(), loc.world) else { return };
    let size = picture_size(win, map.zoom);
    let centre = *map.centre.get_or_insert_with(|| wm.uv(player.feet[0], player.feet[1]));
    // A click on a settlement opens its card (and does not drag); elsewhere, outside the card,
    // it closes the card.
    let mut on_mark = false;
    if mouse.just_pressed(MouseButton::Left) {
        if let Some(at) = win.cursor_position() {
            let mid = Vec2::new(win.width(), win.height()) / 2.0;
            let here = format!("{:08X}", loc.world);
            let hit = map
                .marks
                .iter()
                .filter(|m| m.cat == "settlement" && m.world.eq_ignore_ascii_case(&here))
                .map(|m| {
                    let uv = wm.uv(m.pos[0], m.pos[1]);
                    (m.settlement.clone(), Vec2::new(mid.x + (uv[0] - centre[0]) * size.x, mid.y + (uv[1] - centre[1]) * size.y).distance(at))
                })
                .filter(|(_, d)| *d <= PICK_RADIUS)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let on_card = map.selected.is_some() && at.x >= win.width() - CARD_W - 24.0 && at.y >= 70.0;
            if let Some((sid, _)) = hit {
                on_mark = true;
                map.selected = Some(sid);
                map.dirty = true;
            } else if !on_card && map.selected.take().is_some() {
                map.dirty = true;
            }
        }
    }
    let on_legend = on_mark;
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
    let card = map.selected.as_deref().and_then(|s| map.card(s));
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
            // Settlements as a diamond and their name in capitals, pins as a cross, objectives as
            // a ringed mark; a label only where it overlaps none already placed.
            let mut placed: Vec<Rect> = Vec::new();
            let mut order: Vec<&(Mark, Vec2)> = marks.iter().collect();
            order.sort_by_key(|(m, _)| match m.cat.as_str() {
                "settlement" => 0,
                "objective" => 1,
                _ => 2,
            });
            let picked = map.selected.as_deref();
            for (m, at) in order {
                let (label, px, colour) = match m.cat.as_str() {
                    "settlement" => {
                        let lit = picked == Some(m.settlement.as_str());
                        let d = if lit { 14.0 } else { 11.0 };
                        p.spawn((
                            Node { position_type: PositionType::Absolute, left: Val::Px(at.x - d / 2.0), top: Val::Px(at.y - d / 2.0), width: Val::Px(d), height: Val::Px(d), border: UiRect::all(Val::Px(2.0)), ..default() },
                            BackgroundColor(if lit { amber(255.0) } else { amber(200.0) }),
                            BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.85)),
                            UiTransform::from_rotation(Rot2::degrees(45.0)),
                        ));
                        (m.name.to_uppercase(), 17.0, if lit { Color::srgb(1.0, 0.95, 0.75) } else { ink })
                    }
                    "objective" => {
                        p.spawn((
                            Node { position_type: PositionType::Absolute, left: Val::Px(at.x - 9.0), top: Val::Px(at.y - 9.0), width: Val::Px(18.0), height: Val::Px(18.0), border: UiRect::all(Val::Px(2.0)), border_radius: BorderRadius::all(Val::Percent(50.0)), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
                            BorderColor::all(Color::srgb(1.0, 0.9, 0.55)),
                            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
                        ))
                        .with_children(|r| {
                            r.spawn(text("!", 13.0, Color::srgb(1.0, 0.9, 0.55)));
                        });
                        (String::new(), 13.0, dim)
                    }
                    _ => {
                        for (w, h) in [(14.0, 3.0), (3.0, 14.0)] {
                            p.spawn((Node { position_type: PositionType::Absolute, left: Val::Px(at.x - w / 2.0), top: Val::Px(at.y - h / 2.0), width: Val::Px(w), height: Val::Px(h), ..default() }, BackgroundColor(Color::srgb(0.95, 0.95, 0.9))));
                        }
                        (m.name.clone(), 14.0, Color::srgb(0.95, 0.95, 0.9))
                    }
                };
                if label.is_empty() {
                    continue;
                }
                let r = Rect::new(at.x + 12.0, at.y - 9.0, at.x + 12.0 + label.chars().count() as f32 * px * 0.62, at.y - 5.0 + px);
                if placed.iter().any(|o| !o.intersect(r).is_empty()) {
                    continue;
                }
                placed.push(r);
                p.spawn((abs(at.x + 12.0, at.y - 9.0), text(&label, px, colour)));
            }
            if let Some(at) = me {
                p.spawn((abs(at.x - 7.0, at.y - 11.0), text("^", 22.0, Color::srgb(1.0, 1.0, 1.0)), UiTransform::from_rotation(Rot2::radians(player.heading))));
            }
            // The open settlement's card, the word around town.
            if let Some((name, lines)) = &card {
                p.spawn((
                    Node { position_type: PositionType::Absolute, right: Val::Px(24.0), top: Val::Px(70.0), width: Val::Px(CARD_W), padding: UiRect::all(Val::Px(16.0)), flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), border: UiRect::all(Val::Px(2.0)), border_radius: BorderRadius::all(Val::Px(6.0)), ..default() },
                    BackgroundColor(Color::srgba(0.05, 0.045, 0.035, 0.94)),
                    BorderColor::all(amber(150.0)),
                ))
                .with_children(|c| {
                    c.spawn(text(&name.to_uppercase(), 22.0, ink));
                    c.spawn((Node { height: Val::Px(2.0), width: Val::Percent(100.0), margin: UiRect::vertical(Val::Px(4.0)), ..default() }, BackgroundColor(amber(90.0))));
                    for (head, rows) in lines {
                        c.spawn(text(head, 15.0, amber(255.0)));
                        if rows.is_empty() {
                            c.spawn(text("  Nothing to speak of", 14.0, dim));
                        }
                        for row in rows {
                            c.spawn(text(&format!("  {row}"), 14.0, dim));
                        }
                    }
                });
            }
            // The key.
            p.spawn((abs(24.0, win.height() - 62.0), text("<> settlement     ! your business     + your pin", 14.0, dim)));
            let search = if map.search.is_empty() { "Type to search".to_string() } else { format!("Search: {}_", map.search) };
            p.spawn((abs(24.0, 24.0), text(&search, 18.0, ink)));
            p.spawn((abs(24.0, win.height() - 36.0), text("Click a settlement for the word around town. Drag to pan, wheel to zoom, right click to pin a waypoint, M or Esc to close", 14.0, dim)));
            if map.marks.is_empty() {
                p.spawn((abs(mid.x - 170.0, 64.0), text("Find a settlement's job board to start your map.", 16.0, ink)));
            }
        });
}
