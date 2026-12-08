//! FALLOUT RP's windows (characters, professions, tools, certifications, stash, the job
//! board, a merchant, a work station's recipes) on the widget kit, worked
//! through the chat commands the server already answers (server/PROTOCOL.md). The window
//! sends the command a player would type (`/certs`, `/stash take ...`), takes the server's
//! answer to the asker (a chat line with no speaker, `ch` "me") and shows it as rows:
//!
//! - **Lists** are the answers' items, split at ` | ` (`/certs`, `/certs all`, `/tools`), or a
//!   stash's `n Name, n Name` after its `(a/b slots):` head. An item's `[key]` is what the
//!   row's buttons act on; items without one are the window's status line.
//! - **Actions** send the command with the selected row's key (and a count from the quantity
//!   selector), show the answer on the status line and ask for the list again, so the
//!   window always shows the server's state, never a guess.
//! - A step that cannot be taken back (giving up a certification, abandoning a contract)
//!   asks for a second click within [`CONFIRM_SECS`].
//! - A button that needs words (a new character's name) opens a field in the window: typing
//!   goes there, Enter sends, Esc puts it away.
//! - Some answers come only as the work's progress line (a single craft): such a button
//!   takes no answer within [`QUIET_SECS`] as done.
//!
//! This is the model, without Bevy: time comes in as seconds, out go [`Effect`]s. The
//! commands' names are in [`spec`], in one place, so a server change is one edit.

use super::kit::{Button, Field, Hit, ItemRarity, ListState, Quantity, Row, Window, Workspace};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_REPLY: AtomicU64 = AtomicU64::new(1);

/// After the first line of an answer, how long more lines of it may take, seconds.
pub const GATHER_SECS: f32 = 0.35;
/// How long the server has to answer at all.
pub const TIMEOUT_SECS: f32 = 5.0;
/// How long a confirming second click may take.
pub const CONFIRM_SECS: f32 = 3.0;
/// How long the server's answer to a button stays on the status line before the list's own
/// line comes back.
pub const SAID_SECS: f32 = 6.0;
/// How long a button whose answer may be only the progress line waits for words.
pub const QUIET_SECS: f32 = 1.2;
/// The most letters a field takes (the server's names are up to 32).
pub const FIELD_MAX: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuId {
    Tools,
    Certs,
    Stash,
    Contracts,
    /// A merchant within reach: what it buys and sells.
    Merchant,
    /// A work station within reach: what it makes.
    Craft,
    /// The player's professions: levels, tools.
    Skills,
    /// The account's characters: play one, make one, change the look.
    Chars,
    /// F2: the roleplay hub, a way into each of the player's own pages.
    Hub,
    /// I: what the player carries, with search and sorting (the game's own inventory too).
    Pack,
    /// F10: the realm's administration, for the accounts `staff.json` names. The window asks,
    /// the server decides: every button here is a command whose `admin_command` checks the
    /// asker's account again, and the state changes come back as serviced orders.
    Admin,
}

impl MenuId {
    pub const ALL: [MenuId; 11] = [MenuId::Tools, MenuId::Certs, MenuId::Stash, MenuId::Contracts, MenuId::Merchant, MenuId::Craft, MenuId::Skills, MenuId::Chars, MenuId::Hub, MenuId::Pack, MenuId::Admin];

    pub fn title(self) -> &'static str {
        spec(self).title
    }

    /// The wheel's and the dev channel's name.
    pub fn key(self) -> &'static str {
        match self {
            MenuId::Tools => "tools",
            MenuId::Certs => "certs",
            MenuId::Stash => "stash",
            MenuId::Contracts => "contracts",
            MenuId::Merchant => "merchant",
            MenuId::Craft => "craft",
            MenuId::Skills => "skills",
            MenuId::Chars => "chars",
            MenuId::Hub => "hub",
            MenuId::Pack => "pack",
            MenuId::Admin => "admin",
        }
    }

    pub fn from_key(k: &str) -> Option<MenuId> {
        MenuId::ALL.into_iter().find(|m| m.key() == k)
    }

    /// The key that opens it in play (F2 for the hub, I for the inventory).
    pub fn hotkey(self) -> Option<&'static str> {
        match self {
            MenuId::Hub => Some("F2"),
            MenuId::Pack => Some("I"),
            MenuId::Admin => Some("F10"),
            _ => None,
        }
    }
}

/// How a tab's list is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parse {
    /// Items split at ` | `, keys in `[ ]`.
    Items,
    /// A stash: `Label (a/b slots): n Name, n Name`.
    Stash,
    /// The player's own inventory, from the game (no command).
    Carried,
    /// One part of a job board's lines (`/jobs`): `Job k: ...`, `Contract #n: ...`,
    /// `Offer #n: ...`, one line each.
    Board(BoardPart),
    /// The player's own contracts (`/contracts`): `#n at board: ...`, one line each.
    Mine,
    /// A merchant's lines (`/prices`): `Item: pays P, sells for A (S in stock)`.
    Prices(Trade),
    /// A station's recipes (`/recipes`): `key: Name | inputs | Skill L, S s, X XP | can`.
    Recipes,
    /// Professions (`/skills`): `Mining 12 (Apprentice, 1234 XP, next at 1500)`.
    Skills,
    /// Characters (`/chars`): `1* Name (3 h) | 2 Name (0 h) | 2 of 5`.
    Chars,
}

/// Which side of a merchant a tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trade {
    Buy,
    Sell,
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Sends its command.
    Send,
    /// Opens a field with this hint; Enter sends the command with `{text}` as typed.
    Text(&'static str),
    /// Runs a line in the game's console (the look opens the game's own character creator)
    /// and closes the window.
    Console,
}

/// Which lines of a job board a tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardPart {
    Jobs,
    Contracts,
    Offers,
}

/// A button on a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Act {
    pub label: &'static str,
    /// The command; `{key}` is the selected row's key, `{n}` the quantity.
    pub command: &'static str,
    /// Needs a selected row with a key.
    pub needs_row: bool,
    /// Cannot be taken back: drawn as a warning, asks for a second click.
    pub warn: bool,
    /// What it does.
    pub does: Does,
    /// The answer may be only the progress line: no words within [`QUIET_SECS`] say this.
    pub quiet: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    pub name: &'static str,
    /// The command that lists it (empty for [`Parse::Carried`]).
    pub list: &'static str,
    pub parse: Parse,
    pub acts: &'static [Act],
    /// The tab's rows carry a count: the quantity selector shows for them.
    pub counted: bool,
    /// Shown when the list is empty and the server said nothing.
    pub empty: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub title: &'static str,
    pub tabs: &'static [Tab],
}

const fn act(label: &'static str, command: &'static str, warn: bool) -> Act {
    Act { label, command, needs_row: true, warn, does: Does::Send, quiet: None }
}

/// A button that needs no row.
const fn free(label: &'static str, command: &'static str) -> Act {
    Act { label, command, needs_row: false, warn: false, does: Does::Send, quiet: None }
}

/// A button whose answer may be only the progress line.
const fn quiet(label: &'static str, command: &'static str, needs_row: bool, said: &'static str) -> Act {
    Act { label, command, needs_row, warn: false, does: Does::Send, quiet: Some(said) }
}

/// A button that asks for words first.
const fn words(label: &'static str, command: &'static str, hint: &'static str) -> Act {
    Act { label, command, needs_row: false, warn: false, does: Does::Text(hint), quiet: None }
}

/// A button that runs a console line.
const fn console(label: &'static str, line: &'static str) -> Act {
    Act { label, command: line, needs_row: false, warn: false, does: Does::Console, quiet: None }
}

