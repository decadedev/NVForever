//! FALLOUT RP's windows, wheel and chat on screen: the kit's pieces (`super::kit::Piece`)
//! drawn in the game's own faces (font 7 for titles and rows, font 3 for small print, or
//! the sharp vector font where the Menu Font row says so, `nvf_play::pause::MenuFont`) and
//! the interface colour (`nvf_play::interface::amber`), as the game's own menus and the
//! quick loot list are.
//!
//! Everything is drawn again only when what it shows changes (the pieces, the interface
//! colour or scale, the font); a frame with nothing new does nothing.
//!
//! Clean room: our own code, written for FALLOUT RP.

use super::kit::{self, FaceKind, Hit, Ink, Measure, Piece};
use super::RpUi;
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use nvf_assets::GameData;
use nvf_play::interface::{amber, at, bc_supported, set_line, u, Face};
use nvf_play::start_menu::Faces;
use std::collections::HashMap;

/// Above the HUD and the quick loot list, under the game's own menus.
const Z: i32 = 60;

/// The game's faces as the kit measures them.
pub struct FaceMeasure<'a>(pub &'a Faces);

impl FaceMeasure<'_> {
    pub fn face(&self, f: FaceKind) -> &Face {
        match f {
            FaceKind::Title => &self.0.title,
            FaceKind::Entry => &self.0.entry,
            FaceKind::Small => &self.0.small,
        }
    }
}

impl Measure for FaceMeasure<'_> {
    fn width(&self, face: FaceKind, text: &str) -> f32 {
        self.face(face).font.width(text)
    }
    fn line(&self, face: FaceKind) -> f32 {
        self.face(face).font.size
    }
}

/// A piece's colour.
pub fn colour(ink: Ink) -> Color {
    match ink {
        Ink::Text | Ink::Selected => amber(255.0),
        Ink::Dim => amber(127.0).with_alpha(0.5),
        Ink::Warn => Color::srgb(1.0, 0.36, 0.26),
        Ink::Common => Color::srgb(0.85, 0.78, 0.63),
        Ink::Uncommon => Color::srgb(0.38, 0.72, 0.42),
        Ink::Rare => Color::srgb(0.30, 0.61, 0.88),
        Ink::Epic => Color::srgb(0.71, 0.48, 0.91),
        Ink::Legendary => Color::srgb(0.96, 0.70, 0.20),
        Ink::Backing => Color::BLACK.with_alpha(0.84),
        Ink::Shade => Color::BLACK.with_alpha(0.42),
        Ink::Frame => amber(200.0),
        Ink::Highlight => amber(255.0).with_alpha(40.0 / 255.0),
        Ink::Track => amber(255.0).with_alpha(0.18),
        Ink::Trace => amber(255.0).with_alpha(0.34),
        Ink::Fill => amber(255.0).with_alpha(0.85),
    }
}

#[derive(Component)]
pub(crate) struct Root;

/// The faces, loaded once (again when the game's data arrives) and in the Menu Font row's
/// choice.
#[derive(Default)]
pub(crate) struct Kit {
    raster: Option<(Faces, bool)>,
    drawn_in: Option<(Faces, bool)>,
}

