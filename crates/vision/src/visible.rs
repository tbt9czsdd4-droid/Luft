//! Whether the empty squares look like a board.
//!
//! The piece network reads a square under a window as empty. But a window covers light and dark
//! squares with the same colour, and a picture covers them with many. If the light and dark squares
//! are swapped, the board was cut out one square off.

use crate::last_move::{Rgb, distance, median, middle_colour};
use crate::tiles::RgbTile;

/// A square is divided into this many cells per side, and the outer two are left out, because they
/// can show the next square or a line.
const CELLS: usize = 16;
const MARGIN: usize = 2;
/// The colour of a square is the middle one of 3 x 3 blocks of cells, so that a dot for a legal
/// move or a thin arrow does not change it.
const BLOCK: usize = (CELLS - 2 * MARGIN) / 3;

// Colours are compared with the difference between the light and the dark squares. The limits were
// chosen on 6,800 drawn boards (M22.10 in `DECISIONS.md`).
/// Two empty squares side by side that differ by less than this part of it are covered.
const SAME_COLOUR: f32 = 0.25;
/// An empty square that differs by more than this part from the others of its colour is marked or
/// covered. The second number is the least difference, for boards with little contrast.
const OTHER_COLOUR: (f32, f32) = (0.35, 20.0);
/// A cell belongs to the colour of its square up to this difference.
const OWN_COLOUR: (f32, f32) = (0.5, 25.0);
/// A marked square has its own colour on at least this part of it. A picture has not.
const PLAIN_PART: f32 = 0.6;

/// What the empty squares tell, row by row from the top left of the picture.
pub(crate) struct Ground {
    /// Squares that something else covers.
    pub covered: [bool; 64],
    /// The square at the bottom right is a light one, as on every chessboard.
    pub light_on_right: bool,
}

/// Look at the squares that were read as empty.
pub(crate) fn look_at_ground(tiles: &[RgbTile], empty: &[bool; 64]) -> Ground {
    let mut ground = Ground {
        covered: [false; 64],
        light_on_right: true,
    };
    let cells: Vec<Vec<Rgb>> = tiles.iter().map(inner_cells).collect();
    let colours: Vec<Rgb> = cells.iter().map(|cells| square_colour(cells)).collect();
    let is_empty = |index: usize| empty[index] && index < colours.len();
    let usual = [0, 1].map(|parity| {
        let of_colour: Vec<Rgb> = (0..64)
            .filter(|&index| parity_of(index) == parity && is_empty(index))
            .map(|index| colours[index])
            .collect();
        (!of_colour.is_empty()).then(|| middle_colour(&of_colour))
    });
    let [Some(like_corner), Some(other)] = usual else {
        return ground;
    };
    ground.light_on_right = brightness(like_corner) >= brightness(other);

    let contrast = distance(like_corner, other);
    let limit = |(part, least): (f32, f32)| least.max(part * contrast);
    for index in (0..64).filter(|&index| is_empty(index)) {
        let right = (index % 8 < 7).then_some(index + 1);
        let below = (index < 56).then_some(index + 8);
        for next in [right, below].into_iter().flatten() {
            if is_empty(next) && distance(colours[index], colours[next]) < SAME_COLOUR * contrast {
                ground.covered[index] = true;
                ground.covered[next] = true;
            }
        }
        let usual = [like_corner, other][parity_of(index)];
        if distance(colours[index], usual) > limit(OTHER_COLOUR) {
            let own = cells[index]
                .iter()
                .filter(|&&cell| distance(cell, colours[index]) < limit(OWN_COLOUR))
                .count();
            if (own as f32) < PLAIN_PART * cells[index].len() as f32 {
                ground.covered[index] = true;
            }
        }
    }
    ground
}

/// 0 for squares of the same colour as the corners at the top left and bottom right, else 1.
const fn parity_of(index: usize) -> usize {
    (index / 8 + index % 8) % 2
}

fn brightness([r, g, b]: Rgb) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// Mean colours of the cells of a square without its margin, row by row.
fn inner_cells(tile: &RgbTile) -> Vec<Rgb> {
    let size = tile.size() as usize;
    let pixels = tile.as_rgb().as_chunks::<3>().0;
    let range = |cell: usize| {
        let start = cell * size / CELLS;
        start..((cell + 1) * size / CELLS).max(start + 1)
    };
    let inner = MARGIN..CELLS - MARGIN;
    inner
        .clone()
        .flat_map(|y| inner.clone().map(move |x| (x, y)))
        .map(|(x, y)| {
            mean(
                range(y).flat_map(|row| {
                    range(x).map(move |col| pixels[row * size + col].map(f32::from))
                }),
            )
        })
        .collect()
}

