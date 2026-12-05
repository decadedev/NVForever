//! FALLOUT RP: the chat box. Enter (or `/`, which starts a command) opens a line at the
//! bottom left; Enter sends it to the server, Esc puts it away. The server decides who
//! hears it (say, whisper, shout, `/me`, `/ooc`; server/PROTOCOL.md) and sends each line
//! back stamped with the speaker's name. Lines and server notices stay on screen for
//! [`SHOWN`], all of them while the box is open.
//!
//! While the line is open the keyboard is the box's (`nvf_play::bindings::TextFieldOpen`):
//! no key moves, fires or opens anything, and the world goes on (other players keep moving,
//! the mouse still looks round).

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
/// The lines kept, and the lines drawn.
const KEPT: usize = 60;
const DRAWN: usize = 9;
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
        if self.lines.len() >= KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back((line, Instant::now()));
    }
}

#[derive(Component)]
struct ChatPanel;
#[derive(Component)]
struct ChatLines;
#[derive(Component)]
struct ChatInput;

type InputText<'w, 's> = Query<'w, 's, (&'static mut Text, &'static mut Visibility), (With<ChatInput>, Without<ChatLines>, Without<ChatPanel>)>;

pub struct RpChatPlugin;

impl Plugin for RpChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RpChat>().init_resource::<nvf_play::bindings::TextFieldOpen>().add_systems(Update, (take, keys, draw).chain().in_set(nvf_play::PlaySet::Ui));
    }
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

fn take(mut chat: ResMut<RpChat>) {
    for item in std::mem::take(&mut chat.inbox) {
        if let Some((k, text)) = rp::decode_text(&item) {
            let line = shown(k, &text);
            info!("rp: chat: {line}");
            chat.push(line);
        }
    }
}

/// Send a line typed by the player to the server; false with no link.
pub fn send(coop: Option<&Coop>, line: &str) -> bool {
    let line: String = line.chars().filter(|c| !c.is_control()).take(MAX_INPUT).collect();
    let v = serde_json::json!({ "line": line });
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
) {
    let typed: Vec<KeyboardInput> = typed.read().filter(|k| k.state.is_pressed()).cloned().collect();
    if !chat.open {
        let free = *state.get() == PlayState::Playing
            && console.as_deref().is_none_or(|c| !c.open)
            && active.as_deref().is_none_or(|a| a.0.is_none())
            && loading.as_deref().is_none_or(|l| !l.active());
        if !free || coop.as_deref().is_none_or(|c| c.rp_view().id.is_none()) {
            return;
        }
        let opener = typed.iter().find(|k| matches!(k.key_code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Slash));
        if let Some(k) = opener {
            chat.open = true;
            chat.recall = None;
            chat.input = if k.key_code == KeyCode::Slash { "/".into() } else { String::new() };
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
        field.0 = false;
        info!("rp: chat closed");
    }
}

fn draw(
    mut commands: Commands,
    chat: Res<RpChat>,
    time: Res<Time<Real>>,
    mut panel: Query<&mut Visibility, With<ChatPanel>>,
    mut lines: Query<&mut Text, (With<ChatLines>, Without<ChatInput>)>,
    mut input: InputText,
    mut spawned: Local<bool>,
) {
    if !*spawned {
        *spawned = true;
        let amber = Color::srgb(1.0, 0.76, 0.28);
        let shadow = TextShadow { offset: Vec2::splat(1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.85) };
        commands
            .spawn((
                ChatPanel,
                Node { position_type: PositionType::Absolute, left: Val::Percent(1.5), bottom: Val::Percent(20.0), width: Val::Percent(42.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(4.0), padding: UiRect::all(Val::Px(6.0)), ..default() },
                Visibility::Hidden,
            ))
            .with_children(|p| {
                p.spawn((ChatLines, Text::new(""), TextFont { font_size: FontSize::Px(17.0), ..default() }, TextColor(amber), shadow));
                p.spawn((
                    ChatInput,
                    Text::new(""),
                    TextFont { font_size: FontSize::Px(17.0), ..default() },
                    TextColor(Color::srgb(1.0, 0.9, 0.6)),
                    shadow,
                    BackgroundColor(Color::srgba(0.05, 0.04, 0.0, 0.72)),
                    Node { padding: UiRect::axes(Val::Px(6.0), Val::Px(3.0)), ..default() },
                    Visibility::Hidden,
                ));
            });
        return;
    }
    let recent: Vec<&str> = chat.lines.iter().filter(|(_, at)| chat.open || at.elapsed() < SHOWN).map(|(l, _)| l.as_str()).collect();
    let from = recent.len().saturating_sub(DRAWN);
    let text = recent[from..].join("\n");
    let visible = chat.open || !recent.is_empty();
    for mut v in &mut panel {
        let want = if visible { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
    }
    for mut t in &mut lines {
        if t.0 != text {
            t.0.clone_from(&text);
        }
    }
    let caret = if time.elapsed_secs().fract() < 0.5 { "_" } else { " " };
    for (mut t, mut v) in &mut input {
        let want = if chat.open { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
        let s = format!("Say: {}{caret}", chat.input);
        if chat.open && t.0 != s {
            t.0 = s;
        }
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
}