/// Every window: its tabs, commands and buttons.
pub fn spec(id: MenuId) -> &'static Spec {
    const TOOLS: Spec = Spec { title: "Tools", tabs: &[Tab { name: "Carried", list: "/tools", parse: Parse::Items, acts: &[], counted: false, empty: "You carry no tools." }] };
    const CERTS: Spec = Spec {
        title: "Certifications",
        tabs: &[
            Tab { name: "Held", list: "/certs", parse: Parse::Items, acts: &[act("Give up", "/certs drop {key}", true)], counted: false, empty: "No certifications held." },
            Tab { name: "Catalogue", list: "/certs all", parse: Parse::Items, acts: &[act("Take", "/certs take {key}", false)], counted: false, empty: "No certifications are offered yet." },
        ],
    };
    const STASH: Spec = Spec {
        title: "Stash",
        tabs: &[
            Tab { name: "Stored", list: "/stash", parse: Parse::Stash, acts: &[act("Take", "/stash take {key} {n}", false), act("Take all", "/stash take {key} all", false)], counted: true, empty: "Nothing stored." },
            Tab { name: "Carried", list: "", parse: Parse::Carried, acts: &[act("Store", "/stash put {key} {n}", false), act("Store all", "/stash put {key} all", false)], counted: true, empty: "You carry nothing." },
        ],
    };
    // The job board (B7 jobs and contracts, B11 the exchange), at a board. Posting a
    // contract or an offer takes words (an item, a price) and stays a chat command.
    const CONTRACTS: Spec = Spec {
        title: "Job Board",
        tabs: &[
            Tab { name: "Jobs", list: "/jobs", parse: Parse::Board(BoardPart::Jobs), acts: &[act("Work", "/job {key}", false)], counted: false, empty: "No jobs here." },
            Tab { name: "Contracts", list: "/jobs", parse: Parse::Board(BoardPart::Contracts), acts: &[act("Fill", "/contract fill {key} {n}", false)], counted: true, empty: "No contracts posted. /contract post <item> <count> <price each>" },
            Tab { name: "Offers", list: "/jobs", parse: Parse::Board(BoardPart::Offers), acts: &[act("Buy", "/offer buy {key} {n}", false)], counted: true, empty: "Nothing offered. /offer post <item> <count> <price each>" },
            Tab { name: "Mine", list: "/contracts", parse: Parse::Mine, acts: &[act("Cancel", "/contract cancel {key}", true)], counted: false, empty: "You have no contracts." },
        ],
    };
    // A merchant within reach (E at its counter). Sell all sells every one carried.
    const MERCHANT: Spec = Spec {
        title: "Merchant",
        tabs: &[
            Tab { name: "Buy", list: "/prices", parse: Parse::Prices(Trade::Buy), acts: &[act("Buy", "/buy {key} {n}", false)], counted: true, empty: "Nothing for sale here." },
            Tab { name: "Sell", list: "/prices", parse: Parse::Prices(Trade::Sell), acts: &[act("Sell", "/sell {key} {n}", false), act("Sell all", "/sell {key} all", false)], counted: true, empty: "They buy nothing here." },
        ],
    };
    // A work station within reach (E at it): its recipes; Make starts a batch.
    const CRAFT: Spec = Spec {
        title: "Work Station",
        tabs: &[Tab {
            name: "Recipes",
            list: "/recipes",
            parse: Parse::Recipes,
            acts: &[quiet("Make", "/craft {key} {n}", true, "Working: the progress shows over the crosshair."), free("Stop", "/craft stop")],
            counted: true,
            empty: "No work station within reach.",
        }],
    };
    const SKILLS: Spec = Spec {
        title: "Professions",
        tabs: &[
            Tab { name: "Skills", list: "/skills", parse: Parse::Skills, acts: &[], counted: false, empty: "No profession trained yet." },
            Tab { name: "Tools", list: "/tools", parse: Parse::Items, acts: &[], counted: false, empty: "You carry no tools." },
        ],
    };
    // The account's characters. The look is the game's own character creator; the server
    // keeping it per character is asked of core (COLLABORATION.md).
    const CHARS: Spec = Spec {
        title: "Characters",
        tabs: &[Tab {
            name: "Characters",
            list: "/chars",
            parse: Parse::Chars,
            acts: &[act("Play", "/char {key}", false), words("Create", "/newchar {text}", "Name (First Last)"), console("Look", "ShowRaceMenu")],
            counted: false,
            empty: "Your characters have not loaded yet.",
        }],
    };
    // F2: the roleplay hub. Only the pages the server already answers: professions and
    // their experience, certifications, the job board, the player's own contracts, the
    // stash, and the account's characters. A page without a backend (employment, factions,
    // achievements, services, settings) is left out rather than shown empty.
    const HUB: Spec = Spec {
        title: "Roleplay Hub",
        tabs: &[
            Tab { name: "Professions", list: "/skills", parse: Parse::Skills, acts: &[], counted: false, empty: "No profession trained yet: work a node or a station to begin." },
            Tab { name: "Certifications", list: "/certs", parse: Parse::Items, acts: &[act("Take", "/certs take {key}", false)], counted: false, empty: "No certifications held." },
            Tab { name: "Jobs", list: "/jobs", parse: Parse::Board(BoardPart::Jobs), acts: &[act("Work", "/job {key}", false)], counted: false, empty: "No jobs here: find a job board." },
            Tab { name: "Contracts", list: "/contracts", parse: Parse::Mine, acts: &[act("Cancel", "/contract cancel {key}", true)], counted: false, empty: "You have no contracts." },
            Tab { name: "Stash", list: "/stash", parse: Parse::Stash, acts: &[act("Take", "/stash take {key} {n}", false), act("Take all", "/stash take {key} all", false)], counted: true, empty: "Nothing stored in the footlocker within reach." },
            Tab { name: "Characters", list: "/chars", parse: Parse::Chars, acts: &[act("Play", "/char {key}", false), words("Create", "/newchar {text}", "Name (First Last)")], counted: false, empty: "Your characters have not loaded yet." },
        ],
    };
    // I: what the player carries. The rows are the game's own stacks (the server's
    // inventory is what the game holds), with the bundled artwork, rarity and the authored
    // description; Equip dresses the character through the game's console, as the join
    // does, and the server's state stays the one that saves it.
    const PACK: Spec = Spec {
        title: "Inventory",
        tabs: &[Tab {
            name: "Carried",
            list: "",
            parse: Parse::Carried,
            acts: &[Act { label: "Equip", command: "player.equipitem {key} 1", needs_row: true, warn: false, does: Does::Console, quiet: None }],
            counted: false,
            empty: "You carry nothing.",
        }],
    };
    // F10: the staff's own page. The list of who is on, their places, the item registry
    // (grant anything the realm knows), travel, and the realm's existing pages. A button is
    // a command like any other: `admin_command` decides, so this window has no authority of
    // its own and a player without the account gets `You are not staff of this realm.`
    const ADMIN: Spec = Spec {
        title: "Administration",
        tabs: &[
            Tab {
                name: "Players",
                list: "/admin players",
                parse: Parse::Items,
                acts: &[act("Go to", "/admin tp {key}", false), act("Bring", "/admin tphere {key}", false)],
                counted: false,
                empty: "No one else is on this server.",
            },
            Tab {
                name: "Self",
                list: "/admin self",
                parse: Parse::Items,
                acts: &[
                    free("Heal", "/admin heal"),
                    free("God mode", "/admin god"),
                    free("Noclip", "/admin noclip"),
                    free("Invisible", "/admin invis"),
                ],
                counted: false,
                empty: "Where you stand comes back when the server answers.",
            },
            Tab {
                name: "Items",
                list: "/admin registry",
                parse: Parse::Items,
                acts: &[act("Give", "/admin give {key} 1", false), act("Give 5", "/admin give {key} 5", false)],
                counted: true,
                empty: "The realm's item registry is empty.",
            },
            Tab {
                name: "Travel",
                list: "/admin log",
                parse: Parse::Items,
                acts: &[words("To a place (x y z)", "/admin tpcoord {text}", "x y z"), words("To a player", "/admin tp {text}", "Player name")],
                counted: false,
                empty: "No administrative action yet.",
            },
            Tab {
                name: "Realm",
                list: "",
                parse: Parse::Items,
                acts: &[free("My businesses", "/property"), free("My faction", "/faction"), free("Government", "/gov")],
                counted: false,
                empty: "The realm's pages answer in the chat box.",
            },
        ],
    };
    match id {
        MenuId::Tools => &TOOLS,
        MenuId::Certs => &CERTS,
        MenuId::Stash => &STASH,
        MenuId::Contracts => &CONTRACTS,
        MenuId::Merchant => &MERCHANT,
        MenuId::Craft => &CRAFT,
        MenuId::Skills => &SKILLS,
        MenuId::Chars => &CHARS,
        MenuId::Hub => &HUB,
        MenuId::Pack => &PACK,
        MenuId::Admin => &ADMIN,
    }
}

/// A reply split into rows and what is left for the status line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub rows: Vec<Row>,
    pub status: String,
}

/// The last `[key]` in `s` and `s` without it.
fn take_key(s: &str) -> (Option<String>, String) {
    let Some(open) = s.rfind('[') else { return (None, s.trim().to_string()) };
    let Some(len) = s[open..].find(']') else { return (None, s.trim().to_string()) };
    let key = s[open + 1..open + len].trim();
    if key.is_empty() || key.contains(' ') {
        return (None, s.trim().to_string());
    }
    let rest = format!("{}{}", s[..open].trim_end(), &s[open + len + 1..]);
    (Some(key.to_string()), rest.trim().to_string())
}

/// A name and what follows it: `Name (detail)` or `Name: detail`.
fn name_and_detail(s: &str) -> (String, String) {
    let paren = s.find(" (");
    let colon = s.find(": ");
    let cut = match (paren, colon) {
        (Some(p), Some(c)) => Some(p.min(c)),
        (p, c) => p.or(c),
    };
    match cut {
        Some(i) => {
            let detail = s[i..].trim_start_matches(':').trim();
            let detail = detail.strip_prefix('(').and_then(|d| d.strip_suffix(')')).unwrap_or(detail);
            (s[..i].trim().to_string(), detail.trim().to_string())
        }
        None => (s.trim().to_string(), String::new()),
    }
}

/// Items split at ` | ` (`/certs`, `/tools`, `/jobs`).
pub fn parse_items(reply: &str) -> Parsed {
    let items: Vec<&str> = reply.split(" | ").map(str::trim).filter(|s| !s.is_empty()).collect();
    let keyed = items.iter().any(|s| take_key(s).0.is_some());
    let mut out = Parsed::default();
    if !keyed && items.len() <= 1 {
        out.status = items.first().map(|s| s.to_string()).unwrap_or_default();
        return out;
    }
    let mut status = Vec::new();
    for item in items {
        let (key, rest) = take_key(item);
        if keyed && key.is_none() {
            status.push(rest);
            continue;
        }
        let (name, detail) = name_and_detail(&rest);
        out.rows.push(Row { key, text: name, tip: if detail.is_empty() { String::new() } else { rest.clone() }, right: short_detail(&detail), ..Row::default() });
    }
    out.status = status.join("  ");
    out
}

/// A short figure for a row's right: a tier, a level.
fn short_detail(detail: &str) -> String {
    for (word, label) in [("tier ", "Tier "), ("level ", "Lv ")] {
        if let Some(i) = detail.to_ascii_lowercase().find(word) {
            let n: String = detail[i + word.len()..].chars().take_while(char::is_ascii_digit).collect();
            if !n.is_empty() {
                return format!("{label}{n}");
            }
        }
    }
    String::new()
}

/// A stash: `Label (a/b slots): n Name, n Name`, or `Label: empty (...)`.
pub fn parse_stash(reply: &str) -> Parsed {
    let reply = reply.trim();
    let mut out = Parsed::default();
    let Some(i) = reply.find("): ") else {
        out.status = reply.to_string();
        return out;
    };
    out.status = reply[..=i].to_string();
    for item in reply[i + 3..].split(", ") {
        let item = item.trim().trim_end_matches('.');
        let (n, name) = item.split_once(' ').unwrap_or(("", item));
        let Ok(n) = n.parse::<u32>() else { continue };
        out.rows.push(Row { key: Some(name.to_string()), text: name.to_string(), right: format!("x{n}"), ..Row::default() });
    }
    out
}

/// A job board's lines (`/jobs`), the part `part` of them. Lines of other parts are left
/// out; the board's own lines (its name and treasury, residence) are the jobs' status, a
/// part's "none" line its own.
pub fn parse_board(reply: &str, part: BoardPart) -> Parsed {
    let mut out = Parsed::default();
    let mut status = Vec::new();
    for line in reply.split(" | ").map(str::trim).filter(|l| !l.is_empty()) {
        let body = |l: &str| l.split(". /").next().unwrap_or(l).trim_end_matches('.').to_string();
        if let Some(rest) = line.strip_prefix("Job ") {
            let Some((key, rest)) = rest.split_once(": ") else { continue };
            if part != BoardPart::Jobs {
                continue;
            }
            let rest = body(rest);
            let (name, terms) = rest.split_once(" — ").or_else(|| rest.split_once(" - ")).unwrap_or((rest.as_str(), ""));
            let pay = terms.split(", ").find(|t| t.ends_with(" caps") || t.contains(" caps")).map(|t| t.split(" + ").next().unwrap_or(t).trim().to_string()).unwrap_or_default();
            out.rows.push(Row { key: Some(key.trim().to_string()), text: name.trim().to_string(), right: pay, tip: rest.clone(), ..Row::default() });
        } else if let Some((which, rest)) = line.strip_prefix("Contract #").map(|r| (BoardPart::Contracts, r)).or_else(|| line.strip_prefix("Offer #").map(|r| (BoardPart::Offers, r))) {
            let Some((key, rest)) = rest.split_once(": ") else { continue };
            if part != which {
                continue;
            }
            let rest = body(rest);
            let verb = if which == BoardPart::Contracts { " wants " } else { " sells " };
            let (who, what) = rest.split_once(verb).unwrap_or(("", rest.as_str()));
            let (goods, price) = what.split_once(" at ").unwrap_or((what, ""));
            let (n, item) = goods.split_once(' ').unwrap_or(("", goods));
            let price = price.split(", ").next().unwrap_or("").replace(" caps each", "c each");
            let text = if price.is_empty() { item.to_string() } else { format!("{item}, {price}") };
            let text = if who.is_empty() { text } else { format!("{text} ({who})") };
            let right = n.parse::<u32>().map(|n| format!("x{n}")).unwrap_or_default();
            out.rows.push(Row { key: Some(key.trim().to_string()), text, right, tip: rest.clone(), ..Row::default() });
        } else {
            let none = line.starts_with("No contracts") || line.starts_with("Nothing offered");
            let mine = match part {
                BoardPart::Jobs => !none,
                BoardPart::Contracts => line.starts_with("No contracts"),
                BoardPart::Offers => line.starts_with("Nothing offered"),
            };
            if mine {
                status.push(body(line));
            }
        }
    }
    out.status = status.join("  ");
    out
}

/// The player's own contracts (`/contracts`): `#n at board: what`, one a line.
pub fn parse_mine(reply: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut status = Vec::new();
    for line in reply.split(" | ").map(str::trim).filter(|l| !l.is_empty()) {
        match line.strip_prefix('#').and_then(|r| r.split_once(": ")) {
            Some((head, what)) => {
                let (key, board) = head.split_once(" at ").unwrap_or((head, ""));
                out.rows.push(Row { key: Some(key.trim().to_string()), text: what.trim().to_string(), right: board.trim().to_string(), tip: line.to_string(), ..Row::default() });
            }
            None => status.push(line.to_string()),
        }
    }
    out.status = status.join("  ");
    out
}