fn square_colour(cells: &[Rgb]) -> Rgb {
    let side = CELLS - 2 * MARGIN;
    let blocks: Vec<Rgb> = (0..9)
        .map(|block| {
            let (top, left) = (block / 3 * BLOCK, block % 3 * BLOCK);
            mean((0..BLOCK * BLOCK).map(|n| cells[(top + n / BLOCK) * side + left + n % BLOCK]))
        })
        .collect();
    std::array::from_fn(|channel| median(blocks.iter().map(|rgb| rgb[channel]).collect()))
}

fn mean(colours: impl Iterator<Item = Rgb>) -> Rgb {
    let (mut sum, mut count) = ([0.0_f32; 3], 0.0_f32);
    for colour in colours {
        sum = std::array::from_fn(|channel| sum[channel] + colour[channel]);
        count += 1.0;
    }
    sum.map(|total| total / count.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_buf::{BoardRect, RgbaImage};
    use crate::last_move::tests::{drawn_board, paint};
    use crate::tiles::extract_64_tiles;

    const PIECES: &str = "4k3/pp3ppp/8/8/8/8/PP3PPP/4K3";

    fn look((image, rect): &(RgbaImage, BoardRect)) -> Ground {
        let empty = std::array::from_fn(|index| match index / 8 {
            0 | 7 => index % 8 != 4,
            1 | 6 => (2..5).contains(&(index % 8)),
            _ => true,
        });
        let tiles = extract_64_tiles(image, *rect, 48).expect("tiles");
        look_at_ground(&tiles, &empty)
    }

    fn covered(picture: &(RgbaImage, BoardRect)) -> Vec<usize> {
        let ground = look(picture);
        (0..64).filter(|&index| ground.covered[index]).collect()
    }

    #[test]
    fn a_window_over_empty_squares_is_seen() {
        let window = [26, 27, 34, 35];
        // In the colour of the light squares, as a white window on a printed board, the light
        // squares beside the window cannot be told from it.
        let and_beside = [18, 25, 26, 27, 34, 35, 36, 43];
        let cases: [([u8; 3], &[usize]); 3] = [
            ([250; 3], &window),
            ([30; 3], &window),
            ([240, 217, 181], &and_beside),
        ];
        for (colour, expected) in cases {
            let picture = paint(drawn_board(PIECES, "", true), colour, |x, y| {
                (1.8..4.3).contains(&x) && (2.9..5.2).contains(&y)
            });
            assert_eq!(covered(&picture), expected, "{colour:?}");
        }
    }

    #[test]
    fn a_picture_over_empty_squares_is_seen() {
        let colours = [[250, 20, 20], [20, 60, 250], [250, 240, 30], [10, 10, 10]];
        let mut picture = drawn_board(PIECES, "", true);
        for (n, colour) in colours.into_iter().enumerate() {
            picture = paint(picture, colour, |x, y| {
                let stripe = ((x + 2.0 * y) * 4.0) as usize % 4;
                (2.0..3.0).contains(&x) && (3.0..4.0).contains(&y) && stripe == n
            });
        }
        assert_eq!(covered(&picture), [26]);
    }

    #[test]
    fn marks_dots_and_arrows_cover_nothing() {
        // The marks of the last move are side by side.
        let plain = drawn_board(PIECES, "d4 d5 g3", true);
        assert_eq!(covered(&plain), []);
        let dots = paint(plain, [90, 110, 60], |x, y| {
            (x.fract() - 0.5).hypot(y.fract() - 0.5) < 0.16
        });
        assert_eq!(covered(&dots), []);
        let arrow = paint(dots, [240, 90, 70], |x, y| {
            (2.42..2.58).contains(&x) && (2.5..5.5).contains(&y)
        });
        assert_eq!(covered(&arrow), []);
    }

    #[test]
    fn a_board_one_square_off_has_a_dark_square_on_the_right() {
        let (image, rect) = drawn_board("8/8/8/8/8/8/8/8", "", true);
        assert!(look(&(image.clone(), rect)).light_on_right);
        let tiles = extract_64_tiles(&image, rect, 48).expect("tiles");
        let shifted: Vec<RgbTile> = (0..64).map(|index| tiles[index ^ 1].clone()).collect();
        assert!(!look_at_ground(&shifted, &[true; 64]).light_on_right);
    }

    #[test]
    fn without_empty_squares_of_both_colours_nothing_is_said() {
        let (image, rect) = drawn_board(PIECES, "", true);
        let tiles = extract_64_tiles(&image, rect, 48).expect("tiles");
        let ground = look_at_ground(&tiles, &[false; 64]);
        assert!(ground.light_on_right && ground.covered == [false; 64]);
    }
}
