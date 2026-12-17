//! User board drawings: Lichess modifier-to-colour mapping, palette, and 800x800 SVG path
//! geometry for user-drawn arrows and square-highlight circles.
//!
//! Rendered on Layer 4 (beneath engine arrows on Layer 5) so user annotations remain legible
//! even when an engine arrow shares the same squares.

use luft_core::{BoardDrawing, DrawingColor, Square};

use crate::arrows::ARROW_VIEWBOX_SIZE;
use crate::board::square_to_grid;

const SQUARE_SIZE: f32 = ARROW_VIEWBOX_SIZE / 8.0;

/// Alpha for committed user drawings (~78% opacity, slightly bolder than engine arrows at 70%).
pub const USER_DRAWING_ALPHA: u8 = 200;

/// Alpha for the live right-drag preview before the mouse button is released (~55% opacity).
pub const USER_DRAWING_PREVIEW_ALPHA: u8 = 140;

/// Shaft width of a user-drawn arrow in 800x800 viewbox units (14% of a square).
pub const USER_ARROW_WIDTH: f32 = 14.0;
const USER_ARROW_HEAD_LENGTH: f32 = 34.0;
const USER_ARROW_HEAD_HALF_BASE: f32 = 22.0;
const USER_ARROW_START_INSET: f32 = 12.0;
const USER_ARROW_TIP_GAP: f32 = 10.0;

/// Outer and inner radii of a user-drawn square highlight ring in 800x800 viewbox units.
const USER_CIRCLE_OUTER_RADIUS: f32 = 46.5;
const USER_CIRCLE_INNER_RADIUS: f32 = 37.5;

/// Lichess / Chessground RGB colour (`0xRRGGBB`) for each [`DrawingColor`].
#[must_use]
pub const fn drawing_color_rgb(color: DrawingColor) -> u32 {
    match color {
        DrawingColor::Green => 0x15_78_1b,
        DrawingColor::Red => 0x88_20_20,
        DrawingColor::Blue => 0x00_30_88,
        DrawingColor::Yellow => 0xe6_8f_00,
    }
}

/// Resolve keyboard modifiers held on right-button press into a Lichess [`DrawingColor`].
///
/// - Plain right-click/drag -> Green
/// - `Shift` or `Ctrl`/`Cmd` -> Red
/// - `Alt` -> Blue
/// - `Shift`/`Ctrl`/`Cmd` + `Alt` -> Yellow
#[must_use]
pub const fn drawing_color_from_modifiers(
    ctrl: bool,
    meta: bool,
    alt: bool,
    shift: bool,
) -> DrawingColor {
    let shift_or_primary = shift || ctrl || meta;
    match (shift_or_primary, alt) {
        (false, false) => DrawingColor::Green,
        (true, false) => DrawingColor::Red,
        (false, true) => DrawingColor::Blue,
        (true, true) => DrawingColor::Yellow,
    }
}

/// One projected user drawing ready for Slint's Layer 4 `Path` repeater.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDrawingPath {
    /// SVG path commands in the 800x800 board viewbox.
    pub commands: String,
    /// `0xRRGGBB` colour from [`drawing_color_rgb`].
    pub rgb: u32,
    /// Fill alpha (`USER_DRAWING_ALPHA` or `USER_DRAWING_PREVIEW_ALPHA`).
    pub alpha: u8,
}

impl UserDrawingPath {
    /// Packed `0xAARRGGBB` colour suitable for `slint::Color::from_argb_encoded`.
    #[must_use]
    pub const fn argb(&self) -> u32 {
        (self.alpha as u32) << 24 | (self.rgb & 0x00ff_ffff)
    }
}

