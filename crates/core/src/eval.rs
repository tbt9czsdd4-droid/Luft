//! Unified engine evaluation (`Eval`) and engine kind detection.
//!
//! UCI engines report scores from the side-to-move's point of view. Luft stores every
//! evaluation from **White's** point of view, so values from different plies can be compared
//! directly. Convert raw UCI values with [`UciEval::to_white_pov`].
//!
//! The derived expected score `E` (see [`Eval::expected_score`]) is the only value that may be
//! compared across engine kinds; never compare raw centipawns between alpha-beta and MCTS engines.

use shakmaty::Color;

/// Logistic slope used to map centipawns to an expected score when no WDL or Q is available.
///
/// `E = 1 / (1 + exp(-k * cp))`, the curve lichess uses for its win-percentage display.
pub const CP_LOGISTIC_SLOPE: f64 = 0.003_682_08;

/// Score from White's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Score {
    /// Centipawns, positive when White is better.
    Cp(i32),
    /// Forced mate: `winner` delivers mate in `moves` full moves (`0` = already checkmated).
    Mate { winner: Color, moves: u32 },
}

impl Score {
    /// Converts a raw UCI score reported from `side_to_move`'s point of view.
    #[must_use]
    pub fn from_uci(side_to_move: Color, score: UciScore) -> Self {
        match score {
            UciScore::Cp(cp) => Self::Cp(match side_to_move {
                Color::White => cp,
                Color::Black => cp.saturating_neg(),
            }),
            // UCI `mate 0` means the side to move is already checkmated.
            UciScore::Mate(n) if n > 0 => Self::Mate {
                winner: side_to_move,
                moves: n.unsigned_abs(),
            },
            UciScore::Mate(n) => Self::Mate {
                winner: !side_to_move,
                moves: n.unsigned_abs(),
            },
        }
    }
}

/// Whether a score is exact or only a search bound (from White's point of view).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ScoreBound {
    #[default]
    Exact,
    /// The true score is at least the reported score (for White).
    Lower,
    /// The true score is at most the reported score (for White).
    Upper,
}

impl ScoreBound {
    /// Returns the bound as seen from the opponent's point of view.
    #[must_use]
    pub fn flipped(self) -> Self {
        match self {
            Self::Exact => Self::Exact,
            Self::Lower => Self::Upper,
            Self::Upper => Self::Lower,
        }
    }
}

/// Win/draw/loss probabilities in permille.
///
/// Inside an [`Eval`] these are from White's point of view (`win` = White wins).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wdl {
    pub win: u16,
    pub draw: u16,
    pub loss: u16,
}

impl Wdl {
    /// Returns the WDL as seen from the opponent's point of view.
    #[must_use]
    pub fn flipped(self) -> Self {
        Self {
            win: self.loss,
            draw: self.draw,
            loss: self.win,
        }
    }

    /// Expected score `(W + D/2) / total`, or `None` if all three values are zero.
    ///
    /// Divides by the actual total rather than a fixed 1000 so rounded engine output
    /// (e.g. totals of 999 or 1001) still yields a value within `[0, 1]`.
    #[must_use]
    pub fn expected_score(self) -> Option<f64> {
        let total = f64::from(self.win) + f64::from(self.draw) + f64::from(self.loss);
        if total <= 0.0 {
            return None;
        }
        Some((f64::from(self.win) + f64::from(self.draw) / 2.0) / total)
    }
}

/// Raw UCI score from the side-to-move's point of view (`score cp` / `score mate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UciScore {
    Cp(i32),
    /// Positive: side to move mates in `n`; negative: side to move is mated in `-n`;
    /// `0`: side to move is already checkmated.
    Mate(i32),
}

/// Raw evaluation as reported by a UCI engine, from the side-to-move's point of view.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct UciEval {
    pub score: Option<UciScore>,
    pub bound: ScoreBound,
    pub wdl: Option<Wdl>,
    /// Lc0-style Q in `[-1, 1]`.
    pub q: Option<f64>,
}

impl UciEval {
    /// Normalises this side-to-move evaluation to White's point of view.
    #[must_use]
    pub fn to_white_pov(self, side_to_move: Color) -> Eval {
        let flip = side_to_move == Color::Black;
        Eval {
            score: self.score.map(|score| Score::from_uci(side_to_move, score)),
            bound: if flip {
                self.bound.flipped()
            } else {
                self.bound
            },
            wdl: self.wdl.map(|wdl| if flip { wdl.flipped() } else { wdl }),
            q: self
                .q
                .filter(|q| q.is_finite())
                .map(|q| if flip { -q } else { q }.clamp(-1.0, 1.0)),
        }
    }
}

/// Unified evaluation, always from White's point of view.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Eval {
    pub score: Option<Score>,
    pub bound: ScoreBound,
    pub wdl: Option<Wdl>,
    /// Lc0-style Q in `[-1, 1]`, positive when White is better.
    pub q: Option<f64>,
}

