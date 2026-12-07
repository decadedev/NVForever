//! FALLOUT RP: the chat box. T or Enter (or `/`, which starts a command) opens a line at the
//! bottom left; Enter sends it to the server, Esc puts it away. The server decides who
//! hears it (say, whisper, shout, `/me`, `/ooc`; server/PROTOCOL.md) and sends each line
//! back stamped with the speaker's name. Lines and server notices stay on screen for
//! [`SHOWN`], all of them while the box is open.
//!
//! While the line is open the keyboard is the box's (`nvf_play::bindings::TextFieldOpen`):
//! no key moves, fires or opens anything, and the world goes on (other players keep moving,
//! the mouse still looks round, and Auto Move keeps walking).
//!
//! On a roleplay server time is shared, so T, the game's Wait key, opens chat instead and the
//! Wait and Sleep menus stay shut (`nvf_play::wait::WaitDisabled`). Auto Move (Q) and Always
//! Run (Caps Lock) are the auto-walk and auto-run toggles; drawing a weapon or being downed
//! stops Auto Move, as Forward and Back do.
//!
//! The box is drawn in the game's own faces and the interface colour, as the RP windows are
//! (BACKLOG A6; `super::ui::chatbox`, `super::ui::draw`). While an RP window waits for the
//! server's answer to its command, the lines the server sends this player only (tells and
//! notices) are the window's: kept here, not shown (`super::ui::RpUi::take_line`). The action
//! wheel's Chat opens the line too.

use crate::coop::Coop;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use nvf_coop::rp::{self, kind};
use nvf_play::PlayState;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a line stays on screen with the box closed.
const SHOWN: Duration = Duration::from_secs(18);
/// The lines kept.
const KEPT: usize = 60;
/// The longest line a player may type (the server cuts longer ones too).
const MAX_INPUT: usize = 240;

#[derive(Resource, Default)]
pub struct RpChat {
    /// Items for this module, routed by `super::sync`.
    pub inbox: Vec<Vec<u8>>,
    pub open: bool,
    input: String,
    lines: VecDeque<(String, Instant)>,
    history: Vec<String>,
    recall: Option<usize>,
}

impl RpChat {
    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(|(l, _)| l.as_str())
    }

    fn push(&mut self, line: String) {
        self.push_at(line, Instant::now());
    }

    /// Kept, not shown with the box closed (a window's answer).
    fn push_quiet(&mut self, line: String) {
        let at = Instant::now().checked_sub(SHOWN).unwrap_or_else(Instant::now);
        self.push_at(line, at);
    }

    fn push_at(&mut self, line: String, at: Instant) {
        if self.lines.len() >= KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back((line, at));
    }

    /// The lines on screen now, oldest first: all kept with the box open, else the recent.
    pub fn recent(&self) -> Vec<&str> {
        self.lines.iter().filter(|(_, at)| self.open || at.elapsed() < SHOWN).map(|(l, _)| l.as_str()).collect()
    }

    /// The line being typed, with the box open.
    pub fn typed(&self) -> Option<&str> {
        self.open.then_some(self.input.as_str())
    }
}

pub struct RpChatPlugin;

impl Plugin for RpChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpChat>().init_resource::<nvf_play::bindings::TextFieldOpen>().add_systems(Update, (take, keys).chain().in_set(super::ui::RpUiSet::Chat)).add_systems(Update, shared_time);
    }
}

/// Whether a line the server sent is to this player only (a notice, or a line with no
/// speaker: a command's answer), so an RP window waiting for an answer may take it.
fn to_me(k: u8, text: &str) -> bool {
    k == kind::NOTICE || serde_json::from_str::<Value>(text).is_ok_and(|v| v.get("from").is_none())
}

/// A line the server sent, as shown.
fn shown(k: u8, text: &str) -> String {
    if k == kind::NOTICE {
        return format!("[Server] {text}");
    }
    let Ok(v) = serde_json::from_str::<Value>(text) else { return text.to_string() };
    let line = v.get("line").and_then(Value::as_str).unwrap_or("");
    match (v.get("ch").and_then(Value::as_str), v.get("from").and_then(Value::as_str)) {
        (Some("me"), _) => line.to_string(),
        (Some(ch), Some(from)) if ch != "say" => format!("[{}] {from}: {line}", ch.to_uppercase()),
        (_, Some(from)) => format!("{from}: {line}"),
        _ => line.to_string(),
    }
}

