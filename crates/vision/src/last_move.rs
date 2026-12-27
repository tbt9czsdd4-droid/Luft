//! Side to move from the marked squares of the last move.
//!
//! Websites and chess programs colour the two squares of the last move. The piece on one of them
//! has just moved, so the other side is to move. Anything else that is marked gives no answer,
//! because no answer is better than a wrong one.

use luft_core::{Board, Color, File, Rank, Role, Square};

use crate::image_buf::{BoardRect, RgbaImage};
use crate::tiles::composite_rgb;

pub(crate) type Rgb = [f32; 3];

/// A square is divided into this many cells per side, and the second cell from the edge is looked
/// at all around: inside the line between two squares, and mostly beside the piece.
const CELLS: usize = 16;
const RING: usize = 4 * (CELLS - 3);
/// A mark is at least this far from the usual colour (distance in RGB, 0 to 441).
const MIN_DIFFERENCE: f32 = 20.0;
/// On boards with a texture or a shadow, a mark must also stand out from the usual differences.
const USUAL_DIFFERENCES: f32 = 4.0;
/// A square with at least this part of its ring in the usual colour is not marked. The rest can be
/// covered by a wide piece, text, an arrow, or a circle.
const USUAL_PART: f32 = 0.15;
/// At least this part of the ring of a marked square has the same colour.
const MARKED_PART: f32 = 0.40;

/// Squares of the picture (row by row from the top left) whose background is not the usual colour
/// of the light or dark squares.
pub(crate) fn marked_squares(image: &RgbaImage, rect: BoardRect) -> [bool; 64] {
    let rings: Vec<Vec<Rgb>> = (0..64)
        .map(|index| ring_colours(image, rect, index / 8, index % 8))
        .collect();
    let mut marked = [false; 64];
    for parity in 0..2 {
        let of_colour = || (0..64).filter(move |index| (index / 8 + index % 8) % 2 == parity);
        let all: Vec<Rgb> = of_colour().flat_map(|index| rings[index].clone()).collect();
        let usual = middle_colour(&all);
        let spread = median(all.iter().map(|&rgb| distance(rgb, usual)).collect());
        let limit = MIN_DIFFERENCE.max(USUAL_DIFFERENCES * spread);
        for index in of_colour() {
            let ring = &rings[index];
            let part_like = |colour| {
                ring.iter()
                    .filter(|&&rgb| distance(rgb, colour) <= limit)
                    .count() as f32
                    / ring.len() as f32
            };
            marked[index] = part_like(usual) < USUAL_PART
                && ring
                    .iter()
                    .any(|&rgb| distance(rgb, usual) > limit && part_like(rgb) >= MARKED_PART);
        }
    }
    marked
}

/// The side that made the last move, if exactly its squares are marked.
pub(crate) fn last_mover(board: &Board, marked: &[Square]) -> Option<Color> {
    if let Some(color) = Color::ALL
        .into_iter()
        .find(|&color| has_castled(board, marked, color))
    {
        return Some(color);
    }
    let &[a, b] = marked else {
        return None;
    };
    let (from, to) = match (board.piece_at(a), board.piece_at(b)) {
        (None, Some(_)) => (a, b),
        (Some(_), None) => (b, a),
        _ => return None,
    };
    let color = board.color_at(to)?;
    can_have_moved(board, from, to).then_some(color)
}

/// Programs mark the king's two squares, its square and the rook's, or all four.
fn has_castled(board: &Board, marked: &[Square], color: Color) -> bool {
    let rank = color.fold_wb(Rank::First, Rank::Eighth);
    let is =
        |file, role: Role| board.piece_at(Square::from_coords(file, rank)) == Some(role.of(color));
    [(File::G, File::F, File::H), (File::C, File::D, File::A)]
        .into_iter()
        .any(|(king, rook, corner)| {
            let [start, king_to, rook_to, rook_from] =
                [File::E, king, rook, corner].map(|file| Square::from_coords(file, rank));
            is(king, Role::King)
                && is(rook, Role::Rook)
                && marked.contains(&start)
                && (marked.contains(&king_to) || marked.contains(&rook_from))
                && marked
                    .iter()
                    .all(|square| [start, king_to, rook_to, rook_from].contains(square))
        })
}

/// Whether the piece on `to` can have come from the empty square `from` in one move.
fn can_have_moved(board: &Board, from: Square, to: Square) -> bool {
    let Some(piece) = board.piece_at(to) else {
        return false;
    };
    let files = (from.file() as i32 - to.file() as i32).abs();
    let forward = (to.rank() as i32 - from.rank() as i32) * piece.color.fold_wb(1, -1);
    let start = piece.color.fold_wb(Rank::Second, Rank::Seventh);
    let last = piece.color.fold_wb(Rank::Eighth, Rank::First);
    let promoted = to.rank() == last && forward == 1 && files <= 1;
    match piece.role {
        Role::Pawn => {
            (forward == 1 && files <= 1) || (forward == 2 && files == 0 && from.rank() == start)
        }
        Role::King => board.attacks_from(to).contains(from),
        _ => promoted || board.attacks_from(to).contains(from),
    }
}

