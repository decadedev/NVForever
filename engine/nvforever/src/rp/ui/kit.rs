//! FALLOUT RP's widget kit (BACKLOG A11): the parts every RP window is made of. Windows
//! with a title and a close box, tabs, a scrolling list of rows with a selection, buttons,
//! a quantity selector, progress bars and tooltips.
//!
//! This module is only the model and the layout: what a window holds ([`Window`]), where
//! each part goes ([`layout`] → [`Laid`]) and what the pointer is over ([`Laid::hit`]). It
//! has no Bevy in it, so every rule here is tested without a screen. `super::draw` puts a
//! [`Laid`] on screen in the game's own fonts and the interface colour; `super::menus` makes
//! the windows.
//!
//! - Units are the interface's: the screen is 960 units high, as wide as its aspect makes it
//!   (`nvf_play::interface::u`).
//! - Every control works with the mouse; the arrow keys, Enter and the wheel are extras
//!   (PRODUCT.md, Interface).
//! - Text that does not fit is cut with `...`; the whole text is the row's tooltip.
//!
//! Clean room: our own design, written for FALLOUT RP.

/// A box on screen, interface units, from its top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// The faces text is set in: the window's title, the rows' and buttons' words, and the small
/// face (tabs, the status line, figures, tooltips).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceKind {
    Title,
    Entry,
    Small,
}

/// How text is measured: the game's fonts in game, a fixed width in tests.
pub trait Measure {
    /// The width `text` takes in `face`, interface units.
    fn width(&self, face: FaceKind, text: &str) -> f32;
    /// The height of one line in `face`.
    fn line(&self, face: FaceKind) -> f32;
}

/// Every character the same width; for tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub struct Mono {
    pub title: (f32, f32),
    pub entry: (f32, f32),
    pub small: (f32, f32),
}

#[cfg(test)]
impl Default for Mono {
    fn default() -> Mono {
        Mono { title: (12.0, 30.0), entry: (10.0, 24.0), small: (8.0, 18.0) }
    }
}

#[cfg(test)]
impl Mono {
    fn of(&self, face: FaceKind) -> (f32, f32) {
        match face {
            FaceKind::Title => self.title,
            FaceKind::Entry => self.entry,
            FaceKind::Small => self.small,
        }
    }
}

#[cfg(test)]
impl Measure for Mono {
    fn width(&self, face: FaceKind, text: &str) -> f32 {
        self.of(face).0 * text.chars().count() as f32
    }
    fn line(&self, face: FaceKind) -> f32 {
        self.of(face).1
    }
}

/// How a piece is coloured: interface tones, semantic warnings and item-rarity accents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    /// Words, full brightness.
    Text,
    /// Words that matter less, or a control that cannot be used now.
    Dim,
    /// The selected row's or the hovered control's words (drawn dark on [`Ink::Highlight`]).
    Selected,
    /// A warning or a refusal.
    Warn,
    Common,
    Uncommon,
    Rare,
    Epic,
    Legendary,
    /// The window's backing.
    Backing,
    /// Frames and rules.
    Frame,
    /// The selection's and the hovered control's bar.
    Highlight,
    /// A bar's or a scroll bar's empty part.
    Track,
    /// Hairline rules and unfilled marks.
    Trace,
    /// A bar's full part.
    Fill,
    /// A light shade behind words over the world (the chat's lines with the box closed).
    Shade,
}

/// One thing to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// A line of text, `top` the top of its line.
    Text { text: String, x: f32, top: f32, face: FaceKind, ink: Ink },
    /// A filled box.
    Fill { rect: Rect, ink: Ink },
    /// A box's edge, `line` units thick.
    Frame { rect: Rect, ink: Ink, line: f32 },
    /// A bundled original item icon, drawn by the native UI renderer.
    Image { key: String, rect: Rect },
}

/// What a point on a window is: the parts the pointer can work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hit {
    /// The title bar (the window is dragged by it).
    Title,
    Close,
    Tab(usize),
    /// A row, by its index in [`Window::rows`].
    Row(usize),
    Button(usize),
    ScrollUp,
    ScrollDown,
    /// The scroll bar's track, at a share of its length (0 to 1000).
    ScrollTrack(u16),
    Less,
    More,
    /// The field being typed into.
    Field,
    Search,
    ClearSearch,
    Sort,
    Availability,
    /// The window's backing anywhere else: the click stays with the window.
    Backing,
}

/// A window laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    pub frame: Rect,
    pub pieces: Vec<Piece>,
    /// The parts the pointer works, in drawing order: the last that holds a point is on top.
    pub hits: Vec<(Rect, Hit)>,
    /// The rows shown now (a range of [`Window::rows`]).
    pub visible: std::ops::Range<usize>,
    /// How many rows the list shows at most.
    pub page: usize,
}

impl Laid {
    /// What is under `p`, the topmost first.
    pub fn hit(&self, p: (f32, f32)) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h)
    }

    /// Where a hit's box is (the first with it).
    pub fn rect_of(&self, hit: Hit) -> Option<Rect> {
        self.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)
    }
}

/// One row of a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// What the server calls it (`[key]` in its replies): rows with a key can be acted on.
    pub key: Option<String>,
    /// The row's words.
    pub text: String,
    /// A short figure at the row's right (a count, a level).
    pub right: String,
    /// More about it, shown while the pointer rests on the row.
    pub tip: String,
    /// A bar under the words, full at 1.
    pub progress: Option<f32>,
    /// Drawn dim: shown but not available now.
    pub dim: bool,
    /// Optional bundled item icon key; used by item-aware rows only.
    pub item_icon: Option<&'static str>,
    /// Explicit rarity metadata. None means the source definition has no rarity.
    pub rarity: Option<ItemRarity>,
    /// Authored description, when present in the item definition.
    pub description: Option<String>,
    /// Source-backed attributes, never inferred from tier or value.
    pub item_attributes: Vec<String>,
    /// One letter for a row with no bundled artwork, drawn in a framed badge so an item
    /// always has a mark in the list.
    pub badge: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRarity { Common, Uncommon, Rare, Epic, Legendary }

impl Row {
    #[cfg(test)]
    pub fn text(s: impl Into<String>) -> Row {
        Row { text: s.into(), ..Row::default() }
    }
}

/// A button along the window's foot.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub enabled: bool,
    /// The button does something that cannot be taken back: drawn in [`Ink::Warn`].
    pub warn: bool,
}

