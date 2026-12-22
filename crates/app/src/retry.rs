//! Retry session: replaying one side's own mistakes and looking for a better move.
//!
//! A session only reads the game. [`crate::state::AppState`] shows the position before the open
//! mistake, passes answers on, and ends the session when the game changes.

use std::collections::HashMap;

use luft_core::{
    Color, CoreError, GameNode, GameTree, Move, MoveClassification, NodeId, PositionState,
    saved_best_line,
};

use crate::action::Action;
use crate::analysis::format_san_line;

/// Best known line of each analysed position, as UCI moves.
pub type AnalysedLines = HashMap<NodeId, Vec<String>>;

/// One mistake of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryMistake {
    /// The move marked `?` or `??`.
    pub move_id: NodeId,
    /// The position it was played in.
    pub position_id: NodeId,
    /// UCI moves of the best line, starting with the best move.
    pub best_line: Vec<String>,
    best_move: Move,
}

/// What has happened to the open mistake so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryStatus {
    /// Waiting for an answer. Holds the latest wrong one (SAN), if any.
    Open { wrong_answer: Option<String> },
    /// Answered correctly with the move `answer` (SAN). `line` is the best line, or only the
    /// answer itself if that is another checkmate.
    Found { answer: String, line: Vec<String> },
    /// The solution was shown before a correct answer.
    Shown,
}

const UNANSWERED: RetryStatus = RetryStatus::Open { wrong_answer: None };

/// Why no session can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryUnavailable {
    /// The side has no main-line move marked `?` or `??`.
    NoMistakes,
    /// The side has such moves, but no better move is known for any of them.
    NoBestMoves,
}

impl RetryUnavailable {
    /// Status note for the user.
    #[must_use]
    pub const fn note(self, side: Color) -> &'static str {
        match (self, side) {
            (Self::NoMistakes, Color::White) => "White has no moves marked ? or ?? to retry.",
            (Self::NoMistakes, Color::Black) => "Black has no moves marked ? or ?? to retry.",
            (Self::NoBestMoves, _) => {
                "No better moves are known for these mistakes. Run a whole-game analysis first."
            }
        }
    }
}

/// A round through one side's mistakes in game order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrySession {
    side: Color,
    mistakes: Vec<RetryMistake>,
    /// Index of the open mistake; `mistakes.len()` once the round is finished.
    index: usize,
    status: RetryStatus,
    found: usize,
}

impl RetrySession {
    /// Collect the main-line moves of `side` marked `?` or `??` for which a better move is known,
    /// from `analysed` or else from the line saved in the game.
    pub fn new(
        tree: &GameTree,
        side: Color,
        analysed: &AnalysedLines,
    ) -> Result<Self, RetryUnavailable> {
        let mut any_marked = false;
        let mut mistakes = Vec::new();
        for move_id in tree.main_line() {
            let Some((node, position)) = marked_move(tree, move_id, side) else {
                continue;
            };
            any_marked = true;
            mistakes.extend(retry_mistake(tree, node, position, analysed));
        }
        if mistakes.is_empty() {
            return Err(if any_marked {
                RetryUnavailable::NoBestMoves
            } else {
                RetryUnavailable::NoMistakes
            });
        }
        Ok(Self {
            side,
            mistakes,
            index: 0,
            status: UNANSWERED,
            found: 0,
        })
    }

    /// The side whose mistakes are retried.
    #[must_use]
    pub const fn side(&self) -> Color {
        self.side
    }

    /// The open mistake, or `None` once the round is finished.
    #[must_use]
    pub fn mistake(&self) -> Option<&RetryMistake> {
        self.mistakes.get(self.index)
    }