/// Mean colours of the cells around the edge of a square.
fn ring_colours(image: &RgbaImage, rect: BoardRect, row: usize, col: usize) -> Vec<Rgb> {
    let cell = |start: u32, length: u32, square: usize, index: usize| {
        let size = length as f32 / (8 * CELLS) as f32;
        let from = start as f32 + (square * CELLS + index) as f32 * size;
        (from, from + size)
    };
    let (near, far) = (1, CELLS - 2);
    let mut colours = Vec::with_capacity(RING);
    for y in near..=far {
        for x in near..=far {
            if [near, far].contains(&x) || [near, far].contains(&y) {
                colours.push(mean_colour(
                    image,
                    cell(rect.x, rect.width, col, x),
                    cell(rect.y, rect.height, row, y),
                ));
            }
        }
    }
    colours
}

fn mean_colour(image: &RgbaImage, x: (f32, f32), y: (f32, f32)) -> Rgb {
    let pixels = |(start, end): (f32, f32)| {
        let start = start.round() as u32;
        start..(end.round() as u32).max(start + 1)
    };
    let mut sum = [0.0_f32; 3];
    let mut count = 0.0_f32;
    for py in pixels(y) {
        for px in pixels(x) {
            let rgb = composite_rgb(image.pixel_clamped(px, py));
            for (total, value) in sum.iter_mut().zip(rgb) {
                *total += value;
            }
            count += 1.0;
        }
    }
    sum.map(|total| total / count)
}

/// The middle value of each channel, so that single other colours do not count.
pub(crate) fn middle_colour(colours: &[Rgb]) -> Rgb {
    std::array::from_fn(|channel| median(colours.iter().map(|rgb| rgb[channel]).collect()))
}

