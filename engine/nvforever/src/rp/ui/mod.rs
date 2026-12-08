//! FALLOUT RP's own windows and action wheel, drawn by the client without pausing the world.
//!
//! - [`kit`] (BACKLOG A11): the widget kit's model and layout (windows, tabs, lists,
//!   buttons, quantities, tooltips).
//! - [`menus`]: the windows over the server's existing chat commands (`/tools`, `/certs`,
//!   `/stash`, contracts): no new messages. A window sends the command as typed chat and
//!   takes the server's next lines to this player as its answer.
//! - [`wheel`] (A12): the action wheel. Hold [`WHEEL_KEY`]: work the object under the
//!   crosshair, emotes, the windows, the chat.
//! - [`chatbox`] (A6): the chat box laid out in the game's faces.
//! - [`draw`]: all of it on screen in the game's own fonts and the interface colour.
//!
//! While a window or the wheel is up the game's controls are off
//! (`nvf_play::bindings::TextFieldOpen`, so Esc closes the window and does not pause) and
//! the pointer is free (`nvf_play::bindings::OverlayPointer`), so the view stands still;
//! the world, other players and the server go on.
//!
//! Keys in a window: Up and Down move the selection, Page Up and Page Down scroll, Left and
//! Right change the quantity (Shift: by ten), Tab the next tab, Enter the first button,
//! Esc closes. The mouse works everything; the wheel scrolls the list or, over `-` and
//! `+`, the quantity; the title bar drags the window.
//! A button that takes words (a new character's name) opens a field in the status line:
//! typing goes there, Enter sends, Esc closes the field and keeps the window.
//!
//! E on a service object opens its window instead of striking it: a merchant (`shop`) the
//! Merchant, a work station (`st`) its recipes, a job board the Job Board, storage the
//! Stash (`super::world::Service`).
//!
//! Log lines: `rp: ui: ...`.
//!
//! Clean room: our own design, written for FALLOUT RP.

pub mod chatbox;
pub mod draw;
pub mod kit;
mod item_ui;
pub mod menus;
pub mod wheel;

use crate::coop::Coop;
use bevy::ecs::system::SystemParam;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use kit::{Hit, Laid};
use menus::{Cue, Effect, MenuId, Open};
use nvf_play::activate::outcome::Action;
use nvf_play::activate::Target;
use nvf_play::ui_sounds::{UiEvent, UiMenu, UiSound};
use nvf_play::PlayState;
use wheel::{Slice, Wheel};

/// The key held for the action wheel (free in play: the game uses it only inside menus).
pub const WHEEL_KEY: KeyCode = KeyCode::KeyX;
/// Seconds the pointer rests on a part before its tooltip shows.
pub const TIP_DELAY: f32 = 0.5;
/// How often the carried tab reads the inventory, seconds.
const CARRIED_EVERY: f32 = 0.5;
/// How long a window waits after opening before its player leaving play closes it: the game's
/// own start menu arrives a moment after play does.
const SETTLE_SECS: f32 = 1.5;

/// What a slice of the action wheel does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelAction {
    /// Strike the object under the crosshair (as E on it).
    Work,
    /// Show the emotes (the player's eight, `nvf_play::emotes::EmoteSlots`).
    Emotes,
    /// Play catalogue emote `i`.
    Emote(usize),
    Menu(MenuId),
    /// Open the chat line.
    Chat,
}

/// Which ring the wheel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    Actions,
    Emotes,
}