    /// 0-based index of the open mistake; equals [`Self::total`] once the round is finished.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Number of mistakes in the round.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.mistakes.len()
    }

    /// Number of mistakes answered correctly so far.
    #[must_use]
    pub const fn found(&self) -> usize {
        self.found
    }

    #[must_use]
    pub const fn status(&self) -> &RetryStatus {
        &self.status
    }

    /// Whether a mistake waits for an answer.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.mistake().is_some() && matches!(self.status, RetryStatus::Open { .. })
    }

    /// UCI moves of the line to show, once the open mistake is solved or given up.
    #[must_use]
    pub fn solution(&self) -> Option<&[String]> {
        let mistake = self.mistake()?;
        match &self.status {
            RetryStatus::Open { .. } => None,
            RetryStatus::Found { line, .. } => Some(line),
            RetryStatus::Shown => Some(&mistake.best_line),
        }
    }

    /// What the analysis key (`Space`) and the main button of the card do: show the solution,
    /// go on to the next mistake or the result, and finally leave.
    #[must_use]
    pub fn next_step(&self) -> Action {
        if self.is_open() {
            Action::ShowRetrySolution
        } else if self.mistake().is_some() {
            Action::NextRetry
        } else {
            Action::StopRetry
        }
    }

    /// What `action` does during the session: nothing if it would give the answer away, change
    /// the drawings or engine settings, or enter a move when none is expected.
    pub(crate) fn redirect(&self, action: Action) -> Option<Action> {
        match action {
            Action::ToggleAnalysis => Some(self.next_step()),
            Action::ClickSquare(_) | Action::PlayMove { .. } | Action::ChoosePromotion(_) => {
                self.is_open().then_some(action)
            }
            // A slip of the finger must not restart an unfinished round.
            Action::RetryBottomSide => self.mistake().is_none().then_some(action),
            Action::PrevMistake
            | Action::NextMistake
            | Action::ToggleDrawing(_)
            | Action::ClearDrawings
            | Action::PlayEngineLine(_)
            | Action::FocusSearchMove(_)
            | Action::AddFocusSearchMove(_)
            | Action::ExcludeSearchMove(_)
            | Action::ExcludeTopSearchMove
            | Action::ClearSearchFocus
            | Action::ToggleThreat
            | Action::ClearThreat
            | Action::IncreaseMultiPv
            | Action::DecreaseMultiPv => None,
            other => Some(other),
        }
    }

    /// Position to display: the one before the open mistake, or before the last one at the end.
    pub(crate) fn position_id(&self) -> Option<NodeId> {
        self.mistake()
            .or_else(|| self.mistakes.last())
            .map(|mistake| mistake.position_id)
    }

    /// Judge the UCI move `uci`: the best move and any checkmate are correct.
    ///
    /// Returns whether the session changed; it does not once the mistake is solved or shown.
    pub(crate) fn answer(&mut self, tree: &GameTree, uci: &str) -> Result<bool, CoreError> {
        if !matches!(self.status, RetryStatus::Open { .. }) {
            return Ok(false);
        }
        let Some(mistake) = self.mistakes.get(self.index) else {
            return Ok(false);
        };
        let position = tree
            .node(mistake.position_id)
            .ok_or(CoreError::InvalidNodeId(mistake.position_id))?
            .position();
        let mv = position.parse_uci(uci)?;
        let (after, record) = position.play(mv)?;
        self.status = if mv == mistake.best_move || after.is_checkmate() {
            self.found += 1;
            RetryStatus::Found {
                answer: record.san,
                line: if mv == mistake.best_move {
                    mistake.best_line.clone()
                } else {
                    vec![record.uci]
                },
            }
        } else {
            RetryStatus::Open {
                wrong_answer: Some(record.san),
            }
        };
        Ok(true)
    }

    /// Give up on the open mistake. Returns whether the session changed.
    pub(crate) fn show_solution(&mut self) -> bool {
        let open = self.is_open();
        if open {
            self.status = RetryStatus::Shown;
        }
        open
    }

    /// Go to the next mistake or finish the round. Returns whether the session changed.
    pub(crate) fn advance(&mut self) -> bool {
        if self.mistake().is_none() {
            return false;
        }
        self.index += 1;
        self.status = UNANSWERED;
        true
    }
}

