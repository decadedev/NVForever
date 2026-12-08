//! FALLOUT RP's items on the reliable stream (our fork): kinds 0x80-0x8F, between our
//! dedicated server (the session's host) and each client. The other co-op pieces never
//! see them (`is_rp_item`).
//!
//! - [`kind::INV_SET`] server → client: the character's inventory as the server holds it,
//!   the whole of it, in parts; the client makes its own inventory match.
//! - [`kind::INV_REPORT`] client → server: the client's inventory as it is now, the same
//!   form, sent when it changed.
//! - [`kind::CHAT`] both ways: a chat line (UTF-8 JSON: the server routes and stamps it).
//! - [`kind::NOTICE`] server → client: a line to show the player.
//! - [`kind::SERVER`] server → client: "this host is FALLOUT RP's dedicated server" (UTF-8
//!   JSON `{"name"}`): it has no game world of its own for the client to wait for.
//! - [`kind::SPOT`] server → client: where the character last stood (UTF-8 JSON
//!   `{"interior","form","feet","yaw"}`), for the client to go back to.
//! - [`kind::PLACE`] server → client: world objects the server owns (UTF-8 JSON `{"objs":[{"k",
//!   "b","w","i","p","r","n","v","s"}]}`: key, base form, worldspace or interior, position,
//!   rotation in radians, name, the work verb, state), for the client to place.
//! - [`kind::OBJ`] server → client: one object's state changed (`{"k","s"}`; 1 is used up).
//! - [`kind::WORK`] client → server: the player works an object (`{"k"}`).
//! - [`kind::PROGRESS`] server → client: how the work goes (`{"k","step","of","text","snd"}`).
//! - [`kind::ROSTER`] server → client: the players' roleplay names (`{"names":[{"id","name"}]}`).
//!
//! Inventory parts: `[kind][serial u32][part u8][parts u8][n u16]` then `n` entries of
//! `[form u32][count i32]`, little-endian. A serial names one whole inventory; parts of an
//! older serial are dropped once a newer one starts.

pub mod kind {
    pub const INV_SET: u8 = 0x80;
    pub const INV_REPORT: u8 = 0x81;
    pub const CHAT: u8 = 0x82;
    pub const NOTICE: u8 = 0x83;
    pub const SERVER: u8 = 0x84;
    pub const SPOT: u8 = 0x85;
    pub const PLACE: u8 = 0x86;
    pub const OBJ: u8 = 0x87;
    pub const WORK: u8 = 0x88;
    pub const PROGRESS: u8 = 0x89;
    pub const ROSTER: u8 = 0x8A;
    /// A profession minigame: server to client a `mini::Start`, client to server a `mini::Done`.
    pub const MINI: u8 = 0x8C;
    /// A staff order (F10 administration): server to client JSON, run as one of a fixed set
    /// of actions. Never arbitrary console text: the client runs only its own lines.
    pub const ORDER: u8 = 0x8B;
    pub const FIRST: u8 = 0x80;
    pub const LAST: u8 = 0x8F;
}

/// Entries in one part: the part stays under the stream's item size (1100 bytes).
pub const PER_PART: usize = 120;
/// The most parts one inventory may take (120 × 64 = 7680 stacks).
pub const MAX_PARTS: usize = 64;
/// The longest text item, bytes.
pub const MAX_TEXT: usize = 1000;

pub fn is_rp_item(item: &[u8]) -> bool {
    item.first().is_some_and(|k| (kind::FIRST..=kind::LAST).contains(k))
}

/// An inventory as `(form, count)` stacks, `kind` INV_SET or INV_REPORT, in parts.
pub fn encode_inventory(kind: u8, serial: u32, stacks: &[(u32, i32)]) -> Vec<Vec<u8>> {
    let chunks: Vec<&[(u32, i32)]> = if stacks.is_empty() { vec![&[][..]] } else { stacks.chunks(PER_PART).take(MAX_PARTS).collect() };
    let parts = chunks.len() as u8;
    chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut b = Vec::with_capacity(9 + c.len() * 8);
            b.push(kind);
            b.extend_from_slice(&serial.to_le_bytes());
            b.push(i as u8);
            b.push(parts);
            b.extend_from_slice(&(c.len() as u16).to_le_bytes());
            for (f, n) in *c {
                b.extend_from_slice(&f.to_le_bytes());
                b.extend_from_slice(&n.to_le_bytes());
            }
            b
        })
        .collect()
}

/// One inventory part, read: (kind, serial, part, parts, stacks).
pub type Part = (u8, u32, u8, u8, Vec<(u32, i32)>);