/// Build a single closed SVG path outline (round tail, shaft, pointed head) for a user arrow
/// in the 800x800 board viewbox. Returns `None` when `from == to`.
#[must_use]
pub fn user_arrow_path(from: Square, to: Square, flipped: bool) -> Option<String> {
    if from == to {
        return None;
    }
    let (x1, y1) = square_centre(from, flipped);
    let (x2, y2) = square_centre(to, flipped);
    let dx = x2 - x1;
    let dy = y2 - y1;
    let length = dx.hypot(dy);
    if length <= USER_ARROW_TIP_GAP + 1.0 {
        return None;
    }

    let (ux, uy) = (dx / length, dy / length);
    // Left-hand normal in screen coordinates (y points down).
    let (nx, ny) = (-uy, ux);

    let half = USER_ARROW_WIDTH / 2.0;
    let start_inset = USER_ARROW_START_INSET.min(length * 0.2);
    let tip_gap = USER_ARROW_TIP_GAP.min(length * 0.15);
    let usable = (length - start_inset - tip_gap).max(1.0);
    let head_length = USER_ARROW_HEAD_LENGTH.min(usable * 0.55);
    let half_base = USER_ARROW_HEAD_HALF_BASE;

    let (sx, sy) = (x1 + ux * start_inset, y1 + uy * start_inset);
    let (tx, ty) = (x2 - ux * tip_gap, y2 - uy * tip_gap);
    let (bx, by) = (tx - ux * head_length, ty - uy * head_length);

    let pt = |x: f32, y: f32| format!("{x:.1} {y:.1}");
    Some(format!(
        "M {} L {} L {} L {} L {} L {} A {half:.1} {half:.1} 0 0 0 {} Z",
        pt(bx + nx * half, by + ny * half),
        pt(bx + nx * half_base, by + ny * half_base),
        pt(tx, ty),
        pt(bx - nx * half_base, by - ny * half_base),
        pt(bx - nx * half, by - ny * half),
        pt(sx - nx * half, sy - ny * half),
        pt(sx + nx * half, sy + ny * half),
    ))
}

/// Build an SVG path for a square highlight ring (two concentric circles with opposite winding
/// so the hole is preserved under both non-zero and even-odd fill rules).
#[must_use]
pub fn user_circle_path(square: Square, flipped: bool) -> String {
    let (cx, cy) = square_centre(square, flipped);
    let outer = USER_CIRCLE_OUTER_RADIUS;
    let inner = USER_CIRCLE_INNER_RADIUS;
    format!(
        "M {ox1:.1} {cy:.1} A {outer:.1} {outer:.1} 0 1 0 {ox2:.1} {cy:.1} A {outer:.1} {outer:.1} 0 1 0 {ox1:.1} {cy:.1} Z \
         M {ix1:.1} {cy:.1} A {inner:.1} {inner:.1} 0 1 1 {ix2:.1} {cy:.1} A {inner:.1} {inner:.1} 0 1 1 {ix1:.1} {cy:.1} Z",
        ox1 = cx - outer,
        ox2 = cx + outer,
        ix1 = cx - inner,
        ix2 = cx + inner,
    )
}

/// Project committed per-node `drawings` plus an optional live drag `preview` into paint-ordered
/// Layer 4 paths (committed circles, then committed arrows, then live preview on top).
#[must_use]
pub fn project_user_drawings(
    drawings: &[BoardDrawing],
    preview: Option<BoardDrawing>,
    flipped: bool,
) -> Vec<UserDrawingPath> {
    let mut out = Vec::with_capacity(drawings.len() + usize::from(preview.is_some()));

    for &drawing in drawings {
        if let BoardDrawing::Circle { color, square } = drawing {
            out.push(UserDrawingPath {
                commands: user_circle_path(square, flipped),
                rgb: drawing_color_rgb(color),
                alpha: USER_DRAWING_ALPHA,
            });
        }
    }

    for &drawing in drawings {
        if let BoardDrawing::Arrow { color, from, to } = drawing
            && let Some(commands) = user_arrow_path(from, to, flipped)
        {
            out.push(UserDrawingPath {
                commands,
                rgb: drawing_color_rgb(color),
                alpha: USER_DRAWING_ALPHA,
            });
        }
    }

    if let Some(shape) = preview
        && let Some(path) = drawing_to_path(shape, USER_DRAWING_PREVIEW_ALPHA, flipped)
    {
        out.push(path);
    }

    out
}

fn drawing_to_path(drawing: BoardDrawing, alpha: u8, flipped: bool) -> Option<UserDrawingPath> {
    match drawing {
        BoardDrawing::Circle { color, square } => Some(UserDrawingPath {
            commands: user_circle_path(square, flipped),
            rgb: drawing_color_rgb(color),
            alpha,
        }),
        BoardDrawing::Arrow { color, from, to } => Some(UserDrawingPath {
            commands: user_arrow_path(from, to, flipped)?,
            rgb: drawing_color_rgb(color),
            alpha,
        }),
    }
}