/// Most moves of the solution line on the card.
const CARD_LINE_MOVES: usize = 12;

/// How the feedback line of the card is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryFeedback {
    None,
    Wrong,
    Found,
    Shown,
}

/// Texts of the card shown in place of the engine lines and move list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryCardView {
    pub title: String,
    pub prompt: String,
    pub feedback_kind: RetryFeedback,
    pub feedback: String,
    /// Solution line with move numbers; empty while the mistake is open.
    pub solution: String,
    /// Label of the button for [`RetrySession::next_step`].
    pub next_label: &'static str,
}

/// Project the card of `session` on the game `tree`.
#[must_use]
pub fn project_retry_card(session: &RetrySession, tree: &GameTree) -> RetryCardView {
    let total = session.total();
    let open_mistake = session.mistake().and_then(|mistake| {
        let position = tree.node(mistake.position_id)?.position();
        let played = tree.node(mistake.move_id)?.incoming()?;
        Some((position, played))
    });
    let Some((position, played)) = open_mistake else {
        return RetryCardView {
            title: "Round finished".to_owned(),
            prompt: format!("{} of {total} found", session.found()),
            feedback_kind: RetryFeedback::None,
            feedback: String::new(),
            solution: String::new(),
            next_label: "Done",
        };
    };

    let played_move = format_san_line(position, std::slice::from_ref(&played.uci), 1);
    let solution = session.solution().unwrap_or_default();
    let (feedback_kind, feedback) = match session.status() {
        RetryStatus::Open { wrong_answer: None } => (RetryFeedback::None, String::new()),
        RetryStatus::Open {
            wrong_answer: Some(san),
        } if *san == played.san => (
            RetryFeedback::Wrong,
            format!("{san} is the move you played. Try again."),
        ),
        RetryStatus::Open {
            wrong_answer: Some(san),
        } => (
            RetryFeedback::Wrong,
            format!("{san} is not the best move. Try again."),
        ),
        RetryStatus::Found { answer, .. } if answer.ends_with('#') => {
            (RetryFeedback::Found, format!("{answer} is checkmate!"))
        }
        RetryStatus::Found { answer, .. } => {
            (RetryFeedback::Found, format!("{answer} is the best move!"))
        }
        RetryStatus::Shown => (RetryFeedback::Shown, "The best move was:".to_owned()),
    };
    RetryCardView {
        title: format!("Mistake {} of {total}", session.index() + 1),
        prompt: if session.is_open() {
            format!("You played {played_move}. Find a better move.")
        } else {
            format!("You played {played_move}.")
        },
        feedback_kind,
        feedback,
        solution: format_san_line(position, solution, CARD_LINE_MOVES),
        next_label: if session.is_open() {
            "Show solution"
        } else if session.index() + 1 < total {
            "Next mistake"
        } else {
            "Show result"
        },
    }
}

/// The node `move_id` and the position before it, if `side` played it and it is marked `?` or `??`.
fn marked_move(
    tree: &GameTree,
    move_id: NodeId,
    side: Color,
) -> Option<(&GameNode, &PositionState)> {
    let node = tree.node(move_id)?;
    let position = tree.node(node.parent()?)?.position();
    let marked = matches!(
        node.annotations().marked_mistake(),
        Some(MoveClassification::Mistake | MoveClassification::Blunder)
    );
    (marked && position.turn() == side).then_some((node, position))
}

/// `None` if no better move than the played one is known.
fn retry_mistake(
    tree: &GameTree,
    node: &GameNode,
    position: &PositionState,
    analysed: &AnalysedLines,
) -> Option<RetryMistake> {
    let position_id = node.parent()?;
    let played = node.incoming()?.mv;
    let with_best_move = |best_line: Vec<String>| {
        let best_move = position.parse_uci(best_line.first()?).ok()?;
        (best_move != played).then_some((best_line, best_move))
    };
    let (best_line, best_move) = analysed
        .get(&position_id)
        .cloned()
        .and_then(with_best_move)
        .or_else(|| saved_best_line(tree, node.id()).and_then(with_best_move))?;
    Some(RetryMistake {
        move_id: node.id(),
        position_id,
        best_line,
        best_move,
    })
}