pub(crate) fn distance(a: Rgb, b: Rgb) -> f32 {
    std::iter::zip(a, b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        .sqrt()
}

pub(crate) fn median(mut values: Vec<f32>) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const SIDE: u32 = 40;
    const LIGHT: [u8; 3] = [240, 217, 181];
    const DARK: [u8; 3] = [181, 136, 99];
    const MARK: [u8; 3] = [155, 199, 0];

    fn board(pieces: &str) -> Board {
        Board::from_ascii_board_fen(pieces.as_bytes()).expect("board")
    }

    fn squares(names: &str) -> Vec<Square> {
        names
            .split_whitespace()
            .map(|name| name.parse().expect("square"))
            .collect()
    }

    /// Row and column of a square in the picture.
    fn place(square: Square, white_below: bool) -> (u32, u32) {
        let (rank, file) = (square.rank() as u32, square.file() as u32);
        if white_below {
            (7 - rank, file)
        } else {
            (rank, 7 - file)
        }
    }

    /// A board with pieces as wide as those of real sets, on a page with a margin.
    pub(crate) fn drawn_board(
        pieces: &str,
        marked: &str,
        white_below: bool,
    ) -> (RgbaImage, BoardRect) {
        let (board, marked) = (board(pieces), squares(marked));
        let (margin, side) = (15, 8 * SIDE);
        let size = side + 2 * margin;
        let mut rgba = vec![255_u8; (size * size * 4) as usize];
        for square in Square::ALL {
            let (row, col) = place(square, white_below);
            let mut ground = if (row + col) % 2 == 0 { LIGHT } else { DARK };
            if marked.contains(&square) {
                ground = std::array::from_fn(|c| {
                    ((u16::from(ground[c]) * 55 + u16::from(MARK[c]) * 45) / 100) as u8
                });
            }
            let piece = board
                .color_at(square)
                .map(|color| color.fold_wb([250; 3], [30; 3]));
            for y in 0..SIDE {
                for x in 0..SIDE {
                    // A foot along the lower edge, and a body that is narrow at the top.
                    let covered = (y > 33 && (3..37).contains(&x))
                        || (y > 5 && (15 - y / 4..25 + y / 4).contains(&x));
                    let rgb = piece.filter(|_| covered).unwrap_or(ground);
                    let at = ((margin + row * SIDE + y) * size + margin + col * SIDE + x) * 4;
                    rgba[at as usize..at as usize + 3].copy_from_slice(&rgb);
                }
            }
        }
        let rect = BoardRect {
            x: margin,
            y: margin,
            width: side,
            height: side,
        };
        (
            RgbaImage::from_rgba(size, size, rgba).expect("picture"),
            rect,
        )
    }

    /// Paints every pixel of the board for which `covers` is true, with places in squares.
    pub(crate) fn paint(
        (image, rect): (RgbaImage, BoardRect),
        colour: [u8; 3],
        covers: impl Fn(f32, f32) -> bool,
    ) -> (RgbaImage, BoardRect) {
        let mut rgba = image.as_rgba().to_vec();
        for y in 0..rect.height {
            for x in 0..rect.width {
                if covers(x as f32 / SIDE as f32, y as f32 / SIDE as f32) {
                    let at = (((rect.y + y) * image.width() + rect.x + x) * 4) as usize;
                    rgba[at..at + 3].copy_from_slice(&colour);
                }
            }
        }
        let image = RgbaImage::from_rgba(image.width(), image.height(), rgba).expect("picture");
        (image, rect)
    }

    fn found((image, rect): &(RgbaImage, BoardRect), white_below: bool) -> Vec<Square> {
        let marked = marked_squares(image, *rect);
        Square::ALL
            .into_iter()
            .filter(|&square| {
                let (row, col) = place(square, white_below);
                marked[(row * 8 + col) as usize]
            })
            .collect()
    }

    #[test]
    fn the_marked_squares_tell_who_moved_from_both_sides() {
        use Color::{Black, White};
        let cases = [
            (
                "a pawn",
                "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
                "e2 e4",
                White,
            ),
            (
                "a pawn of Black",
                "rnbqkbnr/pp1ppppp/8/2p5/4P3/8/PPPP1PPP/RNBQKBNR",
                "c7 c5",
                Black,
            ),
            (
                "a knight",
                "rnbqkbnr/pp1ppppp/8/2p5/4P3/5N2/PPPP1PPP/RNBQKB1R",
                "g1 f3",
                White,
            ),
            (
                "a capture",
                "rnb1kbnr/ppp1pppp/8/3q4/8/8/PPPP1PPP/RNBQKBNR",
                "d8 d5",
                Black,
            ),
            (
                "a pawn capture",
                "rnbqkbnr/ppp1pppp/8/3P4/8/8/PPPP1PPP/RNBQKBNR",
                "e4 d5",
                White,
            ),
            (
                "en passant",
                "rnbqkbnr/ppp2ppp/3Pp3/8/8/8/PPP1PPPP/RNBQKBNR",
                "e5 d6",
                White,
            ),
            ("a promotion", "3Nk3/8/8/8/8/8/8/4K3", "c7 d8", White),
            (
                "O-O",
                "r1bqk1nr/pppp1ppp/2n5/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1",
                "e1 g1",
                White,
            ),
            (
                "O-O by rook",
                "r1bqk1nr/pppp1ppp/2n5/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1",
                "e1 h1",
                White,
            ),
            (
                "O-O-O, all four",
                "2kr1bnr/pppqpppp/2n5/3p4/3P4/2N5/PPP1PPPP/R2QKBNR",
                "e8 d8 c8 a8",
                Black,
            ),
        ];
        for (name, pieces, marked, mover) in cases {
            for white_below in [true, false] {
                let mut expected = squares(marked);
                expected.sort_unstable();
                let found = found(&drawn_board(pieces, marked, white_below), white_below);
                assert_eq!(found, expected, "{name}");
                assert_eq!(last_mover(&board(pieces), &found), Some(mover), "{name}");
            }
        }
    }

    #[test]
    fn other_marks_give_no_answer() {
        let pieces = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR";
        for marked in [
            "", "e4", "e2", "e2 e4 d5",
            // Two pieces, two empty squares, and a move that does not exist.
            "d2 d7", "c4 c5", "e3 a1", // A pawn does not go back.
            "e5 e4",
        ] {
            let found = found(&drawn_board(pieces, marked, true), true);
            assert_eq!(found.len(), squares(marked).len(), "{marked:?}");
            assert_eq!(last_mover(&board(pieces), &found), None, "{marked:?}");
        }
        // Castling marks only squares of one side.
        let castled = board("4k3/8/8/8/8/8/8/5RK1");
        assert_eq!(last_mover(&castled, &squares("e1 g1 h1 a1")), None);
    }

    #[test]
    fn arrows_and_circles_are_no_marks() {
        let pieces = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR";
        let colour = [240, 90, 70];
        let arrow = |x: f32, y: f32| (3.38..3.62).contains(&x) && (1.5..6.5).contains(&y);
        let circle = |x: f32, y: f32| {
            let radius = (x - 2.5).hypot(y - 4.5);
            (0.41..0.48).contains(&radius)
        };
        for marked in ["", "e2 e4"] {
            let picture = paint(drawn_board(pieces, marked, true), colour, |x, y| {
                arrow(x, y) || circle(x, y)
            });
            assert_eq!(found(&picture, true), squares(marked));
        }
    }

    #[test]
    fn a_window_over_the_board_is_no_last_move() {
        let pieces = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR";
        let picture = paint(drawn_board(pieces, "e2 e4", true), [250; 3], |x, y| {
            (1.2..5.1).contains(&x) && (2.1..5.8).contains(&y)
        });
        assert_eq!(last_mover(&board(pieces), &found(&picture, true)), None);
    }
}
