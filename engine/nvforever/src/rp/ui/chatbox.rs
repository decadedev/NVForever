//! FALLOUT RP's chat box as drawn (BACKLOG A6): the lines and the line being typed, laid
//! out in the game's own faces and the interface colour like the RP windows (`super::kit`).
//! The box itself (what is sent, kept, recalled) is `crate::rp::chat`; this is only where
//! its words go. No Bevy here.
//!
//! - Bottom left, above the HUD's health bar, [`WIDTH`] units wide; the newest line lowest.
//! - Closed: the recent lines on a light shade, no frame. Open: a framed backing like the
//!   windows', the kept lines and the typed line under them.
//! - Lines wrap at spaces; at most [`LINES`] wrapped lines show, the newest.
//!
//! Clean room: our own design, written for FALLOUT RP.

use super::kit::{wrap, FaceKind, Ink, Measure, Piece, Rect};

pub const LEFT: f32 = 30.0;
/// The box's foot, from the screen's foot (clear of the HUD's bottom left).
pub const FOOT: f32 = 190.0;
pub const WIDTH: f32 = 640.0;
pub const LINES: usize = 9;
const PAD: f32 = 8.0;

/// The chat laid out on a screen `screen` units across and high: `lines` oldest first,
/// `typed` the line being typed with its caret when the box is open.
pub fn layout(lines: &[&str], typed: Option<&str>, m: &dyn Measure, screen: (f32, f32)) -> Vec<Piece> {
    let width = WIDTH.min(screen.0 - 2.0 * LEFT).max(200.0);
    let text_w = width - 2.0 * PAD;
    let step = m.line(FaceKind::Small);
    let mut wrapped: Vec<String> = lines.iter().flat_map(|l| wrap(m, FaceKind::Small, l, text_w)).collect();
    let from = wrapped.len().saturating_sub(LINES);
    wrapped.drain(..from);
    if wrapped.is_empty() && typed.is_none() {
        return Vec::new();
    }
    let input_h = if typed.is_some() { step + 2.0 * PAD } else { 0.0 };
    let lines_h = step * wrapped.len() as f32;
    let foot = screen.1 - FOOT;
    let top = foot - input_h - lines_h - if wrapped.is_empty() { 0.0 } else { 2.0 * PAD };
    let mut out = Vec::new();
    match typed {
        Some(t) => {
            let all = Rect::new(LEFT, top, width, foot - top);
            out.push(Piece::Fill { rect: all, ink: Ink::Backing });
            out.push(Piece::Frame { rect: all, ink: Ink::Frame, line: 2.0 });
            let field = Rect::new(LEFT, foot - input_h, width, input_h);
            out.push(Piece::Frame { rect: field, ink: Ink::Frame, line: 2.0 });
            let shown = super::kit::fit_end(m, FaceKind::Small, &format!("Say: {t}"), text_w);
            out.push(Piece::Text { text: shown, x: LEFT + PAD, top: field.y + PAD, face: FaceKind::Small, ink: Ink::Text });
        }
        None => {
            out.push(Piece::Fill { rect: Rect::new(LEFT, top, width, foot - top), ink: Ink::Shade });
        }
    }
    let first = top + PAD;
    for (i, l) in wrapped.into_iter().enumerate() {
        let ink = if l.starts_with("[Server]") { Ink::Warn } else { Ink::Text };
        out.push(Piece::Text { text: l, x: LEFT + PAD, top: first + step * i as f32, face: FaceKind::Small, ink });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::kit::Mono;
    use super::*;

    const SCREEN: (f32, f32) = (1706.0, 960.0);

    fn texts(p: &[Piece]) -> Vec<String> {
        p.iter().filter_map(|p| if let Piece::Text { text, .. } = p { Some(text.clone()) } else { None }).collect()
    }

    #[test]
    fn nothing_to_show_draws_nothing() {
        assert!(layout(&[], None, &Mono::default(), SCREEN).is_empty());
    }

    #[test]
    fn closed_shows_the_newest_lines_without_a_frame() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let p = layout(&refs, None, &Mono::default(), SCREEN);
        let t = texts(&p);
        assert_eq!(t.len(), LINES);
        assert_eq!(t.last().unwrap(), "line 19");
        assert!(!p.iter().any(|p| matches!(p, Piece::Frame { .. })));
    }

    #[test]
    fn open_shows_the_typed_line_last_in_a_frame() {
        let p = layout(&["Ada: hi"], Some("hello_"), &Mono::default(), SCREEN);
        let t = texts(&p);
        assert_eq!(t, vec!["Say: hello_".to_string(), "Ada: hi".to_string()]);
        assert!(p.iter().any(|p| matches!(p, Piece::Frame { .. })));
        // The typed line is below the lines.
        let top = |s: &str| p.iter().find_map(|p| if let Piece::Text { text, top, .. } = p { (text == s).then_some(*top) } else { None }).unwrap();
        assert!(top("Say: hello_") > top("Ada: hi"));
    }

    #[test]
    fn long_lines_wrap_and_server_lines_warn() {
        let long = "word ".repeat(60);
        let p = layout(&[long.trim(), "[Server] Restart in 5"], None, &Mono::default(), SCREEN);
        assert!(texts(&p).len() > 2);
        assert!(p.iter().any(|p| matches!(p, Piece::Text { ink: Ink::Warn, .. })));
    }

    #[test]
    fn a_long_typed_line_keeps_its_end() {
        let typed = format!("{}END_", "x".repeat(200));
        let p = layout(&[], Some(&typed), &Mono::default(), SCREEN);
        assert!(texts(&p)[0].ends_with("END_"));
    }
}