#[cfg(test)]
mod tests {
    use luft_core::parse_pgn;

    use super::*;

    /// Black's `?!`, `?`, and `??` with notes, White's `?` without a known better move.
    const GAME: &str = "1. e4 e5 2. Nf3 d6 3. Bc4 Bg4?! { Inaccuracy. Be7 was best. } \
        4. Nc3? g6? { Mistake. Nc6 was best. } (4... Nc6 5. h3 Bh5) \
        5. Nxe5 Bxd1?? { Blunder. dxe5 was best. } 6. Bxf7+ Ke7 7. Nd5# 1-0";

    fn open(wrong_answer: Option<&str>) -> RetryStatus {
        RetryStatus::Open {
            wrong_answer: wrong_answer.map(str::to_owned),
        }
    }

    #[test]
    fn a_round_visits_mistakes_and_blunders_of_one_side() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let line = tree.main_line();
        let mut session =
            RetrySession::new(&tree, Color::Black, &AnalysedLines::new()).expect("session");
        assert_eq!((session.side(), session.total()), (Color::Black, 2));

        // 4... g6?, not 3... Bg4?!: a wrong answer can be repeated and still be found.
        let mistake = session.mistake().expect("first mistake").clone();
        assert_eq!((mistake.position_id, mistake.move_id), (line[7], line[8]));
        assert_eq!(mistake.best_line, ["b8c6", "h2h3", "g4h5"]);
        assert_eq!(session.answer(&tree, "g7g6"), Ok(true));
        assert_eq!(*session.status(), open(Some("g6")));
        assert!(session.answer(&tree, "g7g3").is_err());
        assert_eq!(*session.status(), open(Some("g6")));
        assert_eq!(session.answer(&tree, "b8c6"), Ok(true));
        let found = RetryStatus::Found {
            answer: "Nc6".to_owned(),
            line: mistake.best_line,
        };
        assert_eq!((session.status(), session.found()), (&found, 1));

        // Once solved, neither answers nor the solution change anything.
        assert_eq!(session.answer(&tree, "g7g6"), Ok(false));
        assert!(!session.show_solution());
        assert_eq!((session.status(), session.found()), (&found, 1));

        // 5... Bxd1??: after the solution was shown, the best move no longer counts.
        assert!(session.advance());
        assert_eq!((session.index(), session.status()), (1, &open(None)));
        assert_eq!(session.position_id(), Some(line[9]));
        assert!(session.show_solution());
        assert_eq!(session.answer(&tree, "d6e5"), Ok(false));
        assert_eq!(session.status(), &RetryStatus::Shown);

