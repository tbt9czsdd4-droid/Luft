//! Per-side summary of an evaluated game: accuracy and number of marked mistakes.

use shakmaty::Color;

use crate::annotate::{MoveClassification, expected_score_loss};
use crate::eval::{Eval, Score};
use crate::tree::GameTree;

/// Evaluation of the standard starting position (White POV centipawns, the value Lichess uses)
/// for games without their own: PGN has no usual place for an evaluation before the first move.
const STANDARD_START_CP: i32 = 15;

/// How one side played.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SideReport {
    /// Average move accuracy in percent (`0.0..=100.0`), or `None` if this side made no move.
    pub accuracy: Option<f64>,
    /// Main-line moves marked `?!`.
    pub inaccuracies: usize,
    /// Main-line moves marked `?`.
    pub mistakes: usize,
    /// Main-line moves marked `??`.
    pub blunders: usize,
}

/// How both sides played on the main line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GameReport {
    pub white: SideReport,
    pub black: SideReport,
}

impl GameReport {
    #[must_use]
    pub const fn side(&self, color: Color) -> &SideReport {
        match color {
            Color::White => &self.white,
            Color::Black => &self.black,
        }
    }
}

/// Accuracy in percent of one move that lost `loss` expected score (`E`, in `[0, 1]`).
///
/// This is Lichess's published curve, which takes the loss in percentage points.
#[must_use]
pub fn move_accuracy(loss: f64) -> f64 {
    if loss <= 0.0 {
        return 100.0;
    }
    let accuracy = 103.166_810_071_164_9 * (-0.043_544_153_867_539_51 * loss * 100.0).exp()
        - 3.166_924_740_191_411;
    accuracy.clamp(0.0, 100.0)
}

/// Report on the main line of `tree`, given the evaluation of each of its positions.
///
/// `evals` runs parallel to [`GameTree::main_line`], starting with the root. Returns `None` if
/// the main line has no moves or any of its positions has no evaluation; only the standard
/// starting position may lack one.
///
/// Mistakes are counted from the marks on the moves, not from the evaluations, so marks set or
/// removed by hand count as well.
#[must_use]
pub fn game_report(tree: &GameTree, evals: &[Option<Eval>]) -> Option<GameReport> {
    let main_line = tree.main_line();
    if main_line.len() < 2 || main_line.len() != evals.len() {
        return None;
    }

    let mut report = GameReport::default();
    let mut accuracy_sums = [0.0_f64; 2];
    let mut move_counts = [0_u32; 2];
    let mut before = evals[0].or_else(|| standard_start_eval(tree))?;
    let mut mover = tree.node(tree.root())?.position().turn();

    for (&node_id, after) in main_line.iter().zip(evals).skip(1) {
        let after = (*after)?;
        let loss = expected_score_loss(&before, &after, mover)?;
        let side_index = usize::from(mover.is_black());
        accuracy_sums[side_index] += move_accuracy(loss);
        move_counts[side_index] += 1;

        let side = match mover {
            Color::White => &mut report.white,
            Color::Black => &mut report.black,
        };
        match tree.node(node_id)?.annotations().marked_mistake() {
            Some(MoveClassification::Inaccuracy) => side.inaccuracies += 1,
            Some(MoveClassification::Mistake) => side.mistakes += 1,
            Some(MoveClassification::Blunder) => side.blunders += 1,
            Some(MoveClassification::Ok) | None => {}
        }

        before = after;
        mover = !mover;
    }

    let average =
        |i: usize| (move_counts[i] > 0).then(|| accuracy_sums[i] / f64::from(move_counts[i]));
    report.white.accuracy = average(0);
    report.black.accuracy = average(1);
    Some(report)
}

fn standard_start_eval(tree: &GameTree) -> Option<Eval> {
    tree.root_fen().is_none().then(|| Eval {
        score: Some(Score::Cp(STANDARD_START_CP)),
        ..Eval::default()
    })
}

#[cfg(test)]
mod tests {
    use shakmaty::CastlingMode;

    use super::*;
    use crate::annotations::Nag;
    use crate::eval::Wdl;

    /// Evaluation with exactly this White-POV expected score.
    fn e(permille: u16) -> Option<Eval> {
        Some(Eval {
            wdl: Some(Wdl {
                win: permille,
                draw: 0,
                loss: 1000 - permille,
            }),
            ..Eval::default()
        })
    }

    fn mate(winner: Color, moves: u32) -> Option<Eval> {
        Some(Eval {
            score: Some(Score::Mate { winner, moves }),
            ..Eval::default()
        })
    }

    fn play(tree: &mut GameTree, sans: &[&str]) {
        let mut current = tree.root();
        for san in sans {
            current = tree.add_san_move(current, san).expect("legal move");
        }
    }

    fn mark(tree: &mut GameTree, ply: usize, nags: &[Nag]) {
        let id = tree.main_line()[ply];
        tree.annotations_mut(id).expect("node").nags = nags.to_vec();
    }