/// The windows and the wheel.
#[derive(Resource, Default)]
pub struct RpUi {
    pub open: Option<Open>,
    pub wheel: Option<(Ring, Wheel<WheelAction>)>,
    /// The wheel stays up with the key let go (the emote ring): a click or Enter picks.
    pub sticky: bool,
    /// Real seconds the wheel key has been held, before the wheel opens.
    held: Option<f32>,
    /// The window is being dragged by its title: the pointer's offset from its corner.
    drag: Option<(f32, f32)>,
    /// The open window as last laid out (what the pointer works).
    pub laid: Laid,
    /// The pointer, interface units, while it is free.
    pub pointer: Option<(f32, f32)>,
    /// The screen, interface units.
    pub screen: (f32, f32),
    /// What the pointer rests on, and since when.
    rest: Option<(Hit, f32)>,
    /// The wheel asked for the chat line.
    pub chat_wanted: bool,
    /// Frames the game's controls stay off after the last window or wheel went (so the Esc
    /// or click that closed it does nothing more).
    linger: u8,
    /// Effects asked for from outside (the development channel), done next frame.
    pub queued: Vec<Effect>,
    /// A wheel action asked for from outside, done next frame.
    pub queued_action: Option<WheelAction>,
    /// Real seconds now (as last ticked).
    pub now: f32,
    last_carried: f32,
    /// Console lines a window asked for (the Characters window's Look opens the game's
    /// own face and body menu), run on the script frame.
    pub console: Vec<String>,
}

impl RpUi {
    /// A window or the wheel is up.
    pub fn busy(&self) -> bool {
        self.open.is_some() || self.wheel.is_some()
    }

    /// A line the server sent to this player only (a tell or a notice). True when a window
    /// took it as its answer; the chat then keeps it without showing it.
    pub fn take_reply_line(&mut self, rid: Option<u64>, line: &str) -> bool {
        let now = self.now;
        self.open.as_mut().is_some_and(|o| o.take_reply_line(rid, line, now))
    }

    pub fn take_data(&mut self, reply: &serde_json::Value) {
        if let Some(open) = self.open.as_mut() {
            open.take_data(reply);
        }
    }

    /// Open window `id` (closing any other); its first effects.
    pub fn open_menu(&mut self, id: MenuId) -> Vec<Effect> {
        let (o, fx) = Open::structured(id, self.now);
        info!("rp: ui: {} opened", id.title());
        self.open = Some(o);
        self.drag = None;
        self.rest = None;
        fx
    }

    /// Take the chat request (the wheel's Chat).
    pub fn take_chat(&mut self) -> bool {
        std::mem::take(&mut self.chat_wanted)
    }

    /// The window and wheel as text, for the development channel.
    pub fn report(&self) -> serde_json::Value {
        let now = self.now;
        let window = self.open.as_ref().map(|o| {
            let w = o.window(now);
            serde_json::json!({
                "menu": o.id.key(),
                "title": w.title,
                "tabs": w.tabs,
                "tab": w.tab,
                "rows": w.rows.iter().map(|r| serde_json::json!({ "key": r.key, "text": r.text, "right": r.right, "tip": r.tip, "dim": r.dim })).collect::<Vec<_>>(),
                "selected": w.list.selected,
                "buttons": w.buttons.iter().map(|b| serde_json::json!({ "label": b.label, "enabled": b.enabled, "warn": b.warn })).collect::<Vec<_>>(),
                "quantity": w.quantity.map(|q| serde_json::json!({ "value": q.value, "min": q.min, "max": q.max })),
                "status": w.status,
                "warn": w.status_warn,
                "waiting": o.waiting(),
                "field": w.field.as_ref().map(|f| serde_json::json!({ "hint": f.hint, "text": f.text })),
                "empty": w.empty,
            })
        });
        let wheel = self.wheel.as_ref().map(|(ring, w)| {
            serde_json::json!({
                "ring": format!("{ring:?}"),
                "slices": w.slices.iter().map(|s| serde_json::json!({ "label": s.label, "enabled": s.enabled })).collect::<Vec<_>>(),
                "picked": w.picked,
            })
        });
        serde_json::json!({ "window": window, "wheel": wheel, "busy": self.busy() })
    }
}

/// Whether play is free for the RP's own windows: playing, no console, game menu or
/// loading screen, linked to the RP server.
#[derive(SystemParam)]
pub struct Free<'w> {
    state: Res<'w, State<PlayState>>,
    console: Option<Res<'w, nvf_play::console::Console>>,
    active: Option<Res<'w, nvf_play::menu::ActiveMenu>>,
    loading: Option<Res<'w, nvf_play::loading::Loading>>,
    coop: Option<Res<'w, Coop>>,
}

