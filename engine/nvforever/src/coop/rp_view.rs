//! FALLOUT RP: a read-only view of the co-op link for our development channel
//! (`crate::rp::devctl`): this game's player number and every other player it knows,
//! with the newest state it drew them from. Nothing here changes the session.

use super::Coop;
use nvf_coop::net::PlayerId;
use nvf_coop::net::{Place, PlayerState};

/// Another player as this game knows it.
pub(crate) struct PeerView {
    pub id: PlayerId,
    pub name: String,
    pub lost: bool,
    pub drawn: bool,
    pub newest: Option<PlayerState>,
}

pub(crate) struct LinkView {
    pub joined: bool,
    pub host: bool,
    pub id: Option<PlayerId>,
    pub peers: Vec<PeerView>,
}

/// FALLOUT RP items heard from the server, oldest first, for `crate::rp` to take.
static INBOX: std::sync::Mutex<Vec<(PlayerId, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());
/// The most items kept unread (a game behind a long load): the oldest go first.
const INBOX_MAX: usize = 512;

/// Set once our dedicated server said it is one (`nvf_coop::rp::kind::SERVER`).
static DEDICATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this game's host is FALLOUT RP's dedicated server: no game world of its own, so
/// nothing of the host's world is waited for (`super::syncing`).
pub(crate) fn dedicated() -> bool {
    DEDICATED.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn inbox_push(id: PlayerId, item: Vec<u8>) {
    if item.first() == Some(&nvf_coop::rp::kind::SERVER) {
        DEDICATED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let mut q = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= INBOX_MAX {
        q.remove(0);
    }
    q.push((id, item));
}

pub(crate) fn inbox_take() -> Vec<(PlayerId, Vec<u8>)> {
    std::mem::take(&mut *INBOX.lock().unwrap_or_else(|e| e.into_inner()))
}

impl Coop {
    /// Send a FALLOUT RP item to the server (a guest's stream goes to its host); false with
    /// no link, or when the stream is full.
    pub(crate) fn rp_send(&self, item: Vec<u8>) -> bool {
        self.link.as_ref().is_some_and(|l| !l.is_host() && l.send_reliable(None, item))
    }

    pub(crate) fn rp_view(&self) -> LinkView {
        let link = self.link.as_ref();
        LinkView {
            joined: link.is_some(),
            host: link.is_some_and(|l| l.is_host()),
            id: link.and_then(|l| l.id()),
            peers: self.peers.iter().map(|(id, p)| PeerView { id: *id, name: p.name.clone(), lost: p.lost, drawn: p.root.is_some(), newest: p.newest() }).collect(),
        }
    }
}

/// A place as text: `interior 0001A2B3` or `exterior 000DA726`.
pub(crate) fn place_text(p: Place) -> String {
    match p {
        Place::Interior(f) => format!("interior {f:08X}"),
        Place::Exterior(f) => format!("exterior {f:08X}"),
    }
}
