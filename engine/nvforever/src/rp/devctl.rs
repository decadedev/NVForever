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
//! draws, frame rate), `screenshot` (captures the rendered client window), `console` (`args.line`: run on the game's own console, as the test
//! aid runs lines; the reply holds the lines it said), `quit`; world inspection for
//! placing content: `look` (what the crosshair's ray meets: point, surface normal, the
//! reference, its base, type and name), `ground {x, y}` (the first collision straight
//! down there: the height to stand an object on), `nearby {radius, limit}` (drawn
//! references around the player, nearest first), `target` (the prompt under the
//! crosshair); FALLOUT RP: `objects` (the server's world objects and their references
//! here), `chat {line}` (as if typed), `chatlog`, `work {key}` (one strike, as E would);
//! the RP windows and wheel (`super::ui`): `ui` (the open window's title, tabs, rows,
//! buttons, quantity and status line, and the wheel's slices), `menu {op}` with `op`
//! `open {id}` (`tools`, `certs`, `stash`, `contracts`), `close`, `click {hit, i}` (`hit`
//! one of `row`, `tab`, `button`, `less`, `more`, `close`, `refresh`), `key {by}` (the
//! selection moved as by the arrows); `pov {third}`, `shot {path}` (a PNG of the window); `wheel {action}` (`work`, `emotes`, `tools`,
//! `certs`, `stash`, `contracts`, `chat`, `emote:<catalogue index>`), as if picked.

use crate::coop::rp_view::{place_text, LinkView};
use crate::coop::Coop;
use bevy::app::AppExit;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use nvf_play::console::{Console, ConsoleAid, ConsoleCall, SearchIndex};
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

/// What the world tools read besides the request itself.
#[derive(SystemParam)]
struct Inspect<'w, 's> {
    phys: Option<ResMut<'w, nvf_play::phys::PhysState>>,
    sim: Option<Res<'w, nvf_play::sim::SimState>>,
    target: Option<Res<'w, nvf_play::activate::Target>>,
    world: Option<ResMut<'w, super::world::RpWorld>>,
    chat: Option<Res<'w, super::chat::RpChat>>,
    ui: Option<ResMut<'w, super::ui::RpUi>>,
    mini: Option<ResMut<'w, super::mini::RpMini>>,
    index: Option<Res<'w, SearchIndex>>,
    visuals: Query<'w, 's, (&'static nvf_play::RefVisual, &'static GlobalTransform)>,
    control: Option<ResMut<'w, nvf_play::control::PlayerControl>>,
    commands: Commands<'w, 's>,
}

/// A form's editor ID, from the console's search index (built the first time the console
/// opens; none before).
fn edid_of(index: Option<&SearchIndex>, id: u32) -> Option<String> {
    index?.ready.as_ref()?.iter().find(|f| f.id.0 == id).and_then(|f| f.edid.clone())
}

fn ref_json(r: u32, sim: Option<&nvf_play::sim::SimState>, index: Option<&SearchIndex>) -> Value {
    let base = sim.and_then(|s| s.base_of(r));
    json!({
        "ref": format!("{r:08X}"),
        "base": base.map(|b| format!("{:08X}", b.0)),
        "edid": base.and_then(|b| edid_of(index, b.0)),
        "type": base.and_then(|b| sim.and_then(|s| s.forms.sig(b))).map(|g| String::from_utf8_lossy(&g).to_string()),
        "name": base.and_then(|b| sim.and_then(|s| s.name(b))),
    })
}

