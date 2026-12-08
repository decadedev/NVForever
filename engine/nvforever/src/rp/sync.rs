//! FALLOUT RP: the character's inventory is the server's (`nvf_coop::rp`).
//!
//! - **Server → client.** An `INV_SET` is the whole inventory the server holds. Once the
//!   world is playable, the difference from the player's own inventory is made up with
//!   the game's own AddItem / RemoveItem (silent), run on the script frame as console
//!   lines are, so equipment, weight and the item menus follow as they would for a script.
//! - **Client → server.** Every [`REPORT_EVERY`], when the player's inventory differs from
//!   the last one reported (a pickup, a purchase, a use), it goes to the server whole as an
//!   `INV_REPORT`; the server decides what it keeps (server/mojave-server).
//! - **Start-up.** A fresh run's own scripts hand out the new-game kit a few seconds in.
//!   For [`STARTUP_PIN`] after the first inventory of a run, the server's is kept: what
//!   the start-up adds or takes is undone, never reported (a new character waits it out
//!   before its first report, so the server adopts the inventory whole).
//! - **Notices** from the server are shown in the top-left message area; notices and chat
//!   lines go on to the chat box (`super::chat`), world objects to `super::world`.
//! - **Release.** The server's hello is answered with this game's release
//!   (`super::release`), which the server checks.
//! - **The character's spot.** On joining, the server says where the character last stood;
//!   once the world is playable the player travels there (behind a loading screen).

use crate::coop::rp_view;
use crate::coop::Coop;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_coop::rp::{self, kind, Assembler};
use nvf_play::console::ConsoleCall;
use nvf_play::corner_messages::CornerMessages;
use nvf_play::loading::TravelRequest;
use nvf_play::{Location, Travel};
use nvf_play::script::ScriptState;
use nvf_play::script_events::Note;
use nvf_play::sim::SimState;
use std::time::{Duration, Instant};

/// An inventory by form: (FormID, count), forms in order.
type Stacks = Vec<(u32, i32)>;

const REPORT_EVERY: Duration = Duration::from_secs(2);
/// How long after a run's first inventory the start-up's own changes are undone.
const STARTUP_PIN: Duration = Duration::from_secs(30);

#[derive(Resource, Default)]
pub struct RpSync {
    assembler: Assembler,
    /// The server's inventory waiting to be applied (serial, stacks).
    want: Option<(u32, Stacks)>,
    /// The serial last applied, and the lines still running for it.
    applied: Option<u32>,
    reported: Option<Stacks>,
    report_serial: u32,
    last_report: Option<Instant>,
    /// Frames to wait after applying before reporting (the lines run on the next frames).
    settle: u32,
    /// Where the server says the character last stood, until the player is sent there.
    spot: Option<Travel>,
    /// Until when, and to what, the start-up's changes are undone (`None` for a new
    /// character: nothing to keep, only reports held).
    pin: Option<(Instant, Option<Stacks>)>,
    /// The run's first inventory has come (the pin is only for the start-up).
    started: bool,
    /// What the server says the character wore and held (`SPOT` `worn`, `weapon`), put on
    /// again once its inventory is in.
    dress: Option<Vec<u32>>,
    /// The character's look (`SPOT` `look`, `crate::coop::encode_look` bytes), put on once
    /// the game runs.
    look: Option<Vec<u8>>,
    /// The server asked for character creation (`SERVER` `create`): the Characters window
    /// opens once the game runs.
    create: bool,
}

/// Standard base64 (with or without padding), as the server sends a look.
fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

impl RpSync {
    pub fn applied_serial(&self) -> Option<u32> {
        self.applied
    }
}

pub struct RpSyncPlugin;

impl Plugin for RpSyncPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpSync>()
            .init_resource::<super::forms::RpForms>()
            // The realm plugin's load index is read once the game's load order is open,
            // before any of the server's forms are used.
            .add_systems(Update, (super::forms::resolve_forms, sync).chain().in_set(nvf_play::PlaySet::Sync));
    }
}

/// The player's own inventory, by form, sorted: only what a player owns (counts above 0).
/// The player's inventory as (form, count) stacks (the RP windows' carried tabs too).
pub(crate) fn player_stacks(sim: &mut SimState) -> Option<Stacks> {
    native(sim)
}

fn native(sim: &mut SimState) -> Option<Stacks> {
    let inv = sim.world.inventory_mut(FormId::PLAYER_REF).ok()?;
    let mut m: std::collections::BTreeMap<u32, i32> = std::collections::BTreeMap::new();
    for (f, n) in inv.iter() {
        if n > 0 {
            *m.entry(f.0).or_default() += n;
        }
    }
    Some(m.into_iter().collect())
}

/// Make inventory changes with the game's own silent AddItem / RemoveItem, run on the
/// script frame as console lines are.
fn run_changes(st: &mut ScriptState, changes: &[(u32, i32)]) {
    for (form, d) in changes {
        let line = if *d > 0 { format!("player.additem {form:08X} {d} 1") } else { format!("player.removeitem {form:08X} {} 1", -d) };
        st.console.push(ConsoleCall { line, selected: None, active_quest: None });
    }
}