    fn assert_close(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("accuracy");
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn move_accuracy_follows_the_published_curve() {
        for (loss, expected) in [
            (0.0, 100.0),
            (-0.1, 100.0),
            (0.05, 79.82),
            (0.10, 63.58),
            (0.20, 40.02),
            (0.50, 8.53),
            (1.0, 0.0),
        ] {
            let actual = move_accuracy(loss);
            assert!((actual - expected).abs() < 0.01, "{loss}: {actual}");
        }
    }

    #[test]
    fn averages_each_side_and_ignores_gains() {
        let mut tree = GameTree::new();
        play(&mut tree, &["e4", "e5", "Nf3", "Nc6"]);
        // White loses 0.10, then nothing; Black gives away 0.20, then 0.05.
        let report = game_report(&tree, &[e(500), e(400), e(600), e(600), e(650)]).expect("report");
        assert_close(report.white.accuracy, (move_accuracy(0.10) + 100.0) / 2.0);
        assert_close(
            report.black.accuracy,
            (move_accuracy(0.20) + move_accuracy(0.05)) / 2.0,
        );

        // A position that improves for the mover counts as a perfect move.
        let gains = game_report(&tree, &[e(500), e(600), e(500), e(600), e(500)]).expect("report");
        assert_close(gains.white.accuracy, 100.0);
        assert_close(gains.black.accuracy, 100.0);
    }

    #[test]
    fn counts_marked_moves_per_side_on_the_main_line_only() {
        let mut tree = GameTree::new();
        play(&mut tree, &["e4", "e5", "Nf3", "Nc6", "Bb5", "a6"]);
        mark(&mut tree, 0, &[Nag::BLUNDER]);
        mark(&mut tree, 1, &[Nag::DUBIOUS]);
        mark(&mut tree, 2, &[Nag::BLUNDER]);
        mark(&mut tree, 3, &[Nag::GOOD]);
        mark(&mut tree, 4, &[Nag::EQUAL, Nag::MISTAKE]);
        mark(&mut tree, 5, &[Nag::DUBIOUS]);
        // Contradictory marks from another program count once.
        mark(&mut tree, 6, &[Nag::GOOD, Nag::MISTAKE, Nag::BLUNDER]);
        let variation = tree.add_san_move(tree.root(), "g4").expect("g4");
        tree.annotations_mut(variation)
            .expect("node")
            .add_nag(Nag::BLUNDER);

        let report = game_report(&tree, &[e(500); 7]).expect("report");
        let counts = |side: &SideReport| (side.inaccuracies, side.mistakes, side.blunders);
        assert_eq!(counts(report.side(Color::White)), (2, 0, 0));
        assert_eq!(counts(report.side(Color::Black)), (0, 2, 1));
    }

    #[test]
    fn mates_count_as_a_certain_result() {
        // Fool's mate: 2. g4 allows mate in one from an even position.
        let mut tree = GameTree::new();
        play(&mut tree, &["f3", "e5", "g4", "Qh4#"]);
        let evals = [
            e(500),
            e(500),
            e(500),
            mate(Color::Black, 1),
            mate(Color::Black, 0),
        ];
        let report = game_report(&tree, &evals).expect("report");
        assert_close(report.white.accuracy, (100.0 + move_accuracy(0.5)) / 2.0);
        assert_close(report.black.accuracy, 100.0);
    }

    #[test]
    fn custom_start_with_black_to_move() {
        let fen = "4k3/8/8/8/8/8/4P3/4K3 b - - 0 1";
        let mut tree = GameTree::from_fen(fen, CastlingMode::Standard).expect("fen");
        play(&mut tree, &["Kd7"]);
        mark(&mut tree, 1, &[Nag::MISTAKE]);
        let report = game_report(&tree, &[e(700), e(800)]).expect("report");
        assert_close(report.black.accuracy, move_accuracy(0.1));
        assert_eq!(report.black.mistakes, 1);
        assert_eq!(report.white, SideReport::default());

        // The value of a custom start is unknown without an evaluation.
        assert_eq!(game_report(&tree, &[None, e(800)]), None);
    }

    #[test]
    fn incomplete_games_have_no_report() {
        let mut tree = GameTree::new();
        assert_eq!(game_report(&tree, &[e(500)]), None);

        play(&mut tree, &["e4", "e5"]);
        assert_eq!(game_report(&tree, &[]), None);
        assert_eq!(game_report(&tree, &[e(500), None, e(500)]), None);
        assert_eq!(game_report(&tree, &[e(500), e(500), None]), None);
        let without_score = Some(Eval::default());
        assert_eq!(game_report(&tree, &[e(500), without_score, e(500)]), None);
    }

    #[test]
    fn standard_start_needs_no_evaluation() {
        let mut tree = GameTree::new();
        play(&mut tree, &["e4"]);
        let start = 1.0 / (1.0 + (-0.003_682_08_f64 * 15.0).exp());
        let report = game_report(&tree, &[None, e(400)]).expect("report");
        assert_close(report.white.accuracy, move_accuracy(start - 0.4));
        assert_eq!(report.black.accuracy, None);
    }
}
