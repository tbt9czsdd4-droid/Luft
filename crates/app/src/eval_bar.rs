//! Evaluation bar: White's expected score `E` of the best line, projected for a vertical bar.
//!
//! The bar is split into a White and a Black segment; White's share is `E` of the node's best
//! line ([`NodeAnalysis::best_line`]), so a forced mate fills it completely for the winner.
//! Without an evaluation the bar stays at 50% with no text, so the board never shifts. The text is
//! the White-POV score in the arrow-label format (`+0.3`, `-12`, `#5`, `#-3`), drawn at the end
//! of the leading side's segment (White's when level).

use luft_core::Eval;

use crate::analysis::NodeAnalysis;
use crate::arrows::{compact_score, winrate};

/// Which side of the board the evaluation bar sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EvalBarSide {
    #[default]
    Left,
    Right,
}

impl EvalBarSide {
    /// Every side in menu order.
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    /// Menu title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

/// Presentational state of the bar, already oriented for the board flip.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalBarView {
    /// Share of the bar height filled from the bottom, `0.0..=1.0`.
    pub bottom_share: f32,
    /// The bottom segment is White's (board not flipped).
    pub bottom_is_white: bool,
    /// White-POV score text; empty without an evaluation.
    pub text: String,
    /// The text sits at the bottom end of the bar (else at the top).
    pub text_at_bottom: bool,
}

/// Projects the bar from the displayed node's analysis (`None` = not analysed yet).
#[must_use]
pub fn eval_bar_view(analysis: Option<&NodeAnalysis>, flipped: bool) -> EvalBarView {
    let eval = analysis
        .and_then(NodeAnalysis::best_line)
        .and_then(|line| line.best_eval());
    let white_e = eval.and_then(|eval| eval.expected_score());
    let (white_share, text) = match (eval, white_e) {
        (Some(eval), Some(e)) => (e.clamp(0.0, 1.0), bar_text(eval)),
        _ => (0.5, String::new()),
    };
    let white_leads = white_share >= 0.5;
    #[allow(clippy::cast_possible_truncation)] // display only, in 0..=1
    let white_share = white_share as f32;
    EvalBarView {
        bottom_share: if flipped {
            1.0 - white_share
        } else {
            white_share
        },
        bottom_is_white: !flipped,
        text,
        text_at_bottom: white_leads != flipped,
    }
}

/// Compact White-POV score; a percentage when the engine only reports WDL / Q.
fn bar_text(eval: Eval) -> String {
    if eval.score.is_some() {
        compact_score(eval)
    } else {
        format!("{}%", winrate(eval))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::AnalysisLine;
    use luft_core::{Color, EngineKind, Score, Wdl};

    fn line(uci: &str, multipv: u32, eval: Option<Eval>) -> AnalysisLine {
        AnalysisLine {
            first_move: uci.to_owned(),
            multipv: Some(multipv),
            pv: vec![uci.to_owned()],
            eval,
            depth: Some(20),
            seldepth: None,
            stats: None,
            stats_eval: None,
        }
    }

    fn score(score: Score) -> Option<Eval> {
        Some(Eval {
            score: Some(score),
            ..Eval::default()
        })
    }

    fn analysis(lines: Vec<AnalysisLine>) -> NodeAnalysis {
        NodeAnalysis {
            kind: EngineKind::AlphaBeta,
            search: None,
            running: true,
            lines,
            depth: None,
            seldepth: None,
            nodes: None,
            nps: None,
            root_visits: None,
        }
    }

    fn approx(a: f32, b: f64) -> bool {
        (f64::from(a) - b).abs() < 1e-4
    }

    #[test]
    fn no_evaluation_is_a_neutral_half_bar_without_text() {
        for analysis in [
            None,
            Some(analysis(Vec::new())),
            Some(analysis(vec![line("e2e4", 1, None)])),
        ] {
            let view = eval_bar_view(analysis.as_ref(), false);
            assert!(approx(view.bottom_share, 0.5));
            assert!(view.bottom_is_white);
            assert_eq!(view.text, "");
        }
    }

    #[test]
    fn best_line_drives_the_white_share_and_score_text() {
        // `multipv 1` is the best line even if listed after `multipv 2`.
        let node = analysis(vec![
            line("d2d4", 2, score(Score::Cp(-300))),
            line("e2e4", 1, score(Score::Cp(150))),
        ]);
        let e = luft_core::cp_to_expected_score(150);
        let view = eval_bar_view(Some(&node), false);
        assert!(approx(view.bottom_share, e));
        assert_eq!(view.text, "+1.5");
        assert!(
            view.text_at_bottom,
            "White leads: text in White's bottom segment"
        );

        // Flipped: White's segment is on top, and so is the text.
        let view = eval_bar_view(Some(&node), true);
        assert!(approx(view.bottom_share, 1.0 - e));
        assert!(!view.bottom_is_white);
        assert!(!view.text_at_bottom);
    }

    #[test]
    fn black_advantage_puts_the_text_in_blacks_segment_and_level_goes_to_white() {
        let node = analysis(vec![line("e7e5", 1, score(Score::Cp(-1250)))]);
        let view = eval_bar_view(Some(&node), false);
        assert!(view.bottom_share < 0.05);
        assert_eq!(view.text, "-12");
        assert!(!view.text_at_bottom);
        assert!(eval_bar_view(Some(&node), true).text_at_bottom);

        let level = analysis(vec![line("e2e4", 1, score(Score::Cp(0)))]);
        let view = eval_bar_view(Some(&level), false);
        assert!(approx(view.bottom_share, 0.5));
        assert_eq!(view.text, "0.0");
        assert!(view.text_at_bottom);
    }

    #[test]
    fn mates_fill_the_bar_for_the_winner() {
        let white = analysis(vec![line(
            "d1h5",
            1,
            score(Score::Mate {
                winner: Color::White,
                moves: 3,
            }),
        )]);
        let view = eval_bar_view(Some(&white), false);
        assert!(approx(view.bottom_share, 1.0));
        assert_eq!(view.text, "#3");
        assert!(view.text_at_bottom);

        let black = analysis(vec![line(
            "d8h4",
            1,
            score(Score::Mate {
                winner: Color::Black,
                moves: 1,
            }),
        )]);
        let view = eval_bar_view(Some(&black), true);
        assert!(
            approx(view.bottom_share, 1.0),
            "flipped: Black's segment is the bottom one"
        );
        assert_eq!(view.text, "#-1");
        assert!(view.text_at_bottom);
    }

    #[test]
    fn wdl_only_evaluation_shows_a_percentage() {
        let eval = Eval {
            wdl: Some(Wdl {
                win: 300,
                draw: 500,
                loss: 200,
            }),
            ..Eval::default()
        };
        let node = analysis(vec![line("e2e4", 1, Some(eval))]);
        let view = eval_bar_view(Some(&node), false);
        assert!(approx(view.bottom_share, 0.55));
        assert_eq!(view.text, "55%");
    }
}
