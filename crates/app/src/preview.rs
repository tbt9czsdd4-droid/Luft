//! Board preview of a hovered analysis line.
//!
//! Hovering a move of an analysis-panel line shows the position after that move on the board
//! (hovering the row's score shows the whole displayed line). The preview only changes what the
//! board shows: the game tree, the current node, and the engine search are untouched.

use luft_core::{CastlingMode, PositionState, Square};

use crate::analysis::AnalysisRowView;

/// Hovered part of the analysis panel, by position on screen: panel `row` and the number of
/// line moves to preview (`0` = the whole displayed line).
///
/// Keyed by position (not by move) so the preview always matches what is under the pointer
/// when the engine re-ranks its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineHover {
    pub row: usize,
    pub plies: usize,
}

/// What the board shows while previewing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardPreview {
    /// UCI moves played from the current position.
    pub moves: Vec<String>,
    /// Position after `moves`.
    pub position: PositionState,
    /// Highlight squares of the last previewed move.
    pub last_move: (Square, Square),
}

/// Whether `hover` still points at a displayed move: rows and moves can disappear under a
/// pointer that has not moved, and their hover-exit event then never arrives.
#[must_use]
pub fn hover_is_valid(rows: &[AnalysisRowView], hover: LineHover) -> bool {
    rows.get(hover.row)
        .is_some_and(|row| !row.moves.is_empty() && hover.plies <= row.moves.len())
}

/// The position after `moves` from `position`; `None` if `moves` is empty or one is illegal.
#[must_use]
pub fn preview_after(
    position: &PositionState,
    mode: CastlingMode,
    moves: &[String],
) -> Option<BoardPreview> {
    let mut pos = position.clone();
    let mut last_move = None;
    for uci in moves {
        let mv = pos.parse_uci(uci).ok()?;
        let (next, record) = pos.play(mv).ok()?;
        last_move = Some((record.from_square(), record.highlight_to_square(mode)));
        pos = next;
    }
    Some(BoardPreview {
        moves: moves.to_vec(),
        position: pos,
        last_move: last_move?,
    })
}

/// Preview of the hovered part of the displayed `rows` of `position`, if any.
#[must_use]
pub fn hovered_preview(
    rows: &[AnalysisRowView],
    hover: Option<LineHover>,
    position: &PositionState,
    mode: CastlingMode,
) -> Option<BoardPreview> {
    let hover = hover.filter(|&h| hover_is_valid(rows, h))?;
    let moves = rows.get(hover.row)?.uci_prefix(hover.plies);
    preview_after(position, mode, &moves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::PvMoveView;
    use luft_core::Role;

    fn row(moves: &[(&str, &str)]) -> AnalysisRowView {
        AnalysisRowView {
            uci: moves.first().map(|m| m.1.to_owned()).unwrap_or_default(),
            score: String::new(),
            stat: String::new(),
            moves: moves
                .iter()
                .map(|&(text, uci)| PvMoveView {
                    text: text.to_owned(),
                    uci: uci.to_owned(),
                })
                .collect(),
            stats: String::new(),
        }
    }

    #[test]
    fn hovering_a_move_previews_the_line_up_to_it() {
        let rows = [
            row(&[("1. e4", "e2e4"), ("e5", "e7e5"), ("2. Nf3", "g1f3")]),
            row(&[("1. d4", "d2d4")]),
        ];
        let start = PositionState::initial();
        let mode = CastlingMode::Standard;
        let at = |row, plies| hovered_preview(&rows, Some(LineHover { row, plies }), &start, mode);

        let two = at(0, 2).expect("preview");
        assert_eq!(two.moves, ["e2e4", "e7e5"]);
        assert_eq!(two.last_move, (Square::E7, Square::E5));
        assert_eq!(
            two.position.piece_at(Square::E5).map(|p| p.role),
            Some(Role::Pawn)
        );
        assert_eq!(
            two.position.piece_at(Square::G1).map(|p| p.role),
            Some(Role::Knight)
        );

        let whole = at(0, 0).expect("whole line");
        assert_eq!(whole.moves.len(), 3);
        assert_eq!(whole.last_move, (Square::G1, Square::F3));

        assert_eq!(at(1, 1).expect("d4").last_move, (Square::D2, Square::D4));
        // Rows or moves that are gone (e.g. after a re-rank) give no preview.
        assert_eq!(at(1, 2), None);
        assert_eq!(at(2, 1), None);
        assert_eq!(hovered_preview(&rows, None, &start, mode), None);
        assert!(!hover_is_valid(&[row(&[])], LineHover { row: 0, plies: 0 }));
    }

    #[test]
    fn castling_previews_highlight_like_the_board() {
        let fen = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";
        let pos = PositionState::from_fen(fen, CastlingMode::Standard).expect("fen");
        let castle = ["e1g1".to_owned()];
        assert_eq!(
            preview_after(&pos, CastlingMode::Standard, &castle)
                .expect("O-O")
                .last_move,
            (Square::E1, Square::G1)
        );
        assert_eq!(preview_after(&pos, CastlingMode::Standard, &[]), None);
        assert_eq!(
            preview_after(&pos, CastlingMode::Standard, &["e2e4".to_owned()]),
            None
        );
    }
}
