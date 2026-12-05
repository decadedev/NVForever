//! FALLOUT RP's windows (tools, certifications, stash, contracts) on the widget kit, worked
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
//!
//! This is the model, without Bevy: time comes in as seconds, out go [`Effect`]s. The
//! commands' names are in [`spec`], in one place, so a server change is one edit.

use super::kit::{Button, Hit, ListState, Quantity, Row, Window};

/// After the first line of an answer, how long more lines of it may take, seconds.
pub const GATHER_SECS: f32 = 0.35;
/// How long the server has to answer at all.
pub const TIMEOUT_SECS: f32 = 5.0;
/// How long a confirming second click may take.
pub const CONFIRM_SECS: f32 = 3.0;
/// How long the server's answer to a button stays on the status line before the list's own
/// line comes back.
pub const SAID_SECS: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuId {
    Tools,
    Certs,
    Stash,
    Contracts,
}

impl MenuId {
    pub const ALL: [MenuId; 4] = [MenuId::Tools, MenuId::Certs, MenuId::Stash, MenuId::Contracts];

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
        }
    }

    pub fn from_key(k: &str) -> Option<MenuId> {
        MenuId::ALL.into_iter().find(|m| m.key() == k)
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
    Act { label, command, needs_row: true, warn }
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
    match id {
        MenuId::Tools => &TOOLS,
        MenuId::Certs => &CERTS,
        MenuId::Stash => &STASH,
        MenuId::Contracts => &CONTRACTS,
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

/// The count a row shows as `xN`.
pub fn count_of(row: &Row) -> Option<u32> {
    row.right.strip_prefix('x').and_then(|n| n.parse().ok())
}

/// The player's inventory as rows: (form, count, name); the key is the form in hex.
pub fn carried_rows(stacks: &[(u32, i32, String)]) -> Vec<Row> {
    let mut rows: Vec<Row> = stacks.iter().filter(|(_, n, _)| *n > 0).map(|(f, n, name)| Row { key: Some(format!("{f:08X}")), text: if name.is_empty() { format!("{f:08X}") } else { name.clone() }, right: format!("x{n}"), ..Row::default() }).collect();
    rows.sort_by(|a, b| a.text.to_lowercase().cmp(&b.text.to_lowercase()));
    rows
}

/// The command for `act` on `key` with count `n`.
pub fn command(act: &Act, key: &str, n: u32) -> String {
    act.command.replace("{key}", key).replace("{n}", &n.to_string())
}

/// What the window asks the rest of the game to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Send this line to the server, as typed chat.
    Send(String),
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

#[derive(Clone, Debug, PartialEq)]
struct Request {
    purpose: Purpose,
    /// A list asked for by a tab the player has since left: its answer is still taken (it
    /// is not chat), but it lists nothing and holds nothing up.
    stale: bool,
    sent: f32,
    lines: Vec<String>,
    last: Option<f32>,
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
}

impl Open {
    /// Open `id` at time `now`: the window and what it sends first.
    pub fn new(id: MenuId, now: f32) -> (Open, Vec<Effect>) {
        let mut o = Open { id, tab: 0, rows: Vec::new(), list: ListState::default(), note: String::new(), said: None, quantity: None, hover: None, at: None, waiting: None, confirm: None, carried: Vec::new() };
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
            self.rows = carried_rows(&self.carried);
            self.list.fit(self.rows.len(), super::kit::size::ROWS);
            self.fit_quantity();
            return Vec::new();
        }
        self.waiting = Some(Request { purpose: Purpose::List, stale: false, sent: now, lines: Vec::new(), last: None });
        vec![Effect::Send(tab.list.to_string())]
    }

    /// The player's inventory changed (for a carried tab).
    pub fn set_carried(&mut self, carried: Vec<(u32, i32, String)>) {
        if self.carried == carried {
            return;
        }
        self.carried = carried;
        if self.tab_spec().parse == Parse::Carried {
            self.rows = carried_rows(&self.carried);
            self.list.fit(self.rows.len(), super::kit::size::ROWS);
            self.fit_quantity();
        }
    }

    /// A line the server sent to this player only. True when the window took it.
    pub fn take_line(&mut self, line: &str, now: f32) -> bool {
        let Some(r) = self.waiting.as_mut() else { return false };
        r.lines.push(line.to_string());
        r.last = Some(now);
        true
    }

    /// Time passes: an answer complete, or no answer.
    pub fn tick(&mut self, now: f32) -> Vec<Effect> {
        let Some(r) = self.waiting.as_ref() else { return Vec::new() };
        let done = r.last.is_some_and(|l| now - l >= GATHER_SECS - 1e-3);
        let late = now - r.sent >= TIMEOUT_SECS;
        if !done && !late {
            return Vec::new();
        }
        let r = self.waiting.take().expect("checked");
        if r.stale {
            return Vec::new();
        }
        if r.lines.is_empty() {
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
                };
                self.rows = parsed.rows;
                self.note = parsed.status;
                self.list.fit(self.rows.len(), super::kit::size::ROWS);
                if self.list.selected.is_none() && !self.rows.is_empty() {
                    self.list.select(0, self.rows.len(), super::kit::size::ROWS);
                }
                self.fit_quantity();
                Vec::new()
            }
            Purpose::Action => {
                let warn = refusal(&reply);
                self.said = Some((reply, warn, now));
                let mut fx = vec![Effect::Sound(if warn { Cue::Refused } else { Cue::Picked })];
                fx.extend(self.refresh(now));
                fx
            }
        }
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
            empty: if self.waiting() { "Asking the server...".into() } else { tab.empty.to_string() },
            list: self.list,
            buttons,
            quantity: self.quantity,
            status: self.status(now).0,
            status_warn: self.status(now).1,
            busy: self.waiting.as_ref().filter(|r| !r.stale).map(|r| ((now - r.sent) / TIMEOUT_SECS).clamp(0.0, 1.0)),
            hover: self.hover,
            at: self.at,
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

    fn button(&mut self, b: usize, now: f32) -> Vec<Effect> {
        if self.waiting() {
            return vec![Effect::Sound(Cue::Refused)];
        }
        let acts = self.tab_spec().acts;
        if b == acts.len() {
            self.confirm = None;
            return self.refresh(now);
        }
        let Some(act) = acts.get(b) else { return Vec::new() };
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
        self.waiting = Some(Request { purpose: Purpose::Action, stale: false, sent: now, lines: Vec::new(), last: None });
        vec![Effect::Sound(Cue::Picked), Effect::Send(command(act, &key, n))]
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
    fn every_window_has_a_title_and_its_tabs_a_list() {
        for id in MenuId::ALL {
            let s = spec(id);
            assert!(!s.title.is_empty());
            assert_eq!(MenuId::from_key(id.key()), Some(id));
            for t in s.tabs {
                assert_eq!(t.list.is_empty(), t.parse == Parse::Carried, "{} {}", s.title, t.name);
                for a in t.acts {
                    assert!(a.command.starts_with('/'));
                    assert_eq!(a.command.contains("{n}"), t.counted && !a.command.ends_with("all"), "{} {}", s.title, a.label);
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
}
