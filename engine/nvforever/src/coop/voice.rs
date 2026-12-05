//! FALLOUT RP: voice chat with the other players of our dedicated server.
//!
//! Hold **B** to talk to the players near you; hold **Alt+B** to talk on your radio
//! (the server's `/radio tune` channel). How far you carry (whisper, normal, shout) is the
//! character's `/voice` choice, kept by the server. The microphone is read only while a key
//! is held.
//!
//! What this game says goes to the server as Opus frames (`nvf_voip::Encoder`, 20 ms each,
//! `nvf_coop` `Msg::Voice`); the server picks who hears it and how loud (distance, region,
//! radio channel, mutes) and relays the frames undecoded. What this game hears goes into
//! [`nvf_voip::Voices`], which plays two streams that never end: the near voices into the
//! Voice category (panned to where each speaker stands) and the radio into the Radio
//! category (through the radio's filter), so the audio settings' sliders set both.
//!
//! Settings (environment, read once): `NVF_VOICE=off` turns voice chat off (nothing is
//! opened or sent); `NVF_VOICE_MIC=<part of a device's name>` picks the microphone (the
//! system's default otherwise). The log lists the microphones when one is opened.
//!
//! Only with FALLOUT RP's dedicated server ([`super::rp_view::dedicated`]): a co-op host's
//! game has no voice relay.

use super::{place_of, Coop, DELAY};
use bevy::prelude::*;
use nvf_play::audio_out::{AudioOut, SoundCategory};
use nvf_play::player::Player;
use nvf_play::Location;
use nvf_coop::net::PlayerId;
use nvf_voip::mic::Mic;
use nvf_voip::{Encoder, Voices};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// The voices this game hears: shared by the link's events (frames in), the pan and the
/// audio thread's two streams.
fn voices() -> &'static Voices {
    static VOICES: OnceLock<Voices> = OnceLock::new();
    VOICES.get_or_init(Voices::default)
}

/// A frame the server relayed (the link's `Event::Voice`).
pub(crate) fn heard(id: PlayerId, seq: u16, gain: u8, radio: bool, frame: &[u8]) {
    if enabled() {
        voices().push(id, seq, gain, radio, frame, Instant::now());
    }
}

/// A player left (or went out of view): its voice and its place are dropped.
pub(crate) fn forget(id: PlayerId) {
    voices().forget(id);
}

/// Voice chat as this game has it now (the dev channel's `voice`).
pub(crate) struct State {
    /// Voice chat is on (`NVF_VOICE` is not off).
    pub on: bool,
    /// The microphone's name, once one is open.
    pub mic: Option<String>,
    /// This player's own voice is going out: `Some(radio)`.
    pub talking: Option<bool>,
    /// The players heard now: number, and whether on the radio.
    pub speaking: Vec<(PlayerId, bool)>,
}

pub(crate) fn state() -> State {
    State { on: enabled(), mic: MIC.lock().unwrap_or_else(|e| e.into_inner()).clone(), talking: talking(), speaking: voices().speaking(Instant::now()) }
}

fn talking() -> Option<bool> {
    *TALKING.lock().unwrap_or_else(|e| e.into_inner())
}

static TALKING: Mutex<Option<bool>> = Mutex::new(None);
static MIC: Mutex<Option<String>> = Mutex::new(None);

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("NVF_VOICE").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "no" | "false")))
}

/// The microphone and encoder, once this game is a guest of the dedicated server.
#[derive(Resource, Default)]
pub(crate) struct Talk {
    inner: Mutex<TalkInner>,
}

#[derive(Default)]
struct TalkInner {
    mic: Option<Mic>,
    /// The microphone being opened on its own thread (opening can take a moment).
    opening: Option<Receiver<Result<Mic, String>>>,
    /// Opening failed: not tried again this run (the log says why).
    failed: bool,
    encoder: Option<Encoder>,
    /// Held now: `Some(radio)`.
    held: Option<bool>,
    /// The two streams are playing.
    playing: bool,
}

pub(crate) struct VoicePlugin;

impl Plugin for VoicePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Talk>().add_systems(Update, (start, push_to_talk, place_voices, indicator));
    }
}