impl Eval {
    /// Expected score `E` in `[0, 1]` for White.
    ///
    /// Priority: forced mate (`1.0` / `0.0`), then WDL `(W + D/2) / 1000`, then Q `(Q + 1) / 2`,
    /// then a logistic curve over centipawns. Returns `None` if no source is available.
    #[must_use]
    pub fn expected_score(&self) -> Option<f64> {
        if let Some(Score::Mate { winner, .. }) = self.score {
            return Some(match winner {
                Color::White => 1.0,
                Color::Black => 0.0,
            });
        }
        if let Some(e) = self.wdl.and_then(Wdl::expected_score) {
            return Some(e);
        }
        if let Some(q) = self.q.filter(|q| q.is_finite()) {
            return Some((q.clamp(-1.0, 1.0) + 1.0) / 2.0);
        }
        match self.score {
            Some(Score::Cp(cp)) => Some(cp_to_expected_score(cp)),
            _ => None,
        }
    }

    /// Expected score `E` from `pov`'s point of view (`1 - E` for Black).
    #[must_use]
    pub fn expected_score_for(&self, pov: Color) -> Option<f64> {
        self.expected_score().map(|e| match pov {
            Color::White => e,
            Color::Black => 1.0 - e,
        })
    }
}

/// Maps White-POV centipawns to an expected score in `[0, 1]` via [`CP_LOGISTIC_SLOPE`].
#[must_use]
pub fn cp_to_expected_score(cp: i32) -> f64 {
    1.0 / (1.0 + (-CP_LOGISTIC_SLOPE * f64::from(cp)).exp())
}

/// Search algorithm family of a UCI engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    /// Classical alpha-beta (Stockfish-style): best move is `multipv 1`.
    AlphaBeta,
    /// Monte Carlo tree search (Lc0-style): best move is the highest visit count `N`.
    Mcts,
}

/// Case-insensitive `id name` fragments that identify an MCTS engine.
const MCTS_NAME_MARKERS: [&str; 3] = ["lc0", "leela", "ceres"];