/// A merchant's lines (`/prices`), one side of them. The head (`Name (till N caps): /buy
/// ...`) is the status; the command hints are left out.
pub fn parse_prices(lines: &[String], side: Trade) -> Parsed {
    let mut out = Parsed::default();
    for line in lines {
        let line = line.trim();
        if let Some(i) = line.find("): /") {
            out.status = line[..=i].to_string();
            continue;
        }
        let Some((name, terms)) = line.split_once(": ") else {
            if out.status.is_empty() {
                out.status = line.to_string();
            }
            continue;
        };
        let mut pays = None;
        let mut asks = None;
        for t in terms.split(", ") {
            if let Some(p) = t.strip_prefix("pays ") {
                pays = p.trim().parse::<u32>().ok();
            } else if let Some(rest) = t.strip_prefix("sells for ") {
                let (price, stock) = rest.split_once(" (").unwrap_or((rest, ""));
                let stock = stock.split(' ').next().and_then(|n| n.parse::<u32>().ok());
                asks = price.trim().parse::<u32>().ok().map(|p| (p, stock));
            }
        }
        let row = match (side, pays, asks) {
            (Trade::Sell, Some(p), _) => Row { key: Some(name.to_string()), text: name.to_string(), right: format!("{p}c"), tip: line.to_string(), ..Row::default() },
            (Trade::Buy, _, Some((p, stock))) => {
                let right = match stock {
                    Some(n) => format!("{p}c  x{n}"),
                    None => format!("{p}c"),
                };
                Row { key: Some(name.to_string()), text: name.to_string(), right, tip: line.to_string(), dim: stock == Some(0), ..Row::default() }
            }
            _ => continue,
        };
        out.rows.push(row);
    }
    out
}

/// A station's recipes (`/recipes`): a head (`Smelter makes (3): /craft ...`) and a line a
/// recipe, `key: Name | inputs | Skill L, S s, X XP | can`.
pub fn parse_recipes(lines: &[String]) -> Parsed {
    let mut out = Parsed::default();
    for line in lines {
        let line = line.trim();
        if let Some(i) = line.find(" makes (") {
            let n: String = line[i + 8..].chars().take_while(char::is_ascii_digit).collect();
            out.status = format!("{}: {n} recipes", &line[..i]);
            continue;
        }
        let parts: Vec<&str> = line.splitn(2, ": ").collect();
        let (Some(key), Some(rest)) = (parts.first(), parts.get(1)) else {
            out.status = line.to_string();
            continue;
        };
        if key.contains(' ') {
            out.status = line.to_string();
            continue;
        }
        let fields: Vec<&str> = rest.split(" | ").map(str::trim).collect();
        let name = fields.first().copied().unwrap_or(rest);
        let can = fields.last().copied().unwrap_or("");
        let (right, dim) = if let Some(n) = can.strip_prefix("you can make ") {
            let n = n.trim().parse::<u32>().unwrap_or(0);
            (format!("x{n}"), n == 0)
        } else if can.starts_with("master recipe") {
            ("Master".to_string(), true)
        } else {
            let n: String = can.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
            (if n.is_empty() { String::new() } else { format!("Lv {n}") }, true)
        };
        out.rows.push(Row { key: Some(key.to_string()), text: name.to_string(), right, tip: fields[1..].join(". "), dim,
            item_icon: super::item_ui::icon_for_recipe(key), ..Row::default() });
    }
    out
}

/// Professions (`/skills`): `Mining 12 (Apprentice, 1234 XP, next at 1500)`, ` | ` between.
/// When the server adds `level at N` to an item, a bar shows the way to the next level.
pub fn parse_skills(reply: &str) -> Parsed {
    let mut out = Parsed::default();
    for item in reply.split(" | ").map(str::trim).filter(|s| !s.is_empty()) {
        let (head, detail) = name_and_detail(item);
        let Some((name, level)) = head.rsplit_once(' ').filter(|(_, l)| l.parse::<u32>().is_ok()) else {
            out.status = item.to_string();
            continue;
        };
        let figure = |word: &str| -> Option<f32> {
            let i = detail.find(word)?;
            detail[i + word.len()..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
        };
        let xp = detail.split(", ").find_map(|p| p.strip_suffix(" XP")).and_then(|n| n.trim().parse::<f32>().ok());
        let progress = match (xp, figure("level at "), figure("next at ")) {
            (Some(x), Some(from), Some(to)) if to > from => Some(((x - from) / (to - from)).clamp(0.0, 1.0)),
            _ => None,
        };
        let rank = detail.split(", ").next().unwrap_or("").to_string();
        let text = if rank.is_empty() { name.to_string() } else { format!("{name}, {rank}") };
        out.rows.push(Row { key: None, text, right: format!("Lv {level}"), tip: item.to_string(), progress, ..Row::default() });
    }
    out
}

/// Characters (`/chars`): `1* Name (3 h) | 2 Name (0 h) | 2 of 5 | /char <n> ...`. The one
/// played is marked `*`.
pub fn parse_chars(reply: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut status = Vec::new();
    for item in reply.split(" | ").map(str::trim).filter(|s| !s.is_empty()) {
        let digits: String = item.chars().take_while(char::is_ascii_digit).collect();
        let rest = &item[digits.len()..];
        let playing = rest.starts_with('*');
        let rest = rest.trim_start_matches('*');
        if digits.is_empty() || !rest.starts_with(' ') || rest.trim_start().starts_with("of ") {
            if !item.starts_with('/') {
                status.push(item.to_string());
            }
            continue;
        }
        let (name, detail) = name_and_detail(rest.trim());
        let right = if playing { "Playing".to_string() } else { detail.clone() };
        out.rows.push(Row { key: Some(digits), text: name, right, tip: item.to_string(), ..Row::default() });
    }
    out.status = status.join("  ");
    out
}

/// The count a row shows as `xN` (its last word).
pub fn count_of(row: &Row) -> Option<u32> {
    row.right.split_whitespace().last()?.strip_prefix('x')?.parse().ok()
}

/// How many of `name` the player carries, by the game's names.
fn held(carried: &[(u32, i32, String)], name: &str) -> Option<u32> {
    let n: i64 = carried.iter().filter(|(_, _, s)| s.eq_ignore_ascii_case(name)).map(|(_, n, _)| i64::from(*n)).sum();
    (n > 0).then(|| n.min(i64::from(u32::MAX)) as u32)
}

/// The player's inventory as rows: (form, count, name); the key is the form in hex.
pub fn carried_rows(stacks: &[(u32, i32, String)]) -> Vec<Row> {
    let mut rows: Vec<Row> = stacks.iter().filter(|(_, n, _)| *n > 0).map(|(f, n, name)| {
        let form = format!("{f:08X}");
        let text = if name.is_empty() { form.clone() } else { name.clone() };
        let icon = super::item_ui::icon_for_form(&form);
        // Every item has a mark: its bundled artwork where the manifest has it, else the
        // first letter of its name in a framed badge.
        let badge = match icon {
            Some(_) => None,
            None => text.chars().find(|c| c.is_ascii_alphanumeric()),
        };
        Row { item_icon: icon, badge, text, key: Some(form), right: format!("x{n}"), ..Row::default() }
    }).collect();
    rows.sort_by(|a, b| a.text.to_lowercase().cmp(&b.text.to_lowercase()));
    rows
}

/// The command for `act` on `key` with count `n`.
pub fn command(act: &Act, key: &str, n: u32) -> String {
    act.command.replace("{key}", key).replace("{n}", &n.to_string())
}

/// What may be typed into a field: printable, and `{` `}` never (they are the commands'
/// places).
fn typeable(c: char) -> bool {
    !c.is_control() && c != '{' && c != '}'
}

/// What the window asks the rest of the game to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Send this line to the server, as typed chat.
    Send(String),
    /// Request a correlated data reply from the existing CHAT command.
    Request(String, u64),
    /// Run this line in the game's console.
    Console(String),
    Close,
    /// A sound: the window opened, the selection moved, a button worked, a refusal.
    Sound(Cue),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Open,
    Close,
    Focus,
    Switch,
    Picked,
    Refused,
}

#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    List,
    Action,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Browse {
    source: Vec<Row>,
    query: String,
    focused: bool,
    by_name: bool,
    craftable: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Request {
    purpose: Purpose,
    /// No words within [`QUIET_SECS`] say this (the answer was the progress line).
    quiet: Option<&'static str>,
    /// A list asked for by a tab the player has since left: its answer is still taken (it
    /// is not chat), but it lists nothing and holds nothing up.
    stale: bool,
    /// A successful answer closes the window (the Characters window, once Play switches).
    closes: bool,
    sent: f32,
    lines: Vec<String>,
    last: Option<f32>,
    data: Option<DataRequest>,
}

#[derive(Clone, Debug, PartialEq)]
struct DataRequest {
    id: u64,
    /// The `what` this tab's list command answers with.
    what: &'static str,
    pages: Option<u64>,
    head: Value,
    items: BTreeMap<u64, Vec<Value>>,
}

/// The data reply a list tab asks for; `None` for the lists the server only answers in text.
fn data_what(id: MenuId, parse: Parse, structured: bool) -> Option<&'static str> {
    match parse {
        _ if id == MenuId::Tools => Some("tools"),
        Parse::Prices(_) if structured => Some("prices"),
        Parse::Recipes if structured => Some("recipes"),
        Parse::Stash if structured => Some("stash"),
        _ => None,
    }
}

fn rarity_of(item: &Value) -> Option<ItemRarity> {
    match item["rarity"].as_str()? {
        "common" => Some(ItemRarity::Common),
        "uncommon" => Some(ItemRarity::Uncommon),
        "rare" => Some(ItemRarity::Rare),
        "epic" => Some(ItemRarity::Epic),
        "legendary" => Some(ItemRarity::Legendary),
        _ => None,
    }
}

/// Icon, rarity and authored text the server sent with an item stack or ware.
fn decorate(row: &mut Row, item: &Value) {
    if let Some(form) = item["form"].as_str() {
        row.item_icon = row.item_icon.or_else(|| super::item_ui::icon_for_form(form));
    }
    row.rarity = rarity_of(item);
    row.description = item["desc"].as_str().map(str::to_owned);
}

fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// `/prices` as a data reply: one row a ware for the side shown.
pub fn data_prices(head: &Value, items: &[Value], side: Trade) -> Parsed {
    let mut out = Parsed::default();
    if let (Some(name), Some(till)) = (head["name"].as_str(), head["till"].as_u64()) {
        out.status = format!("{name} (till {till} caps)");
    }
    for w in items {
        let Some(name) = w["name"].as_str() else { continue };
        let (buys, sells) = (w["buys"].as_bool().unwrap_or(false), w["sells"].as_bool().unwrap_or(false));
        let (pays, asks, stock) = (count(&w["pays"]), count(&w["asks"]), count(&w["stock"]));
        let mut row = match side {
            Trade::Sell if buys => Row { right: format!("{pays}c"), ..Row::default() },
            Trade::Buy if sells => Row { right: format!("{asks}c  x{stock}"), dim: stock == 0, ..Row::default() },
            _ => continue,
        };
        row.key = Some(name.to_string());
        row.text = name.to_string();
        let mut terms = Vec::new();
        if buys {
            terms.push(format!("pays {pays}"));
        }
        if sells {
            terms.push(format!("sells for {asks} ({stock} in stock)"));
        }
        row.tip = format!("{name}: {}", terms.join(", "));
        decorate(&mut row, w);
        if let Some(v) = w["value"].as_u64() {
            row.item_attributes.push(format!("Value: {v}"));
        }
        if let Some(c) = w["category"].as_str() {
            row.item_attributes.push(format!("Category: {c}"));
        }
        out.rows.push(row);
    }
    out
}