impl Free<'_> {
    pub fn playing(&self) -> bool {
        *self.state.get() == PlayState::Playing
            && self.console.as_deref().is_none_or(|c| !c.open)
            && self.active.as_deref().is_none_or(|a| a.0.is_none())
            && self.loading.as_deref().is_none_or(|l| !l.active())
    }

    pub fn linked(&self) -> bool {
        self.coop.as_deref().is_some_and(|c| c.rp_view().id.is_some())
    }

    pub fn coop(&self) -> Option<&Coop> {
        self.coop.as_deref()
    }
}

/// The systems' order: input, then the chat's own (it reads whether the UI is busy), then
/// the answers, then drawing.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum RpUiSet {
    Input,
    /// The chat's own systems (`super::chat`).
    Chat,
    Tick,
    Draw,
}

pub struct RpUiPlugin;

impl Plugin for RpUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpUi>()
            .init_resource::<nvf_play::bindings::TextFieldOpen>()
            .init_resource::<nvf_play::bindings::OverlayPointer>()
            .add_message::<UiSound>()
            .add_message::<nvf_play::emotes::EmoteAsk>()
            .configure_sets(Update, (RpUiSet::Input, RpUiSet::Chat, RpUiSet::Tick, RpUiSet::Draw).chain().in_set(nvf_play::PlaySet::Ui))
            .add_systems(Update, (wheel_input, window_input).chain().in_set(RpUiSet::Input))
            .add_systems(Update, (carried, tick, controls, console_calls).chain().in_set(RpUiSet::Tick))
            .add_systems(Update, draw::draw.in_set(RpUiSet::Draw));
    }
}

/// A cue as the game's menu sound.
fn sound(c: Cue) -> UiSound {
    let event = match c {
        Cue::Open => UiEvent::Opened,
        Cue::Close => UiEvent::Closed,
        Cue::Focus => UiEvent::Focus,
        Cue::Switch => UiEvent::Switch,
        Cue::Picked => UiEvent::Picked,
        Cue::Refused => UiEvent::Refused,
    };
    UiSound { menu: UiMenu::Pause, event }
}

/// Carry out a window's effects.
fn run(ui: &mut RpUi, fx: Vec<Effect>, coop: Option<&Coop>, sounds: &mut MessageWriter<UiSound>) {
    for e in fx {
        match e {
            Effect::Send(line) => {
                info!("rp: ui: sends {line:?}");
                if !super::chat::send(coop, &line) {
                    if let Some(o) = ui.open.as_mut() {
                        o.said = Some(("Not sent: no link to the server.".into(), true, ui.now));
                        o.cancel();
                    }
                }
            }
            Effect::Request(line, rid) => {
                if !super::chat::send_with_id(coop, &line, Some(rid)) {
                    if let Some(o) = ui.open.as_mut() {
                        o.said = Some(("Not sent: no link to the server.".into(), true, ui.now));
                        o.cancel();
                    }
                }
            }
            Effect::Close => {
                if let Some(o) = ui.open.take() {
                    info!("rp: ui: {} closed", o.id.title());
                }
                ui.drag = None;
                ui.rest = None;
            }
            Effect::Sound(c) => {
                sounds.write(sound(c));
            }
            Effect::Console(line) => {
                info!("rp: ui: runs {line:?}");
                ui.console.push(line);
            }
        }
    }
}

/// The wheel's main ring, as things stand: Work only with an object to work under the
/// crosshair.
fn action_ring(can_work: bool) -> Wheel<WheelAction> {
    let s = |label: &str, enabled: bool, action: WheelAction| Slice { label: label.to_string(), enabled, action };
    Wheel::new(vec![
        s("Work", can_work, WheelAction::Work),
        s("Emotes", true, WheelAction::Emotes),
        s("Professions", true, WheelAction::Menu(MenuId::Skills)),
        s("Certifications", true, WheelAction::Menu(MenuId::Certs)),
        s("Stash", true, WheelAction::Menu(MenuId::Stash)),
        s("Job Board", true, WheelAction::Menu(MenuId::Contracts)),
        s("Characters", true, WheelAction::Menu(MenuId::Chars)),
        s("Chat", true, WheelAction::Chat),
    ])
}