fn take(mut chat: ResMut<RpChat>, mut ui: ResMut<super::ui::RpUi>, mut map: ResMut<super::map::RpMap>) {
    for item in std::mem::take(&mut chat.inbox) {
        if let Some((k, text)) = rp::decode_text(&item) {
            let reply = (k == kind::CHAT).then(|| serde_json::from_str::<Value>(&text).ok()).flatten();
            if let Some(reply) = &reply {
                if reply["ch"] == "data" && reply["what"] == "map" {
                    map.inbox.push(reply.clone());
                    continue;
                }
                if reply["ch"] == "data" {
                    ui.take_data(reply);
                    continue;
                }
            }
            let line = shown(k, &text);
            let rid = reply.as_ref().and_then(|v| v["rid"].as_u64());
            if to_me(k, &text) && ui.take_reply_line(rid, &line) {
                info!("rp: chat: (to the window) {line}");
                chat.push_quiet(line);
                continue;
            }
            info!("rp: chat: {line}");
            chat.push(line);
        }
    }
}

/// Send a line typed by the player to the server; false with no link.
pub fn send(coop: Option<&Coop>, line: &str) -> bool {
    send_with_id(coop, line, None)
}

pub fn send_with_id(coop: Option<&Coop>, line: &str, rid: Option<u64>) -> bool {
    let line: String = line.chars().filter(|c| !c.is_control()).take(MAX_INPUT).collect();
    let v = match rid {
        Some(rid) => serde_json::json!({ "line": line, "rid": rid }),
        None => serde_json::json!({ "line": line }),
    };
    coop.is_some_and(|c| c.rp_send(rp::encode_text(kind::CHAT, &v.to_string())))
}

#[allow(clippy::too_many_arguments)]
fn keys(
    mut chat: ResMut<RpChat>,
    mut typed: MessageReader<KeyboardInput>,
    state: Res<State<PlayState>>,
    mut field: ResMut<nvf_play::bindings::TextFieldOpen>,
    console: Option<Res<nvf_play::console::Console>>,
    active: Option<Res<nvf_play::menu::ActiveMenu>>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    coop: Option<Res<Coop>>,
    mut ui: ResMut<super::ui::RpUi>,
) {
    let typed: Vec<KeyboardInput> = typed.read().filter(|k| k.state.is_pressed()).cloned().collect();
    if !chat.open {
        // Retain ownership for the frame that closed chat, so pause and other
        // input systems cannot see the same Escape or Enter press.
        field.0 = false;
        let wanted = ui.take_chat();
        let free = *state.get() == PlayState::Playing
            && !ui.busy()
            && console.as_deref().is_none_or(|c| !c.open)
            && active.as_deref().is_none_or(|a| a.0.is_none())
            && loading.as_deref().is_none_or(|l| !l.active());
        if !free || coop.as_deref().is_none_or(|c| c.rp_view().id.is_none()) {
            return;
        }
        let opener = typed.iter().find(|k| matches!(k.key_code, KeyCode::KeyT | KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Slash)).map(|k| k.key_code).or(wanted.then_some(KeyCode::Enter));
        if let Some(k) = opener {
            chat.open = true;
            chat.recall = None;
            chat.input = if k == KeyCode::Slash { "/".into() } else { String::new() };
            field.0 = true;
            info!("rp: chat open");
        }
        return;
    }
    let mut close = false;
    for k in &typed {
        match &k.logical_key {
            Key::Enter => {
                let line = std::mem::take(&mut chat.input).trim().to_string();
                if !line.is_empty() {
                    if chat.history.last() != Some(&line) {
                        chat.history.push(line.clone());
                    }
                    if !send(coop.as_deref(), &line) {
                        chat.push("(not sent: no link to the server)".into());
                    }
                }
                close = true;
                break;
            }
            Key::Escape => {
                chat.input.clear();
                close = true;
                break;
            }
            Key::Backspace => {
                chat.input.pop();
            }
            Key::ArrowUp | Key::ArrowDown => {
                let n = chat.history.len();
                if n == 0 {
                    continue;
                }
                let up = k.logical_key == Key::ArrowUp;
                chat.recall = match (chat.recall, up) {
                    (None, true) => Some(0),
                    (None, false) => None,
                    (Some(i), true) => Some((i + 1).min(n - 1)),
                    (Some(0), false) => None,
                    (Some(i), false) => Some(i - 1),
                };
                chat.input = chat.recall.map(|i| chat.history[n - 1 - i].clone()).unwrap_or_default();
            }
            _ => {
                if let Some(t) = k.text.as_deref().filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control())) {
                    if chat.input.chars().count() + t.chars().count() <= MAX_INPUT {
                        chat.input.push_str(t);
                    }
                }
            }
        }
    }
    if close || *state.get() != PlayState::Playing {
        chat.open = false;
        info!("rp: chat closed");
    }
}