fn square_centre(square: Square, flipped: bool) -> (f32, f32) {
    let (col, row) = square_to_grid(square, flipped);
    (
        (f32::from(col) + 0.5) * SQUARE_SIZE,
        (f32::from(row) + 0.5) * SQUARE_SIZE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lichess_modifier_colours_cover_all_combinations() {
        assert_eq!(
            drawing_color_from_modifiers(false, false, false, false),
            DrawingColor::Green
        );
        assert_eq!(
            drawing_color_from_modifiers(false, false, false, true),
            DrawingColor::Red
        );
        assert_eq!(
            drawing_color_from_modifiers(true, false, false, false),
            DrawingColor::Red
        );
        assert_eq!(
            drawing_color_from_modifiers(false, true, false, false),
            DrawingColor::Red
        );
        assert_eq!(
            drawing_color_from_modifiers(false, false, true, false),
            DrawingColor::Blue
        );
        assert_eq!(
            drawing_color_from_modifiers(false, false, true, true),
            DrawingColor::Yellow
        );
        assert_eq!(
            drawing_color_from_modifiers(true, false, true, false),
            DrawingColor::Yellow
        );
        assert_eq!(
            drawing_color_from_modifiers(false, true, true, false),
            DrawingColor::Yellow
        );

        assert_eq!(drawing_color_rgb(DrawingColor::Green), 0x15_78_1b);
        assert_eq!(drawing_color_rgb(DrawingColor::Red), 0x88_20_20);
        assert_eq!(drawing_color_rgb(DrawingColor::Blue), 0x00_30_88);
        assert_eq!(drawing_color_rgb(DrawingColor::Yellow), 0xe6_8f_00);
    }

    #[test]
    fn user_arrow_and_circle_geometry_follow_board_orientation() {
        assert_eq!(user_arrow_path(Square::E2, Square::E2, false), None);

        let normal_arrow = user_arrow_path(Square::E2, Square::E4, false).expect("arrow");
        let flipped_arrow = user_arrow_path(Square::E2, Square::E4, true).expect("flipped arrow");
        assert!(normal_arrow.starts_with("M "));
        assert!(normal_arrow.ends_with(" Z"));
        assert!(normal_arrow.contains(" A "));
        assert_ne!(normal_arrow, flipped_arrow);

        // e4 unflipped: col 4, row 4 -> centre (450, 450). Flipped: col 3, row 3 -> (350, 350).
        let normal_circle = user_circle_path(Square::E4, false);
        let flipped_circle = user_circle_path(Square::E4, true);
        assert!(normal_circle.contains("450.0"));
        assert!(flipped_circle.contains("350.0"));
        // Opposite arc sweep flags (0 for outer, 1 for inner) keep the ring hollow.
        assert!(normal_circle.contains(" 0 1 0 "));
        assert!(normal_circle.contains(" 0 1 1 "));
    }

    #[test]
    fn projection_paints_circles_underneath_arrows_and_preview_on_top() {
        let drawings = vec![
            BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::E2,
                to: Square::E4,
            },
            BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            },
        ];
        let preview = Some(BoardDrawing::Arrow {
            color: DrawingColor::Blue,
            from: Square::G1,
            to: Square::F3,
        });

        let paths = project_user_drawings(&drawings, preview, false);
        assert_eq!(paths.len(), 3);
        // 1st: committed green circle
        assert_eq!(paths[0].rgb, drawing_color_rgb(DrawingColor::Green));
        assert_eq!(paths[0].alpha, USER_DRAWING_ALPHA);
        assert_eq!(paths[0].commands, user_circle_path(Square::E4, false));
        // 2nd: committed red arrow
        assert_eq!(paths[1].rgb, drawing_color_rgb(DrawingColor::Red));
        assert_eq!(paths[1].alpha, USER_DRAWING_ALPHA);
        // 3rd: live blue preview arrow with lower alpha
        assert_eq!(paths[2].rgb, drawing_color_rgb(DrawingColor::Blue));
        assert_eq!(paths[2].alpha, USER_DRAWING_PREVIEW_ALPHA);
        assert_eq!(paths[2].argb(), 0x8c_00_30_88);
    }
}