/// `/recipes` as a data reply: one row a recipe, its first output's icon, rarity and text.
pub fn data_recipes(head: &Value, items: &[Value]) -> Parsed {
    let mut out = Parsed::default();
    if let Some(name) = head["name"].as_str() {
        out.status = format!("{name}: {} recipes", items.len());
    }
    let stacks = |v: &Value, held: bool| -> Vec<String> {
        v.as_array().into_iter().flatten().filter_map(|i| {
            let (n, name) = (count(&i["count"]), i["name"].as_str()?);
            Some(if held { format!("{n} {name} (have {})", count(&i["have"])) } else { format!("{n} {name}") })
        }).collect()
    };
    for r in items {
        let (Some(key), Some(name)) = (r["recipe"].as_str(), r["name"].as_str()) else { continue };
        let can = count(&r["can_make"]);
        let (right, dim) = if r["locked"].as_bool().unwrap_or(false) {
            ("Master".to_string(), true)
        } else if !r["skill_ok"].as_bool().unwrap_or(true) {
            (format!("Lv {}", count(&r["level"])), true)
        } else {
            (format!("x{can}"), can == 0)
        };
        let skill = r["skill"].as_str().unwrap_or("");
        let needs = stacks(&r["inputs"], true);
        let makes = stacks(&r["outputs"], false);
        let mut row = Row {
            key: Some(key.to_string()), text: name.to_string(), right, dim,
            tip: format!("{} -> {}. {} {}, {} s, {} XP", needs.join(" + "), makes.join(" + "), skill, count(&r["level"]), r["seconds"].as_f64().unwrap_or(0.0), count(&r["xp"])),
            item_icon: super::item_ui::icon_for_recipe(key),
            ..Row::default()
        };
        if let Some(first) = r["outputs"].get(0) {
            decorate(&mut row, first);
        }
        row.item_attributes = needs.iter().map(|n| format!("Needs: {n}")).collect();
        out.rows.push(row);
    }
    out
}

/// `/stash` as a data reply.
pub fn data_stash(head: &Value, items: &[Value]) -> Parsed {
    let mut out = Parsed::default();
    if let (Some(label), Some(slots)) = (head["label"].as_str(), head["slots"].as_u64()) {
        out.status = format!("{label} ({}/{slots} slots)", items.len());
    }
    for i in items {
        let Some(name) = i["name"].as_str() else { continue };
        let mut row = Row { key: Some(name.to_string()), text: name.to_string(), right: format!("x{}", count(&i["count"])), ..Row::default() };
        decorate(&mut row, i);
        out.rows.push(row);
    }
    out
}

/// An open window.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub id: MenuId,
    pub tab: usize,
    pub rows: Vec<Row>,
    pub list: ListState,
    /// The list's own status line (what the list answer had besides its rows).
    pub note: String,
    /// The last thing said about a button (the server's answer, a refusal), with whether it
    /// warns and when it was said.
    pub said: Option<(String, bool, f32)>,
    pub quantity: Option<Quantity>,
    pub hover: Option<Hit>,
    pub at: Option<(f32, f32)>,
    waiting: Option<Request>,
    confirm: Option<(usize, String, f32)>,
    /// The player's inventory for a carried tab: (form, count, name).
    carried: Vec<(u32, i32, String)>,
    /// A field being typed into: the button it is for and the words so far.
    pub entry: Option<(usize, String)>,
    /// The player was in play at least once since this window opened: only then does leaving
    /// play close it (a window opened while the world loads, as creation does, stays).
    pub in_play: bool,
    /// When it opened: the game's own start menu arrives a moment after play does, and that
    /// must not close a window the server only just opened.
    pub opened: f32,
    browse: Browse,
    structured: bool,
}

impl Open {
    /// Open `id` at time `now` asking for text answers (the unit tests' way).
    #[cfg(test)]
    pub fn new(id: MenuId, now: f32) -> (Open, Vec<Effect>) {
        Self::start(id, now, false)
    }

    /// `new`, asking the server's structured data replies (`ch:"data"`) wherever it sends
    /// them, not parsing its chat text. The game opens every window this way.
    pub fn structured(id: MenuId, now: f32) -> (Open, Vec<Effect>) {
        Self::start(id, now, true)
    }

    fn start(id: MenuId, now: f32, structured: bool) -> (Open, Vec<Effect>) {
        let mut o = Open { structured, id, tab: 0, rows: Vec::new(), list: ListState::default(), note: String::new(), said: None, quantity: None, hover: None, at: None, waiting: None, confirm: None, carried: Vec::new(), entry: None, in_play: false, opened: now, browse: Browse::default() };
        let mut fx = vec![Effect::Sound(Cue::Open)];
        fx.extend(o.refresh(now));
        (o, fx)
    }