impl Button {
    pub fn new(label: impl Into<String>, enabled: bool) -> Button {
        Button { label: label.into(), enabled, warn: false }
    }
}

/// A count to pick, from `min` to `max`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quantity {
    pub value: u32,
    pub min: u32,
    pub max: u32,
}

impl Quantity {
    #[cfg(test)]
    pub fn new(min: u32, max: u32) -> Quantity {
        Quantity { value: min.min(max), min: min.min(max), max }
    }

    /// Step by `by` (the wheel, the arrows, the buttons; shift steps ten), kept in range.
    pub fn step(&mut self, by: i64) {
        self.value = (i64::from(self.value) + by).clamp(i64::from(self.min), i64::from(self.max)) as u32;
    }
}

/// Where a list is: the selected row and the first row shown. Kept between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListState {
    pub selected: Option<usize>,
    pub scroll: usize,
}

impl ListState {
    /// Select row `i` of `len`, scrolled so it shows in a page of `page` rows.
    pub fn select(&mut self, i: usize, len: usize, page: usize) {
        if len == 0 {
            *self = ListState::default();
            return;
        }
        let i = i.min(len - 1);
        self.selected = Some(i);
        self.reveal(i, len, page);
    }

    /// Move the selection by `by` rows (keys), stopping at the ends.
    pub fn move_by(&mut self, by: i64, len: usize, page: usize) {
        if len == 0 {
            return;
        }
        let i = match self.selected {
            None if by >= 0 => 0,
            None => len - 1,
            Some(i) => (i as i64 + by).clamp(0, len as i64 - 1) as usize,
        };
        self.select(i, len, page);
    }

    /// Scroll by `by` rows (the wheel), the selection left where it is.
    pub fn scroll_by(&mut self, by: i64, len: usize, page: usize) {
        let most = len.saturating_sub(page);
        self.scroll = (self.scroll as i64 + by).clamp(0, most as i64) as usize;
    }

    /// Scroll to a share of the list (0 to 1000), as the scroll bar's track is clicked.
    pub fn scroll_to(&mut self, share: u16, len: usize, page: usize) {
        let most = len.saturating_sub(page);
        self.scroll = ((f32::from(share.min(1000)) / 1000.0) * most as f32).round() as usize;
    }

    /// The rows changed: keep the selection and scroll inside them.
    pub fn fit(&mut self, len: usize, page: usize) {
        self.selected = self.selected.filter(|_| len > 0).map(|s| s.min(len - 1));
        self.scroll = self.scroll.min(len.saturating_sub(page));
        if let Some(s) = self.selected {
            self.reveal(s, len, page);
        }
    }

    fn reveal(&mut self, i: usize, len: usize, page: usize) {
        let page = page.max(1);
        if i < self.scroll {
            self.scroll = i;
        } else if i >= self.scroll + page {
            self.scroll = i + 1 - page;
        }
        self.scroll = self.scroll.min(len.saturating_sub(page));
    }
}

/// A window: everything it shows. Menus build one per frame from their state; the layout
/// is redone only when it changes (`super::draw`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub title: String,
    pub tabs: Vec<String>,
    pub tab: usize,
    pub rows: Vec<Row>,
    /// Shown in the list's place when it has no rows.
    pub empty: String,
    pub list: ListState,
    pub buttons: Vec<Button>,
    pub quantity: Option<Quantity>,
    /// The line above the buttons: the server's last answer, a hint.
    pub status: String,
    /// The status line is a refusal or warning.
    pub status_warn: bool,
    /// A request is out: a bar across the list's top, `0..1` of the time it may take.
    pub busy: Option<f32>,
    /// What the pointer is over (drawn lit).
    pub hover: Option<Hit>,
    /// Where the window's top left is, interface units; `None` centres it.
    pub at: Option<(f32, f32)>,
    /// A field being typed into, drawn in the status line's place.
    pub field: Option<Field>,
    pub workspace: Option<Workspace>,
}

/// Controls and inspector shared by the service windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub artwork: &'static str,
    pub column: &'static str,
    pub value_column: &'static str,
    pub query: String,
    pub searching: bool,
    pub by_name: bool,
    pub available: Option<bool>,
    pub total: usize,
}

/// Words being typed in a window (a new character's name).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    /// What to type, shown before the words.
    pub hint: String,
    pub text: String,
}

/// The window's measures, interface units.
pub mod size {
    pub const WIDTH: f32 = 600.0;
    pub const PAD: f32 = 14.0;
    pub const TITLE: f32 = 46.0;
    pub const TABS: f32 = 34.0;
    pub const ROW_PAD: f32 = 8.0;
    pub const ROWS: usize = 10;
    pub const BUTTONS: f32 = 44.0;
    pub const BUTTON_GAP: f32 = 10.0;
    pub const STATUS: f32 = 26.0;
    pub const SCROLL: f32 = 16.0;
    pub const CLOSE: f32 = 30.0;
    pub const LINE: f32 = 2.0;
    pub const BAR: f32 = 4.0;
    pub const TIP_WIDTH: f32 = 340.0;
    pub const QUANTITY: f32 = 150.0;
}

/// `text` cut to fit `width` in `face`, with `...` where it was cut.
pub fn fit(m: &dyn Measure, face: FaceKind, text: &str, width: f32) -> String {
    if m.width(face, text) <= width {
        return text.to_string();
    }
    let dots = "...";
    let room = width - m.width(face, dots);
    if room <= 0.0 {
        return String::new();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if m.width(face, &out) > room {
            out.pop();
            break;
        }
    }
    format!("{}{dots}", out.trim_end())
}

/// `text` cut from its start to fit `width` in `face`, with `...` before what is kept (a
/// line being typed: its end, where the caret is, stays in view).
pub fn fit_end(m: &dyn Measure, face: FaceKind, text: &str, width: f32) -> String {
    if m.width(face, text) <= width {
        return text.to_string();
    }
    let dots = "...";
    let room = width - m.width(face, dots);
    let mut kept: Vec<char> = Vec::new();
    for c in text.chars().rev() {
        kept.push(c);
        let s: String = kept.iter().rev().collect();
        if m.width(face, &s) > room {
            kept.pop();
            break;
        }
    }
    format!("{dots}{}", kept.iter().rev().collect::<String>())
}