/// The emote ring: the player's eight slots, an empty or missing one dim.
fn emote_ring(slots: Option<&nvf_play::emotes::EmoteSlots>, book: Option<&nvf_play::emotes::EmoteBook>) -> Wheel<WheelAction> {
    use nvf_play::emotes::{EmoteSlots, CATALOG};
    let default = EmoteSlots::default();
    let slots = slots.unwrap_or(&default);
    Wheel::new(
        slots
            .slots
            .iter()
            .map(|e| match e {
                Some(i) => Slice { label: CATALOG[*i].name.to_string(), enabled: book.is_none_or(|b| !b.ready || b.available(*i)), action: WheelAction::Emote(*i) },
                None => Slice { label: "(empty)".into(), enabled: false, action: WheelAction::Emotes },
            })
            .collect(),
    )
}

#[derive(SystemParam)]
struct WheelIo<'w> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    real: Res<'w, Time<Real>>,
    target: Option<Res<'w, Target>>,
    world: Option<ResMut<'w, super::world::RpWorld>>,
    slots: Option<Res<'w, nvf_play::emotes::EmoteSlots>>,
    book: Option<Res<'w, nvf_play::emotes::EmoteBook>>,
    emotes: MessageWriter<'w, nvf_play::emotes::EmoteAsk>,
    sounds: MessageWriter<'w, UiSound>,
    chat: Option<Res<'w, super::chat::RpChat>>,
}

