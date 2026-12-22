//! Retry session: replaying one side's own mistakes and looking for a better move.
//!
//! A session only reads the game. [`crate::state::AppState`] shows the position before the open
//! mistake, passes answers on, and ends the session when the game changes. The UI shell runs the
//! searches a session asks for with [`RetrySession::wanted_search`].

use std::collections::HashMap;

use luft_core::{
    ClassificationThresholds, Color, CoreError, EngineKind, GameNode, GameTree, Move,
    MoveClassification, NodeId, PositionState, classify_loss, saved_best_line,
};

use crate::action::Action;
use crate::analysis::{AnalysisLine, NodeAnalysis, format_san_line};

/// Engine lines of each analysed position, best first.
pub type AnalysedLines = HashMap<NodeId, Vec<AnalysedLine>>;

/// One engine line of a position.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysedLine {
    /// UCI moves of the line.
    pub moves: Vec<String>,
    /// Expected score for the side to move, if the engine looked at the move closely enough to
    /// compare it with others.
    pub expected: Option<f64>,
}

/// Visits an MCTS engine must have spent on a move in a normal analysis for its score to count.
pub const MIN_ANALYSED_VISITS: u64 = 100;
/// The same for the short search that compares only two moves. A move without any visit is
/// reported with the score of its parent, as if it were as good as the best one.
pub const MIN_COMPARED_VISITS: u64 = 1;

/// The lines of `analysis`, a search of a position with `mover` to move.
#[must_use]
pub fn analysed_lines(analysis: &NodeAnalysis, mover: Color, min_visits: u64) -> Vec<AnalysedLine> {
    let is_reliable = |line: &AnalysisLine| match (analysis.kind, line.visits()) {
        (EngineKind::AlphaBeta, _) => true,
        (EngineKind::Mcts, Some(visits)) => visits >= min_visits,
        // Without statistics, a reply at least shows that the move was visited.
        (EngineKind::Mcts, None) => line.pv.len() > 1,
    };
    analysis
        .ranked_lines()
        .into_iter()
        .map(|line| AnalysedLine {
            moves: line.pv.clone(),
            expected: line
                .best_eval()
                .filter(|_| is_reliable(line))
                .and_then(|eval| eval.expected_score_for(mover)),
        })
        .collect()
}

/// A short search the session needs, limited to `moves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrySearch {
    pub position_id: NodeId,
    /// UCI moves: the best move and the answer, or every move but the mistake to find the best.
    pub moves: Vec<String>,
}

/// One mistake of the session.
#[derive(Debug, Clone, PartialEq)]
pub struct RetryMistake {
    /// The move marked `?` or `??`.
    pub move_id: NodeId,
    /// The position it was played in.
    pub position_id: NodeId,
    /// UCI moves of the best line, starting with the best move; empty until the engine has found
    /// one.
    pub best_line: Vec<String>,
    best_move: Option<Move>,
    played: Move,
    /// Lines of the analysis done before the session.
    analysed: Vec<AnalysedLine>,
    /// All legal UCI moves but the played one, if the best move is unknown.
    alternatives: Vec<String>,
}

/// Why an answer was turned down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// It is not the best move, and there is no engine to compare them.
    NotBest,
    /// It is the mistake itself.
    Repeated,
    /// It loses too much compared with the best move.
    TooWeak,
    /// The engine gave no usable score for it.
    NotJudged,
}

/// What has happened to the open mistake so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryStatus {
    /// Waiting for an answer. Holds the latest wrong one (SAN), if any.
    Open {
        rejected: Option<(String, Rejection)>,
    },
    /// The engine compares the answer (SAN and UCI) with the best move.
    Checking { answer: String, uci: String },
    /// Answered correctly with the move `answer` (SAN). `line` is the best line, or the line of
    /// the answer if that is another good move.
    Found { answer: String, line: Vec<String> },
    /// The solution was shown before a correct answer.
    Shown,
}

const UNANSWERED: RetryStatus = RetryStatus::Open { rejected: None };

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
#[derive(Debug, Clone, PartialEq)]
pub struct RetrySession {
    side: Color,
    /// An engine can compare answers and look for unknown best moves.
    has_engine: bool,
    mistakes: Vec<RetryMistake>,
    /// Index of the open mistake; `mistakes.len()` once the round is finished.
    index: usize,
    status: RetryStatus,
    found: usize,
}