    pub fn tab_spec(&self) -> &'static Tab {
        &spec(self.id).tabs[self.tab]
    }

    /// Stop waiting (the request could not be sent).
    pub fn cancel(&mut self) {
        self.waiting = None;
    }

    /// Waiting for the server.
    pub fn waiting(&self) -> bool {
        self.waiting.as_ref().is_some_and(|r| !r.stale)
    }

    /// Ask for the tab's list again.
    pub fn refresh(&mut self, now: f32) -> Vec<Effect> {
        let tab = self.tab_spec();
        if tab.parse == Parse::Carried {
            self.apply_rows(Parsed { rows: carried_rows(&self.carried), status: String::new() });
            return Vec::new();
        }
        let data = data_what(self.id, tab.parse, self.structured).map(|what| DataRequest {
            id: NEXT_REPLY.fetch_add(1, Ordering::Relaxed),
            what,
            pages: None,
            head: Value::Null,
            items: BTreeMap::new(),
        });
        let effect = match &data {
            Some(data) => Effect::Request(tab.list.to_string(), data.id),
            None => Effect::Send(tab.list.to_string()),
        };
        self.waiting = Some(Request { purpose: Purpose::List, quiet: None, stale: false, closes: false, sent: now, lines: Vec::new(), last: None, data });
        vec![effect]
    }

    /// The player's inventory changed (for a carried tab).
    pub fn set_carried(&mut self, carried: Vec<(u32, i32, String)>) {
        if self.carried == carried {
            return;
        }
        self.carried = carried;
        match self.tab_spec().parse {
            Parse::Carried => {
                self.apply_rows(Parsed { rows: carried_rows(&self.carried), status: self.note.clone() });
            }
            Parse::Prices(Trade::Sell) => {
                self.apply_rows(Parsed { rows: self.browse.source.clone(), status: self.note.clone() });
            }
            _ => {}
        }
    }

    /// The tab shows what the player carries (the game's inventory is read for it).
    pub fn needs_carried(&self) -> bool {
        matches!(self.tab_spec().parse, Parse::Carried | Parse::Prices(Trade::Sell))
    }

    /// On a merchant's sell tab: each row's count is how many the player carries.
    fn mark_held(&mut self) {
        for row in &mut self.rows {
            let price = row.right.split_whitespace().next().unwrap_or("").to_string();
            row.right = match held(&self.carried, &row.text) {
                Some(n) => format!("{price}  x{n}"),
                None => price,
            };
            row.dim = !self.carried.is_empty() && held(&self.carried, &row.text).is_none();
        }
    }

    /// A field is open: typing goes to it.
    pub fn typing(&self) -> bool {
        self.entry.is_some() || self.browse.focused
    }

    /// Typed text, into the open field.
    pub fn type_text(&mut self, t: &str) {
        if self.browse.focused {
            for c in t.chars().filter(|c| !c.is_control()) {
                if self.browse.query.chars().count() < 80 {
                    self.browse.query.push(c);
                }
            }
            self.apply_filter(true);
            return;
        }
        let Some((_, text)) = self.entry.as_mut() else { return };
        for c in t.chars().filter(|c| typeable(*c)) {
            if text.chars().count() < FIELD_MAX {
                text.push(c);
            }
        }
    }

    pub fn backspace(&mut self) {
        if self.browse.focused {
            self.browse.query.pop();
            self.apply_filter(true);
            return;
        }
        if let Some((_, text)) = self.entry.as_mut() {
            text.pop();
        }
    }

    /// Esc in a field: it goes, the window stays.
    pub fn cancel_entry(&mut self) -> Vec<Effect> {
        if self.browse.focused {
            self.browse.focused = false;
            return vec![Effect::Sound(Cue::Close), Effect::Close];
        }
        match self.entry.take() {
            Some(_) => vec![Effect::Sound(Cue::Close)],
            None => Vec::new(),
        }
    }

    /// Enter in a field: its button's command with the words.
    pub fn submit_entry(&mut self, now: f32) -> Vec<Effect> {
        if self.browse.focused {
            self.browse.focused = false;
            return Vec::new();
        }
        let Some((b, text)) = self.entry.clone() else { return Vec::new() };
        let text = text.trim().to_string();
        let Some(act) = self.tab_spec().acts.get(b).copied() else {
            self.entry = None;
            return Vec::new();
        };
        if text.is_empty() {
            self.said = Some(("Type a name first.".into(), true, now));
            return vec![Effect::Sound(Cue::Refused)];
        }
        if self.waiting() {
            self.said = Some(("The server has not answered yet.".into(), true, now));
            return vec![Effect::Sound(Cue::Refused)];
        }
        self.entry = None;
        self.waiting = Some(Request { purpose: Purpose::Action, quiet: act.quiet, stale: false, closes: self.id == MenuId::Chars && act.command.starts_with("/char "), sent: now, lines: Vec::new(), last: None, data: None });
        vec![Effect::Sound(Cue::Picked), Effect::Send(act.command.replace("{text}", &text))]
    }

    /// A line the server sent to this player only. True when the window took it.
    #[cfg(test)]
    pub fn take_line(&mut self, line: &str, now: f32) -> bool {
        self.take_reply_line(None, line, now)
    }

    pub fn take_reply_line(&mut self, rid: Option<u64>, line: &str, now: f32) -> bool {
        let Some(r) = self.waiting.as_mut() else { return false };
        if r.data.as_ref().map(|data| data.id) != rid {
            return false;
        }
        r.lines.push(line.to_string());
        r.last = Some(now);
        true
    }

    pub fn take_data(&mut self, reply: &Value) {
        let Some(request) = self.waiting.as_mut().filter(|request| !request.stale) else { return };
        let Some(data) = request.data.as_mut() else { return };
        if reply["rid"].as_u64() != Some(data.id) || reply["what"] != data.what {
            return;
        }
        let (Some(page), Some(pages), Some(items)) = (
            reply["page"].as_u64(), reply["pages"].as_u64(), reply["items"].as_array(),
        ) else { return };
        if page == 0 || page > pages || data.pages.is_some_and(|expected| expected != pages) {
            return;
        }
        data.pages = Some(pages);
        data.head = reply["head"].clone();
        data.items.insert(page, items.clone());
        if data.items.len() as u64 != pages {
            return;
        }
        let (what, head) = (data.what, data.head.clone());
        let all: Vec<Value> = std::mem::take(&mut data.items).into_values().flatten().collect();
        let parsed = match (what, self.tab_spec().parse) {
            ("prices", Parse::Prices(side)) => Some(data_prices(&head, &all, side)),
            ("recipes", _) => Some(data_recipes(&head, &all)),
            ("stash", _) => Some(data_stash(&head, &all)),
            _ => None,
        };
        if let Some(parsed) = parsed {
            self.waiting = None;
            self.apply_rows(parsed);
            return;
        }
        let rows = all.into_iter().filter_map(|item| {
            let form = item["form"].as_str()?;
            let name = item["name"].as_str()?;
            let tier = item["tier"].as_u64()?;
            let level = item["level"].as_u64()?;
            let classes = item["classes"].as_array().into_iter().flatten()
                .filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
            let strike = item["strike_factor"].as_f64();
            let bonus = item["bonus"].as_u64();
            let mut details = vec![format!("Tool tier: {tier}"), format!("Required mining level: {level}")];
            if !classes.is_empty() {
                details.push(format!("Works as: {classes}"));
            }
            if let Some(strike) = strike {
                details.push(format!("Strike factor: {strike:.2}"));
            }
            if let Some(bonus) = bonus {
                details.push(format!("Double yield: {bonus} per 1000"));
            }
            let mut row = Row {
                key: Some(form.to_owned()), text: name.to_owned(),
                right: format!("Tier {tier}"), tip: details.join(". "),
                ..Row::default()
            };
            super::item_ui::decorate_tool(&mut row);
            if row.item_icon.is_some() {
                row.item_attributes.extend(details);
            }
            Some(row)
        }).collect();
        self.waiting = None;
        self.apply_rows(Parsed { rows, status: String::new() });
    }

    /// Time passes: an answer complete, or no answer.
    pub fn tick(&mut self, now: f32) -> Vec<Effect> {
        let Some(r) = self.waiting.as_ref() else { return Vec::new() };
        let done = r.data.is_none() && r.last.is_some_and(|l| now - l >= GATHER_SECS - 1e-3);
        let late = now - r.sent >= if r.quiet.is_some() && r.lines.is_empty() { QUIET_SECS } else { TIMEOUT_SECS };
        if !done && !late {
            return Vec::new();
        }
        let r = self.waiting.take().expect("checked");
        if r.stale {
            return Vec::new();
        }
        if r.lines.is_empty() {
            if let Some(said) = r.quiet {
                self.said = Some((said.to_string(), false, now));
                let mut fx = vec![Effect::Sound(Cue::Picked)];
                fx.extend(self.refresh(now));
                return fx;
            }
            self.said = Some(("The server did not answer.".into(), true, now));
            return vec![Effect::Sound(Cue::Refused)];
        }
        let reply = r.lines.join(" | ");
        match r.purpose {
            Purpose::List => {
                let parsed = match self.tab_spec().parse {
                    Parse::Stash => parse_stash(&reply),
                    Parse::Board(part) => parse_board(&reply, part),
                    Parse::Mine => parse_mine(&reply),
                    Parse::Items | Parse::Carried => parse_items(&reply),
                    Parse::Prices(side) => parse_prices(&r.lines, side),
                    Parse::Recipes => parse_recipes(&r.lines),
                    Parse::Skills => parse_skills(&reply),
                    Parse::Chars => parse_chars(&reply),
                };
                self.apply_rows(parsed);
                Vec::new()
            }
            Purpose::Action => {
                let warn = refusal(&reply);
                self.said = Some((reply, warn, now));
                let mut fx = vec![Effect::Sound(if warn { Cue::Refused } else { Cue::Picked })];
                if r.closes && !warn {
                    // The game is already switching character: leave the answer to talk, and
                    // close, or the player is left in a window with nothing left to click.
                    fx.push(Effect::Close);
                    return fx;
                }
                fx.extend(self.refresh(now));
                fx
            }
        }
    }

    fn apply_rows(&mut self, parsed: Parsed) {
        let selected = self.identity();
        self.rows = parsed.rows;
        self.note = parsed.status;
        if self.tab_spec().parse == Parse::Prices(Trade::Sell) {
            self.mark_held();
        }
        if self.browse_labels().is_some() {
            self.browse.source = std::mem::take(&mut self.rows);
            self.rebuild_view(selected, false);
        } else {
            self.restore_selection(selected);
        }
    }

    fn identity(&self) -> Option<(Option<String>, String)> {
        self.selected_row().map(|row| (row.key.clone(), row.text.clone()))
    }

    fn restore_selection(&mut self, identity: Option<(Option<String>, String)>) {
        self.list.selected = identity.and_then(|(key, name)| self.rows.iter().position(|row| {
            match &key {
                Some(key) => row.key.as_ref() == Some(key),
                None => row.key.is_none() && row.text == name,
            }
        }));
        self.list.fit(self.rows.len(), super::kit::size::ROWS);
        if self.list.selected.is_none() && !self.rows.is_empty() {
            self.list.select(0, self.rows.len(), super::kit::size::ROWS);
        }
        self.fit_quantity();
    }

    fn browse_labels(&self) -> Option<(&'static str, &'static str, &'static str)> {
        Some(match self.id {
            MenuId::Skills => ("profession-certification", "Profession", "Level"),
            MenuId::Hub => ("profession-certification", "Entry", "Detail"),
            MenuId::Pack => ("profession-supply-counter", "Item", "Amount"),
            MenuId::Admin => ("terminal", "Entry", "Value"),
            MenuId::Craft => ("profession-work-station", "Recipe", "Craftable"),
            MenuId::Contracts => ("profession-job-board", "Order", "Terms"),
            MenuId::Merchant => ("profession-supply-counter", "Item", "Quote"),
            MenuId::Stash => ("profession-supply-counter", "Item", "Count"),
            MenuId::Chars => ("profession-certification", "Character", "Time"),
            _ => return None,
        })
    }

    fn apply_filter(&mut self, reset_scroll: bool) {
        self.rebuild_view(self.identity(), reset_scroll);
        self.confirm = None;
    }

    fn rebuild_view(&mut self, selected: Option<(Option<String>, String)>, reset_scroll: bool) {
        let query = self.browse.query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.rows = self.browse.source.iter().filter(|row| {
            if self.browse.craftable && row.dim { return false }
            if terms.is_empty() { return true }
            let text = format!("{} {} {}", row.text, row.right, row.tip).to_lowercase();
            terms.iter().all(|term| text.contains(term))
        }).cloned().collect();
        if self.browse.by_name {
            self.rows.sort_by_cached_key(|row| row.text.to_lowercase());
        }
        if reset_scroll {
            self.list.scroll = 0;
        }
        self.restore_selection(selected);
    }

    fn selected_row(&self) -> Option<&Row> {
        self.list.selected.and_then(|i| self.rows.get(i))
    }

    /// Keep the quantity selector in line with the selected row's count.
    fn fit_quantity(&mut self) {
        let counted = self.tab_spec().counted;
        let max = self.selected_row().and_then(count_of);
        self.quantity = match (counted, max) {
            (true, Some(max)) if max > 0 => {
                let v = self.quantity.map_or(1, |q| q.value).clamp(1, max);
                Some(Quantity { value: v, min: 1, max })
            }
            _ => None,
        };
    }

    /// The window as the kit draws it.
    pub fn window(&self, now: f32) -> Window {
        let s = spec(self.id);
        let tab = self.tab_spec();
        let has_row = self.selected_row().is_some_and(|r| r.key.is_some());
        let buttons = tab
            .acts
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let confirming = self.confirm.as_ref().is_some_and(|(b, _, at)| *b == i && now - at < CONFIRM_SECS);
                let label = if confirming { format!("Confirm {}", a.label.to_lowercase()) } else { a.label.to_string() };
                Button { label, enabled: !self.waiting() && (!a.needs_row || has_row), warn: a.warn }
            })
            .chain(std::iter::once(Button::new("Refresh", !self.waiting())))
            .collect();
        Window {
            title: s.title.to_string(),
            tabs: s.tabs.iter().map(|t| t.name.to_string()).collect(),
            tab: self.tab,
            rows: self.rows.clone(),
            empty: if self.waiting() { "Asking the server...".into() }
                else if !self.browse.source.is_empty() { "No matching entries.".into() }
                else { tab.empty.to_string() },
            list: self.list,
            buttons,
            quantity: self.quantity,
            status: self.status(now).0,
            status_warn: self.status(now).1,
            busy: self.waiting.as_ref().filter(|r| !r.stale).map(|r| ((now - r.sent) / TIMEOUT_SECS).clamp(0.0, 1.0)),
            hover: self.hover,
            at: self.at,
            field: self.entry.as_ref().map(|(b, text)| {
                let hint = match tab.acts.get(*b).map(|a| a.does) {
                    Some(Does::Text(h)) => h,
                    _ => "",
                };
                Field { hint: hint.to_string(), text: text.clone() }
            }),
            workspace: self.browse_labels().map(|(artwork, column, value_column)| Workspace {
                artwork, column, value_column, query: self.browse.query.clone(),
                searching: self.browse.focused, by_name: self.browse.by_name,
                available: (self.id == MenuId::Craft).then_some(self.browse.craftable),
                total: self.browse.source.len(),
            }),
        }
    }

    /// The status line now: the last thing said, while it is fresh, else the list's line.
    pub fn status(&self, now: f32) -> (String, bool) {
        match &self.said {
            Some((s, w, at)) if now - at < SAID_SECS => (s.clone(), *w),
            _ => (self.note.clone(), false),
        }
    }

    /// The pointer clicked `hit` (`share`: where on the scroll track); `big` steps quantities
    /// by ten (shift held).
    pub fn click(&mut self, hit: Hit, share: u16, big: bool, now: f32) -> Vec<Effect> {
        use super::kit::size::ROWS;
        if hit != Hit::Search {
            self.browse.focused = false;
        }
        let len = self.rows.len();
        match hit {
            Hit::Close => vec![Effect::Sound(Cue::Close), Effect::Close],
            Hit::Tab(i) if i != self.tab && i < spec(self.id).tabs.len() => {
                self.tab = i;
                self.rows.clear();
                self.list = ListState::default();
                self.note.clear();
                self.said = None;
                self.confirm = None;
                self.quantity = None;
                self.entry = None;
                self.browse = Browse::default();
                if let Some(r) = self.waiting.as_mut().filter(|r| r.purpose == Purpose::List) {
                    r.stale = true;
                }
                let mut fx = vec![Effect::Sound(Cue::Switch)];
                fx.extend(self.refresh(now));
                fx
            }
            Hit::Row(i) if i < len => {
                if self.list.selected == Some(i) {
                    return Vec::new();
                }
                self.list.select(i, len, ROWS);
                self.confirm = None;
                self.fit_quantity();
                vec![Effect::Sound(Cue::Focus)]
            }
            Hit::Search if self.browse_labels().is_some() => {
                self.entry = None;
                self.browse.focused = true;
                vec![Effect::Sound(Cue::Focus)]
            }
            Hit::ClearSearch if self.browse_labels().is_some() => {
                self.browse.query.clear();
                self.apply_filter(true);
                Vec::new()
            }
            Hit::Sort if self.browse_labels().is_some() => {
                self.browse.by_name = !self.browse.by_name;
                self.apply_filter(true);
                Vec::new()
            }
            Hit::Availability if self.id == MenuId::Craft => {
                self.browse.craftable = !self.browse.craftable;
                self.apply_filter(true);
                Vec::new()
            }
            Hit::ScrollUp => {
                self.list.scroll_by(-1, len, ROWS);
                Vec::new()
            }
            Hit::ScrollDown => {
                self.list.scroll_by(1, len, ROWS);
                Vec::new()
            }
            Hit::ScrollTrack(_) => {
                self.list.scroll_to(share, len, ROWS);
                Vec::new()
            }
            Hit::Less | Hit::More => {
                let by = if big { 10 } else { 1 } * if hit == Hit::Less { -1 } else { 1 };
                match self.quantity.as_mut() {
                    Some(q) => {
                        let was = q.value;
                        q.step(by);
                        if q.value != was {
                            vec![Effect::Sound(Cue::Focus)]
                        } else {
                            Vec::new()
                        }
                    }
                    None => Vec::new(),
                }
            }
            Hit::Button(b) => self.button(b, now),
            _ => Vec::new(),
        }
    }

    /// Say why nothing happened, and sound the refusal.
    fn refuse(&mut self, why: &str, now: f32) -> Vec<Effect> {
        self.said = Some((why.to_string(), true, now));
        vec![Effect::Sound(Cue::Refused)]
    }

    fn button(&mut self, b: usize, now: f32) -> Vec<Effect> {
        // A control drawn dim does nothing, so the picture and the click always agree. A
        // list on its way or no selected row are the two reasons a button is dim, and the
        // status line says which.
        if self.window(now).buttons.get(b).is_some_and(|button| !button.enabled) {
            let why = if self.waiting() { "The server has not answered yet." } else { "Select a row first." };
            return self.refuse(why, now);
        }
        // A name in progress belongs to the player: its own button sends it (a second click
        // on Create makes the character), and another button leaves it for Enter or Esc.
        if let Some(open_for) = self.entry.as_ref().map(|(open_for, _)| *open_for) {
            return if open_for == b { self.submit_entry(now) } else { self.refuse("Enter sends the name; Esc puts it away.", now) };
        }
        match self.tab_spec().acts.get(b).copied() {
            Some(Act { does: Does::Text(_), .. }) => {
                self.confirm = None;
                self.entry = Some((b, String::new()));
                return vec![Effect::Sound(Cue::Focus)];
            }
            Some(a @ Act { does: Does::Console, .. }) => {
                // A console line that names the selected row (`player.equipitem {key}`) works
                // in place and keeps the window; one that does not (the game's own face menu)
                // closes it.
                let key = self.selected_row().and_then(|r| r.key.clone()).unwrap_or_default();
                let mut fx = vec![Effect::Sound(Cue::Picked), Effect::Console(command(&a, &key, 1))];
                if a.needs_row {
                    self.note = format!("{} {key}.", a.label);
                    fx.extend(self.refresh(now));
                } else {
                    fx.push(Effect::Close);
                }
                return fx;
            }
            _ => {}
        }
        let acts = self.tab_spec().acts;
        if b == acts.len() {
            self.confirm = None;
            return self.refresh(now);
        }
        let Some(act) = acts.get(b).copied() else { return Vec::new() };
        let key = self.selected_row().and_then(|r| r.key.clone());
        let Some(key) = key.or_else(|| (!act.needs_row).then(String::new)) else {
            return vec![Effect::Sound(Cue::Refused)];
        };
        if act.warn {
            let confirmed = self.confirm.as_ref().is_some_and(|(cb, ck, at)| *cb == b && *ck == key && now - at < CONFIRM_SECS);
            if !confirmed {
                self.confirm = Some((b, key, now));
                self.said = Some((format!("Click {} again to confirm. This cannot be undone.", act.label.to_lowercase()), true, now));
                return vec![Effect::Sound(Cue::Focus)];
            }
        }
        self.confirm = None;
        let n = self.quantity.map_or(1, |q| q.value);
        // Play switches the character in the game itself: its answer is the window's last word.
        let closes = self.id == MenuId::Chars && act.command.starts_with("/char ");
        self.waiting = Some(Request { purpose: Purpose::Action, quiet: act.quiet, stale: false, closes, sent: now, lines: Vec::new(), last: None, data: None });
        vec![Effect::Sound(Cue::Picked), Effect::Send(command(&act, &key, n))]
    }

    /// The keys: up/down move the selection, Enter does the first button, the wheel scrolls.
    pub fn key_move(&mut self, by: i64) -> Vec<Effect> {
        let was = self.list.selected;
        self.list.move_by(by, self.rows.len(), super::kit::size::ROWS);
        if self.list.selected != was {
            self.confirm = None;
            self.fit_quantity();
            vec![Effect::Sound(Cue::Focus)]
        } else {
            Vec::new()
        }
    }

    pub fn wheel(&mut self, by: i64, over_quantity: bool) -> Vec<Effect> {
        if over_quantity {
            if let Some(q) = self.quantity.as_mut() {
                q.step(-by);
            }
            return Vec::new();
        }
        self.list.scroll_by(by, self.rows.len(), super::kit::size::ROWS);
        Vec::new()
    }
}