/// Hold the wheel key: the wheel opens; point and let go (or click) to do a slice.
fn wheel_input(ui: ResMut<RpUi>, free: Free, mut io: WheelIo, windows: Query<&Window, With<PrimaryWindow>>) {
    let ui = ui.into_inner();
    let dt = io.real.delta_secs();
    let k = windows.single().map_or(1.0, |w| 960.0 / w.height().max(1.0)) / nvf_play::interface::unit_scale();
    let chat_open = io.chat.as_deref().is_some_and(|c| c.open);
    let can_work = io.target.as_deref().and_then(|t| t.0.as_ref()).is_some_and(|t| matches!(t.action, Action::Work { .. }));
    // F2 and I: the roleplay hub and the inventory, straight from play. No other window,
    // the wheel or the chat line up, and the pointer still belongs to the game.
    if ui.open.is_none() && ui.wheel.is_none() && free.playing() && free.linked() && !chat_open {
        for (key, id) in [(KeyCode::F2, MenuId::Hub), (KeyCode::KeyI, MenuId::Pack), (KeyCode::F10, MenuId::Admin)] {
            if io.keys.just_pressed(key) {
                let fx = ui.open_menu(id);
                run(ui, fx, free.coop(), &mut io.sounds);
                return;
            }
        }
    }
    // An action asked for from outside.
    let mut act = ui.queued_action.take();
    // E on a service object (`super::world`): its window.
    if let Some(s) = io.world.as_deref_mut().and_then(|w| w.asked.take()) {
        if act.is_none() && ui.wheel.is_none() && ui.open.is_none() && free.playing() && free.linked() && !chat_open {
            act = Some(WheelAction::Menu(service_menu(s)));
        }
    }
    if ui.wheel.is_none() {
        if !free.playing() || !free.linked() || chat_open || ui.open.is_some() {
            ui.held = None;
        } else if io.keys.just_pressed(WHEEL_KEY) {
            ui.held = Some(0.0);
        } else if let Some(h) = ui.held {
            if !io.keys.pressed(WHEEL_KEY) {
                ui.held = None;
            } else if h + dt >= wheel::HOLD {
                ui.held = None;
                ui.sticky = false;
                ui.wheel = Some((Ring::Actions, action_ring(can_work)));
                io.sounds.write(sound(Cue::Open));
                info!("rp: ui: action wheel opened (work {})", if can_work { "here" } else { "not here" });
            } else {
                ui.held = Some(h + dt);
            }
        }
    }
    if let Some((ring, w)) = ui.wheel.as_mut() {
        if !free.playing() {
            ui.wheel = None;
            return;
        }
        // Work comes and goes with the crosshair.
        if *ring == Ring::Actions && w.slices[0].enabled != can_work {
            w.slices[0].enabled = can_work;
            if w.picked == Some(0) && !can_work {
                w.picked = None;
            }
        }
        let before = w.picked;
        let d = io.motion.delta * k;
        if d != Vec2::ZERO {
            w.moved((d.x, d.y));
        }
        if io.keys.just_pressed(KeyCode::ArrowRight) || io.keys.just_pressed(KeyCode::ArrowDown) {
            w.step(1);
        }
        if io.keys.just_pressed(KeyCode::ArrowLeft) || io.keys.just_pressed(KeyCode::ArrowUp) {
            w.step(-1);
        }
        if w.picked != before && w.picked.is_some() {
            io.sounds.write(sound(Cue::Focus));
        }
        let cancel = io.keys.just_pressed(KeyCode::Escape) || io.mouse.just_pressed(MouseButton::Right) || (ui.sticky && io.keys.just_pressed(WHEEL_KEY));
        let pick = io.mouse.just_pressed(MouseButton::Left) || io.keys.just_pressed(KeyCode::Enter) || (!ui.sticky && !io.keys.pressed(WHEEL_KEY));
        if cancel {
            ui.wheel = None;
            io.sounds.write(sound(Cue::Close));
            info!("rp: ui: action wheel closed: nothing done");
        } else if pick {
            let picked = w.action();
            ui.wheel = None;
            match picked {
                Some(a) => act = Some(a),
                None => {
                    io.sounds.write(sound(Cue::Close));
                    info!("rp: ui: action wheel closed: nothing picked");
                }
            }
        }
    }
    let Some(a) = act else { return };
    info!("rp: ui: action wheel: {a:?}");
    match a {
        WheelAction::Work => {
            let key = io.target.as_deref().and_then(|t| t.0.as_ref()).filter(|t| matches!(t.action, Action::Work { .. })).map(|t| t.form_id);
            let key = key.zip(io.world.as_deref()).and_then(|(r, w)| w.key_of(r));
            let service = key.zip(io.world.as_deref()).and_then(|(k, w)| w.objs.get(&k)).and_then(super::world::Obj::service);
            if let Some(s) = service {
                let fx = ui.open_menu(service_menu(s));
                run(ui, fx, free.coop(), &mut io.sounds);
                return;
            }
            let sent = match (key, io.world.as_deref_mut()) {
                (Some(k), Some(w)) => super::world::send_work(w, free.coop(), k),
                _ => false,
            };
            io.sounds.write(sound(if sent { Cue::Picked } else { Cue::Refused }));
        }
        WheelAction::Emotes => {
            ui.wheel = Some((Ring::Emotes, emote_ring(io.slots.as_deref(), io.book.as_deref())));
            ui.sticky = true;
            io.sounds.write(sound(Cue::Switch));
        }
        WheelAction::Emote(i) => {
            io.emotes.write(nvf_play::emotes::EmoteAsk::Play { emote: i, cancel_after: None, variant: None });
            io.sounds.write(sound(Cue::Picked));
        }
        WheelAction::Menu(id) => {
            let fx = ui.open_menu(id);
            run(ui, fx, free.coop(), &mut io.sounds);
        }
        WheelAction::Chat => {
            ui.chat_wanted = true;
            io.sounds.write(sound(Cue::Picked));
        }
    }
}

/// The window a service object opens.
pub fn service_menu(s: super::world::Service) -> MenuId {
    use super::world::Service;
    match s {
        Service::Merchant => MenuId::Merchant,
        Service::Station => MenuId::Craft,
        Service::Board => MenuId::Contracts,
        Service::Storage => MenuId::Stash,
    }
}

#[derive(SystemParam)]
struct WindowIo<'w, 's> {
    typed: MessageReader<'w, 's, KeyboardInput>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    scroll: Res<'w, AccumulatedMouseScroll>,
    sounds: MessageWriter<'w, UiSound>,
}

