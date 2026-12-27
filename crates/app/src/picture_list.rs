//! Positions that were read from one picture with several boards.
//!
//! [`crate::pgn_store::PgnStore`] keeps this list beside the games made from the boards, so undo
//! brings back a list together with its games.

use std::sync::Arc;

use luft_core::{Color, GameTree};
use luft_vision::{BoardOrientation, BoardRect, RecognitionResult, RgbaImage, SideToMoveInference};

use crate::pgn_store::GameSummary;
use crate::vision_worker::VisionImageSource;

/// How far the reading of a board can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Rated as sure by the recognition.
    Sure,
    /// Not sure, so it opens in the Board Editor instead of on the board.
    ToCheck,
    /// Loaded from the Board Editor by the user.
    Checked,
}

/// State of one position of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureEntry {
    pub reading: Reading,
    /// Black is at the bottom of the board.
    pub flipped: bool,
}

/// Names a position of a list, also after other games were loaded meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureEntryId {
    /// Identity of the store that holds the list, as in [`crate::pgn_store::SaveToken`].
    pub store_id: u64,
    /// 0-based index of the position in the list and of its game in the store.
    pub index: usize,
}

/// The boards of one picture, in the order of the games of the store.
#[derive(Debug, Clone)]
pub struct PictureList {
    picture: Arc<Picture>,
    entries: Vec<PictureEntry>,
}

#[derive(Debug)]
struct Picture {
    source: VisionImageSource,
    image: Arc<RgbaImage>,
    results: Vec<RecognitionResult>,
}

/// Lists are equal if they come from the same reading of a picture and are in the same state.
impl PartialEq for PictureList {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.picture, &other.picture) && self.entries == other.entries
    }
}

impl Eq for PictureList {}

impl PictureList {
    pub(crate) fn new(
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        results: Vec<RecognitionResult>,
    ) -> Self {
        let entries = results
            .iter()
            .map(|result| PictureEntry {
                reading: if result.is_high_confidence() {
                    Reading::Sure
                } else {
                    Reading::ToCheck
                },
                flipped: result.orientation.orientation == BoardOrientation::BlackBottom,
            })
            .collect();
        Self {
            picture: Arc::new(Picture {
                source,
                image,
                results,
            }),
            entries,
        }
    }

    /// A game for each board. A board that was read as an impossible position gets an empty game,
    /// which is neither shown nor saved until the board is checked.
    pub(crate) fn games(&self) -> Vec<GameTree> {
        self.picture
            .results
            .iter()
            .map(|result| {
                result
                    .draft
                    .validate()
                    .map_or_else(|_| GameTree::new(), GameTree::from_position_state)
            })
            .collect()
    }

    #[must_use]
    pub fn entry(&self, index: usize) -> Option<PictureEntry> {
        self.entries.get(index).copied()
    }

    pub(crate) fn set_entry(&mut self, index: usize, entry: PictureEntry) {
        if let Some(slot) = self.entries.get_mut(index) {
            *slot = entry;
        }
    }

    #[must_use]
    pub fn needs_check(&self, index: usize) -> bool {
        self.entry(index)
            .is_some_and(|entry| entry.reading == Reading::ToCheck)
    }

    /// Number of positions that still have to be checked.
    #[must_use]
    pub fn unchecked(&self) -> usize {
        (0..self.entries.len())
            .filter(|&index| self.needs_check(index))
            .count()
    }

    /// Whether there is no position to show or save for this board yet.
    #[must_use]
    pub fn is_unreadable(&self, index: usize) -> bool {
        self.needs_check(index)
            && self
                .picture
                .results
                .get(index)
                .is_some_and(|result| !result.is_legal())
    }

    #[must_use]
    pub fn source(&self) -> &VisionImageSource {
        &self.picture.source
    }

    #[must_use]
    pub fn image(&self) -> &Arc<RgbaImage> {
        &self.picture.image
    }

    #[must_use]
    pub fn result(&self, index: usize) -> Option<&RecognitionResult> {
        self.picture.results.get(index)
    }

    /// Place of a board in the picture.
    #[must_use]
    pub fn board_rect(&self, index: usize) -> Option<BoardRect> {
        self.result(index)?.board_rect
    }

    /// Say in the summary of a game what is known about its position.
    pub(crate) fn describe(&self, summary: &mut GameSummary) {
        let (Some(entry), Some(result)) = (self.entry(summary.index), self.result(summary.index))
        else {
            return;
        };
        if summary.result == "*" {
            summary.result.clear();
        }
        if entry.reading == Reading::ToCheck {
            summary.needs_check = true;
            summary.title = title(summary.index, result.draft.turn());
            summary.subtitle = "Not read for sure. Opens in the board editor".to_owned();
        } else if summary.main_line_plies == 0 {
            summary.subtitle = match (entry.reading, result.side_to_move) {
                (Reading::Checked, _) => "Checked",
                (_, SideToMoveInference::DeducedFromCheck(Color::White)) => "White is in check",
                (_, SideToMoveInference::DeducedFromCheck(Color::Black)) => "Black is in check",
                (_, SideToMoveInference::DeducedFromLastMove(_)) => {
                    "Side to move from the marked last move"
                }
                _ => "Side to move assumed",
            }
            .to_owned();
        }
    }
}