/// `text` broken into lines no wider than `width` at spaces (a word longer than a line is cut).
pub fn wrap(m: &dyn Measure, face: FaceKind, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let tried = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if m.width(face, &tried) <= width || line.is_empty() {
                line = if m.width(face, &tried) <= width { tried } else { fit(m, face, word, width) };
            } else {
                lines.push(std::mem::take(&mut line));
                line = fit(m, face, word, width);
            }
        }
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) && lines.len() > 1 {
        lines.pop();
    }
    lines
}

/// The height of one list row.
pub fn row_height(m: &dyn Measure) -> f32 {
    m.line(FaceKind::Entry) + size::ROW_PAD + size::BAR
}

/// Lay `w` out on a screen `screen` units wide and high.
pub fn layout(w: &Window, m: &dyn Measure, screen: (f32, f32)) -> Laid {
    use size::*;
    let row_h = row_height(m);
    let page = ROWS;
    let has_tabs = w.tabs.len() > 1;
    let list_h = row_h * page as f32;
    let foot = if w.buttons.is_empty() && w.quantity.is_none() { 0.0 } else { BUTTONS + PAD };
    let toolbar = if w.workspace.is_some() { 76.0 } else { 0.0 };
    let width = if w.workspace.is_some() { 1320.0 } else { WIDTH };
    let width = width.min(screen.0 - 2.0 * PAD).max(200.0);
    // A long answer (the server's reply to Play, a list's line) wraps instead of being cut
    // off: the status area grows, by whole lines, to hold it (three at most).
    let status_lines: Vec<String> = if w.field.is_some() || w.status.is_empty() {
        Vec::new()
    } else {
        wrap(m, FaceKind::Small, &w.status, width - 2.0 * PAD - 6.0)
    };
    let shown = status_lines.len().min(3);
    let status_h = if shown > 1 { (m.line(FaceKind::Small) * shown as f32 + 8.0).max(STATUS) } else { STATUS };
    let height = TITLE + if has_tabs { TABS } else { 0.0 } + PAD + toolbar + list_h + PAD / 2.0 + status_h + foot + PAD / 2.0;
    let (x, y) = match w.at {
        Some((x, y)) => (x.clamp(0.0, (screen.0 - width).max(0.0)), y.clamp(0.0, (screen.1 - height).max(0.0))),
        None => (((screen.0 - width) / 2.0).max(0.0), ((screen.1 - height) / 2.0).max(0.0)),
    };
    let frame = Rect::new(x, y, width, height);
    let mut l = Laid { frame, page, ..Laid::default() };
    let lit = |h: Hit| w.hover == Some(h);
    l.pieces.push(Piece::Fill { rect: frame, ink: Ink::Backing });
    l.pieces.push(Piece::Frame { rect: frame, ink: Ink::Frame, line: LINE });
    l.hits.push((frame, Hit::Backing));

    // The title bar: the title, a rule under it, the close box.
    let title_bar = Rect::new(x, y, width, TITLE);
    l.hits.push((title_bar, Hit::Title));
    let close = Rect::new(frame.right() - PAD - CLOSE, y + (TITLE - CLOSE) / 2.0, CLOSE, CLOSE);
    let title_room = close.x - (x + PAD) - PAD;
    l.pieces.push(Piece::Text { text: fit(m, FaceKind::Title, &w.title, title_room), x: x + PAD, top: y + (TITLE - m.line(FaceKind::Title)) / 2.0, face: FaceKind::Title, ink: Ink::Text });
    if lit(Hit::Close) {
        l.pieces.push(Piece::Fill { rect: close, ink: Ink::Highlight });
    }
    l.pieces.push(Piece::Frame { rect: close, ink: Ink::Frame, line: LINE });
    let xw = m.width(FaceKind::Entry, "X");
    l.pieces.push(Piece::Text { text: "X".into(), x: close.x + (CLOSE - xw) / 2.0, top: close.y + (CLOSE - m.line(FaceKind::Entry)) / 2.0, face: FaceKind::Entry, ink: if lit(Hit::Close) { Ink::Selected } else { Ink::Text } });
    l.hits.push((close, Hit::Close));
    let mut top = y + TITLE;
    l.pieces.push(Piece::Fill { rect: Rect::new(x + PAD, top - LINE, width - 2.0 * PAD, LINE), ink: Ink::Frame });

    // Tabs: equal shares of the width.
    if has_tabs {
        let n = w.tabs.len();
        let tab_w = (width - 2.0 * PAD) / n as f32;
        for (i, t) in w.tabs.iter().enumerate() {
            let r = Rect::new(x + PAD + tab_w * i as f32, top + 4.0, tab_w, TABS - 6.0);
            let on = i == w.tab;
            if on || lit(Hit::Tab(i)) {
                l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
            }
            if on {
                l.pieces.push(Piece::Frame { rect: r, ink: Ink::Frame, line: LINE });
            }
            let label = fit(m, FaceKind::Small, &t.to_uppercase(), tab_w - 8.0);
            let lw = m.width(FaceKind::Small, &label);
            let ink = if on || lit(Hit::Tab(i)) { Ink::Selected } else { Ink::Dim };
            l.pieces.push(Piece::Text { text: label, x: r.x + (r.w - lw) / 2.0, top: r.y + (r.h - m.line(FaceKind::Small)) / 2.0, face: FaceKind::Small, ink });
            l.hits.push((r, Hit::Tab(i)));
        }
        top += TABS;
    }
    top += PAD;

    let pane = if w.workspace.is_some() && width >= 920.0 { (width * 0.35).min(440.0) } else { 0.0 };
    // A gap and a rule between the list and the inspector, so the list's own figures never
    // touch the panel.
    let gutter = if pane > 0.0 { 22.0 } else { 0.0 };
    let list_width = width - 2.0 * PAD - pane - gutter;
    if let Some(workspace) = &w.workspace {
        let controls = [
            (Hit::ClearSearch, "Clear", !workspace.query.is_empty()),
            (Hit::Sort, if workspace.by_name { "Name" } else { "Default" }, workspace.by_name),
            (Hit::Availability, if workspace.available == Some(true) { "Craftable" } else { "All recipes" }, workspace.available == Some(true)),
        ];
        let mut right = x + PAD + list_width;
        for (hit, label, active) in controls {
            if hit == Hit::Availability && workspace.available.is_none() { continue }
            let control_width = m.width(FaceKind::Small, label) + 16.0;
            if right - control_width - (x + PAD) < 150.0 { continue }
            right -= control_width;
            let rect = Rect::new(right, top, control_width, 35.0);
            field_piece(&mut l, m, rect, hit, label, active || lit(hit));
            right -= 6.0;
        }
        let search = Rect::new(x + PAD, top, right - (x + PAD), 35.0);
        let label = if workspace.searching {
            format!("{}_", workspace.query)
        } else if workspace.query.is_empty() {
            "Search".into()
        } else {
            workspace.query.clone()
        };
        field_piece(&mut l, m, search, Hit::Search, &label, workspace.searching || lit(Hit::Search));
        l.pieces.push(Piece::Text { text: workspace.column.into(), x: search.x + 4.0, top: top + 44.0, face: FaceKind::Small, ink: Ink::Text });
        let label = format!("{}    {}/{}", workspace.value_column, w.rows.len(), workspace.total);
        let label_w = m.width(FaceKind::Small, &label);
        l.pieces.push(Piece::Text { text: label, x: x + PAD + list_width - label_w - 8.0, top: top + 44.0, face: FaceKind::Small, ink: Ink::Text });
        top += toolbar;
        if pane > 0.0 {
            let rule = Rect::new(x + PAD + list_width + 10.0, top - toolbar, LINE, list_h + toolbar);
            l.pieces.push(Piece::Fill { rect: rule, ink: Ink::Trace });
            let inspector = Rect::new(rule.right() + gutter - 12.0, top - toolbar, pane - gutter + 4.0, list_h + toolbar);
            detail_pane(&mut l, m, inspector, workspace, w.list.selected.and_then(|i| w.rows.get(i)));
        }
    }

    // The list, with a scroll bar when it holds more than a page.
    let len = w.rows.len();
    let scroll = w.list.scroll.min(len.saturating_sub(page));
    let needs_bar = len > page;
    let list = Rect::new(x + PAD, top, list_width - if needs_bar { SCROLL + 6.0 } else { 0.0 }, list_h);
    if let Some(b) = w.busy {
        let track = Rect::new(list.x, list.y - BAR - 2.0, list.w, BAR);
        l.pieces.push(Piece::Fill { rect: track, ink: Ink::Track });
        l.pieces.push(Piece::Fill { rect: Rect::new(track.x, track.y, track.w * b.clamp(0.0, 1.0), BAR), ink: Ink::Fill });
    }
    if len == 0 {
        for (i, line) in wrap(m, FaceKind::Entry, &w.empty, list.w - 8.0).into_iter().enumerate().take(page) {
            l.pieces.push(Piece::Text { text: line, x: list.x + 4.0, top: list.y + row_h * i as f32 + ROW_PAD / 2.0, face: FaceKind::Entry, ink: Ink::Dim });
        }
    }
    let end = (scroll + page).min(len);
    l.visible = scroll..end;
    for (slot, i) in (scroll..end).enumerate() {
        let row = &w.rows[i];
        let r = Rect::new(list.x, list.y + row_h * slot as f32, list.w, row_h);
        let selected = w.list.selected == Some(i);
        let hovered = lit(Hit::Row(i));
        if selected {
            l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
            if w.workspace.is_some() {
                l.pieces.push(Piece::Fill { rect: Rect::new(r.x, r.y, LINE * 2.0, r.h), ink: Ink::Text });
            }
        } else if hovered {
            l.pieces.push(Piece::Frame { rect: r, ink: Ink::Highlight, line: LINE });
        }
        let icon_w = if row.item_icon.is_some() || row.badge.is_some() { 42.0 } else { 0.0 };
        if let Some(key) = row.item_icon {
            let side = (r.h - 8.0).min(38.0);
            l.pieces.push(Piece::Image { key: key.to_string(), rect: Rect::new(r.x + 4.0, r.y + (r.h - side) / 2.0, side, side) });
        } else if let Some(letter) = row.badge {
            // No bundled art for this form: its own mark, in the kit's language.
            let side = (r.h - 10.0).min(32.0);
            let box_ = Rect::new(r.x + 5.0, r.y + (r.h - side) / 2.0, side, side);
            l.pieces.push(Piece::Frame { rect: box_, ink: if selected { Ink::Selected } else { Ink::Trace }, line: LINE / 2.0 });
            let letter = letter.to_ascii_uppercase().to_string();
            let lw = m.width(FaceKind::Small, &letter);
            l.pieces.push(Piece::Text { text: letter, x: box_.x + (box_.w - lw) / 2.0, top: box_.y + (box_.h - m.line(FaceKind::Small)) / 2.0, face: FaceKind::Small, ink: if selected { Ink::Selected } else { Ink::Dim } });
        }
        let right_w = if row.right.is_empty() { 0.0 } else { m.width(FaceKind::Small, &row.right) + 8.0 };
        let text_top = r.y + ROW_PAD / 2.0;
        let name_ink = match row.rarity {
            Some(rarity) => rarity_ink(Some(rarity)),
            None if selected => Ink::Selected,
            None if row.dim => Ink::Dim,
            None => Ink::Text,
        };
        l.pieces.push(Piece::Text { text: fit(m, FaceKind::Entry, &row.text, r.w - 12.0 - right_w - icon_w), x: r.x + 6.0 + icon_w, top: text_top, face: FaceKind::Entry, ink: name_ink });
        if !row.right.is_empty() {
            l.pieces.push(Piece::Text {
                text: row.right.clone(),
                x: r.right() - 6.0 - (right_w - 8.0),
                top: text_top + (m.line(FaceKind::Entry) - m.line(FaceKind::Small)) / 2.0,
                face: FaceKind::Small,
                ink: if selected { Ink::Selected } else { Ink::Dim },
            });
        }
        if let Some(p) = row.progress {
            let bar = Rect::new(r.x + 6.0, r.bottom() - BAR - 2.0, r.w - 12.0, BAR);
            l.pieces.push(Piece::Fill { rect: bar, ink: Ink::Track });
            l.pieces.push(Piece::Fill { rect: Rect::new(bar.x, bar.y, bar.w * p.clamp(0.0, 1.0), BAR), ink: if selected { Ink::Selected } else { Ink::Fill } });
        }
        l.hits.push((r, Hit::Row(i)));
    }
    if needs_bar {
        let bar_x = list.right() + 6.0;
        let up = Rect::new(bar_x, list.y, SCROLL, SCROLL);
        let down = Rect::new(bar_x, list.bottom() - SCROLL, SCROLL, SCROLL);
        let track = Rect::new(bar_x, up.bottom() + 2.0, SCROLL, down.y - up.bottom() - 4.0);
        l.pieces.push(Piece::Fill { rect: track, ink: Ink::Track });
        let most = len - page;
        let thumb_h = (track.h * page as f32 / len as f32).max(SCROLL);
        let thumb_y = track.y + (track.h - thumb_h) * scroll as f32 / most as f32;
        l.pieces.push(Piece::Fill { rect: Rect::new(track.x, thumb_y, SCROLL, thumb_h), ink: Ink::Fill });
        for (r, h, glyph) in [(up, Hit::ScrollUp, "^"), (down, Hit::ScrollDown, "v")] {
            if lit(h) {
                l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
            }
            l.pieces.push(Piece::Frame { rect: r, ink: Ink::Frame, line: LINE / 2.0 });
            let gw = m.width(FaceKind::Small, glyph);
            l.pieces.push(Piece::Text { text: glyph.into(), x: r.x + (r.w - gw) / 2.0, top: r.y + (r.h - m.line(FaceKind::Small)) / 2.0, face: FaceKind::Small, ink: if lit(h) { Ink::Selected } else { Ink::Text } });
        }
        // The track's hits per share: one box for the whole track, the share worked out from
        // the point by `track_share`.
        l.hits.push((track, Hit::ScrollTrack(0)));
        l.hits.push((up, Hit::ScrollUp));
        l.hits.push((down, Hit::ScrollDown));
    }
    top += list_h + PAD / 2.0;

    // The status line.
    l.pieces.push(Piece::Fill { rect: Rect::new(x + PAD, top - LINE, width - 2.0 * PAD, LINE), ink: Ink::Frame });
    if let Some(f) = &w.field {
        let r = Rect::new(x + PAD, top + 1.0, width - 2.0 * PAD, STATUS - 2.0);
        l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
        l.pieces.push(Piece::Frame { rect: r, ink: Ink::Frame, line: LINE / 2.0 });
        let hint = format!("{}: ", f.hint);
        let hw = m.width(FaceKind::Small, &hint);
        l.pieces.push(Piece::Text { text: hint, x: r.x + 6.0, top: r.y + (r.h - m.line(FaceKind::Small)) / 2.0, face: FaceKind::Small, ink: Ink::Dim });
        let typed = fit_end(m, FaceKind::Entry, &format!("{}_", f.text), r.w - 12.0 - hw);
        l.pieces.push(Piece::Text { text: typed, x: r.x + 6.0 + hw, top: r.y + (r.h - m.line(FaceKind::Entry)) / 2.0, face: FaceKind::Entry, ink: Ink::Selected });
        l.hits.push((r, Hit::Field));
    } else if !w.status.is_empty() {
        let face = FaceKind::Small;
        let line_h = m.line(face);
        let ink = if w.status_warn { Ink::Warn } else { Ink::Dim };
        let mut lines = status_lines;
        if lines.len() > shown {
            if let Some(last) = lines.get_mut(shown - 1) {
                *last = fit(m, face, last, width - 2.0 * PAD - 24.0) + " ...";
            }
            lines.truncate(shown);
        }
        if lines.len() <= 1 {
            let s = fit(m, face, &w.status, width - 2.0 * PAD);
            l.pieces.push(Piece::Text { text: s, x: x + PAD, top: top + (STATUS - line_h) / 2.0, face, ink });
        } else {
            let base = top + (status_h - line_h * lines.len() as f32) / 2.0;
            for (i, line) in lines.into_iter().enumerate() {
                l.pieces.push(Piece::Text { text: line, x: x + PAD, top: base + line_h * i as f32, face, ink });
            }
        }
    }
    top += status_h;

    // The foot: the quantity at the left, the buttons from the right.
    if foot > 0.0 {
        let fy = top + PAD / 2.0;
        let mut right = frame.right() - PAD;
        let mut buttons: Vec<(Rect, usize)> = Vec::new();
        for (i, b) in w.buttons.iter().enumerate().rev() {
            let bw = (m.width(FaceKind::Entry, &b.label) + 28.0).max(96.0);
            let r = Rect::new(right - bw, fy, bw, BUTTONS);
            right = r.x - BUTTON_GAP;
            buttons.push((r, i));
        }
        buttons.reverse();
        for (r, i) in buttons {
            let b = &w.buttons[i];
            let on = b.enabled && lit(Hit::Button(i));
            if on {
                l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
            }
            l.pieces.push(Piece::Frame { rect: r, ink: if b.warn && b.enabled { Ink::Warn } else { Ink::Frame }, line: LINE });
            let label = fit(m, FaceKind::Entry, &b.label, r.w - 12.0);
            let lw = m.width(FaceKind::Entry, &label);
            let ink = if !b.enabled {
                Ink::Dim
            } else if on {
                Ink::Selected
            } else if b.warn {
                Ink::Warn
            } else {
                Ink::Text
            };
            l.pieces.push(Piece::Text { text: label, x: r.x + (r.w - lw) / 2.0, top: r.y + (r.h - m.line(FaceKind::Entry)) / 2.0, face: FaceKind::Entry, ink });
            l.hits.push((r, Hit::Button(i)));
        }
        if let Some(q) = w.quantity {
            let side = BUTTONS;
            let less = Rect::new(x + PAD, fy, side, side);
            let more = Rect::new(x + PAD + QUANTITY - side, fy, side, side);
            let mid = Rect::new(less.right(), fy, more.x - less.right(), side);
            for (r, h, glyph, can) in [(less, Hit::Less, "-", q.value > q.min), (more, Hit::More, "+", q.value < q.max)] {
                if can && lit(h) {
                    l.pieces.push(Piece::Fill { rect: r, ink: Ink::Highlight });
                }
                l.pieces.push(Piece::Frame { rect: r, ink: Ink::Frame, line: LINE });
                let gw = m.width(FaceKind::Entry, glyph);
                let ink = if !can { Ink::Dim } else if lit(h) { Ink::Selected } else { Ink::Text };
                l.pieces.push(Piece::Text { text: glyph.into(), x: r.x + (r.w - gw) / 2.0, top: r.y + (r.h - m.line(FaceKind::Entry)) / 2.0, face: FaceKind::Entry, ink });
                l.hits.push((r, h));
            }
            let v = q.value.to_string();
            let vw = m.width(FaceKind::Entry, &v);
            l.pieces.push(Piece::Text { text: v, x: mid.x + (mid.w - vw) / 2.0, top: mid.y + (mid.h - m.line(FaceKind::Entry)) / 2.0, face: FaceKind::Entry, ink: Ink::Text });
        }
    }
    l
}