/// The open window's keys and pointer.
fn window_input(ui: ResMut<RpUi>, free: Free, mut io: WindowIo, windows: Query<&Window, With<PrimaryWindow>>) {
    let ui = ui.into_inner();
    let now = ui.now;
    // The pointer and the screen in interface units.
    if let Ok(win) = windows.single() {
        let k = 960.0 / win.height().max(1.0) / nvf_play::interface::unit_scale();
        ui.screen = (win.width() * k, win.height() * k);
        ui.pointer = win.cursor_position().map(|p| (p.x * k, p.y * k));
    }
    let queued = std::mem::take(&mut ui.queued);
    if !queued.is_empty() {
        run(ui, queued, free.coop(), &mut io.sounds);
    }
    let Some(o) = ui.open.as_mut() else { return };
    // Leaving play closes the window, but a loading screen is not leaving play, and the game's
    // own start menu arrives a moment after play does: the server's creation window opens
    // while all that happens and must survive it.
    let loading = free.loading.as_deref().is_some_and(|l| l.active());
    if free.playing() {
        o.in_play |= now - o.opened >= SETTLE_SECS;
    } else if o.in_play && !loading {
        let fx = vec![Effect::Close];
        run(ui, fx, free.coop(), &mut io.sounds);
        return;
    }
    let shift = io.keys.pressed(KeyCode::ShiftLeft) || io.keys.pressed(KeyCode::ShiftRight);
    let mut fx = Vec::new();
    let typed: Vec<KeyboardInput> = io.typed.read().filter(|k| k.state.is_pressed()).cloned().collect();
    // Keys: a field takes them all while it is open (Enter sends, Esc closes the field).
    let k = &io.keys;
    if o.typing() {
        for t in &typed {
            match &t.logical_key {
                Key::Enter => {
                    fx.extend(o.submit_entry(now));
                    break;
                }
                Key::Escape => {
                    fx.extend(o.cancel_entry());
                    break;
                }
                Key::Backspace => o.backspace(),
                _ => {
                    if let Some(text) = t.text.as_deref() {
                        o.type_text(text);
                    }
                }
            }
        }
    } else if (o.id == MenuId::Hub && k.just_pressed(KeyCode::F2)) || (o.id == MenuId::Pack && k.just_pressed(KeyCode::KeyI)) || (o.id == MenuId::Admin && k.just_pressed(KeyCode::F10)) {
        // The key that opened it closes it again.
        fx.extend([Effect::Sound(Cue::Close), Effect::Close]);
    } else if k.just_pressed(KeyCode::Escape) {
        fx.extend([Effect::Sound(Cue::Close), Effect::Close]);
    } else if k.just_pressed(KeyCode::ArrowDown) {
        fx.extend(o.key_move(1));
    } else if k.just_pressed(KeyCode::ArrowUp) {
        fx.extend(o.key_move(-1));
    } else if k.just_pressed(KeyCode::PageDown) {
        fx.extend(o.key_move(kit::size::ROWS as i64));
    } else if k.just_pressed(KeyCode::PageUp) {
        fx.extend(o.key_move(-(kit::size::ROWS as i64)));
    } else if k.just_pressed(KeyCode::ArrowRight) {
        fx.extend(o.click(Hit::More, 0, shift, now));
    } else if k.just_pressed(KeyCode::ArrowLeft) {
        fx.extend(o.click(Hit::Less, 0, shift, now));
    } else if k.just_pressed(KeyCode::Tab) {
        let n = menus::spec(o.id).tabs.len();
        if n > 1 {
            let next = if shift { (o.tab + n - 1) % n } else { (o.tab + 1) % n };
            fx.extend(o.click(Hit::Tab(next), 0, false, now));
        }
    } else if k.just_pressed(KeyCode::Enter) || k.just_pressed(KeyCode::NumpadEnter) {
        if let Some(i) = o.window(now).buttons.iter().position(|b| b.enabled) {
            fx.extend(o.click(Hit::Button(i), 0, false, now));
        }
    }
    // The pointer.
    let p = ui.pointer;
    let hit = p.and_then(|p| ui.laid.hit(p));
    let o = ui.open.as_mut().expect("open above");
    match (ui.drag, p) {
        (Some((dx, dy)), Some(p)) if io.mouse.pressed(MouseButton::Left) => {
            o.at = Some((p.0 - dx, p.1 - dy));
        }
        _ => ui.drag = None,
    }
    let shown = hit.filter(|h| !matches!(h, Hit::Backing | Hit::Title));
    if o.hover != shown {
        o.hover = shown;
    }
    match (ui.rest, hit) {
        (Some((h, _)), Some(n)) if h == n => {}
        (_, Some(n)) => ui.rest = Some((n, now)),
        (_, None) => ui.rest = None,
    }
    if io.mouse.just_pressed(MouseButton::Left) {
        if let (Some(h), Some(p)) = (hit, p) {
            match h {
                Hit::Title => {
                    let f = ui.laid.frame;
                    ui.drag = Some((p.0 - f.x, p.1 - f.y));
                }
                Hit::Backing => {}
                h => {
                    let share = kit::track_share(&ui.laid, p);
                    let o = ui.open.as_mut().expect("open above");
                    fx.extend(o.click(h, share, shift, now));
                }
            }
        }
    }
    if io.mouse.just_pressed(MouseButton::Right) {
        fx.extend([Effect::Sound(Cue::Close), Effect::Close]);
    }
    let lines = match io.scroll.unit {
        MouseScrollUnit::Line => io.scroll.delta.y,
        MouseScrollUnit::Pixel => io.scroll.delta.y / 40.0,
    };
    if lines.abs() >= 0.5 && hit.is_some() {
        let by = -lines.round() as i64;
        let over_quantity = matches!(hit, Some(Hit::Less | Hit::More));
        let o = ui.open.as_mut().expect("open above");
        fx.extend(o.wheel(if over_quantity { -by } else { by }, over_quantity));
    }
    run(ui, fx, free.coop(), &mut io.sounds);
}