/// One part, read; None when malformed.
pub fn decode_part(b: &[u8]) -> Option<Part> {
    if b.len() < 9 || !matches!(b[0], kind::INV_SET | kind::INV_REPORT) {
        return None;
    }
    let serial = u32::from_le_bytes(b[1..5].try_into().ok()?);
    let (part, parts) = (b[5], b[6]);
    let n = u16::from_le_bytes(b[7..9].try_into().ok()?) as usize;
    if parts == 0 || part >= parts || parts as usize > MAX_PARTS || n > PER_PART || b.len() != 9 + n * 8 {
        return None;
    }
    let stacks = b[9..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|e| (u32::from_le_bytes(e[0..4].try_into().unwrap()), i32::from_le_bytes(e[4..8].try_into().unwrap())))
        .collect();
    Some((b[0], serial, part, parts, stacks))
}

/// Puts an inventory's parts back together.
#[derive(Default)]
pub struct Assembler {
    serial: Option<u32>,
    parts: Vec<Option<Vec<(u32, i32)>>>,
}

impl Assembler {
    /// Take one part; the whole inventory once its last part is in.
    pub fn take(&mut self, item: &[u8]) -> Option<(u32, Vec<(u32, i32)>)> {
        let (_, serial, part, parts, stacks) = decode_part(item)?;
        if self.serial != Some(serial) || self.parts.len() != parts as usize {
            self.serial = Some(serial);
            self.parts = vec![None; parts as usize];
        }
        self.parts[part as usize] = Some(stacks);
        if self.parts.iter().all(Option::is_some) {
            let all = self.parts.drain(..).flatten().flatten().collect();
            self.serial = None;
            return Some((serial, all));
        }
        None
    }
}

/// A text item (every kind but the inventory parts: `CHAT`, `NOTICE`, `SERVER`, `SPOT`),
/// cut to [`MAX_TEXT`] bytes on a character boundary.
pub fn encode_text(kind: u8, text: &str) -> Vec<u8> {
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut b = vec![kind];
    b.extend_from_slice(&text.as_bytes()[..end]);
    b
}

pub fn decode_text(b: &[u8]) -> Option<(u8, String)> {
    let k = *b.first()?;
    if !is_rp_item(b) || matches!(k, kind::INV_SET | kind::INV_REPORT) || b.len() > 1 + MAX_TEXT {
        return None;
    }
    Some((k, String::from_utf8_lossy(&b[1..]).into_owned()))
}

/// What must change in `have` to make it `want`: (form, +add / -remove), forms in order.
pub fn diff(have: &[(u32, i32)], want: &[(u32, i32)]) -> Vec<(u32, i32)> {
    use std::collections::BTreeMap;
    let mut m: BTreeMap<u32, i32> = BTreeMap::new();
    for (f, n) in want {
        *m.entry(*f).or_default() += n;
    }
    for (f, n) in have {
        *m.entry(*f).or_default() -= n;
    }
    m.into_iter().filter(|(_, d)| *d != 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_round_trips_in_parts() {
        let stacks: Vec<(u32, i32)> = (0..300).map(|i| (0x1000 + i, i as i32 + 1)).collect();
        let parts = encode_inventory(kind::INV_SET, 7, &stacks);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= 1100 && is_rp_item(p)));
        let mut a = Assembler::default();
        // Out of order, as a resend may bring them.
        assert!(a.take(&parts[2]).is_none());
        assert!(a.take(&parts[0]).is_none());
        let (serial, back) = a.take(&parts[1]).unwrap();
        assert_eq!(serial, 7);
        let mut back = back;
        back.sort();
        assert_eq!(back, stacks);
    }

    #[test]
    fn empty_inventory_is_one_part() {
        let parts = encode_inventory(kind::INV_REPORT, 1, &[]);
        assert_eq!(parts.len(), 1);
        assert_eq!(Assembler::default().take(&parts[0]), Some((1, vec![])));
    }

    #[test]
    fn malformed_parts_are_refused() {
        assert!(decode_part(&[kind::INV_SET, 0, 0, 0, 0, 0, 1, 1, 0]).is_none());
        assert!(decode_part(&[kind::INV_SET, 0, 0, 0, 0, 2, 1, 0, 0]).is_none());
        assert!(decode_part(&[kind::CHAT, 0, 0, 0, 0, 0, 1, 0, 0]).is_none());
    }

    #[test]
    fn diff_says_what_to_add_and_remove() {
        assert_eq!(diff(&[(0xF, 10), (0x20, 1)], &[(0xF, 25), (0x30, 2)]), vec![(0xF, 15), (0x20, -1), (0x30, 2)]);
    }

    #[test]
    fn every_text_kind_decodes_and_inventory_parts_do_not() {
        for k in [kind::CHAT, kind::NOTICE, kind::SERVER, kind::SPOT] {
            assert_eq!(decode_text(&encode_text(k, "{}")), Some((k, "{}".to_string())));
        }
        assert_eq!(decode_text(&encode_text(kind::INV_SET, "x")), None);
        assert_eq!(decode_text(&[0x10, b'x']), None);
    }

    #[test]
    fn text_is_cut_on_a_character_boundary() {
        let long = "é".repeat(800);
        let b = encode_text(kind::CHAT, &long);
        assert!(b.len() <= 1 + MAX_TEXT);
        assert!(decode_text(&b).unwrap().1.chars().all(|c| c == 'é'));
    }
}