/// What was drawn last: the pieces, the interface colour, the unit scale (hundredths) and
/// whether in the sharp font.
type Drawn = Option<(Vec<Piece>, [u8; 3], i32, bool)>;

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn draw(
    mut commands: Commands,
    mut ui: ResMut<RpUi>,
    chat: Option<Res<crate::rp::chat::RpChat>>,
    real: Res<Time<Real>>,
    (menu_font, mut fonts): (Option<ResMut<nvf_play::pause::MenuFont>>, Option<ResMut<Assets<bevy::text::Font>>>),
    (data, mut images, formats): (Option<Res<GameData>>, ResMut<Assets<Image>>, Option<Res<CompressedImageFormatSupport>>),
    mut kit: Local<Kit>,
    mut item_images: Local<HashMap<String, Handle<Image>>>,
    mut drawn: Local<Drawn>,
    roots: Query<Entity, With<Root>>,
) {
    let ui = ui.as_mut();
    let caret = if real.elapsed_secs().fract() < 0.5 { "_" } else { " " };
    let chat_lines: Vec<&str> = chat.as_deref().map(|c| c.recent()).unwrap_or_default();
    let typed = chat.as_deref().and_then(|c| c.typed()).map(|t| format!("{t}{caret}"));
    let anything = ui.busy() || !chat_lines.is_empty() || typed.is_some();
    if !anything {
        ui.laid = kit::Laid::default();
        if drawn.take().is_some() {
            for e in &roots {
                commands.entity(e).despawn_related::<Children>();
            }
        }
        return;
    }
    // The faces: the game's (loaded again once its data is there), as the Menu Font row says.
    let has_data = data.is_some();
    if kit.raster.as_ref().is_none_or(|(_, d)| !*d && has_data) {
        kit.raster = Some((Faces::load(data.as_deref(), &mut images, bc_supported(formats.as_deref())), has_data));
        kit.drawn_in = None;
        if roots.is_empty() {
            commands.spawn((Root, Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(Z), Pickable::IGNORE));
        }
        return;
    }
    let mut menu_font = menu_font;
    let sharp = menu_font.as_deref().is_some_and(nvf_play::pause::MenuFont::drawn_sharp);
    if kit.drawn_in.as_ref().is_none_or(|(_, s)| *s != sharp) {
        let raster = &kit.raster.as_ref().expect("loaded above").0;
        let faces = match menu_font.as_deref_mut() {
            Some(m) => m.faces(raster, fonts.as_deref_mut()),
            None => raster.clone(),
        };
        kit.drawn_in = Some((faces, sharp));
    }
    let faces = &kit.drawn_in.as_ref().expect("made above").0;
    let m = FaceMeasure(faces);
    let screen = if ui.screen.1 > 0.0 { ui.screen } else { (960.0 * 16.0 / 9.0, 960.0) };

    let mut pieces = super::chatbox::layout(&chat_lines, typed.as_deref(), &m, screen);
    match ui.open.as_ref() {
        Some(o) => {
            let w = o.window(ui.now);
            let laid = kit::layout(&w, &m, screen);
            pieces.extend(laid.pieces.iter().cloned());
            if let (Some(h), Some(p)) = (super::resting(ui), ui.pointer) {
                if let Hit::Row(i) = h {
                    if let Some(row) = w.rows.get(i).filter(|row| {
                        row.item_icon.is_some() || row.rarity.is_some() || row.description.is_some() || !row.item_attributes.is_empty()
                    }) {
                        pieces.extend(kit::item_tooltip(&m, row, p, screen).1);
                    } else if let Some(tip) = kit::tip_for(&w, &laid, &m, h)
                        .filter(|_| w.workspace.is_none() || laid.frame.w < 920.0) {
                        pieces.extend(kit::tooltip(&m, &tip, p, screen).1);
                    }
                } else if let Some(tip) = kit::tip_for(&w, &laid, &m, h) {
                    pieces.extend(kit::tooltip(&m, &tip, p, screen).1);
                }
            }
            if ui.laid != laid {
                ui.laid = laid;
            }
        }
        None => ui.laid = kit::Laid::default(),
    }
    if let Some((ring, w)) = ui.wheel.as_ref() {
        let title = match ring {
            super::Ring::Actions => "Actions",
            super::Ring::Emotes => "Emotes",
        };
        pieces.extend(super::wheel::layout(w, title, "Point at one", &m, screen));
    }
    let key = (pieces, nvf_play::interface::hud_rgb(), (nvf_play::interface::unit_scale() * 100.0).round() as i32, sharp);
    if drawn.as_ref() == Some(&key) {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn_related::<Children>();
        let pieces = key.0.clone();
        let faces = faces.clone();
        commands.entity(e).with_children(|p| spawn(p, &pieces, &faces, &mut images, &mut item_images));
    }
    *drawn = Some(key);
}

fn spawn(p: &mut ChildSpawnerCommands, pieces: &[Piece], faces: &Faces, images: &mut Assets<Image>, cache: &mut HashMap<String, Handle<Image>>) {
    let m = FaceMeasure(faces);
    for piece in pieces {
        match piece {
            Piece::Fill { rect, ink } => {
                p.spawn((at(rect.x, rect.y, rect.w, rect.h), BackgroundColor(colour(*ink)), Pickable::IGNORE));
            }
            Piece::Frame { rect, ink, line } => {
                p.spawn((Node { border: UiRect::all(u(*line)), ..at(rect.x, rect.y, rect.w, rect.h) }, BorderColor::all(colour(*ink)), Pickable::IGNORE));
            }
            Piece::Image { key, rect } => {
                let handle = cache.entry(key.clone()).or_insert_with(|| {
                    let Some(bytes) = super::item_ui::icon_bytes(key) else { return Handle::default() };
                    match Image::from_buffer(bytes, bevy::image::ImageType::Extension("png"), default(), true, default(), default()) {
                        Ok(image) => images.add(image),
                        Err(error) => { warn!("RP item icon {key}: {error}"); Handle::default() }
                    }
                }).clone();
                if handle != Handle::default() {
                    p.spawn((at(rect.x, rect.y, rect.w, rect.h), ImageNode { image_mode: NodeImageMode::Stretch, ..ImageNode::new(handle) }, Pickable::IGNORE));
                }
            }
            Piece::Text { text, x, top, face, ink } => {
                let f = m.face(*face);
                if let Some(line) = f.font.lines(text, None).into_iter().next() {
                    let base = nvf_play::start_menu::base_in(f, f.font.size);
                    set_line(p, f, &line, *x, top + base, colour(*ink));
                }
            }
        }
    }
}