/// The share (0 to 1000) of the scroll track at `p`.
pub fn track_share(laid: &Laid, p: (f32, f32)) -> u16 {
    match laid.rect_of(Hit::ScrollTrack(0)) {
        Some(r) if r.h > 0.0 => (((p.1 - r.y) / r.h).clamp(0.0, 1.0) * 1000.0).round() as u16,
        _ => 0,
    }
}

/// A tooltip with `text` beside the pointer at `p`, kept on the screen: its pieces and box.
pub fn tooltip(m: &dyn Measure, text: &str, p: (f32, f32), screen: (f32, f32)) -> (Rect, Vec<Piece>) {
    use size::*;
    let lines = wrap(m, FaceKind::Small, text, TIP_WIDTH - 2.0 * 8.0);
    let w = lines.iter().map(|l| m.width(FaceKind::Small, l)).fold(0.0f32, f32::max) + 16.0;
    let h = m.line(FaceKind::Small) * lines.len() as f32 + 12.0;
    let mut x = p.0 + 18.0;
    let mut y = p.1 + 18.0;
    if x + w > screen.0 {
        x = (p.0 - 8.0 - w).max(0.0);
    }
    if y + h > screen.1 {
        y = (p.1 - 8.0 - h).max(0.0);
    }
    let r = Rect::new(x, y, w, h);
    let mut pieces = vec![Piece::Fill { rect: r, ink: Ink::Backing }, Piece::Frame { rect: r, ink: Ink::Frame, line: 1.0 }];
    for (i, line) in lines.into_iter().enumerate() {
        pieces.push(Piece::Text { text: line, x: x + 8.0, top: y + 6.0 + m.line(FaceKind::Small) * i as f32, face: FaceKind::Small, ink: Ink::Text });
    }
    (r, pieces)
}

