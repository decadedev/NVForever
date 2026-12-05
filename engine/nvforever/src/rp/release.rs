//! FALLOUT RP: which release this game is, said to our dedicated server on joining.
//!
//! Every FALLOUT RP client bundle carries a release file (`release.json` beside the
//! installed program: version, RP item revision and the fingerprint of the content the
//! plugin is generated from on the player's own game files; fallout-rp
//! tools/release/package.py) and the launcher names it in `NVF_RP_RELEASE`. When the server's hello
//! (`nvf_coop::rp::kind::SERVER`) names a release, the game answers on the same kind with
//! its own: `{"release","rp","plugin"}`. The server decides (it refuses another release
//! with a notice that says why, server/mojave-server/src/release.rs); this side only logs
//! the two and, when they differ, shows a note at once so the player is not left guessing
//! while the server's notice is on its way.

use bevy::log::{info, warn};
use serde_json::{json, Value};
use std::sync::OnceLock;

/// The revision of FALLOUT RP's reliable items this game speaks (server/PROTOCOL.md).
pub const RP_REVISION: u32 = 1;

/// The variable naming the release file.
pub const RELEASE_ENV: &str = "NVF_RP_RELEASE";

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub version: String,
    pub plugin: String,
}

/// This game's release, read once from the file `NVF_RP_RELEASE` names (a developer's run
/// without one is `unknown`).
pub fn installed() -> &'static Installed {
    static ME: OnceLock<Installed> = OnceLock::new();
    ME.get_or_init(|| {
        let Some(path) = std::env::var_os(RELEASE_ENV) else {
            return Installed { version: "unknown".into(), plugin: String::new() };
        };
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
            Ok(me) => me,
            Err(e) => {
                warn!("rp: cannot read the release file {}: {e}", std::path::Path::new(&path).display());
                Installed { version: "unknown".into(), plugin: String::new() }
            }
        }
    })
}

fn parse(text: &str) -> Result<Installed, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let version = v.get("version").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("no version")?;
    Ok(Installed { version: version.to_string(), plugin: v.get("plugin").and_then(Value::as_str).unwrap_or("").to_string() })
}

/// The answer to a server's hello (its text): this game's hello to send, and a note to show
/// at once when the releases differ. `None` when the server names no release (a server
/// that does not check).
pub fn answer(server_hello: &str, me: &Installed) -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_str(server_hello).ok()?;
    let theirs = v.get("release").and_then(Value::as_str)?;
    let rp = v.get("rp").and_then(Value::as_u64).unwrap_or(0);
    let plugin = v.get("plugin").and_then(Value::as_str).unwrap_or("");
    info!("rp: the server runs FALLOUT RP {theirs} (revision {rp}, plugin {plugin}); this game is {} (revision {RP_REVISION}, plugin {})", me.version, me.plugin);
    let hello = json!({ "release": me.version, "rp": RP_REVISION, "plugin": me.plugin }).to_string();
    let note = if theirs != me.version {
        Some(format!("Version mismatch: the server runs FALLOUT RP {theirs}, this game is {}.", me.version))
    } else if rp != u64::from(RP_REVISION) || (!plugin.is_empty() && plugin != me.plugin) {
        Some(format!("Your FALLOUT RP files do not match the server's ({theirs}): run the installer again (Repair)."))
    } else {
        None
    };
    if let Some(n) = &note {
        warn!("rp: {n}");
    }
    Some((hello, note))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Installed {
        Installed { version: "0.1.0-alpha.1".into(), plugin: "abc".into() }
    }

    #[test]
    fn a_checking_server_gets_this_games_release() {
        let (hello, note) = answer(r#"{"name":"FALLOUT RP","release":"0.1.0-alpha.1","rp":1,"plugin":"abc"}"#, &me()).unwrap();
        let v: Value = serde_json::from_str(&hello).unwrap();
        assert_eq!((v["release"].as_str(), v["rp"].as_u64(), v["plugin"].as_str()), (Some("0.1.0-alpha.1"), Some(u64::from(RP_REVISION)), Some("abc")));
        assert_eq!(note, None);
    }

    #[test]
    fn differences_are_shown_at_once() {
        let (_, note) = answer(r#"{"release":"0.1.0-alpha.2","rp":1,"plugin":"abc"}"#, &me()).unwrap();
        assert!(note.unwrap().contains("0.1.0-alpha.2"));
        let (_, note) = answer(r#"{"release":"0.1.0-alpha.1","rp":1,"plugin":"zzz"}"#, &me()).unwrap();
        assert!(note.unwrap().contains("Repair"));
    }

    #[test]
    fn a_server_that_does_not_check_gets_nothing() {
        assert!(answer(r#"{"name":"FALLOUT RP"}"#, &me()).is_none());
        assert!(answer("not json", &me()).is_none());
    }

    #[test]
    fn the_release_file() {
        assert_eq!(parse(r#"{"version":"0.1.0-alpha.1","plugin":"abc","server":"x"}"#), Ok(me()));
        assert!(parse(r#"{"plugin":"abc"}"#).is_err());
        assert!(parse("{").is_err());
    }
}