/// The carried tab's rows: the player's inventory, read twice a second while it shows.
fn carried(ui: ResMut<RpUi>, sim: Option<ResMut<nvf_play::sim::SimState>>) {
    let ui = ui.into_inner();
    let now = ui.now;
    let Some(o) = ui.open.as_ref() else { return };
    if !o.needs_carried() || now - ui.last_carried < CARRIED_EVERY {
        return;
    }
    ui.last_carried = now;
    let Some(mut sim) = sim else { return };
    let stacks = super::sync::player_stacks(&mut sim).unwrap_or_default();
    let named: Vec<(u32, i32, String)> = stacks
        .into_iter()
        .map(|(f, n)| (f, n, sim.name(fnv_sim::FormId(f)).filter(|s| !s.is_empty()).map_or_else(|| format!("{f:08X}"), str::to_string)))
        .collect();
    if let Some(o) = ui.open.as_mut() {
        o.set_carried(named);
    }
}

/// Time passes for the open window: answers gathered, requests timed out.
fn tick(ui: ResMut<RpUi>, real: Res<Time<Real>>, free: Free, mut sounds: MessageWriter<UiSound>) {
    let ui = ui.into_inner();
    ui.now = real.elapsed_secs();
    let now = ui.now;
    let fx = ui.open.as_mut().map(|o| o.tick(now)).unwrap_or_default();
    run(ui, fx, free.coop(), &mut sounds);
}

/// The game's controls off and the pointer free while a window or the wheel is up (the
/// chat's line also keeps the keyboard), a few frames longer once they go.
fn controls(mut ui: ResMut<RpUi>, chat: Option<Res<super::chat::RpChat>>, mini: Option<Res<super::mini::RpMini>>, map: Option<Res<super::map::RpMap>>, mut field: ResMut<nvf_play::bindings::TextFieldOpen>, mut overlay: ResMut<nvf_play::bindings::OverlayPointer>) {
    // Held a few frames past closing, so the key that closed it (Escape) does not reach the
    // game too (the pause menu).
    let held = ui.busy() || chat.as_deref().is_some_and(|c| c.open) || mini.as_deref().is_some_and(|m| m.busy()) || map.as_deref().is_some_and(|m| m.open);
    if held {
        ui.linger = 3;
    } else {
        ui.linger = ui.linger.saturating_sub(1);
    }
    let keys = held || ui.linger > 0;
    if field.0 != keys {
        field.0 = keys;
    }
    // The wheel reads the mouse's motion; the windows the pointer.
    let pointer = ui.open.is_some() || ui.wheel.is_some() || map.as_deref().is_some_and(|m| m.open) || mini.as_deref().is_some_and(|m| m.picking());
    if overlay.0 != pointer {
        overlay.0 = pointer;
    }
}