        // The finished round keeps its last position and result.
        assert!(session.advance());
        assert_eq!(session.mistake(), None);
        assert_eq!((session.index(), session.found()), (2, 1));
        assert_eq!(session.position_id(), Some(line[9]));
        assert!(!session.advance());
        assert!(!session.show_solution());
        assert_eq!(session.answer(&tree, "d6e5"), Ok(false));
    }

    #[test]
    fn the_card_gives_nothing_away_before_the_solution() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let mut session =
            RetrySession::new(&tree, Color::Black, &AnalysedLines::new()).expect("session");
        let card = project_retry_card(&session, &tree);
        assert_eq!(card.title, "Mistake 1 of 2");
        assert_eq!(card.prompt, "You played 4... g6. Find a better move.");
        assert_eq!((card.feedback.as_str(), card.solution.as_str()), ("", ""));
        assert_eq!(card.next_label, "Show solution");
        assert_eq!(session.solution(), None);

        for (answer, feedback) in [
            ("a7a6", "a6 is not the best move. Try again."),
            ("g7g6", "g6 is the move you played. Try again."),
        ] {
            assert_eq!(session.answer(&tree, answer), Ok(true));
            let card = project_retry_card(&session, &tree);
            assert_eq!(card.feedback_kind, RetryFeedback::Wrong);
            assert_eq!(card.feedback, feedback);
            assert_eq!(card.solution, "");
        }

        assert_eq!(session.answer(&tree, "b8c6"), Ok(true));
        let card = project_retry_card(&session, &tree);
        assert_eq!(card.feedback_kind, RetryFeedback::Found);
        assert_eq!(card.feedback, "Nc6 is the best move!");
        assert_eq!(card.solution, "4... Nc6 5. h3 Bh5");
        assert_eq!(card.next_label, "Next mistake");
        assert_eq!(session.next_step(), Action::NextRetry);

        assert!(session.advance());
        assert_eq!(session.next_step(), Action::ShowRetrySolution);
        assert!(session.show_solution());
        let card = project_retry_card(&session, &tree);
        assert_eq!(card.prompt, "You played 5... Bxd1.");
        assert_eq!(card.solution, "5... dxe5");
        assert_eq!(card.next_label, "Show result");

        assert!(session.advance());
        let card = project_retry_card(&session, &tree);
        assert_eq!(card.prompt, "1 of 2 found");
        assert_eq!(card.next_label, "Done");
        assert_eq!(session.next_step(), Action::StopRetry);
    }

    #[test]
    fn analysed_lines_come_before_saved_ones_unless_they_repeat_the_mistake() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let line = tree.main_line();
        let best_line = |analysed: &str| {
            let analysed = AnalysedLines::from([(line[7], vec![analysed.to_owned()])]);
            let session = RetrySession::new(&tree, Color::Black, &analysed).expect("session");
            session.mistake().expect("mistake").best_line[0].clone()
        };
        assert_eq!(best_line("g8f6"), "g8f6");
        assert_eq!(best_line("g7g6"), "b8c6");
        assert_eq!(best_line("e2e4"), "b8c6"); // illegal here
    }

    #[test]
    fn sides_without_usable_mistakes_get_an_explanation() {
        let start = |pgn: &str, side| {
            let tree = parse_pgn(pgn).expect("valid PGN");
            RetrySession::new(&tree, side, &AnalysedLines::new()).map(|session| session.total())
        };
        // White's 4. Nc3? has no known better move.
        assert_eq!(
            start(GAME, Color::White),
            Err(RetryUnavailable::NoBestMoves)
        );
        // Neither `?!` nor marks in variations count.
        assert_eq!(
            start(
                "1. e4?! { Inaccuracy. d4 was best. } (1. f3? { Mistake. e4 was best. }) *",
                Color::White
            ),
            Err(RetryUnavailable::NoMistakes)
        );
        assert_eq!(start("*", Color::Black), Err(RetryUnavailable::NoMistakes));
    }

    #[test]
    fn any_checkmate_and_either_castling_notation_count() {
        // Both Qh5xf7 and Bc4xf7 attack f7, only the queen mates; the known line is another one.
        let tree =
            parse_pgn("1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. d3?? { Blunder. Bxf7+ was best. } *")
                .expect("valid PGN");
        let mut session =
            RetrySession::new(&tree, Color::White, &AnalysedLines::new()).expect("session");
        assert_eq!(session.answer(&tree, "h5f7"), Ok(true));
        assert_eq!(
            session.status(),
            &RetryStatus::Found {
                answer: "Qxf7#".to_owned(),
                line: vec!["h5f7".to_owned()],
            }
        );

        let tree = parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bc4 Bc5 4. a3? { Mistake. O-O was best. } *")
            .expect("valid PGN");
        for castling in ["e1g1", "e1h1"] {
            let mut session =
                RetrySession::new(&tree, Color::White, &AnalysedLines::new()).expect("session");
            assert_eq!(session.answer(&tree, castling), Ok(true));
            assert_eq!(session.found(), 1, "{castling}");
        }
    }
}