impl RetrySession {
    /// Collect the main-line moves of `side` marked `?` or `??`. The best move comes from
    /// `analysed`, or else from the line saved in the game. Without either, `has_engine` decides
    /// whether it is searched for later or the mistake is skipped.
    pub fn new(
        tree: &GameTree,
        side: Color,
        analysed: &AnalysedLines,
        has_engine: bool,
    ) -> Result<Self, RetryUnavailable> {
        let mut any_marked = false;
        let mut mistakes = Vec::new();
        for move_id in tree.main_line() {
            let Some((node, position)) = marked_move(tree, move_id, side) else {
                continue;
            };
            any_marked = true;
            mistakes.extend(
                retry_mistake(tree, node, position, analysed)
                    .filter(|mistake| mistake.best_move.is_some() || has_engine),
            );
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
            has_engine,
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

    /// Whether a mistake waits for an answer, or for the engine's opinion of one.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.mistake().is_some()
            && matches!(
                self.status,
                RetryStatus::Open { .. } | RetryStatus::Checking { .. }
            )
    }

    /// Whether a move entered on the board is taken as an answer.
    #[must_use]
    pub fn accepts_answer(&self) -> bool {
        self.mistake().is_some() && matches!(self.status, RetryStatus::Open { .. })
    }

    /// UCI move of the answer the board shows as played: one that is being checked or is correct.
    #[must_use]
    pub fn shown_answer(&self) -> Option<&str> {
        self.mistake()?;
        match &self.status {
            RetryStatus::Open { .. } | RetryStatus::Shown => None,
            RetryStatus::Checking { uci, .. } => Some(uci),
            RetryStatus::Found { line, .. } => line.first().map(String::as_str),
        }
    }

    /// Whether an engine can judge answers other than the best move.
    #[must_use]
    pub const fn has_engine(&self) -> bool {
        self.has_engine
    }

    /// The search needed now: for an unknown best move, or to compare the answer with it.
    #[must_use]
    pub fn wanted_search(&self) -> Option<RetrySearch> {
        let mistake = self.mistake().filter(|_| self.has_engine)?;
        let moves = match (mistake.best_line.first(), &self.status) {
            (None, RetryStatus::Found { .. }) => return None,
            (None, _) => mistake.alternatives.clone(),
            (Some(best), RetryStatus::Checking { uci, .. }) => vec![best.clone(), uci.clone()],
            (Some(_), _) => return None,
        };
        Some(RetrySearch {
            position_id: mistake.position_id,
            moves,
        })
    }

    /// UCI moves of the line to show, once the open mistake is solved or given up. Empty while
    /// the best move is still being searched for.
    #[must_use]
    pub fn solution(&self) -> Option<&[String]> {
        let mistake = self.mistake()?;
        match &self.status {
            RetryStatus::Open { .. } | RetryStatus::Checking { .. } => None,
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
                self.accepts_answer().then_some(action)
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

    /// Judge the UCI move `uci`: the best move and any checkmate are correct, and so is a move
    /// that loses less than an inaccuracy. The engine has to compare a move that was not analysed.
    ///
    /// Returns whether the session changed; it does not while an answer is being checked, or once
    /// the mistake is solved or shown.
    pub(crate) fn answer(&mut self, tree: &GameTree, uci: &str) -> Result<bool, CoreError> {
        if !self.accepts_answer() {
            return Ok(false);
        }
        self.judge(tree, uci)
    }

    fn judge(&mut self, tree: &GameTree, uci: &str) -> Result<bool, CoreError> {
        let Some(mistake) = self.mistakes.get(self.index) else {
            return Ok(false);
        };
        let position = position_of(tree, mistake)?;
        let mv = position.parse_uci(uci)?;
        let (after, record) = position.play(mv)?;
        self.status = if mistake.best_move == Some(mv) {
            RetryStatus::Found {
                answer: record.san,
                line: mistake.best_line.clone(),
            }
        } else if after.is_checkmate() {
            RetryStatus::Found {
                answer: record.san,
                line: vec![record.uci],
            }
        } else if mv == mistake.played {
            rejected(record.san, Rejection::Repeated)
        } else if let Some(verdict) = mistake.compare(position, mv, &mistake.analysed) {
            verdict.into_status(record.san)
        } else if self.has_engine {
            RetryStatus::Checking {
                answer: record.san,
                uci: record.uci,
            }
        } else {
            rejected(record.san, Rejection::NotBest)
        };
        self.count_if_found();
        Ok(true)
    }

    /// Take the result of [`Self::wanted_search`], best line first. Returns whether the card or
    /// the wanted search changed.
    pub(crate) fn finish_search(
        &mut self,
        tree: &GameTree,
        lines: Vec<AnalysedLine>,
    ) -> Result<bool, CoreError> {
        if self.wanted_search().is_none() {
            return Ok(false);
        }
        let Some(mistake) = self.mistakes.get_mut(self.index) else {
            return Ok(false);
        };
        let position = position_of(tree, mistake)?;
        if mistake.best_move.is_none() {
            let best = lines.into_iter().next().and_then(|line| {
                let mv = position.parse_uci(line.moves.first()?).ok()?;
                Some((mv, line.moves))
            });
            let Some((mv, line)) = best else {
                // Asking again would keep the engine busy for ever.
                return Ok(self.lose_engine());
            };
            mistake.best_move = Some(mv);
            mistake.best_line = line;
            return match self.status.clone() {
                RetryStatus::Checking { uci, .. } => self.judge(tree, &uci),
                RetryStatus::Shown => Ok(true),
                RetryStatus::Open { .. } | RetryStatus::Found { .. } => Ok(false),
            };
        }
        if let RetryStatus::Checking { answer, uci } = &self.status {
            let mv = position.parse_uci(uci)?;
            let answer = answer.clone();
            self.status = match mistake.compare(position, mv, &lines) {
                Some(verdict) => verdict.into_status(answer),
                None => rejected(answer, Rejection::NotJudged),
            };
            self.count_if_found();
        }
        Ok(true)
    }

    /// Go on without an engine: only known best moves are accepted, and mistakes still to come
    /// without one are skipped. Returns whether the session changed.
    pub(crate) fn lose_engine(&mut self) -> bool {
        if !self.has_engine {
            return false;
        }
        self.has_engine = false;
        let skips_open = self.mistake().is_some_and(|m| m.best_move.is_none());
        let mut later = self.mistakes.split_off(self.index);
        later.retain(|mistake| mistake.best_move.is_some());
        self.mistakes.append(&mut later);
        if skips_open {
            self.status = UNANSWERED;
        } else if let RetryStatus::Checking { answer, .. } = &self.status {
            self.status = rejected(answer.clone(), Rejection::NotBest);
        }
        true
    }

    fn count_if_found(&mut self) {
        if matches!(self.status, RetryStatus::Found { .. }) {
            self.found += 1;
        }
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

fn rejected(answer: String, reason: Rejection) -> RetryStatus {
    RetryStatus::Open {
        rejected: Some((answer, reason)),
    }
}

fn position_of<'a>(
    tree: &'a GameTree,
    mistake: &RetryMistake,
) -> Result<&'a PositionState, CoreError> {
    tree.node(mistake.position_id)
        .map(GameNode::position)
        .ok_or(CoreError::InvalidNodeId(mistake.position_id))
}

/// Result of comparing an answer with the best move.
enum Verdict {
    /// Good enough; holds the line of the answer.
    Good(Vec<String>),
    TooWeak,
}

impl Verdict {
    fn into_status(self, answer: String) -> RetryStatus {
        match self {
            Self::Good(line) => RetryStatus::Found { answer, line },
            Self::TooWeak => rejected(answer, Rejection::TooWeak),
        }
    }
}

impl RetryMistake {
    /// Compare `answer` with the best move by their scores in `lines`, which come from one search
    /// of `position`. `None` if one of them has no usable score.
    fn compare(
        &self,
        position: &PositionState,
        answer: Move,
        lines: &[AnalysedLine],
    ) -> Option<Verdict> {
        let line_of = |mv: Move| {
            lines.iter().find(|line| {
                line.moves
                    .first()
                    .is_some_and(|uci| position.parse_uci(uci) == Ok(mv))
            })
        };
        let best = line_of(self.best_move?)?.expected?;
        let line = line_of(answer)?;
        let loss = best - line.expected?;
        let class = classify_loss(loss, ClassificationThresholds::default());
        Some(if class.is_error() {
            Verdict::TooWeak
        } else {
            Verdict::Good(line.moves.clone())
        })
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
    /// The engine is working on the answer or the solution.
    Busy,
}

/// Texts of the card shown in place of the engine lines and move list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryCardView {
    pub title: String,
    pub prompt: String,
    /// Says that other good moves are not accepted; empty with an engine.
    pub note: &'static str,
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
            note: "",
            feedback_kind: RetryFeedback::None,
            feedback: String::new(),
            solution: String::new(),
            next_label: "Done",
        };
    };

    let played_move = format_san_line(position, std::slice::from_ref(&played.uci), 1);
    let solution = session.solution().unwrap_or_default();
    let (feedback_kind, feedback) = match session.status() {
        RetryStatus::Open { rejected: None } => (RetryFeedback::None, String::new()),
        RetryStatus::Open {
            rejected: Some((san, reason)),
        } => (
            RetryFeedback::Wrong,
            match reason {
                Rejection::NotBest => format!("{san} is not the best move. Try again."),
                Rejection::Repeated => format!("{san} is the move you played. Try again."),
                Rejection::TooWeak => format!("{san} is not good enough. Try again."),
                Rejection::NotJudged => {
                    format!("The engine could not judge {san} in time. Try again.")
                }
            },
        ),
        RetryStatus::Checking { answer, .. } => {
            (RetryFeedback::Busy, format!("Checking {answer}\u{2026}"))
        }
        RetryStatus::Found { answer, .. } if answer.ends_with('#') => {
            (RetryFeedback::Found, format!("{answer} is checkmate!"))
        }
        RetryStatus::Found { answer, .. } => {
            let feedback = match other_best_move(session, position) {
                Some(best) => format!("{answer} is good too! The best move was {best}."),
                None => format!("{answer} is the best move!"),
            };
            (RetryFeedback::Found, feedback)
        }
        RetryStatus::Shown if solution.is_empty() => (
            RetryFeedback::Busy,
            "Looking for the best move\u{2026}".to_owned(),
        ),
        RetryStatus::Shown => (RetryFeedback::Shown, "The best move was:".to_owned()),
    };
    RetryCardView {
        title: format!("Mistake {} of {total}", session.index() + 1),
        prompt: if session.is_open() {
            format!("You played {played_move}. Find a better move.")
        } else {
            format!("You played {played_move}.")
        },
        note: if session.is_open() && !session.has_engine() {
            "No engine available: only the known best move is accepted."
        } else {
            ""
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

/// SAN of the best move, if the solution shown starts with another move.
fn other_best_move(session: &RetrySession, position: &PositionState) -> Option<String> {
    let mv = session.mistake()?.best_move?;
    let shown = position.parse_uci(session.solution()?.first()?).ok()?;
    let (_, record) = position.play(mv).ok()?;
    (shown != mv).then_some(record.san)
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

/// The mistake with the best move known for it, if any. `None` if the played move was the only one.
fn retry_mistake(
    tree: &GameTree,
    node: &GameNode,
    position: &PositionState,
    analysed: &AnalysedLines,
) -> Option<RetryMistake> {
    let position_id = node.parent()?;
    let played = node.incoming()?.mv;
    let analysed = analysed.get(&position_id).cloned().unwrap_or_default();
    let with_best_move = |best_line: Vec<String>| {
        let best_move = position.parse_uci(best_line.first()?).ok()?;
        (best_move != played).then_some((best_line, best_move))
    };
    let known = analysed
        .first()
        .and_then(|line| with_best_move(line.moves.clone()))
        .or_else(|| saved_best_line(tree, node.id()).and_then(with_best_move));
    let (best_line, best_move, alternatives) = match known {
        Some((line, mv)) => (line, Some(mv), Vec::new()),
        None => {
            let mut moves = position.legal_uci_moves();
            moves.retain(|uci| position.parse_uci(uci) != Ok(played));
            if moves.is_empty() {
                return None;
            }
            (Vec::new(), None, moves)
        }
    };
    Some(RetryMistake {
        move_id: node.id(),
        position_id,
        best_line,
        best_move,
        played,
        analysed,
        alternatives,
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

    /// A session without an engine or earlier analysis.
    fn without_engine(tree: &GameTree, side: Color) -> RetrySession {
        RetrySession::new(tree, side, &AnalysedLines::new(), false).expect("session")
    }

    /// Engine lines: first move or whole line, and expected score for the side to move.
    fn lines(lines: &[(&str, Option<f64>)]) -> Vec<AnalysedLine> {
        let line = |&(moves, expected): &(&str, Option<f64>)| AnalysedLine {
            moves: moves.split(' ').map(str::to_owned).collect(),
            expected,
        };
        lines.iter().map(line).collect()
    }

    fn found(answer: &str, line: &[&str]) -> RetryStatus {
        RetryStatus::Found {
            answer: answer.to_owned(),
            line: line.iter().map(|&uci| uci.to_owned()).collect(),
        }
    }

    #[test]
    fn a_round_visits_mistakes_and_blunders_of_one_side() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let line = tree.main_line();
        let mut session = without_engine(&tree, Color::Black);
        assert_eq!((session.side(), session.total()), (Color::Black, 2));

        // 4... g6?, not 3... Bg4?!: a wrong answer can be repeated and still be found.
        let mistake = session.mistake().expect("first mistake").clone();
        assert_eq!((mistake.position_id, mistake.move_id), (line[7], line[8]));
        assert_eq!(mistake.best_line, ["b8c6", "h2h3", "g4h5"]);
        assert_eq!(session.answer(&tree, "g7g6"), Ok(true));
        assert_eq!(
            *session.status(),
            rejected("g6".to_owned(), Rejection::Repeated)
        );
        assert!(session.answer(&tree, "g7g3").is_err());
        assert_eq!(
            *session.status(),
            rejected("g6".to_owned(), Rejection::Repeated)
        );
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
        assert_eq!((session.index(), session.status()), (1, &UNANSWERED));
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
        let mut session = without_engine(&tree, Color::Black);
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
            let analysed = AnalysedLines::from([(line[7], lines(&[(analysed, None)]))]);
            let session =
                RetrySession::new(&tree, Color::Black, &analysed, false).expect("session");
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
            RetrySession::new(&tree, side, &AnalysedLines::new(), false)
                .map(|session| session.total())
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
        let mut session = without_engine(&tree, Color::White);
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
            let mut session = without_engine(&tree, Color::White);
            assert_eq!(session.answer(&tree, castling), Ok(true));
            assert_eq!(session.found(), 1, "{castling}");
        }
    }

    #[test]
    fn analysed_answers_are_judged_at_once() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let line = tree.main_line();
        let analysed = AnalysedLines::from([(
            line[7],
            lines(&[
                ("b8c6 h2h3", Some(0.50)),
                ("g8f6 h2h3", Some(0.46)),
                ("h7h6", Some(0.45)),
                ("g7g6", Some(0.49)),
                ("a7a6", None),
            ]),
        )]);
        let start = |has_engine| {
            RetrySession::new(&tree, Color::Black, &analysed, has_engine).expect("session")
        };
        for has_engine in [false, true] {
            let mut session = start(has_engine);
            // An inaccuracy is not good enough, and the mistake itself never is.
            assert_eq!(session.answer(&tree, "h7h6"), Ok(true));
            let status = rejected("h6".to_owned(), Rejection::TooWeak);
            assert_eq!(*session.status(), status);
            assert_eq!(
                project_retry_card(&session, &tree).feedback,
                "h6 is not good enough. Try again."
            );
            assert_eq!(session.answer(&tree, "g7g6"), Ok(true));
            let status = rejected("g6".to_owned(), Rejection::Repeated);
            assert_eq!(*session.status(), status);

            assert_eq!(session.answer(&tree, "g8f6"), Ok(true));
            assert_eq!(*session.status(), found("Nf6", &["g8f6", "h2h3"]));
            assert_eq!((session.found(), session.wanted_search()), (1, None));
            let card = project_retry_card(&session, &tree);
            assert_eq!(card.feedback, "Nf6 is good too! The best move was Nc6.");
            assert_eq!(card.solution, "4... Nf6 5. h3");
        }

        // A move without a usable score needs the engine.
        let mut session = start(false);
        assert_eq!(session.answer(&tree, "a7a6"), Ok(true));
        assert_eq!(
            *session.status(),
            rejected("a6".to_owned(), Rejection::NotBest)
        );
        assert!(!project_retry_card(&session, &tree).note.is_empty());
        let mut session = start(true);
        assert_eq!(session.answer(&tree, "a7a6"), Ok(true));
        assert_eq!(
            session.wanted_search().map(|search| search.moves),
            Some(vec!["b8c6".to_owned(), "a7a6".to_owned()])
        );
        assert_eq!(project_retry_card(&session, &tree).note, "");
    }

    #[test]
    fn the_engine_compares_other_answers_with_the_best_move() {
        let tree = parse_pgn(GAME).expect("valid PGN");
        let new = || {
            RetrySession::new(&tree, Color::Black, &AnalysedLines::new(), true).expect("session")
        };
        let mut session = new();
        assert_eq!(session.wanted_search(), None);
        assert_eq!(session.finish_search(&tree, Vec::new()), Ok(false));

        // The board shows the answer while it is checked, and takes no other one. Nothing is
        // given away meanwhile.
        for (uci, feedback) in [
            ("a7a6", "Checking a6\u{2026}"),
            ("g8f6", "Checking Nf6\u{2026}"),
        ] {
            let mut session = new();
            assert_eq!(session.shown_answer(), None);
            assert_eq!(session.answer(&tree, uci), Ok(true));
            assert_eq!(session.answer(&tree, "b8c6"), Ok(false));
            assert_eq!(session.shown_answer(), Some(uci));
            let search = session.wanted_search().expect("search");
            assert_eq!(search.position_id, tree.main_line()[7]);
            assert_eq!(search.moves, ["b8c6", uci]);
            let card = project_retry_card(&session, &tree);
            assert_eq!(card.feedback_kind, RetryFeedback::Busy);
            assert_eq!((card.feedback.as_str(), &*card.solution), (feedback, ""));
            assert_eq!(card.next_label, "Show solution");
            assert!(session.is_open());
        }

        // Too weak, no score for one of them, and good enough: better than the best move is fine.
        for (scores, status) in [
            (
                lines(&[("b8c6", Some(0.5)), ("g8f6", Some(0.45))]),
                rejected("Nf6".to_owned(), Rejection::TooWeak),
            ),
            (
                lines(&[("b8c6", Some(0.5)), ("g8f6", None)]),
                rejected("Nf6".to_owned(), Rejection::NotJudged),
            ),
            (
                lines(&[("g8f6", Some(0.5))]),
                rejected("Nf6".to_owned(), Rejection::NotJudged),
            ),
            (
                lines(&[("b8c6", Some(0.5)), ("g8f6 h2h3", Some(0.46))]),
                found("Nf6", &["g8f6", "h2h3"]),
            ),
            (
                lines(&[("g8f6", Some(0.6)), ("b8c6", Some(0.5))]),
                found("Nf6", &["g8f6"]),
            ),
        ] {
            let mut session = new();
            assert_eq!(session.answer(&tree, "g8f6"), Ok(true));
            assert_eq!(session.finish_search(&tree, scores), Ok(true));
            assert_eq!(*session.status(), status);
            assert_eq!(session.wanted_search(), None);
            assert_eq!(session.found(), usize::from(!session.is_open()));
            // A wrong answer is taken back, a good one stays until the next mistake.
            let stays = (!session.is_open()).then_some("g8f6");
            assert_eq!(session.shown_answer(), stays);
            session.advance();
            assert_eq!(session.shown_answer(), None);
        }

        // Skipping drops the search; its answer does not count and is taken back.
        assert_eq!(session.answer(&tree, "g8f6"), Ok(true));
        assert!(session.show_solution());
        assert_eq!(session.shown_answer(), None);
        assert_eq!((session.wanted_search(), session.found()), (None, 0));

        // Without its engine, only the best move counts.
        let mut session = new();
        assert_eq!(session.answer(&tree, "g8f6"), Ok(true));
        assert!(session.lose_engine() && !session.lose_engine());
        assert_eq!(
            *session.status(),
            rejected("Nf6".to_owned(), Rejection::NotBest)
        );
        assert_eq!((session.total(), session.wanted_search()), (2, None));
    }

    #[test]
    fn the_engine_finds_unknown_best_moves() {
        // White's 4. Nc3? and 5. Nxe5?? carry no better move, Black's 4... g6? does.
        let tree = parse_pgn(
            "1. e4 e5 2. Nf3 d6 3. Bc4 Bg4 4. Nc3? g6? { Mistake. Nc6 was best. } 5. Nxe5?? *",
        )
        .expect("valid PGN");
        let line = tree.main_line();
        let new = || {
            RetrySession::new(&tree, Color::White, &AnalysedLines::new(), true).expect("session")
        };
        let mut session = new();
        assert_eq!(session.total(), 2);

        // Every move but the mistake is searched, while the user thinks.
        let search = session.wanted_search().expect("search");
        assert_eq!(search.position_id, line[6]);
        assert!(search.moves.contains(&"h2h3".to_owned()));
        assert!(!search.moves.contains(&"b1c3".to_owned()));
        assert_eq!(project_retry_card(&session, &tree).feedback, "");
        let best = lines(&[("h2h3 g4h5", Some(0.6)), ("d2d3", Some(0.59))]);
        assert_eq!(session.finish_search(&tree, best.clone()), Ok(false));
        assert_eq!(
            (session.wanted_search(), session.status()),
            (None, &UNANSWERED)
        );
        assert_eq!(session.answer(&tree, "h2h3"), Ok(true));
        assert_eq!(*session.status(), found("h3", &["h2h3", "g4h5"]));

        // An early answer waits for the best move and is then compared, unless it is that move.
        for answer in ["h2h3", "d2d3"] {
            let mut session = new();
            assert_eq!(session.answer(&tree, answer), Ok(true));
            assert_eq!(session.wanted_search(), Some(search.clone()));
            assert_eq!(session.finish_search(&tree, best.clone()), Ok(true));
            if answer == "h2h3" {
                assert_eq!((session.found(), session.wanted_search()), (1, None));
            } else {
                let next = session.wanted_search().map(|search| search.moves);
                assert_eq!(next, Some(vec!["h2h3".to_owned(), "d2d3".to_owned()]));
            }
        }

        // The solution appears once it is known.
        let mut session = new();
        assert!(session.show_solution());
        let card = project_retry_card(&session, &tree);
        assert_eq!(card.feedback, "Looking for the best move\u{2026}");
        assert_eq!(card.solution, "");
        assert_eq!(session.finish_search(&tree, best.clone()), Ok(true));
        assert_eq!(project_retry_card(&session, &tree).solution, "4. h3 Bh5");

        // Without an engine, the mistakes still unsolved are skipped; the round keeps the rest.
        assert!(session.advance());
        assert_eq!(session.mistake().map(|m| m.position_id), Some(line[8]));
        assert!(session.lose_engine());
        assert_eq!((session.mistake(), session.total()), (None, 1));

        // An engine that finds nothing is as good as none.
        let mut session = new();
        assert_eq!(session.finish_search(&tree, Vec::new()), Ok(true));
        assert_eq!((session.has_engine(), session.total()), (false, 0));

        // There is nothing better than the only legal move.
        let forced =
            parse_pgn("[SetUp \"1\"]\n[FEN \"7k/8/8/8/8/8/r7/7K w - - 0 1\"]\n\n1. Kg1?? *")
                .expect("valid PGN");
        assert_eq!(
            RetrySession::new(&forced, Color::White, &AnalysedLines::new(), true),
            Err(RetryUnavailable::NoBestMoves)
        );
    }
}