fn field_piece(l: &mut Laid, m: &dyn Measure, rect: Rect, hit: Hit, label: &str, active: bool) {
    l.pieces.push(Piece::Fill { rect, ink: if active { Ink::Highlight } else { Ink::Track } });
    l.pieces.push(Piece::Frame { rect, ink: Ink::Frame, line: 1.0 });
    l.pieces.push(Piece::Text {
        text: fit(m, FaceKind::Small, label, rect.w - 12.0), x: rect.x + 6.0,
        top: rect.y + (rect.h - m.line(FaceKind::Small)) / 2.0,
        face: FaceKind::Small, ink: Ink::Text,
    });
    l.hits.push((rect, hit));
}

fn detail_pane(l: &mut Laid, m: &dyn Measure, rect: Rect, workspace: &Workspace, row: Option<&Row>) {
    l.pieces.push(Piece::Frame { rect, ink: Ink::Frame, line: 1.0 });
    let x = rect.x + 10.0;
    let width = rect.w - 20.0;
    let art_h = width / 3.0;
    l.pieces.push(Piece::Image {
        key: workspace.artwork.into(), rect: Rect::new(x, rect.y + 10.0, width, art_h),
    });
    let mut top = rect.y + art_h + 22.0;
    let Some(row) = row else {
        l.pieces.push(Piece::Text { text: "Select a row".into(), x, top, face: FaceKind::Entry, ink: Ink::Text });
        return;
    };
    let icon_width = if let Some(key) = row.item_icon {
        l.pieces.push(Piece::Image { key: key.into(), rect: Rect::new(x, top, 52.0, 52.0) });
        62.0_f32
    } else { 0.0 };
    l.pieces.push(Piece::Text {
        text: fit(m, FaceKind::Entry, &row.text, width - icon_width), x: x + icon_width,
        top, face: FaceKind::Entry, ink: rarity_ink(row.rarity),
    });
    top += m.line(FaceKind::Entry) + 4.0;
    if !row.right.is_empty() {
        l.pieces.push(Piece::Text {
            text: fit(m, FaceKind::Small, &row.right, width - icon_width), x: x + icon_width,
            top, face: FaceKind::Small, ink: Ink::Text,
        });
        top += m.line(FaceKind::Small);
    }
    top = top.max(rect.y + art_h + 22.0 + if icon_width > 0.0 { 52.0 } else { 0.0 }) + 12.0;
    if let Some(progress) = row.progress {
        let progress = progress.clamp(0.0, 1.0);
        let slot = width / 12.0;
        for i in 0..12 {
            let span = slot - 3.0;
            let sx = x + slot * i as f32;
            l.pieces.push(Piece::Fill { rect: Rect::new(sx, top, span, 8.0), ink: Ink::Track });
            let fill = (progress * 12.0 - i as f32).clamp(0.0, 1.0);
            if fill > 0.0 {
                l.pieces.push(Piece::Fill { rect: Rect::new(sx, top, span * fill, 8.0), ink: Ink::Text });
            }
        }
        top += 22.0;
    }
    let attrs = row.item_attributes.join("\n");
    let mut details = vec![row.description.as_deref().unwrap_or(""), row.tip.as_str(), attrs.as_str()];
    details.retain(|part| !part.is_empty());
    let line_height = m.line(FaceKind::Small) + 3.0;
    let mut lines = details.iter().flat_map(|part| part.lines()).flat_map(|line| wrap(m, FaceKind::Small, line, width)).peekable();
    while top + line_height < rect.bottom() - 8.0 {
        let Some(mut line) = lines.next() else { break };
        if top + 2.0 * line_height >= rect.bottom() - 8.0 && lines.peek().is_some() {
            line = fit(m, FaceKind::Small, &format!("{line}..."), width);
        }
        l.pieces.push(Piece::Text { text: line, x, top, face: FaceKind::Small, ink: Ink::Text });
        top += line_height;
    }
}