/// Plays the two streams once the audio output is there, and opens the microphone once
/// this game is a guest of the dedicated server.
fn start(talk: Res<Talk>, out: Option<Res<AudioOut>>, coop: Option<Res<Coop>>) {
    if !enabled() {
        return;
    }
    let mut t = talk.inner.lock().unwrap_or_else(|e| e.into_inner());
    if !t.playing {
        if let Some(out) = out.as_deref() {
            out.play_samples(SoundCategory::Voice, voices().stream(false));
            out.play_samples(SoundCategory::Radio, voices().stream(true));
            t.playing = true;
        }
    }
    let joined = coop.as_deref().is_some_and(|c| c.link.as_ref().is_some_and(|l| !l.is_host() && l.id().is_some()));
    if !joined {
        if t.mic.is_some() {
            info!("rp: voice: off the server, the microphone is closed");
        }
        t.mic = None;
        t.held = None;
        *MIC.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *TALKING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        voices().clear();
        return;
    }
    if !super::rp_view::dedicated() || t.mic.is_some() || t.failed {
        return;
    }
    if let Some(rx) = t.opening.as_ref() {
        match rx.try_recv() {
            Ok(Ok(mic)) => {
                info!("rp: voice: microphone {:?} (hold B to talk, Alt+B on the radio)", mic.name);
                *MIC.lock().unwrap_or_else(|e| e.into_inner()) = Some(mic.name.clone());
                t.mic = Some(mic);
                t.opening = None;
            }
            Ok(Err(e)) => {
                warn!("rp: voice: no microphone ({e}); you can still hear the others");
                t.failed = true;
                t.opening = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                t.failed = true;
                t.opening = None;
            }
        }
        return;
    }
    if t.encoder.is_none() {
        match Encoder::new() {
            Ok(e) => t.encoder = Some(e),
            Err(e) => {
                warn!("rp: voice: the encoder would not start ({e})");
                t.failed = true;
                return;
            }
        }
    }
    let want = std::env::var("NVF_VOICE_MIC").ok().filter(|s| !s.trim().is_empty());
    info!("rp: voice: microphones: {:?}", nvf_voip::mic::devices());
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("rp voice mic".into())
        .spawn(move || {
            let _ = tx.send(Mic::open(want.as_deref()));
        })
        .ok();
    t.opening = Some(rx);
}

/// Hold B to talk (Alt+B: on the radio): the microphone's samples go out as frames while
/// the key is held, and the last part frame when it is let go. Not while a text field
/// (the chat box, the console) or a menu has the keys.
#[allow(clippy::too_many_arguments)]
fn push_to_talk(
    talk: Res<Talk>,
    keys: Res<ButtonInput<KeyCode>>,
    coop: Option<Res<Coop>>,
    field: Option<Res<nvf_play::bindings::TextFieldOpen>>,
    console: Option<Res<nvf_play::console::Console>>,
    active: Option<Res<nvf_play::menu::ActiveMenu>>,
) {
    if !enabled() {
        return;
    }
    let mut guard = talk.inner.lock().unwrap_or_else(|e| e.into_inner());
    let t = &mut *guard;
    let Some(link) = coop.as_deref().and_then(|c| c.link.as_ref()) else { return };
    let (Some(mic), Some(enc)) = (t.mic.as_ref(), t.encoder.as_mut()) else { return };
    let free = field.as_deref().is_none_or(|f| !f.0) && console.as_deref().is_none_or(|c| !c.open) && active.as_deref().is_none_or(|a| a.0.is_none());
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let want = (free && keys.pressed(KeyCode::KeyB)).then_some(alt);
    match (t.held, want) {
        (None, Some(radio)) => {
            // A fresh start: nothing said before the press goes out.
            mic.take();
            enc.clear();
            t.held = Some(radio);
            info!("rp: voice: talking{}", if radio { " on the radio" } else { "" });
        }
        (Some(radio), None) => {
            for (seq, f) in enc.push(&mic.take()) {
                link.send_voice(seq, 1, radio, &f);
            }
            if let Some((seq, f)) = enc.finish() {
                link.send_voice(seq, 1, radio, &f);
            }
            t.held = None;
        }
        (Some(radio), Some(_)) => {
            // Alt pressed or let go while talking: the frames go on as they started.
            for (seq, f) in enc.push(&mic.take()) {
                link.send_voice(seq, 1, radio, &f);
            }
        }
        (None, None) => {}
    }
    *TALKING.lock().unwrap_or_else(|e| e.into_inner()) = t.held;
}