/// Whether the server's answer refuses (it says what went wrong rather than what happened).
pub fn refusal(reply: &str) -> bool {
    let l = reply.to_ascii_lowercase();
    ["no ", "not ", "cannot", "can't", "you need", "nothing was", "unknown", "full", "only ", "use /", "there is no"].iter().any(|w| l.starts_with(w) || l.contains(&format!(". {w}")))
        || l.contains("do not hold")
        || l.contains("the most")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certifications_parse_into_keyed_rows_and_a_status() {
        let p = parse_items("Mining Guild [mining] (no master tier yet, Journeyman at level 40) | Smithing [smithing] (Journeyman, Master at level 70) | 1 of 3 free");
        assert_eq!(p.rows.len(), 2);
        assert_eq!(p.rows[0].key.as_deref(), Some("mining"));
        assert_eq!(p.rows[0].text, "Mining Guild");
        assert_eq!(p.rows[0].right, "Lv 40");
        assert!(p.rows[0].tip.contains("Journeyman at level 40"));
        assert_eq!(p.status, "1 of 3 free");
        let all = parse_items("Mining Guild [mining]: Mining 20+; tiers Journeyman 40, Master 70");
        assert_eq!(all.rows.len(), 1, "one keyed item is a row");
        assert_eq!(all.rows[0].text, "Mining Guild");
        assert_eq!(all.rows[0].tip, "Mining Guild: Mining 20+; tiers Journeyman 40, Master 70");
    }

    #[test]
    fn keyless_answers_are_rows_when_many_and_a_status_when_one() {
        let none = parse_items("No certifications held (3 free). /certs all lists them; /certs take <key>.");
        assert!(none.rows.is_empty());
        assert!(none.status.starts_with("No certifications"));
        let tools = parse_items("Steel Pickaxe (tier 2, works as Pickaxe; 15% fewer strikes, 50‰ double yield; level 20) | Shovel (tier 1, works as Shovel; 0% fewer strikes, 0‰ double yield; level 1)");
        assert_eq!(tools.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Steel Pickaxe", "Shovel"]);
        assert_eq!(tools.rows[0].right, "Tier 2");
        assert!(tools.rows[0].key.is_none());
        assert!(parse_items("").rows.is_empty());
    }

    #[test]
    fn a_stash_parses_its_items_and_counts() {
        let p = parse_stash("Quarry locker (2/20 slots): 5 Iron Ore, 12 Scrap Metal.");
        assert_eq!(p.status, "Quarry locker (2/20 slots)");
        assert_eq!(p.rows.len(), 2);
        assert_eq!((p.rows[0].key.as_deref(), p.rows[0].text.as_str(), count_of(&p.rows[0])), (Some("Iron Ore"), "Iron Ore", Some(5)));
        assert_eq!(count_of(&p.rows[1]), Some(12));
        let empty = parse_stash("Quarry locker: empty (20 slots). /stash put <item> [n|all]");
        assert!(empty.rows.is_empty());
        assert!(empty.status.contains("empty"));
        let refused = parse_stash("There is no stash within reach.");
        assert!(refused.rows.is_empty() && refused.status.starts_with("There is no"));
    }

    #[test]
    fn keys_in_brackets_must_be_single_words() {
        assert_eq!(take_key("Pick [tier 2] x"), (None, "Pick [tier 2] x".into()));
        assert_eq!(take_key("A [a] b [b]"), (Some("b".into()), "A [a] b".into()));
    }

    #[test]
    fn carried_rows_sort_by_name_and_key_by_form() {
        let rows = carried_rows(&[(0x15, 3, "zinc".into()), (0xF, 120, "Bottle caps".into()), (0x20, 0, "gone".into())]);
        assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Bottle caps", "zinc"]);
        assert_eq!(rows[0].key.as_deref(), Some("0000000F"));
        assert_eq!(count_of(&rows[0]), Some(120));
    }

    fn answer(o: &mut Open, line: &str, now: f32) -> Vec<Effect> {
        assert!(o.take_line(line, now));
        o.tick(now + GATHER_SECS)
    }

    #[test]
    fn a_window_lists_acts_and_lists_again() {
        let (mut o, fx) = Open::new(MenuId::Certs, 0.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Open), Effect::Send("/certs".into())]);
        assert!(o.window(0.1).rows.is_empty());
        assert_eq!(o.window(0.1).empty, "Asking the server...");
        assert!(o.tick(0.2).is_empty(), "still waiting");
        answer(&mut o, "Mining Guild [mining] (no master tier yet) | 2 of 3 free", 0.3);
        assert_eq!(o.rows.len(), 1);
        assert_eq!(o.list.selected, Some(0), "the first row is selected");
        // Give up asks for a second click.
        let fx = o.click(Hit::Button(0), 0, false, 1.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Focus)]);
        assert!(o.status(1.0).0.contains("again"));
        assert_eq!(o.window(1.0).buttons[0].label, "Confirm give up");
        let fx = o.click(Hit::Button(0), 0, false, 2.0);
        assert!(fx.contains(&Effect::Send("/certs drop mining".into())));
        assert!(!o.window(2.0).buttons[0].enabled, "buttons wait for the answer");
        let fx = answer(&mut o, "You gave up Mining Guild. Your levels are kept.", 2.1);
        assert!(fx.contains(&Effect::Send("/certs".into())), "the list is asked for again");
        answer(&mut o, "No certifications held (3 free). /certs all lists them; /certs take <key>.", 2.6);
        assert!(o.rows.is_empty());
        assert_eq!(o.status(3.0), ("You gave up Mining Guild. Your levels are kept.".to_string(), false), "the answer stays a while");
        assert!(o.status(2.1 + SAID_SECS + 0.5).0.starts_with("No certifications"), "then the list's own line comes back");
    }

    #[test]
    fn a_late_confirm_asks_again() {
        let (mut o, _) = Open::new(MenuId::Certs, 0.0);
        answer(&mut o, "Mining Guild [mining] (no master tier yet) | 2 of 3 free", 0.1);
        o.click(Hit::Button(0), 0, false, 1.0);
        let fx = o.click(Hit::Button(0), 0, false, 1.0 + CONFIRM_SECS + 0.1);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Send(_))));
    }

    #[test]
    fn tabs_switch_and_ask_for_their_list() {
        let (mut o, _) = Open::new(MenuId::Certs, 0.0);
        answer(&mut o, "A [a] (x) | 3 of 3 free", 0.1);
        let fx = o.click(Hit::Tab(1), 0, false, 1.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Switch), Effect::Send("/certs all".into())]);
        assert!(o.rows.is_empty());
        answer(&mut o, "Mining Guild [mining]: Mining 20+; tiers Journeyman 40", 1.1);
        let fx = o.click(Hit::Button(0), 0, false, 2.0);
        assert!(fx.contains(&Effect::Send("/certs take mining".into())), "Take needs no confirmation");
    }

    #[test]
    fn stash_quantities_follow_the_selected_row() {
        let (mut o, fx) = Open::new(MenuId::Stash, 0.0);
        assert!(fx.contains(&Effect::Send("/stash".into())));
        answer(&mut o, "Locker (2/20 slots): 5 Iron Ore, 12 Scrap Metal", 0.1);
        assert_eq!(o.quantity, Some(Quantity { value: 1, min: 1, max: 5 }));
        o.click(Hit::More, 0, true, 0.5);
        assert_eq!(o.quantity.unwrap().value, 5, "shift steps ten, kept to the count");
        o.click(Hit::Row(1), 0, false, 0.6);
        assert_eq!(o.quantity, Some(Quantity { value: 5, min: 1, max: 12 }));
        let fx = o.click(Hit::Button(0), 0, false, 0.7);
        assert!(fx.contains(&Effect::Send("/stash take Scrap Metal 5".into())));
        answer(&mut o, "You take 5 Scrap Metal.", 0.8);
        // The carried tab lists the game's own inventory, with no command.
        let fx = o.click(Hit::Tab(1), 0, false, 2.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Switch)]);
        o.set_carried(vec![(0x0001_2345, 7, "Iron Ore".into())]);
        assert_eq!(o.rows.len(), 1);
        o.list.select(0, 1, 10);
        o.fit_quantity();
        let fx = o.click(Hit::Button(1), 0, false, 2.1);
        assert!(fx.contains(&Effect::Send("/stash put 00012345 all".into())), "a list still on its way for the stored tab holds nothing up");
    }

    #[test]
    fn no_answer_is_said_and_refusals_are_warnings() {
        let (mut o, _) = Open::new(MenuId::Tools, 0.0);
        let fx = o.tick(TIMEOUT_SECS + 0.1);
        assert_eq!(fx, vec![Effect::Sound(Cue::Refused)]);
        let (s, warn) = o.status(TIMEOUT_SECS + 0.2);
        assert!(warn && s.contains("did not answer"));
        assert!(!o.take_line("late", 6.0), "a late line is chat again");
        assert!(refusal("You hold 3 certifications, the most. Give one up first (/certs drop <key>)."));
        assert!(refusal("Nothing was taken: it holds only 2."));
        assert!(refusal("There is no \"ore\" in it."));
        assert!(!refusal("You take 5 Scrap Metal."));
        assert!(!refusal("You gave up Mining Guild. Your levels are kept."));
    }

    #[test]
    fn tools_wait_for_all_matching_pages_and_use_canonical_forms() {
        let (mut open, effects) = Open::new(MenuId::Tools, 0.0);
        let rid = effects.iter().find_map(|e| match e {
            Effect::Request(line, rid) if line == "/tools" => Some(*rid),
            _ => None,
        }).unwrap();
        let page = |id, page, item| serde_json::json!({
            "rid": id, "what": "tools", "page": page, "pages": 2, "items": [item]
        });
        let steel = serde_json::json!({
            "form": "0A000A01", "name": "Steel Pickaxe", "tier": 3, "level": 40,
            "classes": ["pickaxe"], "strike_factor": 0.7, "bonus": 60
        });
        let shovel = serde_json::json!({
            "form": "0011E46F", "name": "Shovel", "tier": 1, "level": 1, "classes": ["shovel"]
        });
        open.take_data(&page(rid + 1, 1, shovel.clone()));
        open.take_data(&page(rid, 2, steel));
        assert!(open.rows.is_empty() && open.waiting());
        assert!(!open.take_line("unrelated notice", 0.2));
        open.take_data(&page(rid, 1, shovel));
        assert!(!open.waiting());
        assert_eq!(open.rows[0].item_icon, None);
        assert_eq!(open.rows[1].item_icon, Some("steel_pickaxe"));
        assert!(open.rows[1].item_attributes.contains(&"Double yield: 60 per 1000".to_string()));
    }

    #[test]
    fn recipes_prices_and_stash_read_their_data_replies() {
        let (mut open, fx) = Open::structured(MenuId::Craft, 0.0);
        let rid = fx.iter().find_map(|e| match e { Effect::Request(l, r) if l == "/recipes" => Some(*r), _ => None }).unwrap();
        let recipe = serde_json::json!({
            "rid": rid, "what": "recipes", "page": 1, "pages": 1,
            "head": { "station": "smelter", "name": "Smelter" },
            "items": [{ "recipe": "smelt_iron", "name": "Smelt Iron Ingot", "skill": "smelting", "level": 1, "xp": 4, "seconds": 3.0,
                "locked": false, "skill_ok": true, "can_make": 2,
                "inputs": [{ "form": "00031944", "name": "Scrap Metal", "count": 2, "have": 4, "rarity": "common" }],
                "outputs": [{ "form": "0A000880", "name": "Iron Ingot", "count": 1, "rarity": "uncommon", "desc": "A smelted bar." }] }]
        });
        open.take_data(&recipe);
        assert!(!open.waiting());
        assert_eq!(open.rows[0].key.as_deref(), Some("smelt_iron"));
        assert_eq!(open.rows[0].right, "x2");
        assert_eq!(open.rows[0].rarity, Some(ItemRarity::Uncommon));
        assert_eq!(open.rows[0].description.as_deref(), Some("A smelted bar."));
        assert!(open.rows[0].item_attributes[0].contains("have 4"));

        let wares = [serde_json::json!({ "form": "00031944", "name": "Scrap Metal", "value": 8, "buys": true, "sells": false, "pays": 7, "asks": 9, "stock": 0, "rarity": "common", "category": "metal" }),
            serde_json::json!({ "form": "00015169", "name": "Stimpak", "value": 75, "buys": false, "sells": true, "pays": 50, "asks": 90, "stock": 3, "rarity": "uncommon" })];
        let head = serde_json::json!({ "name": "Goodsprings General", "till": 120 });
        let sell = data_prices(&head, &wares, Trade::Sell);
        assert_eq!(sell.rows.len(), 1);
        assert_eq!(sell.rows[0].right, "7c");
        assert_eq!(sell.rows[0].rarity, Some(ItemRarity::Common));
        assert_eq!(sell.status, "Goodsprings General (till 120 caps)");
        let buy = data_prices(&head, &wares, Trade::Buy);
        assert_eq!(buy.rows[0].text, "Stimpak");
        assert_eq!(buy.rows[0].right, "90c  x3");

        let stash = data_stash(&serde_json::json!({ "label": "Footlocker", "slots": 8 }), &[serde_json::json!({ "form": "00031944", "name": "Scrap Metal", "count": 5, "rarity": "common" })]);
        assert_eq!(stash.status, "Footlocker (1/8 slots)");
        assert_eq!(stash.rows[0].right, "x5");
    }

    #[test]
    fn craft_search_sort_and_filter_keep_the_command_key() {
        let (mut open, _) = Open::new(MenuId::Craft, 0.0);
        open.cancel();
        open.apply_rows(parse_recipes(&[
            "smelt_copper: Copper Ingot | 3 Copper Ore | Smelting 20, 6 s, 2 XP | you can make 2".into(),
            "smelt_brass: Brass Ingot | 2 Copper Ore, 2 Zinc Ore | Smelting 30, 7 s, 5 XP | requires level 30".into(),
            "smelt_iron: Iron Ingot | 3 Scrap Metal | Smelting 1, 4 s, 1 XP | you can make 5".into(),
        ]));
        open.click(Hit::Search, 0, false, 0.1);
        open.type_text("copper ore");
        assert_eq!(open.rows.len(), 2);
        open.click(Hit::Sort, 0, false, 0.2);
        assert_eq!(open.rows[0].text, "Brass Ingot");
        open.click(Hit::Availability, 0, false, 0.3);
        assert_eq!(open.rows.len(), 1);
        assert_eq!(open.selected_row().unwrap().key.as_deref(), Some("smelt_copper"));
        assert_eq!(open.window(0.3).workspace.unwrap().total, 3);
        assert!(open.click(Hit::Button(0), 0, false, 0.4)
            .contains(&Effect::Send("/craft smelt_copper 1".into())));
    }

    #[test]
    fn every_window_has_a_title_and_its_tabs_a_list() {
        for id in MenuId::ALL {
            let s = spec(id);
            assert!(!s.title.is_empty());
            assert_eq!(MenuId::from_key(id.key()), Some(id));
            for t in s.tabs {
                assert_eq!(t.list.is_empty(), t.parse == Parse::Carried, "{} {}", s.title, t.name);
                for a in t.acts {
                    assert_eq!(a.command.starts_with('/'), a.does != Does::Console, "{} {}", s.title, a.label);
                    assert_eq!(a.command.contains("{text}"), matches!(a.does, Does::Text(_)), "{} {}", s.title, a.label);
                    if a.command.contains("{n}") {
                        assert!(t.counted, "{} {}", s.title, a.label);
                    }
                    if t.counted && a.needs_row && a.does == Does::Send {
                        assert!(a.command.contains("{n}") || a.command.ends_with("all"), "{} {}", s.title, a.label);
                    }
                }
            }
        }
    }

    const BOARD: &str = "Goodsprings job board. Treasury 1200 caps; your standing 3. | Job lead: Lead for the gunsmith — 5 a lot, 18 caps + 40 Smelting XP, standing 2. /job lead [lots] | Contract #4: Ada Reyes wants 7 Lead at 5 caps each, 2d left. /contract fill 4 [n] | Offer #9: Ben Cole sells 3 Scrap Metal at 4 caps each, 1d left. /offer buy 9 [n] | Goodsprings takes residents with standing 5: 20 caps a day, 10% more job pay, 5% off fees. /reside";

    #[test]
    fn a_board_splits_into_jobs_contracts_and_offers() {
        let jobs = parse_board(BOARD, BoardPart::Jobs);
        assert_eq!(jobs.rows.len(), 1);
        assert_eq!(jobs.rows[0].key.as_deref(), Some("lead"));
        assert_eq!(jobs.rows[0].text, "Lead for the gunsmith");
        assert_eq!(jobs.rows[0].right, "18 caps");
        assert!(jobs.status.starts_with("Goodsprings job board. Treasury 1200 caps"));
        assert!(jobs.status.contains("takes residents"));
        let c = parse_board(BOARD, BoardPart::Contracts);
        assert_eq!(c.rows.len(), 1);
        assert_eq!(c.rows[0].key.as_deref(), Some("4"));
        assert_eq!(c.rows[0].text, "Lead, 5c each (Ada Reyes)");
        assert_eq!(count_of(&c.rows[0]), Some(7));
        assert!(c.status.is_empty());
        let o = parse_board(BOARD, BoardPart::Offers);
        assert_eq!(o.rows[0].key.as_deref(), Some("9"));
        assert_eq!(o.rows[0].text, "Scrap Metal, 4c each (Ben Cole)");
        assert_eq!(count_of(&o.rows[0]), Some(3));
    }

    #[test]
    fn an_empty_board_says_so_on_each_tab() {
        let reply = "Goodsprings job board. Treasury 0 caps; your standing 0. | No contracts posted. /contract post <item> <count> <price each> [days] [@First Last] | Nothing offered for sale. /offer post <item> <count> <price each> [days]";
        assert_eq!(parse_board(reply, BoardPart::Contracts).status, "No contracts posted");
        assert_eq!(parse_board(reply, BoardPart::Offers).status, "Nothing offered for sale");
        assert!(parse_board(reply, BoardPart::Jobs).rows.is_empty());
    }

    #[test]
    fn my_contracts_are_rows_by_number() {
        let p = parse_mine("#4 at goodsprings: 7 of Lead wanted at 5 caps (0 delivered, 35 caps held, 2d left) | #6 at goodsprings: Ada Reyes hires you for 2 Lead at 9 caps each (1d left)");
        assert_eq!(p.rows.len(), 2);
        assert_eq!(p.rows[0].key.as_deref(), Some("4"));
        assert_eq!(p.rows[0].right, "goodsprings");
        assert!(parse_mine("You have no contracts.").rows.is_empty());
    }

    #[test]
    fn filling_a_contract_sends_its_number_and_count() {
        let (mut o, _) = Open::new(MenuId::Contracts, 0.0);
        o.click(Hit::Tab(1), 0, false, 0.0);
        assert!(o.take_line(BOARD, 0.1));
        o.tick(1.0);
        assert_eq!(o.rows.len(), 1);
        o.list.select(0, 1, 10);
        o.fit_quantity();
        let fx = o.click(Hit::More, 0, false, 1.1);
        assert!(fx.is_empty() || fx.iter().all(|e| matches!(e, Effect::Sound(_))));
        let fx = o.click(Hit::Button(0), 0, false, 1.2);
        assert!(fx.contains(&Effect::Send("/contract fill 4 2".into())), "{fx:?}");
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_merchant_splits_into_what_it_sells_and_what_it_buys() {
        let l = lines(&["Goodsprings General Store (till 840 caps): /buy <item> [n] | /sell <item> [n|all]", "Iron Ore: pays 3, sells for 6 (40 in stock)", "Scrap Metal: pays 2", "Stimpak: sells for 75 (0 in stock)"]);
        let buy = parse_prices(&l, Trade::Buy);
        assert_eq!(buy.status, "Goodsprings General Store (till 840 caps)");
        assert_eq!(buy.rows.iter().map(|r| (r.text.as_str(), r.right.as_str(), r.dim)).collect::<Vec<_>>(), [("Iron Ore", "6c  x40", false), ("Stimpak", "75c  x0", true)]);
        assert_eq!(count_of(&buy.rows[0]), Some(40));
        let sell = parse_prices(&l, Trade::Sell);
        assert_eq!(sell.rows.iter().map(|r| (r.text.as_str(), r.right.as_str())).collect::<Vec<_>>(), [("Iron Ore", "3c"), ("Scrap Metal", "2c")]);
        assert_eq!(parse_prices(&lines(&["No merchant within reach."]), Trade::Buy).status, "No merchant within reach.");
    }

    #[test]
    fn selling_counts_what_is_carried_by_name() {
        let (mut o, _) = Open::new(MenuId::Merchant, 0.0);
        o.click(Hit::Tab(1), 0, false, 0.1);
        assert!(o.needs_carried());
        assert!(o.take_line("Store (till 10 caps): /buy <item> [n] | /sell <item> [n|all]", 0.2));
        assert!(o.take_line("Iron Ore: pays 3, sells for 6 (40 in stock)", 0.25));
        assert!(o.take_line("Lead: pays 2", 0.25));
        o.tick(0.25 + GATHER_SECS);
        o.set_carried(vec![(0x0A00_0001, 7, "Iron Ore".into())]);
        assert_eq!(o.rows[0].right, "3c  x7");
        assert!(o.rows[1].dim, "not carried");
        assert_eq!(o.quantity, Some(Quantity { value: 1, min: 1, max: 7 }));
        let fx = o.click(Hit::Button(1), 0, false, 1.0);
        assert!(fx.contains(&Effect::Send("/sell Iron Ore all".into())));
    }

    #[test]
    fn recipes_are_rows_with_what_can_be_made() {
        let l = lines(&[
            "Smelter makes (3): /craft <recipe> [n]",
            "smelt_iron: Iron Ingot | 2 Iron Ore -> 1 Iron Ingot | Smelting 1, 4 s, 3 XP | you can make 5",
            "smelt_steel: Steel Ingot | 2 Iron Ingot -> 1 Steel Ingot | Smelting 20, 6 s, 9 XP | needs Smelting 20",
            "smelt_gold: Gold Bar | 3 Gold Nugget -> 1 Gold Bar | Smelting 70, 9 s, 40 XP | master recipe, needs smelting_master",
        ]);
        let p = parse_recipes(&l);
        assert_eq!(p.status, "Smelter: 3 recipes");
        assert_eq!(p.rows.iter().map(|r| (r.key.as_deref().unwrap(), r.text.as_str(), r.right.as_str(), r.dim)).collect::<Vec<_>>(), [("smelt_iron", "Iron Ingot", "x5", false), ("smelt_steel", "Steel Ingot", "Lv 20", true), ("smelt_gold", "Gold Bar", "Master", true)]);
        assert!(p.rows[0].tip.contains("2 Iron Ore -> 1 Iron Ingot"));
        assert_eq!(parse_recipes(&lines(&["No work station within reach."])).status, "No work station within reach.");
    }

    #[test]
    fn a_single_craft_answered_only_by_progress_is_done() {
        let (mut o, fx) = Open::new(MenuId::Craft, 0.0);
        assert!(fx.contains(&Effect::Send("/recipes".into())));
        assert!(o.take_line("Smelter makes (1): /craft <recipe> [n]", 0.1));
        assert!(o.take_line("smelt_iron: Iron Ingot | 2 Iron Ore -> 1 Iron Ingot | Smelting 1, 4 s, 3 XP | you can make 5", 0.1));
        o.tick(0.1 + GATHER_SECS);
        let fx = o.click(Hit::Button(0), 0, false, 1.0);
        assert!(fx.contains(&Effect::Send("/craft smelt_iron 1".into())));
        assert!(o.tick(1.0 + QUIET_SECS - 0.1).is_empty(), "still waiting for words");
        let fx = o.tick(1.0 + QUIET_SECS + 0.01);
        assert!(fx.contains(&Effect::Send("/recipes".into())), "the list again");
        assert_eq!(o.status(1.0 + QUIET_SECS + 0.02).1, false, "not a refusal");
        answer(&mut o, "smelt_iron: Iron Ingot | 2 Iron Ore -> 1 Iron Ingot | Smelting 1, 4 s, 3 XP | you can make 4", 3.0);
        let fx = o.click(Hit::Button(1), 0, false, 5.0);
        assert!(fx.contains(&Effect::Send("/craft stop".into())), "{fx:?}");
    }

    #[test]
    fn professions_show_level_and_rank_and_a_bar_when_the_server_gives_the_level_start() {
        let p = parse_skills("Mining 12 (Apprentice, 1234 XP, next at 1500) | Smelting 3 (Novice, 200 XP, level at 150, next at 250)");
        assert_eq!(p.rows.iter().map(|r| (r.text.as_str(), r.right.as_str())).collect::<Vec<_>>(), [("Mining, Apprentice", "Lv 12"), ("Smelting, Novice", "Lv 3")]);
        assert_eq!(p.rows[0].progress, None);
        assert_eq!(p.rows[1].progress, Some(0.5));
        let none = parse_skills("No profession trained yet. Find work: mine the deposits near town.");
        assert!(none.rows.is_empty() && none.status.starts_with("No profession"));
    }

    #[test]
    fn characters_list_the_one_played_and_a_new_one_takes_a_name() {
        let p = parse_chars("1* Ada Lane (3 h) | 2 Bo Mack (0 h) | 2 of 5 | /char <n> to switch, /newchar First Last");
        assert_eq!(p.rows.iter().map(|r| (r.key.as_deref().unwrap(), r.text.as_str(), r.right.as_str())).collect::<Vec<_>>(), [("1", "Ada Lane", "Playing"), ("2", "Bo Mack", "3 h".replace('3', "0").as_str())]);
        assert_eq!(p.status, "2 of 5");
        let (mut o, fx) = Open::new(MenuId::Chars, 0.0);
        assert!(fx.contains(&Effect::Send("/chars".into())));
        answer(&mut o, "1* Ada Lane (3 h) | 2 Bo Mack (0 h) | 2 of 5 | /char <n> to switch, /newchar First Last", 0.1);
        o.click(Hit::Row(1), 0, false, 0.5);
        let fx = o.click(Hit::Button(0), 0, false, 0.6);
        assert!(fx.contains(&Effect::Send("/char 2".into())));
        // The game switches character: the window closes on the answer instead of leaving
        // the player in a list of characters they are no longer picking from.
        let fx = answer(&mut o, "You are now Bo Mack.", 0.7);
        assert!(fx.contains(&Effect::Close), "Play closes the Characters window: {fx:?}");
        // Create: a field, typing, Enter.
        let fx = o.click(Hit::Button(1), 0, false, 2.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Focus)]);
        assert!(o.typing());
        assert_eq!(o.window(2.0).field.unwrap().hint, "Name (First Last)");
        o.type_text("Cass {x} Vale");
        o.backspace();
        o.type_text("e");
        assert_eq!(o.entry.as_ref().unwrap().1, "Cass x Vale");
        let fx = o.submit_entry(2.5);
        assert!(fx.contains(&Effect::Send("/newchar Cass x Vale".into())));
        assert!(!o.typing());
        // Esc in a field puts it away and keeps the window.
        answer(&mut o, "Cass x Vale is character 3. /char 3 to play them.", 2.6);
        answer(&mut o, "1 Ada Lane (3 h) | 2* Bo Mack (0 h) | 3 Cass x Vale (0 h) | 3 of 5", 3.0);
        o.click(Hit::Button(1), 0, false, 4.0);
        assert_eq!(o.cancel_entry(), vec![Effect::Sound(Cue::Close)]);
        assert!(!o.typing());
        // Look: the game's own creator, the window closes.
        let fx = o.click(Hit::Button(2), 0, false, 5.0);
        assert_eq!(fx, vec![Effect::Sound(Cue::Picked), Effect::Console("ShowRaceMenu".into()), Effect::Close]);
    }

    #[test]
    fn a_refused_play_keeps_the_window_open() {
        let (mut o, _) = Open::new(MenuId::Chars, 0.0);
        answer(&mut o, "1* Ada Lane (3 h) | 1 of 3", 0.1);
        o.click(Hit::Row(0), 0, false, 0.2);
        o.click(Hit::Button(0), 0, false, 0.3);
        let fx = answer(&mut o, "No such character.", 0.4);
        assert!(!fx.contains(&Effect::Close), "a refusal stays on the window's status line");
    }

    #[test]
    fn a_long_status_line_wraps_instead_of_being_cut() {
        let (o, _) = Open::new(MenuId::Chars, 0.0);
        let mut w = o.window(0.0);
        w.status = "Rae Vega is character 2. /char 2 to play them.".into();
        let m = super::super::kit::Mono::default();
        let laid = super::super::kit::layout(&w, &m, (1600.0, 900.0));
        let said: String = laid.pieces.iter().filter_map(|p| match p {
            super::super::kit::Piece::Text { text, .. } => Some(text.as_str()),
            _ => None,
        }).collect::<Vec<_>>().join(" ");
        assert!(said.contains("play them."), "the whole answer is on screen: {said:?}");
    }

    #[test]
    fn a_field_takes_no_more_than_a_name() {
        let (mut o, _) = Open::new(MenuId::Chars, 0.0);
        answer(&mut o, "1* Ada Lane (3 h) | 1 of 5", 0.1);
        o.click(Hit::Button(1), 0, false, 1.0);
        o.type_text(&"a".repeat(60));
        assert_eq!(o.entry.as_ref().unwrap().1.chars().count(), FIELD_MAX);
        o.entry = Some((1, "   ".into()));
        assert_eq!(o.submit_entry(1.5), vec![Effect::Sound(Cue::Refused)], "nothing typed");
    }

    #[test]
    fn a_second_click_on_create_sends_the_name_instead_of_emptying_it() {
        // The alpha's bug: type a name, click the button, and the field went blank.
        let (mut o, _) = Open::new(MenuId::Chars, 0.0);
        answer(&mut o, "1* Ada Lane (3 h) | 1 of 3", 0.1);
        assert_eq!(o.click(Hit::Button(1), 0, false, 0.2), vec![Effect::Sound(Cue::Focus)]);
        o.type_text("Cass Vale");
        assert_eq!(o.entry.as_ref().map(|(b, t)| (*b, t.as_str())), Some((1, "Cass Vale")));
        let fx = o.click(Hit::Button(1), 0, false, 0.3);
        assert!(fx.contains(&Effect::Send("/newchar Cass Vale".into())), "the click sends the typed name");
        assert!(!o.typing(), "the field closes; it is not emptied for another try");
        // The answer and the refreshed list arrive; then a name in progress is safe from
        // the window's other buttons.
        answer(&mut o, "Cass Vale is character 2. /char 2 to play them.", 0.4);
        answer(&mut o, "1 Ada Lane (3 h) | 2* Cass Vale (0 h) | 2 of 5", 0.5);
        o.click(Hit::Button(1), 0, false, 0.6);
        o.type_text("Bo Mack");
        assert_eq!(o.click(Hit::Button(0), 0, false, 0.7), vec![Effect::Sound(Cue::Refused)]);
        assert_eq!(o.entry.as_ref().unwrap().1, "Bo Mack");
        assert!(o.said.as_ref().is_some_and(|(s, warn, _)| *warn && s.contains("Enter")), "the refusal explains itself");
    }

    #[test]
    fn a_dim_create_says_why_and_sends_once_the_list_is_in() {
        let (mut o, _) = Open::new(MenuId::Chars, 0.0);
        // The character list is still on its way: Create is dim and does nothing, and the
        // status line says why rather than leaving the player guessing.
        assert!(!o.window(0.1).buttons[1].enabled, "Create waits for the list");
        assert_eq!(o.click(Hit::Button(1), 0, false, 0.1), vec![Effect::Sound(Cue::Refused)]);
        assert!(o.said.as_ref().is_some_and(|(s, warn, _)| *warn && s.contains("server")), "the refusal explains itself");
        assert!(!o.typing(), "a dim control opens nothing");
        // Once the list lands, a name is typed and a click sends it.
        answer(&mut o, "1* Ada Lane (3 h) | 1 of 3", 0.2);
        assert!(o.window(0.3).buttons[1].enabled, "Create is usable once the list is in");
        o.click(Hit::Button(1), 0, false, 0.4);
        o.type_text("Cass");
        let fx = o.click(Hit::Button(1), 0, false, 0.5);
        assert!(fx.contains(&Effect::Send("/newchar Cass".into())), "the typed name is sent");
    }
}
