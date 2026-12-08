//! FALLOUT RP's additions to the client (our fork of NVForever). Kept in this one module
//! tree, plugged in with one line in `main.rs`, so rebasing on upstream stays small.
//! Clean room as the rest of the engine: our own code, written from our own designs.

pub mod chat;
pub mod devctl;
pub mod forms;
pub mod map;
pub mod mini;
pub mod release;
pub mod sync;
pub mod ui;
pub mod world;

use bevy::prelude::*;

pub struct RpPlugin;

impl Plugin for RpPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((devctl::DevCtlPlugin, sync::RpSyncPlugin, chat::RpChatPlugin, world::RpWorldPlugin, mini::RpMiniPlugin, ui::RpUiPlugin, map::RpMapPlugin));
    }
}