/// Where each speaker stands, left or right of this player's view, for the near voices'
/// pan (players elsewhere, or not drawn yet, are heard from ahead).
fn place_voices(time: Res<Time>, coop: Option<Res<Coop>>, player: Option<Res<Player>>, loc: Option<Res<Location>>) {
    if !enabled() {
        return;
    }
    let (Some(coop), Some(player), Some(loc)) = (coop.as_deref(), player.as_deref(), loc.as_deref()) else { return };
    let here = place_of(loc);
    let now = time.elapsed_secs();
    for (id, p) in &coop.peers {
        let pan = p.pose(now - DELAY).filter(|(place, ..)| *place == here).map_or(0.0, |(_, feet, ..)| pan_of(player.feet, player.heading, feet));
        voices().set_pan(*id, pan);
    }
}

/// The speaking indicator, at the top left: "Talking" (or "Talking on the radio") while this
/// player's voice goes out, then "Speaking: <name>" for each player heard now, by the name
/// this game shows over them (plain text: the game's fonts have no symbols).
#[derive(Component)]
struct Indicator;

fn indicator(mut commands: Commands, coop: Option<Res<Coop>>, mut text: Query<(&mut Text, &mut Visibility), With<Indicator>>, mut spawned: Local<bool>) {
    if !enabled() {
        return;
    }
    if !*spawned {
        *spawned = true;
        commands.spawn((
            Indicator,
            Text::new(""),
            TextFont { font_size: FontSize::Px(16.0), ..default() },
            TextColor(Color::srgb(1.0, 0.76, 0.28)),
            TextShadow { offset: Vec2::splat(1.5), color: Color::srgba(0.0, 0.0, 0.0, 0.85) },
            Node { position_type: PositionType::Absolute, left: Val::Percent(1.5), top: Val::Percent(14.0), ..default() },
            Visibility::Hidden,
        ));
        return;
    }
    let mut lines = Vec::new();
    match talking() {
        Some(true) => lines.push("Talking on the radio".to_string()),
        Some(false) => lines.push("Talking".to_string()),
        None => {}
    }
    for (id, radio) in voices().speaking(Instant::now()) {
        let name = coop.as_deref().and_then(|c| c.peers.get(&id)).map_or_else(|| format!("Player {}", id as u32 + 1), |p| p.rp_name.clone().unwrap_or_else(|| p.name.clone()));
        lines.push(format!("Speaking: {name}{}", if radio { " (radio)" } else { "" }));
    }
    let s = lines.join("\n");
    for (mut t, mut v) in &mut text {
        if t.0 != s {
            t.0 = s.clone();
        }
        let want = if s.is_empty() { Visibility::Hidden } else { Visibility::Inherited };
        if *v != want {
            *v = want;
        }
    }
}

/// Left (-1) to right (1) of a listener at `ear` facing the compass `heading` (0 north,
/// π/2 east; game space has x east and y north), for a speaker at `at`.
fn pan_of(ear: [f32; 3], heading: f32, at: [f32; 3]) -> f32 {
    let (dx, dy) = (at[0] - ear[0], at[1] - ear[1]);
    if dx * dx + dy * dy < 1.0 {
        return 0.0;
    }
    (dx.atan2(dy) - heading).sin()
}

#[cfg(test)]
mod tests {
    use super::pan_of;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn a_speaker_east_of_a_player_facing_north_is_heard_on_the_right() {
        assert!((pan_of([0.0; 3], 0.0, [100.0, 0.0, 0.0]) - 1.0).abs() < 1e-4);
        assert!((pan_of([0.0; 3], 0.0, [-100.0, 0.0, 0.0]) + 1.0).abs() < 1e-4);
        assert!(pan_of([0.0; 3], 0.0, [0.0, 100.0, 0.0]).abs() < 1e-4);
        // Facing east, a speaker to the north is on the left.
        assert!((pan_of([0.0; 3], FRAC_PI_2, [0.0, 100.0, 0.0]) + 1.0).abs() < 1e-4);
        assert_eq!(pan_of([0.0; 3], 0.0, [0.1, 0.1, 50.0]), 0.0);
    }
}