#[allow(clippy::too_many_arguments)]
fn sync(
    mut s: ResMut<RpSync>,
    loc: Option<Res<Location>>,
    mut travel: MessageWriter<TravelRequest>,
    coop: Option<ResMut<Coop>>,
    mut sim: Option<ResMut<SimState>>,
    mut script: Option<ResMut<ScriptState>>,
    mut corner: Option<ResMut<CornerMessages>>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    (mut chat, mut world, mut mini): (ResMut<super::chat::RpChat>, ResMut<super::world::RpWorld>, ResMut<super::mini::RpMini>),
    mut ui: Option<ResMut<super::ui::RpUi>>,
    forms: Option<Res<super::forms::RpForms>>,
) {
    let Some(mut coop) = coop else { return };
    // The realm plugin's real load index: the server names its records at the content's.
    let forms = forms.as_deref().copied().unwrap_or_default();
    for (_, item) in rp_view::inbox_take() {
        match item.first().copied() {
            Some(kind::INV_SET) => {
                if let Some((serial, stacks)) = s.assembler.take(&item) {
                    info!("rp: the server's inventory {serial}: {} stacks", stacks.len());
                    s.want = Some((serial, stacks));
                }
            }
            // Notices show in the corner as the game's own messages, and in the chat box.
            Some(kind::NOTICE) => {
                if let (Some((_, text)), Some(c)) = (rp::decode_text(&item), corner.as_deref_mut()) {
                    info!("rp: notice {text}");
                    c.push(Note::from(text));
                }
                chat.inbox.push(item);
            }
            Some(kind::CHAT) => chat.inbox.push(item),
            // The server's hello: answer with this game's release (`super::release`).
            Some(kind::SERVER) => {
                let Some((_, text)) = rp::decode_text(&item) else { continue };
                if serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("create").and_then(|c| c.as_bool())) == Some(true) {
                    info!("rp: the server asks for character creation");
                    s.create = true;
                }
                if let Some((hello, note)) = super::release::answer(&text, super::release::installed()) {
                    if !coop.rp_send(rp::encode_text(kind::SERVER, &hello)) {
                        warn!("rp: the release hello was not sent (no stream)");
                    }
                    if let (Some(n), Some(c)) = (note, corner.as_deref_mut()) {
                        c.push(Note::from(n));
                    }
                }
            }
            Some(kind::ROSTER) => {
                let Some(v) = rp::decode_text(&item).and_then(|(_, t)| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
                let me = coop.rp_view().id;
                for n in v.get("names").and_then(|n| n.as_array()).into_iter().flatten() {
                    let (Some(id), Some(name)) = (n.get("id").and_then(|i| i.as_u64()), n.get("name").and_then(|s| s.as_str())) else { continue };
                    if Some(id as u8) != me {
                        coop.rp_rename(id as u8, name);
                    }
                }
            }
            // A staff order (F10 administration) from the server. The client runs only the
            // lines this table names: nothing the server sends is ever run as console text.
            Some(kind::ORDER) => {
                let Some((_, text)) = rp::decode_text(&item) else { continue };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                let num = |k: &str| v.get(k).and_then(|x| x.as_f64()).map(|x| format!("{x:.2}"));
                let mut lines: Vec<String> = Vec::new();
                match v.get("a").and_then(|a| a.as_str()).unwrap_or("") {
                    "heal" => lines.push("player.restoreav health 9999".into()),
                    "god" => lines.push("tgm".into()),
                    "noclip" => lines.push("tcl".into()),
                    "invis" => lines.push(format!("player.setalpha {}", if v.get("on").and_then(|o| o.as_bool()).unwrap_or(true) { "0" } else { "1" })),
                    "tp" => {
                        if let (Some(x), Some(y), Some(z)) = (num("x"), num("y"), num("z")) {
                            lines.extend([format!("player.setpos x {x}"), format!("player.setpos y {y}"), format!("player.setpos z {z}")]);
                        }
                    }
                    other => warn!("rp: order {other:?} is not one this build knows"),
                }
                for line in lines {
                    info!("rp: order {line}");
                    if let Some(st) = script.as_deref_mut() {
                        st.console.push(ConsoleCall { line, selected: None, active_quest: None });
                    }
                }
            }
            Some(kind::PLACE | kind::OBJ | kind::PROGRESS) => world.inbox.push(item),
            Some(kind::MINI) => mini.inbox.push(item),
            Some(kind::SPOT) => {
                let Some(v) = rp::decode_text(&item).and_then(|(_, t)| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
                let form = v.get("form").and_then(|f| f.as_u64()).unwrap_or(0) as u32;
                let interior = v.get("interior").and_then(|i| i.as_bool()).unwrap_or(false);
                let feet: Vec<f32> = v.get("feet").and_then(|f| f.as_array()).map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default();
                let yaw = v.get("yaw").and_then(|y| y.as_f64()).unwrap_or(0.0) as f32;
                let worn: Vec<u32> = v.get("worn").and_then(|w| w.as_array()).into_iter().flatten().filter_map(|f| f.as_u64()).map(|f| f as u32).chain(v.get("weapon").and_then(|w| w.as_u64()).map(|w| w as u32)).filter(|f| *f != 0).collect();
                if !worn.is_empty() {
                    s.dress = Some(worn);
                }
                if let Some(b) = v.get("look").and_then(|l| l.as_str()).and_then(unbase64) {
                    s.look = Some(b);
                }
                if form != 0 && feet.len() == 3 {
                    let (world, interior) = if interior { (None, Some(form)) } else { (Some(form), None) };
                    s.spot = Some(Travel { world, interior, feet: [feet[0], feet[1], feet[2]], heading_deg: yaw.to_degrees(), pitch_deg: None });
                }
            }
            _ => {}
        }
    }
    let joined = coop.rp_view().id.is_some();
    if !joined || loading.as_deref().is_some_and(|l| l.active()) {
        return;
    }
    let (Some(sim), Some(st)) = (sim.as_deref_mut(), script.as_deref_mut()) else { return };
    if st.rt.is_none() {
        return;
    }
    if std::mem::take(&mut s.create) {
        if let Some(ui) = ui.as_deref_mut() {
            let fx = ui.open_menu(super::ui::menus::MenuId::Chars);
            ui.queued.extend(fx);
        }
    }
    if let Some(bytes) = s.look.take() {
        match crate::coop::decode_look(&bytes) {
            Some((Some(look), _)) => {
                info!("rp: the character's look put back on (race {:08X})", look.race.0);
                if let Some(rt) = st.rt.as_mut() {
                    rt.game.player.look = Some(look);
                }
            }
            Some((None, _)) => {}
            None => warn!("rp: the server's look could not be read ({} bytes)", bytes.len()),
        }
    }
    if let Some(t) = s.spot.take() {
        let here = loc.as_deref().map(|l| (l.interior, l.world));
        let same_place = here.is_some_and(|(i, w)| match t.interior {
            Some(c) => i == Some(c),
            None => i.is_none() && t.world == Some(w),
        });
        info!("rp: back to the character's spot {:?} {:?} {:?}{}", t.world, t.interior, t.feet, if same_place { " (same place)" } else { "" });
        travel.write(TravelRequest(t));
        return;
    }
    if let Some((serial, server_want)) = s.want.take() {
        if serial == 0 {
            // A new character: the server has no inventory yet and takes this one.
            info!("rp: the server asks for this character's inventory");
            s.applied = Some(0);
            s.reported = None;
            s.last_report = None;
            if !s.started {
                s.started = true;
                s.pin = Some((Instant::now() + STARTUP_PIN, None));
            }
            return;
        }
        let Some(have) = native(sim) else {
            s.want = Some((serial, server_want));
            return;
        };
        let want: Stacks = server_want.iter().map(|&(f, n)| (forms.local(f), n)).collect();
        let changes = rp::diff(&have, &want);
        run_changes(st, &changes);
        info!("rp: applying the server's inventory {serial}: {} changes", changes.len());
        s.applied = Some(serial);
        if !s.started {
            s.started = true;
            s.pin = Some((Instant::now() + STARTUP_PIN, Some(want.clone())));
        }
        s.reported = Some(want);
        s.settle = 3;
        return;
    }
    if s.settle > 0 {
        s.settle -= 1;
        return;
    }
    // Nothing reported until the server's inventory came and was applied: a fresh
    // client's own starting items are not the character's.
    if s.applied.is_none() || !st.console.is_empty() {
        return;
    }
    // The character's clothes and weapon, once its inventory is in.
    if let Some(dress) = s.dress.take() {
        info!("rp: putting back on {} worn and held form(s)", dress.len());
        for f in dress {
            let f = forms.local(f);
            st.console.push(ConsoleCall { line: format!("player.equipitem {f:08X} 1"), selected: None, active_quest: None });
        }
        return;
    }
    let now = Instant::now();
    if s.last_report.is_some_and(|t| now.duration_since(t) < REPORT_EVERY) {
        return;
    }
    s.last_report = Some(now);
    let Some(have) = native(sim) else { return };
    if let Some((until, keep)) = s.pin.clone() {
        if now >= until {
            info!("rp: start-up over: inventory changes are reported from now on");
            s.pin = None;
        } else {
            if let Some(keep) = keep.filter(|k| *k != have) {
                let changes = rp::diff(&have, &keep);
                run_changes(st, &changes);
                info!("rp: undid {} start-up change(s) to the character's inventory", changes.len());
                s.settle = 3;
            }
            return;
        }
    }
    if s.reported.as_ref() == Some(&have) {
        return;
    }
    s.report_serial = s.report_serial.wrapping_add(1);
    let serial = s.report_serial;
    let named: Stacks = have.iter().map(|&(f, n)| (forms.content(f), n)).collect();
    let parts = rp::encode_inventory(kind::INV_REPORT, serial, &named);
    if parts.into_iter().all(|p| coop.rp_send(p)) {
        info!("rp: reported the inventory to the server ({} stacks)", have.len());
        s.reported = Some(have);
    }
}
