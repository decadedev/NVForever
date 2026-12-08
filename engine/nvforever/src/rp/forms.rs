//! The realm's own plugin, and where it really loads.
//!
//! The server's content names the realm's records by load-order FormID, written against the
//! load order the plugin was made for: `FalloutRP.esp` eleventh, after the game's ten
//! masters ([`CONTENT_INDEX`], `tools/content/design.py` `PLUGIN`). A player whose load
//! order differs — an add-on missing, another mod master before it — loads the same records
//! at another index, so every form the server sends is read at the plugin's real index and
//! every form reported back is written at the content's. With the expected load order both
//! are the identity, which is what every earlier native check saw.
//!
//! The index is found once the game's load order is open, by the plugin's name, never
//! assumed: `0A` is only right for the ten masters the installer requires.

use bevy::prelude::*;
use nvf_play::script::ScriptState;

/// The realm's plugin: the base records the server's content names.
pub const CONTENT_PLUGIN: &str = "FalloutRP.esp";

/// The load index the content was written against (the game's ten masters, then this one).
pub const CONTENT_INDEX: u8 = 0x0A;

/// The realm plugin's index in this run's load order, and the two-way mapping of its forms.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RpForms {
    local: u8,
    resolved: bool,
}

impl Default for RpForms {
    fn default() -> Self {
        RpForms { local: CONTENT_INDEX, resolved: false }
    }
}

impl RpForms {
    /// The mapping for a load order (plugin names, masters first). A plugin that is not in
    /// it keeps the content's index: nothing of it can resolve either way.
    pub fn of(load_order: &[String]) -> RpForms {
        let local = load_order.iter().position(|p| p.eq_ignore_ascii_case(CONTENT_PLUGIN)).filter(|i| *i < 256).map_or(CONTENT_INDEX, |i| i as u8);
        RpForms { local, resolved: true }
    }

    /// The plugin's index here.
    pub fn index(&self) -> u8 {
        self.local
    }

    /// Whether the index is the content's own (no mapping needed).
    pub fn is_content_index(&self) -> bool {
        self.local == CONTENT_INDEX
    }

    /// A form the server named, as this run's load order has it.
    pub fn local(&self, form: u32) -> u32 {
        swap(form, CONTENT_INDEX, self.local)
    }

    /// A form this run's world has, as the server names it.
    pub fn content(&self, form: u32) -> u32 {
        swap(form, self.local, CONTENT_INDEX)
    }
}

/// `form`'s index changed from `from` to `to`, when it is `from`'s.
fn swap(form: u32, from: u8, to: u8) -> u32 {
    if from != to && form >> 24 == from as u32 {
        ((to as u32) << 24) | (form & 0x00FF_FFFF)
    } else {
        form
    }
}

/// Read the realm plugin's index from the open load order, once. Before it, the content's
/// index is assumed, which is the only one that can be right for a fresh client.
pub fn resolve_forms(mut forms: ResMut<RpForms>, script: Option<ResMut<ScriptState>>) {
    if forms.resolved {
        return;
    }
    let Some(st) = script else { return };
    let Some(rt) = st.rt.as_ref() else { return };
    let resolved = RpForms::of(&rt.game.data.load_order);
    if resolved != *forms {
        if resolved.is_content_index() {
            info!("rp: the realm plugin {CONTENT_PLUGIN} loads at {:02X}, the content's own index", resolved.index());
        } else {
            info!(
                "rp: the realm plugin {CONTENT_PLUGIN} loads at {:02X}, not the content's {:02X}: the server's forms of it are read there",
                resolved.index(),
                CONTENT_INDEX
            );
        }
    }
    *forms = resolved;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    const MASTERS: [&str; 10] = ["FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm", "LonesomeRoad.esm", "GunRunnersArsenal.esm", "ClassicPack.esm", "MercenaryPack.esm", "TribalPack.esm", "CaravanPack.esm"];

    #[test]
    fn the_content_index_is_the_identity() {
        let mut names = order(&MASTERS);
        names.push("FalloutRP.esp".into());
        let f = RpForms::of(&names);
        assert_eq!(f.index(), 0x0A);
        assert!(f.is_content_index());
        assert_eq!(f.local(0x0A00_0D00), 0x0A00_0D00);
        assert_eq!(f.content(0x0A00_0D00), 0x0A00_0D00);
        // A vanilla form is never touched.
        assert_eq!(f.local(0x0003_1944), 0x0003_1944);
    }

    #[test]
    fn another_index_maps_both_ways() {
        // An add-on missing: the plugin is tenth.
        let mut names = order(&MASTERS[..9]);
        names.push("FalloutRP.esp".into());
        let f = RpForms::of(&names);
        assert_eq!(f.index(), 0x09);
        assert!(!f.is_content_index());
        assert_eq!(f.local(0x0A00_0D00), 0x0900_0D00);
        assert_eq!(f.content(0x0900_0D00), 0x0A00_0D00);
        // Forms of other plugins keep their index whatever it is.
        assert_eq!(f.local(0x0003_1944), 0x0003_1944);
        assert_eq!(f.content(0x0000_000F), 0x0000_000F);
    }

    #[test]
    fn a_plugin_that_is_not_loaded_keeps_the_content_index() {
        let f = RpForms::of(&order(&MASTERS));
        assert!(f.is_content_index());
        // Not loaded: the fallback is the identity, which is right only at index 0A — the
        // load order `setup: warning` sends the player to fix.
        assert_eq!(f.local(0x0A00_0D00), 0x0A00_0D00);
        // The name is matched without case, as the game's own list is.
        let mut names = order(&MASTERS);
        names.push("falloutrp.ESP".into());
        assert_eq!(RpForms::of(&names).index(), 0x0A);
    }
}