/// Detects the engine kind from the UCI `id name`, unless `forced` overrides it.
#[must_use]
pub fn detect_engine_kind(id_name: &str, forced: Option<EngineKind>) -> EngineKind {
    if let Some(kind) = forced {
        return kind;
    }
    let name = id_name.to_ascii_lowercase();
    if MCTS_NAME_MARKERS.iter().any(|marker| name.contains(marker)) {
        EngineKind::Mcts
    } else {
        EngineKind::AlphaBeta
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    fn approx(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("expected score should be present");
        assert!(
            (actual - expected).abs() < EPS,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn cp_is_negated_for_black_to_move() {
        assert_eq!(
            Score::from_uci(Color::White, UciScore::Cp(35)),
            Score::Cp(35)
        );
        assert_eq!(
            Score::from_uci(Color::Black, UciScore::Cp(35)),
            Score::Cp(-35)
        );
        assert_eq!(
            Score::from_uci(Color::Black, UciScore::Cp(i32::MIN)),
            Score::Cp(i32::MAX)
        );
    }

    #[test]
    fn mate_scores_resolve_winner() {
        let white_mates = Score::Mate {
            winner: Color::White,
            moves: 3,
        };
        let black_mates = Score::Mate {
            winner: Color::Black,
            moves: 3,
        };
        assert_eq!(
            Score::from_uci(Color::White, UciScore::Mate(3)),
            white_mates
        );
        assert_eq!(
            Score::from_uci(Color::White, UciScore::Mate(-3)),
            black_mates
        );
        assert_eq!(
            Score::from_uci(Color::Black, UciScore::Mate(3)),
            black_mates
        );
        assert_eq!(
            Score::from_uci(Color::Black, UciScore::Mate(-3)),
            white_mates
        );
    }

    #[test]
    fn mate_zero_means_side_to_move_is_checkmated() {
        assert_eq!(
            Score::from_uci(Color::White, UciScore::Mate(0)),
            Score::Mate {
                winner: Color::Black,
                moves: 0
            }
        );
        assert_eq!(
            Score::from_uci(Color::Black, UciScore::Mate(0)),
            Score::Mate {
                winner: Color::White,
                moves: 0
            }
        );
    }

    #[test]
    fn white_to_move_keeps_values() {
        let raw = UciEval {
            score: Some(UciScore::Cp(20)),
            bound: ScoreBound::Lower,
            wdl: Some(Wdl {
                win: 300,
                draw: 600,
                loss: 100,
            }),
            q: Some(0.25),
        };
        let eval = raw.to_white_pov(Color::White);
        assert_eq!(eval.score, Some(Score::Cp(20)));
        assert_eq!(eval.bound, ScoreBound::Lower);
        assert_eq!(
            eval.wdl,
            Some(Wdl {
                win: 300,
                draw: 600,
                loss: 100
            })
        );
        assert_eq!(eval.q, Some(0.25));
    }

    #[test]
    fn black_to_move_flips_bound_wdl_and_q() {
        let raw = UciEval {
            score: Some(UciScore::Cp(20)),
            bound: ScoreBound::Lower,
            wdl: Some(Wdl {
                win: 300,
                draw: 600,
                loss: 100,
            }),
            q: Some(0.25),
        };
        let eval = raw.to_white_pov(Color::Black);
        assert_eq!(eval.score, Some(Score::Cp(-20)));
        assert_eq!(eval.bound, ScoreBound::Upper);
        assert_eq!(
            eval.wdl,
            Some(Wdl {
                win: 100,
                draw: 600,
                loss: 300
            })
        );
        assert_eq!(eval.q, Some(-0.25));

        let upper = UciEval {
            bound: ScoreBound::Upper,
            ..UciEval::default()
        };
        assert_eq!(upper.to_white_pov(Color::Black).bound, ScoreBound::Lower);
        assert_eq!(
            UciEval::default().to_white_pov(Color::Black).bound,
            ScoreBound::Exact
        );
    }

    #[test]
    fn q_is_clamped_and_non_finite_dropped() {
        let clamp = UciEval {
            q: Some(1.5),
            ..UciEval::default()
        };
        assert_eq!(clamp.to_white_pov(Color::Black).q, Some(-1.0));
        let nan = UciEval {
            q: Some(f64::NAN),
            ..UciEval::default()
        };
        assert_eq!(nan.to_white_pov(Color::White).q, None);
    }

    #[test]
    fn expected_score_prefers_mate_then_wdl_then_q_then_cp() {
        let wdl = Some(Wdl {
            win: 500,
            draw: 400,
            loss: 100,
        });
        let full = Eval {
            score: Some(Score::Cp(-300)),
            bound: ScoreBound::Exact,
            wdl,
            q: Some(-0.9),
        };
        approx(full.expected_score(), 0.7);

        let no_wdl = Eval { wdl: None, ..full };
        approx(no_wdl.expected_score(), 0.05);

        let cp_only = Eval { q: None, ..no_wdl };
        approx(cp_only.expected_score(), cp_to_expected_score(-300));

        let mate = Eval {
            score: Some(Score::Mate {
                winner: Color::Black,
                moves: 2,
            }),
            ..full
        };
        approx(mate.expected_score(), 0.0);
        let white_mate = Eval {
            score: Some(Score::Mate {
                winner: Color::White,
                moves: 0,
            }),
            ..Eval::default()
        };
        approx(white_mate.expected_score(), 1.0);

        assert_eq!(Eval::default().expected_score(), None);
    }

    #[test]
    fn wdl_expected_score_uses_actual_total() {
        approx(
            Wdl {
                win: 0,
                draw: 1000,
                loss: 0,
            }
            .expected_score(),
            0.5,
        );
        approx(
            Wdl {
                win: 333,
                draw: 333,
                loss: 333,
            }
            .expected_score(),
            0.5,
        );
        assert_eq!(
            Wdl {
                win: 0,
                draw: 0,
                loss: 0
            }
            .expected_score(),
            None
        );
        // An all-zero WDL falls through to the next source.
        let eval = Eval {
            wdl: Some(Wdl {
                win: 0,
                draw: 0,
                loss: 0,
            }),
            q: Some(0.0),
            ..Eval::default()
        };
        approx(eval.expected_score(), 0.5);
    }

    #[test]
    fn cp_logistic_curve_is_symmetric_and_monotonic() {
        approx(Some(cp_to_expected_score(0)), 0.5);
        let plus = cp_to_expected_score(150);
        let minus = cp_to_expected_score(-150);
        assert!((plus + minus - 1.0).abs() < EPS);
        assert!(plus > 0.5 && plus < cp_to_expected_score(300));
        assert!(cp_to_expected_score(i32::MAX) <= 1.0);
        assert!(cp_to_expected_score(i32::MIN) >= 0.0);
    }

    #[test]
    fn expected_score_for_black_is_complement() {
        let eval = UciEval {
            wdl: Some(Wdl {
                win: 700,
                draw: 200,
                loss: 100,
            }),
            ..UciEval::default()
        }
        .to_white_pov(Color::Black);
        approx(eval.expected_score(), 0.2);
        approx(eval.expected_score_for(Color::Black), 0.8);
        approx(eval.expected_score_for(Color::White), 0.2);
    }

    #[test]
    fn detects_mcts_engines_by_name() {
        for name in [
            "Lc0 v0.33.0-rc0",
            "lc0",
            "Leela Chess Zero",
            "Ceres 1.0",
            "CERES",
        ] {
            assert_eq!(detect_engine_kind(name, None), EngineKind::Mcts, "{name}");
        }
        for name in ["Stockfish 19", "Komodo Dragon", "Berserk 13", ""] {
            assert_eq!(
                detect_engine_kind(name, None),
                EngineKind::AlphaBeta,
                "{name}"
            );
        }
    }

    #[test]
    fn override_wins_over_detection() {
        assert_eq!(
            detect_engine_kind("Stockfish 19", Some(EngineKind::Mcts)),
            EngineKind::Mcts
        );
        assert_eq!(
            detect_engine_kind("Lc0 v0.33", Some(EngineKind::AlphaBeta)),
            EngineKind::AlphaBeta
        );
    }
}