/// What a roleplay server turns off: waiting, the inventory without a Pip-Boy, fast travel.
type SharedRules<'w> = (
    Option<ResMut<'w, nvf_play::wait::WaitDisabled>>,
    Option<ResMut<'w, nvf_play::pipboy::NeedsPipBoy>>,
    Option<ResMut<'w, nvf_play::pipboy::data::travel::FastTravelOff>>,
    Option<ResMut<'w, nvf_play::combat::WorldReach>>,
);

/// How much further a melee blow reaches a deposit or log than the weapon's reach: the
/// player's capsule stops short of a boulder's face (`super::world`, Blows).
const WORK_REACH: f32 = 60.0;

/// On a roleplay server: no waiting or fast travel, and Auto Move stops when a weapon is drawn or the
/// player is downed.
fn shared_time(
    coop: Option<Res<Coop>>,
    (wait, needs, travel, reach): SharedRules,
    control: Option<ResMut<nvf_play::control::PlayerControl>>,
    downed: Option<Res<nvf_play::coop_downed::DownedScreen>>,
    mut drawn: Local<bool>,
) {
    let rp = coop.as_deref().is_some_and(|c| c.rp_view().id.is_some());
    if let Some(mut w) = wait {
        w.set_if_neq(nvf_play::wait::WaitDisabled(rp));
    }
    // A character finds its Pip-Boy in the world (PRODUCT R20c): no inventory until it does.
    // The Mojave is walked (or driven by caravan): no fast travel on a roleplay server.
    if let Some(mut t) = travel {
        t.set_if_neq(nvf_play::pipboy::data::travel::FastTravelOff(rp));
    }
    if let Some(mut n) = needs {
        n.set_if_neq(nvf_play::pipboy::NeedsPipBoy(rp));
    }
    if let Some(mut r) = reach {
        r.set_if_neq(nvf_play::combat::WorldReach(if rp { WORK_REACH } else { 0.0 }));
    }
    let Some(mut c) = control else { return };
    let draws = c.weapon_out && !*drawn;
    *drawn = c.weapon_out;
    if rp && c.auto_move && (draws || downed.is_some_and(|d| d.0.is_some())) {
        c.auto_move = false;
        info!("rp: auto move stopped ({})", if draws { "weapon drawn" } else { "downed" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_lines_are_shown_by_channel() {
        assert_eq!(shown(kind::CHAT, r#"{"from":"Ada","line":"hello","ch":"say"}"#), "Ada: hello");
        assert_eq!(shown(kind::CHAT, r#"{"from":"Ada","line":"* Ada waves","ch":"me"}"#), "* Ada waves");
        assert_eq!(shown(kind::CHAT, r#"{"from":"Ada","line":"brb","ch":"ooc"}"#), "[OOC] Ada: brb");
        assert_eq!(shown(kind::NOTICE, "Restart in 5"), "[Server] Restart in 5");
    }

    #[test]
    fn answers_and_notices_are_to_me() {
        assert!(to_me(kind::CHAT, r#"{"line":"You carry no tools.","ch":"me"}"#));
        assert!(to_me(kind::NOTICE, "Restart in 5"));
        assert!(!to_me(kind::CHAT, r#"{"from":"Ada","line":"hello","ch":"say"}"#));
        assert!(!to_me(kind::CHAT, r#"{"from":"Ada","line":"* Ada waves","ch":"me"}"#));
    }
}