/// Console lines the windows asked for, run on the script frame.
fn console_calls(mut ui: ResMut<RpUi>, script: Option<ResMut<nvf_play::script::ScriptState>>) {
    if ui.console.is_empty() {
        return;
    }
    let Some(mut st) = script else { return };
    for line in std::mem::take(&mut ui.console) {
        st.console.push(nvf_play::console::ConsoleCall { line, selected: None, active_quest: None });
    }
}

/// The development channel's `menu`: open, close or work the window as the player would;
/// what it sends goes next frame.
pub fn dev_menu(ui: &mut RpUi, args: &serde_json::Value) -> Result<(), String> {
    let s = |k: &str| args.get(k).and_then(serde_json::Value::as_str).unwrap_or("");
    let i = args.get("i").and_then(serde_json::Value::as_u64).unwrap_or(0) as usize;
    let now = ui.now;
    match s("op") {
        "open" => {
            let id = MenuId::from_key(s("id")).ok_or_else(|| format!("no window {:?}: one of {}", s("id"), MenuId::ALL.map(MenuId::key).join(", ")))?;
            let fx = ui.open_menu(id);
            ui.queued.extend(fx);
        }
        "close" => ui.queued.push(Effect::Close),
        "click" => {
            let o = ui.open.as_mut().ok_or("no window open")?;
            let hit = match s("hit") {
                "row" => Hit::Row(i),
                "tab" => Hit::Tab(i),
                "button" => Hit::Button(i),
                "less" => Hit::Less,
                "more" => Hit::More,
                "close" => Hit::Close,
                "refresh" => Hit::Button(o.window(now).buttons.len().saturating_sub(1)),
                other => return Err(format!("no part {other:?}")),
            };
            let fx = o.click(hit, 0, args.get("big").and_then(serde_json::Value::as_bool).unwrap_or(false), now);
            ui.queued.extend(fx);
        }
        "key" => {
            let o = ui.open.as_mut().ok_or("no window open")?;
            let fx = o.key_move(args.get("by").and_then(serde_json::Value::as_i64).unwrap_or(1));
            ui.queued.extend(fx);
        }
        "type" => {
            let o = ui.open.as_mut().ok_or("no window open")?;
            if !o.typing() {
                return Err("no field open".into());
            }
            o.type_text(s("text"));
        }
        "enter" => {
            let o = ui.open.as_mut().ok_or("no window open")?;
            let fx = o.submit_entry(now);
            ui.queued.extend(fx);
        }
        "esc" => {
            let o = ui.open.as_mut().ok_or("no window open")?;
            let fx = o.cancel_entry();
            ui.queued.extend(fx);
        }
        other => return Err(format!("no op {other:?}: open, close, click, key, type, enter, esc")),
    }
    Ok(())
}

/// The development channel's `wheel`: do a slice's action as if picked.
pub fn dev_wheel(ui: &mut RpUi, args: &serde_json::Value) -> Result<(), String> {
    let a = args.get("action").and_then(serde_json::Value::as_str).unwrap_or("");
    let action = match a {
        "work" => WheelAction::Work,
        "emotes" => WheelAction::Emotes,
        "chat" => WheelAction::Chat,
        _ => match (a.strip_prefix("emote:").and_then(|n| n.parse::<usize>().ok()), MenuId::from_key(a)) {
            (Some(i), _) if i < nvf_play::emotes::CATALOG.len() => WheelAction::Emote(i),
            (_, Some(id)) => WheelAction::Menu(id),
            _ => return Err(format!("no action {a:?}")),
        },
    };
    ui.queued_action = Some(action);
    Ok(())
}

/// The tooltip to show now, if the pointer has rested long enough.
pub(crate) fn resting(ui: &RpUi) -> Option<Hit> {
    ui.rest.filter(|(_, since)| ui.now - since >= TIP_DELAY).map(|(h, _)| h)
}