fn hit_json(h: &fnv_phys::RayHit, sim: Option<&nvf_play::sim::SimState>, index: Option<&SearchIndex>) -> Value {
    let owner = match h.owner {
        fnv_phys::Owner::Ref { form_id, .. } | fnv_phys::Owner::Actor { form_id, .. } => ref_json(form_id, sim, index),
        fnv_phys::Owner::Terrain { x, y } => json!({ "terrain": [x, y] }),
        fnv_phys::Owner::Character { id } => json!({ "character": id }),
    };
    json!({ "point": h.point.map(|c| (c * 10.0).round() / 10.0), "normal": h.normal, "distance": h.distance, "owner": owner })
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
    inspect: Inspect,
) {
    let Inspect { mut phys, sim, target, mut world, chat, mut ui, mut mini, index, visuals, mut control, mut commands } = inspect;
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
        "screenshot" => {
            let Some(request) = id.as_u64() else {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "screenshot needs a numeric request id" }));
                return;
            };
            let path = ch.dir.join(format!("{}-{request}.png", ch.pid));
            if let Err(error) = fnv_install::guard_write(&path, None) {
                write_atomic(&out, &json!({ "id": request, "ok": false, "error": error.to_string() }));
                return;
            }
            commands.spawn(Screenshot::primary_window()).observe(move |event: On<ScreenshotCaptured>| {
                let saved = event.image.clone().try_into_dynamic().map_err(|e| e.to_string())
                    .and_then(|image| image.save(&path).map_err(|e| e.to_string()));
                let reply = match saved {
                    Ok(()) => json!({ "id": request, "ok": true, "path": path }),
                    Err(error) => json!({ "id": request, "ok": false, "error": error }),
                };
                write_atomic(&out, &reply);
            });
            return;
        }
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
        "look" => {
            let (Some(p), Some(ph)) = (player.as_deref(), phys.as_deref_mut()) else {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "no player or physics yet" }));
                return;
            };
            let reach = args.get("reach").and_then(Value::as_f64).unwrap_or(5000.0) as f32;
            let mut f = fnv_phys::Filter::default();
            f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
            let hit = ph.ray(p.eye(), p.look_dir(), reach, f);
            json!({ "id": id, "ok": true, "eye": p.eye(), "dir": p.look_dir(), "hit": hit.map(|h| hit_json(&h, sim.as_deref(), index.as_deref())) })
        }
        "ground" => {
            let (Some(ph), Some(x), Some(y)) = (phys.as_deref_mut(), args.get("x").and_then(Value::as_f64), args.get("y").and_then(Value::as_f64)) else {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "ground needs x and y, and physics" }));
                return;
            };
            let from = args.get("from").and_then(Value::as_f64).unwrap_or(20000.0) as f32;
            let mut f = fnv_phys::Filter::default();
            f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
            let hit = ph.ray([x as f32, y as f32, from], [0.0, 0.0, -1.0], 60000.0, f);
            match hit {
                Some(h) => json!({ "id": id, "ok": true, "z": h.point[2], "hit": hit_json(&h, sim.as_deref(), index.as_deref()) }),
                None => json!({ "id": id, "ok": false, "z": null, "hit": null, "error": "nothing below (cell not loaded?)" }),
            }
        }
        "nearby" => {
            let Some(p) = player.as_deref() else {
                write_atomic(&out, &json!({ "id": id, "ok": false, "error": "no player yet" }));
                return;
            };
            let radius = args.get("radius").and_then(Value::as_f64).unwrap_or(1500.0) as f32;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(60) as usize;
            let mut seen = std::collections::BTreeMap::new();
            for (r, gt) in &visuals {
                let at = nvf_play::space::to_game(gt.translation());
                let d = ((at[0] - p.feet[0]).powi(2) + (at[1] - p.feet[1]).powi(2) + (at[2] - p.feet[2]).powi(2)).sqrt();
                if d <= radius {
                    let e = seen.entry(r.0).or_insert((d, at));
                    if d < e.0 {
                        *e = (d, at);
                    }
                }
            }
            let mut all: Vec<_> = seen.into_iter().collect();
            all.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
            let refs: Vec<Value> = all.into_iter().take(limit).map(|(r, (d, at))| {
                let mut v = ref_json(r, sim.as_deref(), index.as_deref());
                v["distance"] = json!((d * 10.0).round() / 10.0);
                v["at"] = json!(at.map(|c| c.round()));
                v
            }).collect();
            json!({ "id": id, "ok": true, "feet": p.feet, "refs": refs })
        }
        "target" => json!({ "id": id, "ok": true, "target": target.as_deref().and_then(|t| t.0.as_ref()).map(|t| json!({
            "ref": format!("{:08X}", t.form_id), "name": t.name, "action": t.action.label(), "distance": t.distance,
        })) }),
        "objects" => match world.as_deref() {
            Some(w) => json!({ "id": id, "ok": true, "strikes_sent": w.strikes_sent, "objects": w.objs.values().map(|o| json!({
                "key": o.key, "name": o.name, "base": format!("{:08X}", o.base), "pos": o.pos, "state": o.state, "verb": o.verb,
                "ref": w.placed.get(&o.key).filter(|&&r| r != 0).map(|r| format!("{r:08X}")),
                "scale": o.scale,
                "applied_scale": w.placed.get(&o.key).filter(|&&r| r != 0)
                    .and_then(|&r| sim.as_deref().map(|sim| sim.ref_scale(r))),
            })).collect::<Vec<_>>() }),
            None => json!({ "id": id, "ok": false, "error": "no RP world" }),
        },
        "find" => {
            // Forms by editor ID, name or FormID text (the console's `help` index).
            let q = args.get("q").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(40) as usize;
            let sig = args.get("type").and_then(Value::as_str).map(str::to_ascii_uppercase);
            match index.as_deref().and_then(|i| i.ready.as_ref()) {
                Some(all) => json!({ "id": id, "ok": true, "forms": all.iter().filter(|f| {
                    sig.as_deref().is_none_or(|t| t.as_bytes() == f.sig)
                        && (format!("{:08x}", f.id.0).contains(&q)
                            || f.edid.as_deref().is_some_and(|e| e.to_ascii_lowercase().contains(&q))
                            || f.name.as_deref().is_some_and(|n| n.to_ascii_lowercase().contains(&q)))
                }).take(limit).map(|f| json!({
                    "form": format!("{:08X}", f.id.0), "type": String::from_utf8_lossy(&f.sig), "edid": f.edid, "name": f.name,
                })).collect::<Vec<_>>() }),
                None => json!({ "id": id, "ok": false, "error": "the search index is built when the console first opens: run any console line, then ask again" }),
            }
        }
        "chat" => {
            let line = args.get("line").and_then(Value::as_str).unwrap_or("");
            json!({ "id": id, "ok": super::chat::send(coop.as_deref(), line) })
        }
        "chatlog" => json!({ "id": id, "ok": true, "open": chat.as_deref().is_some_and(|c| c.open), "lines": chat.as_deref().map(|c| c.lines().map(str::to_string).collect::<Vec<_>>()).unwrap_or_default() }),
        "voice" => {
            // Voice chat as this game has it: whether a microphone is open, whether this
            // player is talking (and on the radio), and who it hears now.
            let v = crate::coop::voice::state();
            json!({ "id": id, "ok": true, "on": v.on, "mic": v.mic, "talking": v.talking.is_some(), "radio": v.talking == Some(true),
                "speaking": v.speaking.iter().map(|(p, radio)| json!({ "id": p, "radio": radio })).collect::<Vec<_>>() })
        }
        "work" => {
            let key = args.get("key").and_then(Value::as_u64).unwrap_or(0) as u32;
            let ok = world.as_deref_mut().is_some_and(|w| super::world::send_work(w, coop.as_deref(), key));
            json!({ "id": id, "ok": ok })
        }
        // `mini`: {"kind": "herbalism", "seed": 7} starts a preset here; {"press": true|false} presses
        // or lets go of E for it, {"pick": n} picks plant n; no arguments reports.
        "mini" => match mini.as_deref_mut() {
            Some(m) => match args.get("kind").and_then(Value::as_str).map(|k| m.dev_start(k, args.get("seed").and_then(Value::as_u64).unwrap_or(1) as u32)) {
                Some(Err(e)) => json!({ "id": id, "ok": false, "error": e }),
                _ => {
                    if let Some(p) = args.get("press").and_then(Value::as_bool) {
                        m.injected.push(p);
                    }
                    if let Some(n) = args.get("pick").and_then(Value::as_u64) {
                        m.injected_picks.push(n as usize);
                    }
                    json!({ "id": id, "ok": true, "mini": m.report() })
                }
            },
            None => json!({ "id": id, "ok": false, "error": "no minigames" }),
        },
        // `pov {third}`: the player's own view from outside or not, as Toggle POV would.
        "pov" => match control.as_deref_mut() {
            Some(c) => {
                if let Some(t) = args.get("third").and_then(Value::as_bool) {
                    c.pov = if t { nvf_play::control::Pov::Third } else { nvf_play::control::Pov::First };
                }
                json!({ "id": id, "ok": true, "third": c.pov == nvf_play::control::Pov::Third })
            }
            None => json!({ "id": id, "ok": false, "error": "no player control" }),
        },
        // `shot {path}`: the window as it is drawn, saved as a PNG there (a QA folder, never the
        // game's); the file appears a frame or two later.
        "shot" => match args.get("path").and_then(Value::as_str) {
            Some(path) => {
                commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(std::path::PathBuf::from(path)));
                json!({ "id": id, "ok": true, "path": path })
            }
            None => json!({ "id": id, "ok": false, "error": "shot needs a path" }),
        },
        "ui" => match ui.as_deref() {
            Some(ui) => json!({ "id": id, "ok": true, "ui": ui.report() }),
            None => json!({ "id": id, "ok": false, "error": "no RP interface" }),
        },
        "menu" => match ui.as_deref_mut() {
            Some(ui) => match super::ui::dev_menu(ui, &args) {
                Ok(()) => json!({ "id": id, "ok": true }),
                Err(e) => json!({ "id": id, "ok": false, "error": e }),
            },
            None => json!({ "id": id, "ok": false, "error": "no RP interface" }),
        },
        "wheel" => match ui.as_deref_mut() {
            Some(ui) => match super::ui::dev_wheel(ui, &args) {
                Ok(()) => json!({ "id": id, "ok": true }),
                Err(e) => json!({ "id": id, "ok": false, "error": e }),
            },
            None => json!({ "id": id, "ok": false, "error": "no RP interface" }),
        },
        "quit" => {
            write_atomic(&out, &json!({ "id": id, "ok": true }));
            exit.write(AppExit::Success);
            return;
        }
        other => json!({ "id": id, "ok": false, "error": format!("unknown verb {other:?}") }),
    };
    write_atomic(&out, &reply);
}