/// Name of a position without players, such as `"Position 2, Black to move"`.
pub(crate) fn title(index: usize, turn: Color) -> String {
    let side = turn.fold_wb("White", "Black");
    format!("Position {}, {side} to move", index + 1)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use luft_core::{CastlingMode, PositionDraft, Square};
    use luft_vision::{OrientationEstimate, PieceClass, SquareRecognition};

    use super::*;
    use crate::action::Action;
    use crate::state::{AppState, Effect};

    const FIRST: &str = "4k3/8/8/8/8/8/3Q4/4K3 w - - 0 1";
    const SECOND: &str = "4k3/8/8/8/8/8/3R4/4K3 w - - 0 1";
    const THIRD: &str = "4k3/8/8/8/8/8/3B4/4K3 b - - 0 1";
    const CORRECTED: &str = "4k3/8/8/8/8/8/3N4/4K3 b - - 0 1";
    /// Both kings are in check.
    const IMPOSSIBLE: &str = "4k3/4R3/8/8/8/8/4r3/4K3 w - - 0 1";

    fn result(fen: &str, sure: bool, black_below: bool) -> RecognitionResult {
        let draft = PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect(fen);
        let confidence = if sure { 0.99 } else { 0.4 };
        let squares = Box::new(std::array::from_fn(|index| {
            let class = PieceClass::from_piece(draft.piece_at(Square::ALL[index]));
            SquareRecognition {
                square: Square::ALL[index],
                raw_class: class,
                raw_confidence: confidence,
                final_class: class,
                confidence,
                margin: 0.9,
                repaired: false,
                repair_reason: None,
                low_confidence: !sure,
            }
        }));
        RecognitionResult {
            draft,
            orientation: OrientationEstimate {
                orientation: if black_below {
                    BoardOrientation::BlackBottom
                } else {
                    BoardOrientation::WhiteBottom
                },
                white_bottom_score: 5.0,
                black_bottom_score: 1.0,
                confidence: 0.99,
                ambiguous: false,
            },
            side_to_move: SideToMoveInference::AssumedFromBottom(Color::White),
            light_on_right: true,
            squares,
            overall_confidence: confidence,
            localization: None,
            board_rect: None,
        }
    }

    fn load(results: Vec<RecognitionResult>) -> (AppState, Vec<Effect>) {
        let mut state = AppState::new();
        let image = Arc::new(RgbaImage::from_rgba(2, 2, vec![0; 16]).expect("picture"));
        let effects = state.apply(Action::PictureBoardsRecognized {
            source: VisionImageSource::Clipboard,
            image,
            results,
        });
        (state, effects)
    }

    fn three_boards() -> (AppState, Vec<Effect>) {
        load(vec![
            result(FIRST, true, false),
            result(SECOND, false, false),
            result(THIRD, true, true),
        ])
    }

    fn status(effects: &[Effect]) -> Option<&str> {
        effects.iter().rev().find_map(|effect| match effect {
            Effect::ShowStatus(text) => Some(text.as_str()),
            _ => None,
        })
    }

    fn opened(effects: &[Effect]) -> Option<PictureEntryId> {
        effects.iter().find_map(|effect| match effect {
            Effect::OpenRecognizedPosition { entry, .. } => *entry,
            _ => None,
        })
    }

    fn load_corrected(replaces: Option<PictureEntryId>) -> Action {
        let position = luft_core::PositionState::from_fen(CORRECTED, CastlingMode::Standard);
        Action::LoadSetupPosition {
            position: position.expect("position"),
            analyze: false,
            flipped: true,
            replaces,
        }
    }

    fn fens(state: &AppState) -> Vec<String> {
        let games = state.store().games().iter();
        games
            .map(|game| {
                let root = game.node(game.root()).expect("root");
                root.position().to_fen()
            })
            .collect()
    }

    #[test]
    fn boards_of_a_picture_open_as_a_list_that_marks_what_to_check() {
        let (state, effects) = three_boards();
        assert_eq!(
            status(&effects),
            Some("Found 3 positions in clipboard image — 1 to check")
        );
        assert!(state.game_picker_open());
        assert!(!state.is_dirty());
        assert_eq!(state.current_position().to_fen(), FIRST);
        let rows: Vec<_> = state
            .store()
            .summaries()
            .into_iter()
            .map(|game| (game.title, game.subtitle, game.needs_check))
            .collect();
        let row =
            |title: &str, subtitle: &str, check| (title.to_owned(), subtitle.to_owned(), check);
        assert_eq!(
            rows,
            [
                row("Position 1, White to move", "Side to move assumed", false),
                row(
                    "Position 2, White to move",
                    "Not read for sure. Opens in the board editor",
                    true
                ),
                row("Position 3, Black to move", "Side to move assumed", false),
            ]
        );
    }

    #[test]
    fn the_board_turns_as_in_the_picture() {
        let (mut state, _) = three_boards();
        assert!(!state.board_flipped());
        state.apply(Action::SelectGame(2));
        assert_eq!(state.current_position().to_fen(), THIRD);
        assert!(state.board_flipped());
        state.apply(Action::SelectGame(0));
        assert!(!state.board_flipped());
    }

    #[test]
    fn a_corrected_position_replaces_only_its_own_and_can_be_undone() {
        let (mut state, _) = three_boards();
        let effects = state.apply(Action::SelectGame(1));
        assert!(!state.game_picker_open());
        assert_eq!(state.current_position().to_fen(), FIRST, "not on the board");
        let entry = opened(&effects).expect("opens in the editor");
        assert_eq!(entry.index, 1);

        let effects = state.apply(load_corrected(Some(entry)));
        assert_eq!(status(&effects), Some("Loaded position 2 of 3"));
        assert!(effects.contains(&Effect::GameReplaced));
        assert_eq!(fens(&state), [FIRST, CORRECTED, THIRD]);
        assert_eq!(state.store().active_index(), 1);
        assert_eq!(state.current_position().to_fen(), CORRECTED);
        assert!(state.board_flipped());
        assert!(state.is_dirty());
        let row = &state.store().summaries()[1];
        assert_eq!(row.title, "Position 2, Black to move");
        assert_eq!((row.subtitle.as_str(), row.needs_check), ("Checked", false));

        let effects = state.apply(Action::Undo);
        assert!(effects.contains(&Effect::GameReplaced));
        assert_eq!(fens(&state), [FIRST, SECOND, THIRD]);
        assert!(state.store().needs_check(1));
        assert!(!state.is_dirty());
        state.apply(Action::Redo);
        assert_eq!(fens(&state), [FIRST, CORRECTED, THIRD]);
        assert!(!state.store().needs_check(1));
        assert!(state.board_flipped());

        // Undoing the paste itself and redoing it brings the whole list back.
        state.apply(Action::Undo);
        state.apply(Action::Undo);
        assert_eq!(state.store().pictures(), None);
        state.apply(Action::Redo);
        assert_eq!(fens(&state), [FIRST, SECOND, THIRD]);
        assert!(state.store().needs_check(1));
    }

    #[test]
    fn a_correction_without_its_list_opens_as_a_new_game() {
        let (mut state, _) = three_boards();
        let entry = opened(&state.apply(Action::SelectGame(1)));
        state.apply(Action::NewGame);
        state.apply(load_corrected(entry));
        assert_eq!(fens(&state), [CORRECTED]);

        // Also from the editor when it was opened without a list.
        let (mut state, _) = three_boards();
        state.apply(load_corrected(None));
        assert_eq!(fens(&state), [CORRECTED]);
    }

    #[test]
    fn only_a_position_without_moves_is_replaced_by_setting_up_another() {
        let (mut state, _) = three_boards();
        let entry = state.replaceable_picture_entry().expect("first position");
        assert_eq!(entry.index, 0);
        state.apply(load_corrected(Some(entry)));
        assert_eq!(fens(&state), [CORRECTED, SECOND, THIRD]);
        state.apply(Action::PlaySanMove("Kd8".to_owned()));
        assert_eq!(state.replaceable_picture_entry(), None);
        assert_eq!(state.store().summaries()[0].subtitle, "1 move");
        assert_eq!(AppState::new().replaceable_picture_entry(), None);
    }

    #[test]
    fn stepping_through_the_list_skips_what_is_not_checked() {
        let (mut state, _) = three_boards();
        let effects = state.apply(Action::NextGame);
        assert_eq!(state.store().active_index(), 2);
        assert_eq!(status(&effects), Some("Skipped 1 position not checked yet"));
        state.apply(Action::PrevGame);
        assert_eq!(state.store().active_index(), 0);

        let (mut state, _) = load(vec![
            result(FIRST, true, false),
            result(SECOND, false, false),
        ]);
        let effects = state.apply(Action::NextGame);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(
            status(&effects),
            Some("The other positions are not checked yet. Open them in the list.")
        );
    }

    #[test]
    fn saving_says_what_is_not_checked_and_leaves_out_impossible_positions() {
        let (mut state, effects) = load(vec![
            result(FIRST, false, false),
            result(IMPOSSIBLE, false, false),
        ]);
        assert_eq!(
            status(&effects),
            Some("Found 2 positions in clipboard image — all of them to check")
        );
        let effects = state.apply(Action::SavePgn);
        let [
            Effect::SavePgnDialog {
                contents, token, ..
            },
        ] = effects.as_slice()
        else {
            panic!("a new list has no file yet: {effects:?}");
        };
        assert_eq!(contents.matches("[FEN ").count(), 1, "{contents}");
        assert!(contents.contains(FIRST), "{contents}");

        let token = *token;
        let path = PathBuf::from("/tmp/page.pgn");
        let effects = state.apply(Action::PgnFileSaved { path, token });
        assert_eq!(
            status(&effects),
            Some("Saved page.pgn — 2 positions are not checked yet, 1 left out as unreadable")
        );
    }
}