fn rarity_ink(rarity: Option<ItemRarity>) -> Ink {
    match rarity {
        Some(ItemRarity::Common) => Ink::Common,
        Some(ItemRarity::Uncommon) => Ink::Uncommon,
        Some(ItemRarity::Rare) => Ink::Rare,
        Some(ItemRarity::Epic) => Ink::Epic,
        Some(ItemRarity::Legendary) => Ink::Legendary,
        None => Ink::Text,
    }
}

/// Structured item hover panel shared by RP windows. Missing fields are labeled, never guessed.
pub fn item_tooltip(m: &dyn Measure, row: &Row, p: (f32, f32), screen: (f32, f32)) -> (Rect, Vec<Piece>) {
    use size::TIP_WIDTH;
    let mut lines = vec![format!("Rarity: {}", match row.rarity {
        Some(ItemRarity::Common) => "Common", Some(ItemRarity::Uncommon) => "Uncommon",
        Some(ItemRarity::Rare) => "Rare", Some(ItemRarity::Epic) => "Epic",
        Some(ItemRarity::Legendary) => "Legendary", None => "Unassigned",
    })];
    lines.push(row.description.as_deref().unwrap_or("Description unavailable in item data.").to_string());
    lines.extend(row.item_attributes.iter().cloned());
    if row.item_attributes.is_empty() && !row.tip.is_empty() {
        lines.push(row.tip.clone());
    }
    let wrapped: Vec<String> = lines.iter().flat_map(|s| wrap(m, FaceKind::Small, s, TIP_WIDTH - 16.0)).collect();
    let title_w = m.width(FaceKind::Entry, &row.text);
    let body_w = wrapped.iter().map(|s| m.width(FaceKind::Small, s)).fold(0.0f32, f32::max);
    let w = title_w.max(body_w).min(TIP_WIDTH - 16.0) + 16.0;
    let h = m.line(FaceKind::Entry) + wrapped.len() as f32 * m.line(FaceKind::Small) + 18.0;
    let mut x = p.0 + 18.0;
    let mut y = p.1 + 18.0;
    if x + w > screen.0 { x = (p.0 - 8.0 - w).max(0.0); }
    if y + h > screen.1 { y = (p.1 - 8.0 - h).max(0.0); }
    let rect = Rect::new(x, y, w, h);
    let mut pieces = vec![Piece::Fill { rect, ink: Ink::Backing }, Piece::Frame { rect, ink: Ink::Frame, line: 1.0 }];
    pieces.push(Piece::Text { text: fit(m, FaceKind::Entry, &row.text, w - 16.0), x: x + 8.0, top: y + 5.0, face: FaceKind::Entry, ink: rarity_ink(row.rarity) });
    for (i, line) in wrapped.into_iter().enumerate() {
        pieces.push(Piece::Text { text: line, x: x + 8.0, top: y + 8.0 + m.line(FaceKind::Entry) + m.line(FaceKind::Small) * i as f32, face: FaceKind::Small, ink: Ink::Text });
    }
    (rect, pieces)
}

