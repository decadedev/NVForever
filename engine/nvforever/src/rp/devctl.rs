//! FALLOUT RP's development channel: the QA harness and the MCP drive a running client
//! through files, one command at a time. Off unless the client is started with
//! `NVF_RP_DEVCTL_DIR=<dir>` (the QA launcher sets it); a player's game never opens it.
//!
//! - `<dir>/<pid>.ready`: written once at start (pid, role from `NVF_RP_ROLE`, home).
//! - `<dir>/<pid>.cmd`: one request, `{"id": n, "verb": "...", "args": {...}}`; the client
//!   takes it (deletes the file) and writes `<dir>/<pid>.out`, `{"id": n, "ok": bool, ...}`,
//!   by a rename so a reader never sees half a reply.
//!
//! Verbs: `status` (place, position, heading, the co-op link and every other player it
//! draws, frame rate), `console` (`args.line`: run on the game's own console, as the test
//! aid runs lines; the reply holds the lines it said), `quit`.

use crate::coop::rp_view::{place_text, LinkView};
use crate::coop::Coop;
use bevy::app::AppExit;
use bevy::prelude::*;
use nvf_play::console::{Console, ConsoleAid, ConsoleCall};
use nvf_play::script::ScriptState;
use nvf_play::player::Player;
use nvf_play::Location;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const DIR_ENV: &str = "NVF_RP_DEVCTL_DIR";
pub const ROLE_ENV: &str = "NVF_RP_ROLE";
/// The longest a console request waits for its lines to run.
const CONSOLE_WAIT: Duration = Duration::from_secs(15);

#[derive(Resource)]
struct Channel {
    dir: PathBuf,
    pid: u32,
    role: String,
    pending: Option<Pending>,
    fps: f32,
}

struct Pending {
    id: Value,
    from: usize,
    since: Instant,
    frames: u32,
}

pub struct DevCtlPlugin;

impl Plugin for DevCtlPlugin {
    fn build(&self, app: &mut App) {
        let Some(dir) = std::env::var_os(DIR_ENV).map(PathBuf::from) else { return };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!("rp devctl: cannot use {}: {e}", dir.display());
            return;
        }
        let pid = std::process::id();
        let role = std::env::var(ROLE_ENV).unwrap_or_else(|_| "client".into());
        let home = std::env::var(fnv_install::HOME_ENV).unwrap_or_default();
        let ready = json!({ "pid": pid, "role": role, "exe": "nvforever.exe", "home": home, "protocol": 1 });
        // A file left by an earlier process with this pid would answer for the new one.
        let _ = std::fs::remove_file(dir.join(format!("{pid}.out")));
        let _ = std::fs::remove_file(dir.join(format!("{pid}.cmd")));
        write_atomic(&dir.join(format!("{pid}.ready")), &ready);
        info!("rp devctl: on, {} ({role}, pid {pid})", dir.display());
        app.insert_resource(Channel { dir, pid, role, pending: None, fps: 0.0 }).add_systems(Last, serve);
    }
}

fn write_atomic(path: &std::path::Path, v: &Value) {
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, v.to_string()).and_then(|()| std::fs::rename(&tmp, path)).is_err() {
        warn!("rp devctl: cannot write {}", path.display());
    }
}

fn link_json(v: &LinkView) -> Value {
    json!({
        "joined": v.joined,
        "host": v.host,
        "id": v.id,
        "peers": v.peers.iter().map(|p| json!({
            "id": p.id,
            "name": p.name,
            "lost": p.lost,
            "drawn": p.drawn,
            "place": p.newest.map(|s| place_text(s.place)),
            "feet": p.newest.map(|s| s.feet),
            "yaw": p.newest.map(|s| s.yaw),
            "weapon": p.newest.map(|s| s.weapon),
            "flags": p.newest.map(|s| s.flags),
        })).collect::<Vec<_>>(),
    })
}