/// The tooltip a hit shows: a row's tip, or its words when they were cut.
pub fn tip_for(w: &Window, laid: &Laid, m: &dyn Measure, hit: Hit) -> Option<String> {
    let Hit::Row(i) = hit else { return None };
    let row = w.rows.get(i)?;
    if !row.tip.is_empty() && row.tip != row.text {
        return Some(row.tip.clone());
    }
    let cut = laid.pieces.iter().any(|p| matches!(p, Piece::Text { text, face: FaceKind::Entry, .. } if text.ends_with("...") && row.text.starts_with(text.trim_end_matches("...")) && text != &row.text));
    let _ = m;
    cut.then(|| row.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f32, f32) = (1706.0, 960.0);

    fn rows(n: usize) -> Vec<Row> {
        (0..n).map(|i| Row { key: Some(format!("k{i}")), text: format!("Row {i}"), ..Row::default() }).collect()
    }

    fn window(n: usize) -> Window {
        Window { title: "Certifications".into(), tabs: vec!["Held".into(), "Catalogue".into()], rows: rows(n), buttons: vec![Button::new("Take", true), Button::new("Refresh", true)], ..Window::default() }
    }

    fn centre(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn workspace_toolbar_fits_the_labels_in_the_active_face() {
        let m = Mono::default();
        let mut w = window(12);
        w.workspace = Some(Workspace {
            artwork: "profession-work-station", column: "Recipe", value_column: "Craftable",
            query: String::new(), searching: false, by_name: false, available: Some(false), total: 12,
        });
        let laid = layout(&w, &m, SCREEN);
        for (hit, label) in [
            (Hit::ClearSearch, "Clear"), (Hit::Sort, "Default"), (Hit::Availability, "All recipes"),
        ] {
            let rect = laid.rect_of(hit).unwrap();
            assert!(rect.w >= m.width(FaceKind::Small, label) + 12.0);
            assert!(laid.pieces.iter().any(|p| matches!(p, Piece::Text { text, .. } if text == label)));
        }
    }

    #[test]
    fn fit_cuts_with_dots_and_keeps_what_fits() {
        let m = Mono::default();
        assert_eq!(fit(&m, FaceKind::Entry, "Mining", 100.0), "Mining");
        assert_eq!(fit(&m, FaceKind::Entry, "Mining Guild Master", 100.0), "Mining...");
        assert!(m.width(FaceKind::Entry, &fit(&m, FaceKind::Entry, "Mining Guild Master", 100.0)) <= 100.0);
        assert_eq!(fit(&m, FaceKind::Entry, "Anything", 20.0), "");
    }

    #[test]
    fn wrap_breaks_at_spaces_and_cuts_long_words() {
        let m = Mono::default();
        assert_eq!(wrap(&m, FaceKind::Entry, "one two three", 80.0), vec!["one two", "three"]);
        assert_eq!(wrap(&m, FaceKind::Entry, "abcdefghijklmnop", 80.0), vec!["abcde..."]);
        assert_eq!(wrap(&m, FaceKind::Entry, "a\nb", 80.0), vec!["a", "b"]);
    }

    #[test]
    fn the_window_is_centred_and_every_part_can_be_hit() {
        let m = Mono::default();
        let w = window(3);
        let l = layout(&w, &m, SCREEN);
        assert!((l.frame.x - (SCREEN.0 - l.frame.w) / 2.0).abs() < 0.01);
        assert!(l.frame.bottom() <= SCREEN.1);
        for h in [Hit::Close, Hit::Tab(0), Hit::Tab(1), Hit::Row(0), Hit::Row(2), Hit::Button(0), Hit::Button(1)] {
            let r = l.rect_of(h).unwrap_or_else(|| panic!("{h:?} has a box"));
            assert_eq!(l.hit(centre(r)), Some(h), "{h:?} is on top at its centre");
            assert!(r.x >= l.frame.x && r.right() <= l.frame.right() + 0.01, "{h:?} inside the frame");
        }
        assert_eq!(l.hit((l.frame.x - 5.0, l.frame.y)), None);
        assert_eq!(l.visible, 0..3);
        assert!(l.rect_of(Hit::ScrollUp).is_none(), "no scroll bar for three rows");
    }

    #[test]
    fn buttons_do_not_overlap_and_keep_their_order() {
        let m = Mono::default();
        let mut w = window(1);
        w.buttons = vec![Button::new("Take", true), Button::new("Give up", true), Button::new("Refresh", false)];
        w.quantity = Some(Quantity::new(1, 9));
        let l = layout(&w, &m, SCREEN);
        let b: Vec<Rect> = (0..3).map(|i| l.rect_of(Hit::Button(i)).unwrap()).collect();
        assert!(b[0].right() <= b[1].x && b[1].right() <= b[2].x);
        let more = l.rect_of(Hit::More).unwrap();
        assert!(more.right() <= b[0].x, "the quantity stays left of the buttons");
    }

    #[test]
    fn long_lists_scroll_and_show_a_page() {
        let m = Mono::default();
        let mut w = window(25);
        w.list.scroll = 12;
        let l = layout(&w, &m, SCREEN);
        assert_eq!(l.visible, 12..22);
        assert!(l.rect_of(Hit::Row(11)).is_none() && l.rect_of(Hit::Row(12)).is_some());
        assert!(l.rect_of(Hit::ScrollUp).is_some() && l.rect_of(Hit::ScrollDown).is_some());
        let t = l.rect_of(Hit::ScrollTrack(0)).unwrap();
        assert_eq!(track_share(&l, (t.x + 1.0, t.y)), 0);
        assert_eq!(track_share(&l, (t.x + 1.0, t.bottom())), 1000);
        w.list.scroll = 99;
        assert_eq!(layout(&w, &m, SCREEN).visible, 15..25, "past the end scrolls to the last page");
    }

    #[test]
    fn list_state_selects_moves_and_reveals() {
        let mut s = ListState::default();
        s.move_by(1, 25, 10);
        assert_eq!((s.selected, s.scroll), (Some(0), 0));
        s.select(14, 25, 10);
        assert_eq!((s.selected, s.scroll), (Some(14), 5));
        s.move_by(-20, 25, 10);
        assert_eq!((s.selected, s.scroll), (Some(0), 0));
        s.move_by(99, 25, 10);
        assert_eq!((s.selected, s.scroll), (Some(24), 15));
        s.fit(3, 10);
        assert_eq!((s.selected, s.scroll), (Some(2), 0));
        s.fit(0, 10);
        assert_eq!(s.selected, None);
        s.scroll_to(1000, 25, 10);
        assert_eq!(s.scroll, 15);
        s.scroll_by(-3, 25, 10);
        assert_eq!(s.scroll, 12);
        let mut up = ListState::default();
        up.move_by(-1, 4, 10);
        assert_eq!(up.selected, Some(3), "up from nothing picks the last");
    }

    #[test]
    fn quantity_stays_in_range() {
        let mut q = Quantity::new(1, 12);
        q.step(-5);
        assert_eq!(q.value, 1);
        q.step(10);
        assert_eq!(q.value, 11);
        q.step(10);
        assert_eq!(q.value, 12);
        assert_eq!(Quantity::new(5, 2).value, 2, "an empty range holds its max");
    }

    #[test]
    fn empty_lists_show_their_message_and_rows_cut_long_words() {
        let m = Mono::default();
        let mut w = window(0);
        w.empty = "No certifications held (3 free).".into();
        let l = layout(&w, &m, SCREEN);
        assert!(l.pieces.iter().any(|p| matches!(p, Piece::Text { text, ink: Ink::Dim, .. } if text.starts_with("No certifications"))));
        w.rows = vec![Row::text("A very long name ".repeat(10))];
        let l = layout(&w, &m, SCREEN);
        let hit = l.rect_of(Hit::Row(0)).unwrap();
        assert!(tip_for(&w, &l, &m, Hit::Row(0)).is_some(), "a cut row shows its words as a tooltip");
        assert!(l.pieces.iter().all(|p| match p {
            Piece::Text { text, x, face: FaceKind::Entry, .. } if text.contains("long") => x + m.width(FaceKind::Entry, text) <= hit.right(),
            _ => true,
        }));
    }

    #[test]
    fn a_dragged_window_stays_on_screen_and_tooltips_too() {
        let m = Mono::default();
        let mut w = window(2);
        w.at = Some((5000.0, -40.0));
        let l = layout(&w, &m, SCREEN);
        assert!(l.frame.right() <= SCREEN.0 + 0.01 && l.frame.y >= 0.0);
        let (r, pieces) = tooltip(&m, "Mining 20+; tiers Journeyman 40, Master 70, Grandmaster 90", (SCREEN.0 - 4.0, SCREEN.1 - 4.0), SCREEN);
        assert!(r.right() <= SCREEN.0 && r.bottom() <= SCREEN.1 && r.x >= 0.0 && r.y >= 0.0);
        assert!(pieces.len() >= 3);
    }

    #[test]
    fn item_tooltip_keeps_rarity_color_and_source_backed_fields() {
        let row = Row { text: "Steel Pickaxe".into(), rarity: Some(ItemRarity::Rare), description: None,
            item_attributes: vec!["Tool tier: 3".into(), "Weight: 9".into()], ..Row::default() };
        let (_, pieces) = item_tooltip(&Mono::default(), &row, (500.0, 400.0), SCREEN);
        assert!(pieces.iter().any(|p| matches!(p, Piece::Text { text, ink: Ink::Rare, .. } if text == "Steel Pickaxe")));
        assert!(pieces.iter().any(|p| matches!(p, Piece::Text { text, .. } if text.contains("Description unavailable"))));
        assert!(pieces.iter().any(|p| matches!(p, Piece::Text { text, .. } if text == "Tool tier: 3")));
    }

    #[test]
    fn the_hovered_and_selected_parts_are_lit() {
        let m = Mono::default();
        let mut w = window(3);
        w.list.selected = Some(1);
        w.hover = Some(Hit::Button(0));
        let l = layout(&w, &m, SCREEN);
        let sel = l.rect_of(Hit::Row(1)).unwrap();
        assert!(l.pieces.iter().any(|p| matches!(p, Piece::Fill { rect, ink: Ink::Highlight } if *rect == sel)));
        let b = l.rect_of(Hit::Button(0)).unwrap();
        assert!(l.pieces.iter().any(|p| matches!(p, Piece::Fill { rect, ink: Ink::Highlight } if *rect == b)));
        w.buttons[0].enabled = false;
        let l = layout(&w, &m, SCREEN);
        assert!(!l.pieces.iter().any(|p| matches!(p, Piece::Fill { rect, ink: Ink::Highlight } if *rect == b)), "a disabled button is not lit");
    }
}