#[allow(clippy::too_many_arguments)]
fn serve(
    mut ch: ResMut<Channel>,
    time: Res<Time>,
    coop: Option<Res<Coop>>,
    player: Option<Res<Player>>,
    loc: Option<Res<Location>>,
    console: Option<Res<Console>>,
    mut aid: Option<ResMut<ConsoleAid>>,
    mut script: Option<ResMut<ScriptState>>,
    sync: Option<Res<super::sync::RpSync>>,
    mut exit: MessageWriter<AppExit>,
) {
    let dt = time.delta_secs();
    if dt > 0.0 {
        ch.fps = if ch.fps == 0.0 { 1.0 / dt } else { ch.fps * 0.95 + 0.05 / dt };
    }
    let out = ch.dir.join(format!("{}.out", ch.pid));
    // A console request answers once its lines have run (the queue is empty and the
    // console closed again), or when it waited too long.
    if let Some(p) = ch.pending.as_mut() {
        p.frames += 1;
        let queued = script.as_deref().is_some_and(|st| !st.console.is_empty() || !st.console_out.is_empty());
        let done = p.frames > 2 && !queued && aid.as_ref().is_none_or(|a| a.pending() == 0) && console.as_ref().is_none_or(|c| !c.open);
        let p = &*p;
        if done || p.since.elapsed() > CONSOLE_WAIT {
            let lines: Vec<String> = console.as_ref().map(|c| c.said_since(p.from).to_vec()).unwrap_or_default();
            write_atomic(&out, &json!({ "id": p.id, "ok": done, "lines": lines, "error": if done { Value::Null } else { json!("timed out: is the world playing (no menu, not loading)?") } }));
            ch.pending = None;
        }
        return;
    }
    let cmd = ch.dir.join(format!("{}.cmd", ch.pid));
    let Ok(text) = std::fs::read_to_string(&cmd) else { return };
    let _ = std::fs::remove_file(&cmd);
    let req: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let verb = req.get("verb").and_then(Value::as_str).unwrap_or("");
    let args = req.get("args").cloned().unwrap_or(Value::Null);
    let reply = match verb {
        "status" => {
            let link = coop.as_deref().map(|c| link_json(&c.rp_view()));
            json!({
                "id": id, "ok": true, "pid": ch.pid, "role": ch.role,
                "place": loc.as_deref().map(|l| match l.interior { Some(i) => format!("interior {i:08X}"), None => format!("exterior {:08X}", l.world) }),
                "feet": player.as_deref().map(|p| p.feet),
                "heading": player.as_deref().map(|p| p.heading),
                "pitch": player.as_deref().map(|p| p.pitch),
                "fps": (ch.fps * 10.0).round() / 10.0,
                "coop": link,
                "inventory_serial": sync.as_deref().and_then(|s| s.applied_serial()),
            })
        }
        "console" => {
            let line = args.get("line").and_then(Value::as_str).unwrap_or("").trim().to_string();
            // `ui: true` types it on the visible console (as the test aid does); otherwise
            // the statements go straight to the script frame, as the console sends them,
            // and the console never opens.
            let ui = args.get("ui").and_then(Value::as_bool).unwrap_or(false);
            let Some(c) = console.as_deref() else {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "no console in this game" }));
                return;
            };
            if line.is_empty() {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "an empty line" }));
                return;
            }
            let from = c.said_count();
            match (ui, aid.as_deref_mut(), script.as_deref_mut()) {
                (true, Some(a), _) => {
                    a.queue_now(line);
                    a.queue_now("close");
                }
                (false, _, Some(st)) => {
                    let selected = c.selected;
                    for s in nvf_play::console::statements(&line) {
                        st.console.push(ConsoleCall { line: s, selected, active_quest: None });
                    }
                }
                _ => {
                    write_atomic(&out, &json!({ "id": id, "ok": false, "error": "no script frame yet (still loading?)" }));
                    return;
                }
            }
            ch.pending = Some(Pending { id, from, since: Instant::now(), frames: 0 });
            return;
        }
        "quit" => {
            write_atomic(&out, &json!({ "id": id, "ok": true }));
            exit.write(AppExit::Success);
            return;
        }
        other => json!({ "id": id, "ok": false, "error": format!("unknown verb {other:?}") }),
    };
    write_atomic(&out, &reply);
}
