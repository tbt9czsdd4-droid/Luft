//! Engine arrows: ranking, filtering, colour classes, draw order, visual styles, and board geometry.
//!
//! Follows Nibbler's `81_arrows.js` (GPL-3.0) ranking and filtering rules:
//! - Candidates come from [`NodeAnalysis::ranked_lines`] (alpha-beta by `multipv`, MCTS by `N`).
//! - MCTS arrows need a visit share of at least 1%; alpha-beta engines always show all of their
//!   MultiPV lines (capped by [`ArrowOptions::alpha_beta_max_arrows`] when set) coloured by
//!   expected-score loss. The best line always gets an arrow.
//! - Colour by expected-score loss vs the best line, from the side to move's point of view:
//!   best, good (`< 0.02`), bad (`< 0.04`), terrible.
//! - Only the best-ranked arrow to a square owns the head square (label + one-click move);
//!   arrows are returned longest (Manhattan) first so long arrows sit underneath, ties with
//!   fewer visits first.
//! - Castling arrows run king -> king destination.
//!
//! Visual presentation is controlled by [`ArrowStyle`] (`Minimal`, `Nibbler`, `Classic`) and
//! [`KnightArrowStyle`] (`Elbow`, `Straight`). Every arrow is built as one closed SVG outline
//! (no double-alpha overlaps) with optional subtle dark halo stroke and style-matched
//! [`HeadLabel`] badges.
//!
//! Luft's played-move arrow (optional) differs from Nibbler: when the move actually played next
//! is not one of the kept engine arrows it is still drawn, in its own [`ArrowClass::NextMove`]
//! colour; when it is, the engine arrow is only marked [`EngineArrow::is_next_move`].

use std::cmp::Reverse;
use std::collections::HashSet;
use std::f32::consts::FRAC_PI_2;
use std::fmt::Write as _;

use luft_core::{
    CastlingMode, Color, EngineKind, Eval, Move, PositionState, Score, Square,
    standard_castle_king_dest,
};
use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisLine, NodeAnalysis};
use crate::board::square_to_grid;

/// Side of the square viewbox the arrow geometry is expressed in (100 units per square).
pub const ARROW_VIEWBOX_SIZE: f32 = 800.0;
const SQUARE_SIZE: f32 = ARROW_VIEWBOX_SIZE / 8.0;
/// Shaft width of the best arrow in viewbox units for [`ArrowStyle::Classic`] (10% of a square).
pub const ARROW_BEST_WIDTH: f32 = 10.0;
/// Shaft width of other arrows without loss in [`ArrowStyle::Classic`]; they thin linearly to
/// [`ARROW_MIN_WIDTH`] at [`ARROW_WIDTH_LOSS_RANGE`] expected-score loss.
pub const ARROW_MAX_WIDTH: f32 = 8.0;
/// Thinnest shaft width in viewbox units for [`ArrowStyle::Classic`].
pub const ARROW_MIN_WIDTH: f32 = 4.0;
/// Shaft width of an arrow whose loss is unknown (no score, or not an engine line).
pub const ARROW_UNKNOWN_LOSS_WIDTH: f32 = 6.0;
/// Loss at which non-best arrows reach minimum shaft width.
pub const ARROW_WIDTH_LOSS_RANGE: f64 = 0.10;
/// Alpha of every engine arrow fill in [`ArrowStyle::Classic`] (70%).
pub const ARROW_ALPHA: u8 = 179;
/// Crimson fill (`0xRRGGBB`) of the "Show Threat" arrow, distinct from the softer red of
/// [`ArrowClass::Terrible`] engine arrows.
pub const THREAT_RGB: u32 = 0xdc_14_3c;
/// Classic pointed head minimums.
const HEAD_MIN_LENGTH: f32 = 24.0;
const HEAD_MIN_HALF_BASE: f32 = 13.0;
/// Classic gap between the head tip and the centre of the target square.
const TIP_GAP: f32 = 2.0;
/// Samples along the crisp quarter-circle outer bend of an L-elbow knight arrow.
const ELBOW_OUTER_ARC_SEGMENTS: usize = 6;

/// Visual preset for engine analysis arrows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowStyle {
    /// Ultra-slim low-clutter tapered arrows with strong secondary fade and compact corner badges.
    #[default]
    #[serde(alias = "sleek")]
    Minimal,
    /// Clean shafts terminating in compact circular target pins with centred labels inside.
    Nibbler,
    /// Luft's original slim translucent arrows with Nibbler colours and solid head-base pills.
    #[serde(alias = "bold")]
    Classic,
}

impl ArrowStyle {
    /// Every arrow style in Preferences / View menu order.
    pub const ALL: [Self; 3] = [Self::Minimal, Self::Nibbler, Self::Classic];

    /// Human-readable menu and Preferences title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Minimal => "Minimal",
            Self::Nibbler => "Nibbler Pins",
            Self::Classic => "Classic",
        }
    }

    /// Short one-line description shown under the selector in Preferences.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Minimal => "Ultra-slim low-clutter shafts, soft fade & target-corner badges",
            Self::Nibbler => "Clean shafts with compact circular target pins & centred labels",
            Self::Classic => "Luft's original slim translucent arrows & solid coloured pills",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Nibbler => "nibbler",
            Self::Classic => "classic",
        }
    }

    /// RGB (`0xRRGGBB`) colour for `class` in this style.
    #[must_use]
    pub const fn class_rgb(self, class: ArrowClass) -> u32 {
        match self {
            Self::Classic | Self::Nibbler => class.rgb(),
            Self::Minimal => match class {
                ArrowClass::Best => 0x22_b8_cf,
                ArrowClass::Good => 0x40_c0_57,
                ArrowClass::Bad => 0xf5_9f_00,
                ArrowClass::Terrible => 0xe8_59_59,
                ArrowClass::NextMove => 0xd9_8b_4e,
                ArrowClass::Threat => THREAT_RGB,
            },
        }
    }

    /// Fill opacity (`0..=255`) for `class` in this style.
    #[must_use]
    pub const fn fill_alpha(self, class: ArrowClass) -> u8 {
        match self {
            Self::Classic => match class {
                ArrowClass::Threat => 224,
                _ => ARROW_ALPHA,
            },
            Self::Nibbler => match class {
                ArrowClass::Best => 232,
                ArrowClass::Good => 204,
                ArrowClass::Bad => 176,
                ArrowClass::Terrible => 148,
                ArrowClass::NextMove => 196,
                ArrowClass::Threat => 236,
            },
            Self::Minimal => match class {
                ArrowClass::Best => 218,
                ArrowClass::Good => 166,
                ArrowClass::Bad => 124,
                ArrowClass::Terrible => 92,
                ArrowClass::NextMove => 160,
                ArrowClass::Threat => 230,
            },
        }
    }

    /// Fill ARGB (`0xAARRGGBB`) for `class` in this style.
    #[must_use]
    pub const fn fill_argb(self, class: ArrowClass) -> u32 {
        ((self.fill_alpha(class) as u32) << 24) | self.class_rgb(class)
    }

    /// Subtle dark halo stroke ARGB (`0x0000_0000` when outline is disabled).
    ///
    /// Scales proportionally with the arrow's fill opacity so faint secondary arrows never get a
    /// muddy dark outline.
    #[must_use]
    pub const fn stroke_argb(self, class: ArrowClass) -> u32 {
        let base_alpha: u32 = match self {
            Self::Classic => 0,
            Self::Nibbler => 105,
            Self::Minimal => 95,
        };
        if base_alpha == 0 {
            return 0;
        }
        let fill_alpha = self.fill_alpha(class) as u32;
        let scaled = (base_alpha * fill_alpha + 112) / 224;
        let alpha = if scaled > 255 { 255 } else { scaled };
        (alpha << 24) | 0x0b_11_20
    }

    /// Outline stroke width in viewbox units (`0.0` when outline is disabled).
    #[must_use]
    pub const fn stroke_width(self) -> f32 {
        match self {
            Self::Classic => 0.0,
            Self::Nibbler => 1.6,
            Self::Minimal => 1.5,
        }
    }

    /// Distance in viewbox units to inset the tail from the source square centre.
    #[must_use]
    const fn tail_inset(self) -> f32 {
        match self {
            Self::Classic => 0.0,
            Self::Nibbler => 20.0,
            Self::Minimal => 26.0,
        }
    }

    /// Tail-to-neck width ratio (`1.0` = uniform shaft; `< 1.0` = widens smoothly toward the head).
    #[must_use]
    const fn tail_width_scale(self) -> f32 {
        match self {
            Self::Classic | Self::Nibbler => 1.0,
            Self::Minimal => 0.65,
        }
    }

    /// `(best, max_secondary, min_secondary, unknown_loss)` shaft neck widths in viewbox units.
    #[must_use]
    const fn width_band(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Classic => (
                ARROW_BEST_WIDTH,
                ARROW_MAX_WIDTH,
                ARROW_MIN_WIDTH,
                ARROW_UNKNOWN_LOSS_WIDTH,
            ),
            Self::Nibbler => (8.5, 6.8, 3.6, 5.2),
            Self::Minimal => (6.8, 5.2, 2.8, 4.0),
        }
    }

    /// Shaft width at the head neck for `arrow` in this style.
    #[must_use]
    pub fn shaft_width(self, arrow: &EngineArrow) -> f32 {
        let (best, max_w, min_w, unknown) = self.width_band();
        if matches!(arrow.class, ArrowClass::Best | ArrowClass::Threat) {
            return best;
        }
        match arrow.loss {
            #[allow(clippy::cast_possible_truncation)] // fraction in 0..=1
            Some(loss) => {
                let t = (loss / ARROW_WIDTH_LOSS_RANGE).clamp(0.0, 1.0) as f32;
                max_w - (max_w - min_w) * t
            }
            None => unknown,
        }
    }
}

/// Routing style for knight-move engine arrows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnightArrowStyle {
    /// Direct straight line from origin to destination.
    #[default]
    Straight,
    /// Crisp Chess.com-style 90-degree L-shaped elbow (2 squares along the long axis, then 1).
    #[serde(alias = "curved")]
    Elbow,
}

impl KnightArrowStyle {
    /// Every knight-arrow style in Preferences order (default on the left).
    pub const ALL: [Self; 2] = [Self::Straight, Self::Elbow];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Elbow => "L-Elbow",
            Self::Straight => "Straight",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Elbow => "elbow",
            Self::Straight => "straight",
        }
    }
}

/// Colour class of an engine arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowClass {
    /// The engine's best move.
    Best,
    /// Loses less than [`ArrowOptions::good_max_loss`] expected score.
    Good,
    /// Loses less than [`ArrowOptions::bad_max_loss`] expected score.
    Bad,
    /// Loses more.
    Terrible,
    /// The move played next in the game, shown although it is not one of the engine arrows.
    NextMove,
    /// The opponent's top null-move threat ("Show Threat"), drawn in crimson above all others.
    Threat,
}

impl ArrowClass {
    /// Fill colour as `0xRRGGBB` (Nibbler's palette); drawn at [`ARROW_ALPHA`].
    #[must_use]
    pub const fn rgb(self) -> u32 {
        match self {
            Self::Best => 0x66_aa_aa,
            Self::Good => 0x66_aa_66,
            Self::Bad => 0xcc_cc_66,
            Self::Terrible => 0xcc_66_66,
            Self::NextMove => 0xcc_99_66,
            Self::Threat => THREAT_RGB,
        }
    }
}

/// What the arrowhead label shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowLabel {
    /// Engine score, compact (`+0.3`, `-12`, `#5`, `#-3`).
    #[default]
    Score,
    /// Expected score in whole percent (`54`); `100`/`0` only for mates.
    Winrate,
    /// Share of the node's visits in whole percent (MCTS; alpha-beta falls back to the score).
    Visits,
    /// Lc0 policy in whole percent (falls back to the score without verbose stats).
    Policy,
    /// 1-based rank of the line (= analysis panel row).
    Rank,
    /// Plain heads.
    None,
}

impl ArrowLabel {
    /// Every label type in menu order.
    pub const ALL: [Self; 6] = [
        Self::Score,
        Self::Winrate,
        Self::Visits,
        Self::Policy,
        Self::Rank,
        Self::None,
    ];

    /// Menu / Preferences title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Score => "Score",
            Self::Winrate => "Winrate",
            Self::Visits => "Visits % (Lc0)",
            Self::Policy => "Policy (Lc0)",
            Self::Rank => "Rank",
            Self::None => "None",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::Winrate => "winrate",
            Self::Visits => "visits",
            Self::Policy => "policy",
            Self::Rank => "rank",
            Self::None => "none",
        }
    }
}

/// Filter thresholds and the optional played-move arrow.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowOptions {
    /// MCTS: minimum share of the node's visits (`N / total`) for an arrow.
    pub mcts_min_visit_share: f64,
    /// Alpha-beta: optional cap matching the engine's active `MultiPV` setting (`None` = show all
    /// alpha-beta lines). Alpha-beta arrows are never hidden for expected-score loss.
    pub alpha_beta_max_arrows: Option<usize>,
    /// Loss below this is [`ArrowClass::Good`].
    pub good_max_loss: f64,
    /// Loss below this (and not good) is [`ArrowClass::Bad`]; the rest is terrible.
    pub bad_max_loss: f64,
    /// The move played next in the game, if the played-move arrow is enabled.
    pub next_move: Option<Move>,
}

impl Default for ArrowOptions {
    fn default() -> Self {
        Self {
            mcts_min_visit_share: 0.01,
            alpha_beta_max_arrows: None,
            good_max_loss: 0.02,
            bad_max_loss: 0.04,
            next_move: None,
        }
    }
}

/// One arrow to draw, in board squares.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineArrow {
    pub mv: Move,
    /// UCI move (the engine's notation for engine lines).
    pub uci: String,
    /// Index into [`NodeAnalysis::ranked_lines`] (= analysis panel row); `None` if not a line.
    pub rank: Option<usize>,
    pub from: Square,
    /// Where the arrow ends (castling: the king's destination).
    pub to: Square,
    pub class: ArrowClass,
    /// Whether this arrow owns the head square `to` (best-ranked arrow to it): its label is
    /// drawn and a click there plays it.
    pub has_head: bool,
    /// Expected-score loss against the best line (side to move); `None` if unknown.
    pub loss: Option<f64>,
    /// Whether this is the move played next in the game.
    pub is_next_move: bool,
    /// Visit count `N` (MCTS lines only).
    pub visits: Option<u64>,
}

/// Engine arrows for `analysis` of `position`, in draw order (first = bottom).
#[must_use]
pub fn engine_arrows(
    analysis: &NodeAnalysis,
    position: &PositionState,
    options: &ArrowOptions,
) -> Vec<EngineArrow> {
    let turn = position.turn();
    let mover_e = |line: &AnalysisLine| line.best_eval().and_then(|e| e.expected_score_for(turn));
    let total = analysis.total_visits().filter(|&n| n > 0);
    let mut best_e = None;
    let mut seen: Vec<Move> = Vec::new();
    let mut arrows = Vec::new();

    for (rank, line) in analysis.ranked_lines().into_iter().enumerate() {
        let Ok(mv) = position.parse_uci(&line.first_move) else {
            continue;
        };
        if seen.contains(&mv) {
            // A stale alpha-beta slot can repeat a move of a better slot.
            continue;
        }
        let is_best = seen.is_empty();
        seen.push(mv);
        let e = mover_e(line);
        if is_best {
            best_e = e;
        }
        let known_loss = match (best_e, e) {
            (Some(best), Some(e)) => Some(best - e),
            _ => None,
        };
        let loss = known_loss.unwrap_or(0.0);
        let kept = is_best
            || match analysis.kind {
                EngineKind::AlphaBeta => options
                    .alpha_beta_max_arrows
                    .is_none_or(|max| seen.len() <= max),
                #[allow(clippy::cast_precision_loss)] // ratio only
                EngineKind::Mcts => match (line.visits(), total) {
                    (Some(n), Some(total)) if n > 0 => {
                        n as f64 / total as f64 >= options.mcts_min_visit_share
                    }
                    _ => false,
                },
            };
        let is_next_move = options.next_move == Some(mv);
        let class = if is_best {
            ArrowClass::Best
        } else if !kept {
            ArrowClass::NextMove
        } else if loss < options.good_max_loss {
            ArrowClass::Good
        } else if loss < options.bad_max_loss {
            ArrowClass::Bad
        } else {
            ArrowClass::Terrible
        };
        if kept || is_next_move {
            arrows.push(arrow(
                mv,
                line.first_move.clone(),
                Some(rank),
                class,
                line.visits(),
            ));
            if let Some(last) = arrows.last_mut() {
                last.loss = if is_best { Some(0.0) } else { known_loss };
                last.is_next_move = is_next_move;
            }
        }
    }

    if let Some(next) = options.next_move
        && !seen.contains(&next)
        && position.legal_moves().contains(&next)
    {
        let uci = next.to_uci(position.castling_mode()).to_string();
        let mut next_arrow = arrow(next, uci, None, ArrowClass::NextMove, None);
        next_arrow.is_next_move = true;
        arrows.push(next_arrow);
    }

    // Heads go to the best-ranked arrow per target square, decided before reordering.
    let mut heads = HashSet::new();
    for arrow in &mut arrows {
        arrow.has_head = heads.insert(arrow.to);
    }
    arrows.sort_by_key(|a| (Reverse(manhattan(a.from, a.to)), a.visits.unwrap_or(0)));
    arrows
}

fn arrow(
    mv: Move,
    uci: String,
    rank: Option<usize>,
    class: ArrowClass,
    visits: Option<u64>,
) -> EngineArrow {
    let (from, to) = endpoints(mv);
    EngineArrow {
        mv,
        uci,
        rank,
        from,
        to,
        class,
        has_head: false,
        loss: None,
        is_next_move: false,
        visits,
    }
}

impl EngineArrow {
    /// Shaft width in viewbox units: the best arrow is widest, others thin with their loss.
    #[must_use]
    pub fn width(&self) -> f32 {
        if matches!(self.class, ArrowClass::Best | ArrowClass::Threat) {
            return ARROW_BEST_WIDTH;
        }
        match self.loss {
            #[allow(clippy::cast_possible_truncation)] // fraction in 0..=1
            Some(loss) => {
                let t = (loss / ARROW_WIDTH_LOSS_RANGE).clamp(0.0, 1.0) as f32;
                ARROW_MAX_WIDTH - (ARROW_MAX_WIDTH - ARROW_MIN_WIDTH) * t
            }
            None => ARROW_UNKNOWN_LOSS_WIDTH,
        }
    }
}

/// Drawn endpoints: castling runs king -> king destination (the rook square if the king stays,
/// which only happens in Chess960).
fn endpoints(mv: Move) -> (Square, Square) {
    match mv {
        Move::Castle { king, rook } => {
            let dest = standard_castle_king_dest(king, rook);
            (king, if dest == king { rook } else { dest })
        }
        other => (other.from().unwrap_or_else(|| other.to()), other.to()),
    }
}

fn manhattan(a: Square, b: Square) -> u32 {
    let file = |s: Square| i32::from(u8::from(s.file()));
    let rank = |s: Square| i32::from(u8::from(s.rank()));
    (file(a) - file(b)).unsigned_abs() + (rank(a) - rank(b)).unsigned_abs()
}

/// Slint `Path` outline of one arrow in a [`ARROW_VIEWBOX_SIZE`] square viewbox.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowShape {
    /// One closed outline, so translucent fills and outer halo strokes stay uniform.
    pub path: String,
    /// Centre of the label anchor in viewbox units (head base, pin centre, or target corner).
    pub head_base: (f32, f32),
}

/// Geometry of `arrow` in [`ArrowStyle::Classic`] with straight knight routing; `None` if it
/// starts and ends on the same square.
#[must_use]
pub fn arrow_shape(arrow: &EngineArrow, flipped: bool) -> Option<ArrowShape> {
    arrow_shape_styled(
        arrow,
        ArrowStyle::Classic,
        KnightArrowStyle::Straight,
        flipped,
    )
}

/// Geometry of `arrow` rendered with `style` and `knight_style` for `flipped` orientation;
/// `None` if it starts and ends on the same square.
#[must_use]
pub fn arrow_shape_styled(
    arrow: &EngineArrow,
    style: ArrowStyle,
    knight_style: KnightArrowStyle,
    flipped: bool,
) -> Option<ArrowShape> {
    let p1 = square_centre(arrow.from, flipped);
    let p2 = square_centre(arrow.to, flipped);
    let length = (p2.0 - p1.0).hypot(p2.1 - p1.1);
    if length <= TIP_GAP + 1.0 {
        return None;
    }

    let neck_width = style.shaft_width(arrow);
    let half_neck = neck_width / 2.0;
    let half_tail = half_neck * style.tail_width_scale();
    let head_spec = HeadSpec::for_arrow(style, arrow, neck_width, length);
    let attach_dist = head_spec.attach_distance(half_neck);

    let use_elbow = knight_style == KnightArrowStyle::Elbow && is_knight_move(arrow.from, arrow.to);
    let (path, head_base) = if use_elbow {
        build_elbow_knight_outline(
            p1,
            p2,
            style.tail_inset(),
            attach_dist,
            head_spec,
            half_tail,
            half_neck,
        )
    } else {
        let samples = sample_straight(p1, p2, style.tail_inset(), attach_dist);
        build_arrow_outline(&samples, head_spec, half_tail, half_neck, p2)
    };
    let label_anchor = match style {
        ArrowStyle::Minimal => (
            (p2.0 + 22.0).clamp(36.0, ARROW_VIEWBOX_SIZE - 36.0),
            (p2.1 - 28.0).clamp(22.0, ARROW_VIEWBOX_SIZE - 22.0),
        ),
        _ => head_base,
    };

    Some(ArrowShape {
        path,
        head_base: label_anchor,
    })
}

/// True when `from -> to` is a standard knight leap (`(1, 2)` or `(2, 1)`).
#[must_use]
pub fn is_knight_move(from: Square, to: Square) -> bool {
    let df = (i32::from(u8::from(from.file())) - i32::from(u8::from(to.file()))).abs();
    let dr = (i32::from(u8::from(from.rank())) - i32::from(u8::from(to.rank()))).abs();
    (df == 1 && dr == 2) || (df == 2 && dr == 1)
}

#[derive(Debug, Clone, Copy)]
struct SpineSample {
    pos: (f32, f32),
    dir: (f32, f32),
    /// Normalized progress from tail (`0.0`) to head neck (`1.0`).
    t: f32,
}

#[derive(Debug, Clone, Copy)]
enum HeadSpec {
    /// Pointed triangle or swept-back barbed chevron (`notch = 0` for flat base).
    Pointed {
        tip_gap: f32,
        head_length: f32,
        half_base: f32,
        notch: f32,
    },
    /// Circular target pin centred on the target square (`Nibbler` style).
    Circle { radius: f32 },
}

impl HeadSpec {
    fn for_arrow(style: ArrowStyle, arrow: &EngineArrow, width: f32, length: f32) -> Self {
        match style {
            ArrowStyle::Classic => {
                let head_length = (3.0 * width)
                    .max(HEAD_MIN_LENGTH)
                    .min((length - TIP_GAP) / 2.0);
                let half_base = (1.8 * width).max(HEAD_MIN_HALF_BASE);
                Self::Pointed {
                    tip_gap: TIP_GAP,
                    head_length,
                    half_base,
                    notch: 0.0,
                }
            }
            ArrowStyle::Minimal => {
                let tip_gap = 6.0;
                let head_length = (3.4 * width).max(20.0).min((length - tip_gap) * 0.42);
                let half_base = (1.9 * width).max(11.0);
                Self::Pointed {
                    tip_gap,
                    head_length,
                    half_base,
                    notch: head_length * 0.28,
                }
            }
            ArrowStyle::Nibbler => {
                let radius = if arrow.has_head {
                    if arrow.class == ArrowClass::Best {
                        17.5
                    } else {
                        15.5
                    }
                } else {
                    8.0
                };
                Self::Circle { radius }
            }
        }
    }

    /// Distance back from the target square centre where the shaft joins the head.
    fn attach_distance(self, half_neck: f32) -> f32 {
        match self {
            Self::Pointed {
                tip_gap,
                head_length,
                notch,
                ..
            } => tip_gap + (head_length - notch).max(4.0),
            Self::Circle { radius } => {
                let r = radius.max(half_neck + 1.5);
                (r * r - half_neck * half_neck).max(1.0).sqrt()
            }
        }
    }
}

fn sample_straight(
    p1: (f32, f32),
    p2: (f32, f32),
    tail_inset: f32,
    attach_dist: f32,
) -> Vec<SpineSample> {
    let length = (p2.0 - p1.0).hypot(p2.1 - p1.1);
    let dir = ((p2.0 - p1.0) / length, (p2.1 - p1.1) / length);
    let inset = tail_inset.min((length - attach_dist - 10.0).max(0.0));
    let start = (p1.0 + dir.0 * inset, p1.1 + dir.1 * inset);
    let end = (p2.0 - dir.0 * attach_dist, p2.1 - dir.1 * attach_dist);
    vec![
        SpineSample {
            pos: start,
            dir,
            t: 0.0,
        },
        SpineSample {
            pos: end,
            dir,
            t: 1.0,
        },
    ]
}

/// Build a crisp Chess.com-style 90-degree L-elbow knight arrow: two dead-straight perpendicular
/// legs meeting right at the elbow square centre with a sharp 90-degree inner bend and a tight
/// quarter-circle outer elbow matching `stroke-linejoin: round`.
fn build_elbow_knight_outline(
    p1: (f32, f32),
    p2: (f32, f32),
    tail_inset: f32,
    attach_dist: f32,
    head: HeadSpec,
    half_tail: f32,
    half_neck: f32,
) -> (String, (f32, f32)) {
    let dx = p2.0 - p1.0;
    let dy = p2.1 - p1.1;
    let (u1, long_len, u2, short_len) = if dx.abs() > dy.abs() {
        ((dx.signum(), 0.0), dx.abs(), (0.0, dy.signum()), dy.abs())
    } else {
        ((0.0, dy.signum()), dy.abs(), (dx.signum(), 0.0), dx.abs())
    };
    let corner = (p1.0 + u1.0 * long_len, p1.1 + u1.1 * long_len);
    let inset = tail_inset.min((long_len - half_neck - 10.0).max(0.0));
    let start = (p1.0 + u1.0 * inset, p1.1 + u1.1 * inset);
    let end = (p2.0 - u2.0 * attach_dist, p2.1 - u2.1 * attach_dist);

    // Taper fraction at the elbow corner based on leg lengths.
    let l1 = (long_len - inset).max(1.0);
    let l2 = (short_len - attach_dist).max(1.0);
    let corner_t = l1 / (l1 + l2);
    let half_corner = half_tail + (half_neck - half_tail) * corner_t;

    // Left-hand normals in screen coordinates (y down).
    let n1 = (-u1.1, u1.0);
    let n2 = (-u2.1, u2.0);
    // `cross = u1 x u2 == n1 . u2`: negative => left edge is outer; positive => right edge is outer.
    let cross = u1.0 * u2.1 - u1.1 * u2.0;

    let tail_left = (start.0 + n1.0 * half_tail, start.1 + n1.1 * half_tail);
    let tail_right = (start.0 - n1.0 * half_tail, start.1 - n1.1 * half_tail);
    let neck_left = (end.0 + n2.0 * half_neck, end.1 + n2.1 * half_neck);
    let neck_right = (end.0 - n2.0 * half_neck, end.1 - n2.1 * half_neck);

    let mut left_pts = Vec::with_capacity(ELBOW_OUTER_ARC_SEGMENTS + 3);
    let mut right_pts = Vec::with_capacity(ELBOW_OUTER_ARC_SEGMENTS + 3);
    left_pts.push(tail_left);
    right_pts.push(tail_right);

    #[allow(clippy::cast_precision_loss)] // small loop index
    let denom = ELBOW_OUTER_ARC_SEGMENTS as f32;
    if cross < 0.0 {
        // Left edge wraps tightly around the outer 90-degree corner; right edge meets sharply inside.
        for i in 0..=ELBOW_OUTER_ARC_SEGMENTS {
            #[allow(clippy::cast_precision_loss)] // small loop index
            let theta = (i as f32 / denom) * FRAC_PI_2;
            let (sin_t, cos_t) = theta.sin_cos();
            left_pts.push((
                corner.0 + (n1.0 * cos_t + n2.0 * sin_t) * half_corner,
                corner.1 + (n1.1 * cos_t + n2.1 * sin_t) * half_corner,
            ));
        }
        right_pts.push((
            corner.0 - (n1.0 + n2.0) * half_corner,
            corner.1 - (n1.1 + n2.1) * half_corner,
        ));
    } else {
        // Left edge meets sharply inside; right edge wraps tightly around the outer 90-degree corner.
        left_pts.push((
            corner.0 + (n1.0 + n2.0) * half_corner,
            corner.1 + (n1.1 + n2.1) * half_corner,
        ));
        for i in 0..=ELBOW_OUTER_ARC_SEGMENTS {
            #[allow(clippy::cast_precision_loss)] // small loop index
            let theta = (i as f32 / denom) * FRAC_PI_2;
            let (sin_t, cos_t) = theta.sin_cos();
            right_pts.push((
                corner.0 - (n1.0 * cos_t + n2.0 * sin_t) * half_corner,
                corner.1 - (n1.1 * cos_t + n2.1 * sin_t) * half_corner,
            ));
        }
    }

    left_pts.push(neck_left);
    right_pts.push(neck_right);

    assemble_closed_arrow(&left_pts, &right_pts, u2, head, half_tail, half_neck, p2)
}

fn build_arrow_outline(
    samples: &[SpineSample],
    head: HeadSpec,
    half_tail: f32,
    half_neck: f32,
    target: (f32, f32),
) -> (String, (f32, f32)) {
    let mut left = Vec::with_capacity(samples.len());
    let mut right = Vec::with_capacity(samples.len());
    for s in samples {
        // Left-hand normal in screen coordinates (y down): (-uy, ux).
        let (nx, ny) = (-s.dir.1, s.dir.0);
        let half = half_tail + (half_neck - half_tail) * s.t;
        left.push((s.pos.0 + nx * half, s.pos.1 + ny * half));
        right.push((s.pos.0 - nx * half, s.pos.1 - ny * half));
    }

    let arrival = samples.last().map_or((0.0, -1.0), |sample| sample.dir);
    assemble_closed_arrow(&left, &right, arrival, head, half_tail, half_neck, target)
}

fn assemble_closed_arrow(
    left: &[(f32, f32)],
    right: &[(f32, f32)],
    arrival_dir: (f32, f32),
    head: HeadSpec,
    half_tail: f32,
    half_neck: f32,
    target: (f32, f32),
) -> (String, (f32, f32)) {
    let (ux, uy) = arrival_dir;
    let (nx, ny) = (-uy, ux);
    let last_left = left.len().saturating_sub(1);
    let last_right = right.len().saturating_sub(1);

    let mut path = String::with_capacity(256);
    let _ = write!(path, "M {:.1} {:.1}", left[last_left].0, left[last_left].1);

    let head_base = match head {
        HeadSpec::Pointed {
            tip_gap,
            head_length,
            half_base,
            notch,
        } => {
            let tip = (target.0 - ux * tip_gap, target.1 - uy * tip_gap);
            let wing_base = (tip.0 - ux * head_length, tip.1 - uy * head_length);
            let wing_left = (wing_base.0 + nx * half_base, wing_base.1 + ny * half_base);
            let wing_right = (wing_base.0 - nx * half_base, wing_base.1 - ny * half_base);
            let _ = write!(
                path,
                " L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}",
                wing_left.0,
                wing_left.1,
                tip.0,
                tip.1,
                wing_right.0,
                wing_right.1,
                right[last_right].0,
                right[last_right].1,
            );
            // Place head label on the base (slightly behind tip for barbed chevrons).
            if notch > 0.0 {
                (
                    wing_base.0 + ux * (notch * 0.35),
                    wing_base.1 + uy * (notch * 0.35),
                )
            } else {
                wing_base
            }
        }
        HeadSpec::Circle { radius } => {
            let r = radius.max(half_neck + 1.5);
            // Large counter-clockwise arc around the target square centre from left join to right join.
            let _ = write!(
                path,
                " A {r:.1} {r:.1} 0 1 0 {:.1} {:.1}",
                right[last_right].0, right[last_right].1,
            );
            target
        }
    };

    // Walk back along the right shaft edge to the tail.
    for &(rx, ry) in right[..last_right].iter().rev() {
        let _ = write!(path, " L {rx:.1} {ry:.1}");
    }
    // Round semicircular tail cap (counter-clockwise from right[0] to left[0]).
    let _ = write!(
        path,
        " A {half_tail:.1} {half_tail:.1} 0 0 0 {:.1} {:.1}",
        left[0].0, left[0].1
    );
    // Walk forward along the left shaft edge back to the head neck (skip index 0 already reached,
    // and skip last_left when straight because Z closes directly to M left[last_left]).
    if last_left > 1 {
        for &(lx, ly) in &left[1..last_left] {
            let _ = write!(path, " L {lx:.1} {ly:.1}");
        }
    }
    path.push_str(" Z");
    (path, head_base)
}

/// One rendered engine-arrow outline with its resolved fill and optional dark halo stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct StyledArrowPath {
    pub commands: String,
    pub class: ArrowClass,
    /// Fill colour as `0xAARRGGBB`.
    pub fill_argb: u32,
    /// Outline stroke colour as `0xAARRGGBB` (`0` = no stroke).
    pub stroke_argb: u32,
    /// Outline stroke width in viewbox units (`0.0` = no stroke).
    pub stroke_width: f32,
}

/// A label badge drawn on an engine arrow (solid pill, dark contrast pill, corner badge, or bare
/// centred text inside a Nibbler circle pin).
#[derive(Debug, Clone, PartialEq)]
pub struct HeadLabel {
    /// Badge centre in board fractions (`0..1`, left to right, top to bottom).
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// Class of the labelled arrow.
    pub class: ArrowClass,
    /// Pill background colour as `0xAARRGGBB` (`0` when [`Self::bare`] is true).
    pub fill_argb: u32,
    /// Label text colour as `0xAARRGGBB`.
    pub text_argb: u32,
    /// Pill border colour as `0xAARRGGBB` (`0` when borderless).
    pub border_argb: u32,
    /// Pill border thickness in logical pixels (`0.0` when borderless).
    pub border_width: f32,
    /// Relative badge scale (`1.0` standard, `< 1.0` compact Minimal badge).
    pub scale: f32,
    /// True when text is drawn directly inside a circular pin without a pill background.
    pub bare: bool,
}

fn styled_head_label(
    style: ArrowStyle,
    class: ArrowClass,
    x: f32,
    y: f32,
    text: String,
) -> HeadLabel {
    let rgb = style.class_rgb(class);
    match style {
        ArrowStyle::Classic => HeadLabel {
            x,
            y,
            text,
            class,
            fill_argb: 0xff00_0000 | rgb,
            text_argb: 0xff00_0000,
            border_argb: 0,
            border_width: 0.0,
            scale: 1.0,
            bare: false,
        },
        ArrowStyle::Nibbler => HeadLabel {
            x,
            y,
            text,
            class,
            fill_argb: 0,
            text_argb: 0xff0b_0f14,
            border_argb: 0,
            border_width: 0.0,
            scale: 0.88,
            bare: true,
        },
        ArrowStyle::Minimal => HeadLabel {
            x,
            y,
            text,
            class,
            fill_argb: 0xe611_161f,
            text_argb: 0xfff8_fafc,
            border_argb: 0xee00_0000 | rgb,
            border_width: 1.2,
            scale: 0.88,
            bare: false,
        },
    }
}

/// Everything the engine-arrow layer of the board needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArrowLayer {
    /// Styled `Path` outlines in paint order (one outline per arrow).
    pub paths: Vec<StyledArrowPath>,
    /// Head labels (painted above the paths).
    pub labels: Vec<HeadLabel>,
    /// Move (UCI) played by a click on each head square.
    pub head_moves: Vec<(Square, String)>,
}

/// Arrows of `analysis` for the board in [`ArrowStyle::Classic`] with straight knight arrows.
#[must_use]
pub fn arrow_layer(
    analysis: &NodeAnalysis,
    position: &PositionState,
    options: &ArrowOptions,
    label: ArrowLabel,
    pov: Color,
    flipped: bool,
) -> ArrowLayer {
    arrow_layer_styled(
        analysis,
        position,
        options,
        label,
        ArrowStyle::Classic,
        KnightArrowStyle::Straight,
        pov,
        flipped,
    )
}

/// Arrows of `analysis` for the board rendered with `style` and `knight_style`, head labels
/// formatted from `pov`'s point of view, and one-click target-square moves.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn arrow_layer_styled(
    analysis: &NodeAnalysis,
    position: &PositionState,
    options: &ArrowOptions,
    label: ArrowLabel,
    style: ArrowStyle,
    knight_style: KnightArrowStyle,
    pov: Color,
    flipped: bool,
) -> ArrowLayer {
    let arrows = engine_arrows(analysis, position, options);
    let lines = analysis.ranked_lines();
    let total = analysis.total_visits().filter(|&n| n > 0);
    let mut layer = ArrowLayer::default();
    for arrow in &arrows {
        let Some(shape) = arrow_shape_styled(arrow, style, knight_style, flipped) else {
            continue;
        };
        layer.paths.push(StyledArrowPath {
            commands: shape.path,
            class: arrow.class,
            fill_argb: style.fill_argb(arrow.class),
            stroke_argb: style.stroke_argb(arrow.class),
            stroke_width: style.stroke_width(),
        });
        if arrow.has_head {
            let line = arrow.rank.and_then(|rank| lines.get(rank).copied());
            let text = label_text(arrow, line, total, label, pov);
            if !text.is_empty() {
                let (x, y) = shape.head_base;
                layer.labels.push(styled_head_label(
                    style,
                    arrow.class,
                    x / ARROW_VIEWBOX_SIZE,
                    y / ARROW_VIEWBOX_SIZE,
                    text,
                ));
            }
            layer.head_moves.push((arrow.to, arrow.uci.clone()));
        }
    }
    layer
}

/// Crimson "Show Threat" arrow for the opponent's top move in the null-move `threat` analysis of
/// `threat_position`, shaped like a best-move arrow of `style`. It carries no head label and no
/// click target (the move is not legal for the side to move); `None` without a legal top line.
#[must_use]
pub fn threat_arrow_path(
    threat: &NodeAnalysis,
    threat_position: &PositionState,
    style: ArrowStyle,
    knight_style: KnightArrowStyle,
    flipped: bool,
) -> Option<StyledArrowPath> {
    let line = threat.ranked_lines().into_iter().next()?;
    single_arrow_path(
        &line.first_move,
        threat_position,
        ArrowClass::Threat,
        style,
        knight_style,
        flipped,
    )
}

/// Arrow of the legal move `uci` in `position` alone, without a head label or click target.
#[must_use]
pub fn single_arrow_path(
    uci: &str,
    position: &PositionState,
    class: ArrowClass,
    style: ArrowStyle,
    knight_style: KnightArrowStyle,
    flipped: bool,
) -> Option<StyledArrowPath> {
    let mv = position.parse_uci(uci).ok()?;
    if !position.legal_moves().contains(&mv) {
        return None;
    }
    let mut single = arrow(mv, uci.to_owned(), None, class, None);
    single.has_head = true;
    single.loss = Some(0.0);
    let shape = arrow_shape_styled(&single, style, knight_style, flipped)?;
    Some(StyledArrowPath {
        commands: shape.path,
        class,
        fill_argb: style.fill_argb(class),
        stroke_argb: style.stroke_argb(class),
        stroke_width: style.stroke_width(),
    })
}

/// Sample 4x4 bottom-right (`e4..h1`) arrow layer for the live preview in Preferences -> Analysis.
///
/// Showcases all four quality classes (`Best`, `Good`, `Bad`, `Terrible`) across a straight pawn
/// push (`e2->e4`), a knight leap (`g1->f3`), a diagonal bishop move (`f1->h3`), and a short
/// one-square rook move (`h1->h2`) with no overlapping target squares.
#[must_use]
pub fn preview_arrow_layer(
    style: ArrowStyle,
    knight_style: KnightArrowStyle,
    label: ArrowLabel,
    pov: Color,
) -> ArrowLayer {
    let Ok(pos) =
        PositionState::from_fen("4k3/8/8/8/8/8/4P3/4KBNR w K - 0 1", CastlingMode::Standard)
    else {
        return ArrowLayer::default();
    };
    let make_line = |uci: &str, multipv: u32, cp: i32, visits: u64, policy: f64| AnalysisLine {
        first_move: uci.to_owned(),
        multipv: Some(multipv),
        pv: vec![uci.to_owned()],
        eval: Some(Eval {
            score: Some(Score::Cp(cp)),
            ..Eval::default()
        }),
        depth: Some(20),
        seldepth: None,
        stats: Some(luft_engine::VerboseMoveStats {
            target: luft_engine::VerboseTarget::Move(uci.to_owned()),
            n: visits,
            in_flight: None,
            p_percent: Some(policy),
            wl: None,
            d: None,
            m: None,
            q: None,
            u: None,
            s: None,
            v: None,
            bound: None,
        }),
        stats_eval: None,
    };
    let node = NodeAnalysis {
        kind: EngineKind::Mcts,
        search: None,
        running: false,
        lines: vec![
            make_line("e2e4", 1, 42, 540, 44.0),
            make_line("g1f3", 2, 34, 290, 32.0),
            make_line("f1h3", 3, 12, 110, 14.0),
            make_line("h1h2", 4, -85, 60, 5.0),
        ],
        depth: Some(20),
        seldepth: None,
        nodes: Some(1000),
        nps: None,
        root_visits: Some(1000),
    };
    arrow_layer_styled(
        &node,
        &pos,
        &ArrowOptions::default(),
        label,
        style,
        knight_style,
        pov,
        false,
    )
}

/// Head label of `arrow` (`line` = its analysis line, `total` = the node's visits).
fn label_text(
    arrow: &EngineArrow,
    line: Option<&AnalysisLine>,
    total: Option<u64>,
    label: ArrowLabel,
    pov: Color,
) -> String {
    let Some(line) = line else {
        return String::new();
    };
    let score = || {
        line.best_eval()
            .map(|eval| compact_score_for(eval, pov))
            .unwrap_or_default()
    };
    match label {
        ArrowLabel::None => String::new(),
        ArrowLabel::Score => score(),
        ArrowLabel::Winrate => line
            .best_eval()
            .map(|eval| winrate_for(eval, pov))
            .unwrap_or_default(),
        #[allow(clippy::cast_precision_loss)] // display only
        ArrowLabel::Visits => match (line.visits(), total) {
            (Some(n), Some(total)) => format!("{:.0}", 100.0 * n as f64 / total as f64),
            _ => score(),
        },
        ArrowLabel::Policy => line
            .stats
            .as_ref()
            .and_then(|s| s.p_percent)
            .map_or_else(score, |p| format!("{p:.0}")),
        ArrowLabel::Rank => arrow.rank.map(|r| (r + 1).to_string()).unwrap_or_default(),
    }
}

/// White-POV score short enough for a head: tenths of a pawn below 10, whole pawns above.
pub(crate) fn compact_score(eval: Eval) -> String {
    compact_score_for(eval, Color::White)
}

/// Score from `pov`'s point of view, short enough for an arrowhead.
pub(crate) fn compact_score_for(eval: Eval, pov: Color) -> String {
    match eval.score {
        Some(Score::Cp(cp)) => {
            let cp = match pov {
                Color::White => cp,
                Color::Black => cp.saturating_neg(),
            };
            let tenths = (f64::from(cp) / 10.0).round();
            if tenths == 0.0 {
                "0.0".to_owned()
            } else if tenths.abs() < 100.0 {
                format!("{:+.1}", tenths / 10.0)
            } else {
                format!("{:+.0}", f64::from(cp) / 100.0)
            }
        }
        Some(Score::Mate { winner, moves }) => {
            if winner == pov {
                format!("#{moves}")
            } else {
                format!("#-{moves}")
            }
        }
        None => winrate_for(eval, pov),
    }
}

/// White-POV expected score in whole percent; `100` and `0` are kept for mates.
pub(crate) fn winrate(eval: Eval) -> String {
    winrate_for(eval, Color::White)
}

/// Expected score in whole percent from `pov`'s point of view; `100` and `0` are kept for mates.
pub(crate) fn winrate_for(eval: Eval, pov: Color) -> String {
    let Some(e) = eval.expected_score_for(pov) else {
        return String::new();
    };
    let mate = |side| matches!(eval.score, Some(Score::Mate { winner, .. }) if winner == side);
    let percent = (e * 100.0).round();
    let percent = if percent >= 100.0 && !mate(pov) {
        99.0
    } else if percent <= 0.0 && !mate(!pov) {
        1.0
    } else {
        percent
    };
    format!("{percent:.0}")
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
    use luft_core::{CastlingMode, Eval, GameTree, Score};
    use luft_engine::{VerboseMoveStats, VerboseTarget};

    fn line(uci: &str, multipv: u32, cp: Option<i32>, visits: Option<u64>) -> AnalysisLine {
        AnalysisLine {
            first_move: uci.to_owned(),
            multipv: Some(multipv),
            pv: vec![uci.to_owned()],
            eval: cp.map(|cp| Eval {
                score: Some(Score::Cp(cp)),
                ..Eval::default()
            }),
            depth: Some(20),
            seldepth: None,
            stats: visits.map(|n| VerboseMoveStats {
                target: VerboseTarget::Move(uci.to_owned()),
                n,
                in_flight: None,
                p_percent: None,
                wl: None,
                d: None,
                m: None,
                q: None,
                u: None,
                s: None,
                v: None,
                bound: None,
            }),
            stats_eval: None,
        }
    }

    /// White-POV centipawns whose expected score is `e` for White.
    fn cp_for_white_e(e: f64) -> i32 {
        #[allow(clippy::cast_possible_truncation)] // test helper, small values
        let cp = ((e / (1.0 - e)).ln() / luft_core::CP_LOGISTIC_SLOPE).round() as i32;
        cp
    }

    fn analysis(kind: EngineKind, lines: Vec<AnalysisLine>) -> NodeAnalysis {
        NodeAnalysis {
            kind,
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

    fn summary(arrows: &[EngineArrow]) -> Vec<(String, ArrowClass, bool)> {
        arrows
            .iter()
            .map(|a| (a.uci.clone(), a.class, a.has_head))
            .collect()
    }

    fn position(fen: &str) -> PositionState {
        PositionState::from_fen(fen, CastlingMode::Standard).expect("valid fen")
    }

    #[test]
    fn alpha_beta_arrows_are_coloured_by_expected_score_loss_and_respect_multipv() {
        let base = 0.60;
        let cp = |loss: f64| Some(cp_for_white_e(base - loss));
        let lines = vec![
            line("e2e4", 1, cp(0.0), None),
            line("d2d4", 2, cp(0.01), None),
            line("c2c4", 3, cp(0.03), None),
            line("g1f3", 4, cp(0.06), None),
            // Large loss (0.45 E) is still kept as Terrible instead of being hidden.
            line("b1c3", 5, cp(0.45), None),
            // Stale slot repeating a better slot's move.
            line("e2e4", 6, cp(0.0), None),
        ];
        let node = analysis(EngineKind::AlphaBeta, lines);
        let arrows = engine_arrows(&node, &PositionState::initial(), &ArrowOptions::default());
        let mut by_rank: Vec<_> = arrows
            .iter()
            .map(|a| (a.rank, a.uci.as_str(), a.class))
            .collect();
        by_rank.sort_by_key(|(rank, ..)| *rank);
        assert_eq!(
            by_rank,
            [
                (Some(0), "e2e4", ArrowClass::Best),
                (Some(1), "d2d4", ArrowClass::Good),
                (Some(2), "c2c4", ArrowClass::Bad),
                (Some(3), "g1f3", ArrowClass::Terrible),
                (Some(4), "b1c3", ArrowClass::Terrible),
            ]
        );

        // When MultiPV is active (e.g. 3), at most that many alpha-beta arrows are shown.
        let capped = engine_arrows(
            &node,
            &PositionState::initial(),
            &ArrowOptions {
                alpha_beta_max_arrows: Some(3),
                ..ArrowOptions::default()
            },
        );
        let mut capped_ranks: Vec<_> = capped
            .iter()
            .map(|a| (a.rank, a.uci.as_str(), a.class))
            .collect();
        capped_ranks.sort_by_key(|(rank, ..)| *rank);
        assert_eq!(
            capped_ranks,
            [
                (Some(0), "e2e4", ArrowClass::Best),
                (Some(1), "d2d4", ArrowClass::Good),
                (Some(2), "c2c4", ArrowClass::Bad),
            ]
        );
    }

    #[test]
    fn loss_is_measured_for_the_side_to_move() {
        // Black to move: White-POV scores rising means Black's moves get worse.
        let pos = position("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1");
        let lines = vec![
            line("e7e5", 1, Some(cp_for_white_e(0.45)), None),
            line("c7c5", 2, Some(cp_for_white_e(0.46)), None),
            line("a7a6", 3, Some(cp_for_white_e(0.48)), None),
        ];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions::default(),
        );
        let classes: Vec<_> = arrows.iter().map(|a| (a.uci.as_str(), a.class)).collect();
        assert!(classes.contains(&("e7e5", ArrowClass::Best)));
        assert!(classes.contains(&("c7c5", ArrowClass::Good)));
        assert!(classes.contains(&("a7a6", ArrowClass::Bad)));
    }

    #[test]
    fn mcts_arrows_need_one_percent_of_visits_except_the_best() {
        let lines = vec![
            line("e2e4", 1, None, Some(600)),
            line("d2d4", 2, None, Some(390)),
            line("c2c4", 3, None, Some(10)),
            line("a2a3", 4, None, Some(9)),
            line("h2h3", 5, None, None),
        ];
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        let arrows = engine_arrows(&node, &PositionState::initial(), &ArrowOptions::default());
        let mut kept: Vec<_> = arrows.iter().map(|a| a.uci.as_str()).collect();
        kept.sort_unstable();
        assert_eq!(kept, ["c2c4", "d2d4", "e2e4"]);

        // The best (most visited) move keeps its arrow even below the threshold.
        let mut sparse = analysis(EngineKind::Mcts, vec![line("e2e4", 1, None, Some(5))]);
        sparse.root_visits = Some(1000);
        let arrows = engine_arrows(&sparse, &PositionState::initial(), &ArrowOptions::default());
        assert_eq!(
            summary(&arrows),
            [("e2e4".to_owned(), ArrowClass::Best, true)]
        );
    }

    #[test]
    fn one_head_per_target_square_and_longest_arrows_first() {
        // After 1. e4 e5. Manhattan lengths: Qh5 8, Bc4 6, Qf3 4, Nf3 3, Ne2 3.
        let pos = position("rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2");
        let lines = vec![
            line("g1f3", 1, None, Some(500)),
            line("d1h5", 2, None, Some(200)),
            line("f1c4", 3, None, Some(150)),
            line("d1f3", 4, None, Some(100)),
            line("g1e2", 5, None, Some(50)),
        ];
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        // Lines illegal in the position (here: all but Nf3 from the start) are skipped.
        let arrows = engine_arrows(&node, &PositionState::initial(), &ArrowOptions::default());
        assert_eq!(
            summary(&arrows),
            [("g1f3".to_owned(), ArrowClass::Best, true)]
        );

        let arrows = engine_arrows(&node, &pos, &ArrowOptions::default());
        assert_eq!(
            arrows
                .iter()
                .map(|a| (a.uci.as_str(), a.has_head))
                .collect::<Vec<_>>(),
            [
                ("d1h5", true),
                ("f1c4", true),
                // f3 already belongs to the better-ranked Nf3.
                ("d1f3", false),
                // Equal length: fewer visits underneath.
                ("g1e2", true),
                ("g1f3", true),
            ]
        );
    }

    #[test]
    fn castling_arrows_end_on_the_kings_destination() {
        let pos = position("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        let lines = vec![
            line("e1g1", 1, Some(20), None),
            line("e1c1", 2, Some(15), None),
        ];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions::default(),
        );
        let ends: Vec<_> = arrows.iter().map(|a| (a.from, a.to)).collect();
        assert!(ends.contains(&(Square::E1, Square::G1)));
        assert!(ends.contains(&(Square::E1, Square::C1)));

        // Chess960 with the king already on g1: the arrow points at the castling rook.
        let pos960 = PositionState::from_fen(
            "1r4kr/8/8/8/8/8/8/1R4KR w HBhb - 0 1",
            CastlingMode::Chess960,
        )
        .expect("960 fen");
        let castle = pos960
            .legal_moves()
            .into_iter()
            .find(|m| matches!(m, Move::Castle { rook, .. } if *rook == Square::H1))
            .expect("kingside castling is legal");
        assert_eq!(endpoints(castle), (Square::G1, Square::H1));
    }

    #[test]
    fn played_move_is_marked_forced_through_filters_or_added() {
        let base = 0.55;
        let lines = vec![
            line("e2e4", 1, Some(cp_for_white_e(base)), None),
            line("d2d4", 2, Some(cp_for_white_e(base - 0.01)), None),
            line("f2f3", 3, Some(cp_for_white_e(base - 0.20)), None),
        ];
        let node = analysis(EngineKind::AlphaBeta, lines);
        let root = PositionState::initial();
        let cap_two = ArrowOptions {
            alpha_beta_max_arrows: Some(2),
            ..ArrowOptions::default()
        };
        let next = |uci: &str| ArrowOptions {
            alpha_beta_max_arrows: Some(2),
            next_move: Some(root.parse_uci(uci).expect("legal")),
            ..ArrowOptions::default()
        };
        let find =
            |arrows: &[EngineArrow], uci: &str| arrows.iter().find(|a| a.uci == uci).cloned();

        // Off by default: f2f3 (beyond MultiPV cap of 2) is hidden, nothing is marked.
        let arrows = engine_arrows(&node, &root, &cap_two);
        assert!(find(&arrows, "f2f3").is_none());
        assert!(arrows.iter().all(|a| !a.is_next_move));

        // Played move among the kept arrows: keeps its class, only marked.
        let arrows = engine_arrows(&node, &root, &next("d2d4"));
        let d4 = find(&arrows, "d2d4").expect("d4 arrow");
        assert_eq!(
            (d4.class, d4.is_next_move, d4.rank),
            (ArrowClass::Good, true, Some(1))
        );

        // Played move filtered out (beyond MultiPV cap): shown anyway in the played-move colour.
        let arrows = engine_arrows(&node, &root, &next("f2f3"));
        let f3 = find(&arrows, "f2f3").expect("f3 arrow");
        assert_eq!(
            (f3.class, f3.is_next_move, f3.rank),
            (ArrowClass::NextMove, true, Some(2))
        );

        // Played move the engine never mentioned: added without a rank.
        let arrows = engine_arrows(&node, &root, &next("g1f3"));
        let nf3 = find(&arrows, "g1f3").expect("Nf3 arrow");
        assert_eq!(
            (nf3.class, nf3.rank, nf3.has_head),
            (ArrowClass::NextMove, None, true)
        );
        assert_eq!(arrows.len(), 3);

        // Played castling move from the game tree is matched to the engine's `e1g1`.
        let mut tree = GameTree::new();
        let mut node_id = tree.root();
        for uci in ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6"] {
            node_id = tree.add_uci_move(node_id, uci).expect("legal");
        }
        let pos = tree.node(node_id).expect("node").position().clone();
        let castle = pos.parse_uci("e1g1").expect("castling");
        let lines = vec![line("e1g1", 1, Some(30), None)];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions {
                next_move: Some(castle),
                ..ArrowOptions::default()
            },
        );
        assert_eq!(arrows.len(), 1);
        assert!(arrows[0].is_next_move);
        assert_eq!(arrows[0].class, ArrowClass::Best);
    }

    #[test]
    fn widths_shrink_with_loss_and_best_is_widest() {
        let base = 0.55;
        let lines = vec![
            line("e2e4", 1, Some(cp_for_white_e(base)), None),
            line("d2d4", 2, Some(cp_for_white_e(base)), None),
            line("c2c4", 3, Some(cp_for_white_e(base - 0.05)), None),
            line("f2f3", 4, Some(cp_for_white_e(base - 0.30)), None),
            line("b2b3", 5, None, None),
        ];
        let root = PositionState::initial();
        let options = ArrowOptions {
            next_move: Some(root.parse_uci("g1f3").expect("legal")),
            ..ArrowOptions::default()
        };
        let arrows = engine_arrows(&analysis(EngineKind::AlphaBeta, lines), &root, &options);
        let width = |uci: &str| {
            arrows
                .iter()
                .find(|a| a.uci == uci)
                .map(EngineArrow::width)
                .expect("arrow")
        };
        assert!((width("e2e4") - ARROW_BEST_WIDTH).abs() < 1e-6);
        assert!((width("d2d4") - ARROW_MAX_WIDTH).abs() < 0.05);
        // Half the loss range: half way between the widths (rounding of `cp` aside).
        assert!((width("c2c4") - 6.0).abs() < 0.1, "{}", width("c2c4"));
        assert!((width("f2f3") - ARROW_MIN_WIDTH).abs() < 1e-6);
        // No score (b3) or no line at all (the played Nf3): middle width.
        assert!((width("b2b3") - ARROW_UNKNOWN_LOSS_WIDTH).abs() < 1e-6);
        assert!((width("g1f3") - ARROW_UNKNOWN_LOSS_WIDTH).abs() < 1e-6);
    }

    #[test]
    fn shape_is_one_outline_following_board_orientation() {
        let root = PositionState::initial();
        let e4 = arrow(
            root.parse_uci("e2e4").expect("legal"),
            "e2e4".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );

        // White at the bottom: e2 centre (450, 650), e4 centre (450, 450). Width 10: head 30
        // long and 36 wide, tip 2 short of the centre, round tail around e2's centre.
        let shape = arrow_shape(&e4, false).expect("shape");
        assert_eq!(
            shape.path,
            "M 455.0 482.0 L 468.0 482.0 L 450.0 452.0 L 432.0 482.0 L 445.0 482.0 \
             L 445.0 650.0 A 5.0 5.0 0 0 0 455.0 650.0 Z"
        );
        assert_eq!(shape.head_base, (450.0, 482.0));

        // Flipped: e2 centre (350, 150), e4 centre (350, 350).
        let flipped = arrow_shape(&e4, true).expect("shape");
        assert!(
            flipped
                .path
                .starts_with("M 345.0 318.0 L 332.0 318.0 L 350.0 348.0"),
            "{}",
            flipped.path
        );

        // Thin arrows keep a visible head.
        let mut thin = e4.clone();
        thin.class = ArrowClass::Terrible;
        thin.loss = Some(1.0);
        let thin = arrow_shape(&thin, false).expect("shape");
        assert!(
            thin.path
                .contains("L 463.0 476.0 L 450.0 452.0 L 437.0 476.0"),
            "{}",
            thin.path
        );
    }

    #[test]
    fn layer_paints_one_outline_per_arrow_with_labels_and_head_moves() {
        let mut lines = vec![
            line("g1f3", 1, Some(31), Some(600)),
            line("e2e4", 2, Some(-4), Some(300)),
            line("d2d4", 3, None, Some(100)),
        ];
        if let Some(stats) = lines[0].stats.as_mut() {
            stats.p_percent = Some(41.6);
        }
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        let root = PositionState::initial();
        let layer = |label| {
            arrow_layer(
                &node,
                &root,
                &ArrowOptions::default(),
                label,
                Color::White,
                false,
            )
        };

        let score = layer(ArrowLabel::Score);
        // One translucent outline per arrow, in draw order.
        assert_eq!(score.paths.len(), 3);
        assert!(
            score
                .paths
                .iter()
                .all(|p| p.commands.matches(" A ").count() == 1)
        );
        assert_eq!(
            score.head_moves,
            // Draw order: equal lengths put fewer visits (d4) first.
            [
                (Square::F3, "g1f3".to_owned()),
                (Square::D4, "d2d4".to_owned()),
                (Square::E4, "e2e4".to_owned()),
            ]
        );
        let texts = |layer: &ArrowLayer| {
            layer
                .labels
                .iter()
                .map(|l| l.text.clone())
                .collect::<Vec<_>>()
        };
        // d4 has no score at all: no label.
        assert_eq!(texts(&score), ["+0.3", "0.0"]);
        // Labels sit on the head base, in the arrow's class.
        let base = arrow_shape(
            engine_arrows(&node, &root, &ArrowOptions::default())
                .iter()
                .find(|a| a.uci == "g1f3")
                .expect("Nf3"),
            false,
        )
        .expect("shape")
        .head_base;
        assert_eq!(
            (score.labels[0].x, score.labels[0].y, score.labels[0].class),
            (
                base.0 / ARROW_VIEWBOX_SIZE,
                base.1 / ARROW_VIEWBOX_SIZE,
                ArrowClass::Best
            )
        );

        assert_eq!(texts(&layer(ArrowLabel::Visits)), ["60", "10", "30"]);
        assert_eq!(texts(&layer(ArrowLabel::Rank)), ["1", "3", "2"]);
        // Without verbose policy the score stands in.
        assert_eq!(texts(&layer(ArrowLabel::Policy)), ["42", "0.0"]);
        assert_eq!(texts(&layer(ArrowLabel::Winrate)), ["53", "50"]);
        assert!(layer(ArrowLabel::None).labels.is_empty());

        // Alpha-beta has no visits: the visit label falls back to the score.
        let ab = analysis(EngineKind::AlphaBeta, vec![line("e2e4", 1, Some(25), None)]);
        let ab_layer = arrow_layer(
            &ab,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Visits,
            Color::White,
            false,
        );
        assert_eq!(texts(&ab_layer), ["+0.3"]);

        // Black POV flips score and winrate labels.
        let black_score = arrow_layer(
            &node,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Score,
            Color::Black,
            false,
        );
        assert_eq!(texts(&black_score), ["-0.3", "0.0"]);
        let black_wr = arrow_layer(
            &node,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Winrate,
            Color::Black,
            false,
        );
        assert_eq!(texts(&black_wr), ["47", "50"]);
    }

    #[test]
    fn head_scores_are_compact_and_winrates_keep_certainty_for_mates() {
        let cp = |cp| Eval {
            score: Some(Score::Cp(cp)),
            ..Eval::default()
        };
        let mate = |winner, moves| Eval {
            score: Some(Score::Mate { winner, moves }),
            ..Eval::default()
        };
        let shown: Vec<_> = [cp(0), cp(-4), cp(34), cp(35), cp(-149), cp(994), cp(1260)]
            .into_iter()
            .map(compact_score)
            .collect();
        assert_eq!(shown, ["0.0", "0.0", "+0.3", "+0.4", "-1.5", "+9.9", "+13"]);
        assert_eq!(compact_score(mate(Color::White, 5)), "#5");
        assert_eq!(compact_score(mate(Color::Black, 2)), "#-2");

        assert_eq!(winrate(cp(5000)), "99");
        assert_eq!(winrate(cp(-5000)), "1");
        assert_eq!(winrate(mate(Color::White, 3)), "100");
        assert_eq!(winrate(mate(Color::Black, 3)), "0");
        assert_eq!(winrate(Eval::default()), "");
    }

    #[test]
    fn arrow_colours_follow_nibblers_palette() {
        assert_eq!(ArrowClass::Best.rgb(), 0x66aaaa);
        assert_eq!(ArrowClass::Good.rgb(), 0x66aa66);
        assert_eq!(ArrowClass::Bad.rgb(), 0xcccc66);
        assert_eq!(ArrowClass::Terrible.rgb(), 0xcc6666);
        assert_eq!(ArrowClass::NextMove.rgb(), 0xcc9966);
    }

    fn assert_path_bounds(path: &str, min_xy: f32, max_xy: f32) {
        assert!(path.starts_with("M "), "missing M start: {path}");
        assert!(path.ends_with(" Z"), "missing Z close: {path}");
        assert!(
            !path.contains("NaN") && !path.contains("inf"),
            "non-finite path: {path}"
        );
        let tokens: Vec<&str> = path.split_whitespace().collect();
        let mut i = 0;
        while i < tokens.len() {
            match tokens[i] {
                "M" | "L" => {
                    let x: f32 = tokens[i + 1].parse().expect("x coord");
                    let y: f32 = tokens[i + 2].parse().expect("y coord");
                    assert!(
                        (min_xy..=max_xy).contains(&x) && (min_xy..=max_xy).contains(&y),
                        "point ({x}, {y}) outside [{min_xy}, {max_xy}] in {path}"
                    );
                    i += 3;
                }
                "A" => {
                    let rx: f32 = tokens[i + 1].parse().expect("rx");
                    let ry: f32 = tokens[i + 2].parse().expect("ry");
                    let x: f32 = tokens[i + 6].parse().expect("arc x");
                    let y: f32 = tokens[i + 7].parse().expect("arc y");
                    assert!(rx > 0.0 && ry > 0.0, "non-positive radius in {path}");
                    assert!(
                        (min_xy..=max_xy).contains(&x) && (min_xy..=max_xy).contains(&y),
                        "arc end ({x}, {y}) outside [{min_xy}, {max_xy}] in {path}"
                    );
                    i += 8;
                }
                "Z" => i += 1,
                other => panic!("unexpected SVG token {other:?} in {path}"),
            }
        }
    }

    #[test]
    fn all_arrow_styles_and_knight_routes_produce_valid_in_bounds_geometry() {
        // Knight on d4 can leap in all 8 directions, plus straight/diagonal/1-square moves.
        let pos = position("4k3/8/8/8/3N4/8/4P3/4K2R w K - 0 1");
        let ucis = [
            "d4e6", "d4f5", "d4f3", "d4e2", "d4c2", "d4b3", "d4b5", "d4c6", // 8 knight leaps
            "e2e4", "e2e3", "e1g1", "h1h8", "h1h2",
        ];
        for style in ArrowStyle::ALL {
            // Opacity hierarchy: modern styles step down from Best -> Good -> Bad -> Terrible.
            if style == ArrowStyle::Classic {
                assert_eq!(style.stroke_width(), 0.0);
                assert_eq!(style.stroke_argb(ArrowClass::Best), 0);
                assert_eq!(style.fill_alpha(ArrowClass::Best), ARROW_ALPHA);
                assert_eq!(style.fill_alpha(ArrowClass::Terrible), ARROW_ALPHA);
            } else {
                assert!(style.stroke_width() > 0.0);
                assert!(style.stroke_argb(ArrowClass::Best) >> 24 > 0);
                assert!(
                    style.fill_alpha(ArrowClass::Best) > style.fill_alpha(ArrowClass::Good)
                        && style.fill_alpha(ArrowClass::Good) > style.fill_alpha(ArrowClass::Bad)
                        && style.fill_alpha(ArrowClass::Bad)
                            > style.fill_alpha(ArrowClass::Terrible),
                    "expected opacity hierarchy for {style:?}"
                );
            }

            for knight in KnightArrowStyle::ALL {
                for &flipped in &[false, true] {
                    for uci in ucis {
                        let Ok(mv) = pos.parse_uci(uci) else {
                            continue;
                        };
                        let mut a = arrow(mv, uci.to_owned(), Some(0), ArrowClass::Best, None);
                        a.has_head = true;
                        let shape = arrow_shape_styled(&a, style, knight, flipped).expect("shape");
                        assert_path_bounds(&shape.path, 0.0, ARROW_VIEWBOX_SIZE);
                        assert!(
                            (0.0..=ARROW_VIEWBOX_SIZE).contains(&shape.head_base.0)
                                && (0.0..=ARROW_VIEWBOX_SIZE).contains(&shape.head_base.1),
                            "anchor {:?} out of bounds for {style:?}/{knight:?}/{uci}",
                            shape.head_base
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn knight_routing_differs_only_on_knight_moves_and_nibbler_uses_circle_heads() {
        let root = PositionState::initial();
        let mut nf3 = arrow(
            root.parse_uci("g1f3").expect("legal"),
            "g1f3".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );
        nf3.has_head = true;
        let mut e4 = arrow(
            root.parse_uci("e2e4").expect("legal"),
            "e2e4".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );
        e4.has_head = true;

        assert!(is_knight_move(nf3.from, nf3.to));
        assert!(!is_knight_move(e4.from, e4.to));

        // Knight move produces distinct paths for Elbow vs Straight, and Elbow turns crisply at g3 (650, 550).
        let elbow = arrow_shape_styled(&nf3, ArrowStyle::Minimal, KnightArrowStyle::Elbow, false)
            .expect("elbow");
        let straight =
            arrow_shape_styled(&nf3, ArrowStyle::Minimal, KnightArrowStyle::Straight, false)
                .expect("straight");
        assert_ne!(elbow.path, straight.path);
        // Inner 90-degree corner sits crisply inside the g3 elbow square at (647.0, 553.0).
        assert!(
            elbow.path.contains("647.0 553.0"),
            "expected crisp 90-degree inner corner near g3 in {}",
            elbow.path
        );

        // Non-knight move ignores knight routing.
        assert_eq!(
            arrow_shape_styled(&e4, ArrowStyle::Minimal, KnightArrowStyle::Elbow, false),
            arrow_shape_styled(&e4, ArrowStyle::Minimal, KnightArrowStyle::Straight, false)
        );

        // Nibbler pin uses a compact circular target arc and anchors the label dead-centre on target square.
        let pin = arrow_shape_styled(&e4, ArrowStyle::Nibbler, KnightArrowStyle::Elbow, false)
            .expect("pin");
        assert!(pin.path.contains("A 17.5 17.5 0 1 0"), "{}", pin.path);
        assert_eq!(pin.head_base, square_centre(Square::E4, false));

        // Nibbler secondary arrow without head ownership draws a compact dot.
        let mut sub_pin = e4.clone();
        sub_pin.has_head = false;
        let sub_shape = arrow_shape_styled(
            &sub_pin,
            ArrowStyle::Nibbler,
            KnightArrowStyle::Elbow,
            false,
        )
        .expect("sub pin");
        assert!(
            sub_shape.path.contains("A 8.0 8.0 0 1 0"),
            "{}",
            sub_shape.path
        );

        // Minimal places corner labels strictly inside the board even on edge square h8.
        let edge_pos = position("7k/8/8/8/8/8/8/6RK w - - 0 1");
        let mut to_h8 = arrow(
            edge_pos.parse_uci("g1g8").expect("legal"),
            "g1g8".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );
        to_h8.to = Square::H8;
        to_h8.has_head = true;
        let edge_shape =
            arrow_shape_styled(&to_h8, ArrowStyle::Minimal, KnightArrowStyle::Elbow, false)
                .expect("edge shape");
        assert!(edge_shape.head_base.0 <= ARROW_VIEWBOX_SIZE - 36.0);
        assert!(edge_shape.head_base.1 >= 22.0);
    }

    #[test]
    fn preview_arrow_layer_populates_bottom_right_quadrant_for_every_style() {
        for style in ArrowStyle::ALL {
            for knight in KnightArrowStyle::ALL {
                let layer = preview_arrow_layer(style, knight, ArrowLabel::Score, Color::White);
                assert_eq!(layer.paths.len(), 4, "{style:?}/{knight:?}");
                assert_eq!(layer.labels.len(), 4, "{style:?}/{knight:?}");
                for p in &layer.paths {
                    assert_path_bounds(&p.commands, 400.0, 800.0);
                }
                for label in &layer.labels {
                    assert!((0.5..=1.0).contains(&label.x) && (0.5..=1.0).contains(&label.y));
                    assert_eq!(label.bare, style == ArrowStyle::Nibbler);
                }
            }
        }
        assert!(
            preview_arrow_layer(
                ArrowStyle::Minimal,
                KnightArrowStyle::Elbow,
                ArrowLabel::None,
                Color::White
            )
            .labels
            .is_empty()
        );
    }

    #[test]
    fn threat_arrow_is_crimson_unlabelled_and_drawn_only_for_a_legal_top_line() {
        // Null-move position of 1. e4 e5 2. Qh5 Nc6 3. Bc4: White to move threatens Qxf7#.
        let null = position("r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 3 4");
        let threat = analysis(
            EngineKind::AlphaBeta,
            vec![
                line("h5f7", 1, Some(30_000), None),
                line("c4f7", 2, Some(150), None),
            ],
        );
        for style in ArrowStyle::ALL {
            let path = threat_arrow_path(&threat, &null, style, KnightArrowStyle::Straight, false)
                .expect("threat arrow");
            assert_eq!(path.class, ArrowClass::Threat);
            assert_eq!(path.fill_argb & 0x00ff_ffff, THREAT_RGB);
            assert!(
                path.fill_argb >> 24 >= 224,
                "threat arrow stays nearly opaque"
            );
            assert_eq!(path.stroke_argb, style.stroke_argb(ArrowClass::Threat));
            assert_path_bounds(&path.commands, 0.0, ARROW_VIEWBOX_SIZE);
            // Flipping mirrors the geometry.
            let flipped =
                threat_arrow_path(&threat, &null, style, KnightArrowStyle::Straight, true)
                    .expect("flipped threat arrow");
            assert_ne!(flipped.commands, path.commands);
        }
        // Distinct from every engine-arrow colour in every style.
        for style in ArrowStyle::ALL {
            for class in [
                ArrowClass::Best,
                ArrowClass::Good,
                ArrowClass::Bad,
                ArrowClass::Terrible,
                ArrowClass::NextMove,
            ] {
                assert_ne!(style.class_rgb(class), THREAT_RGB);
            }
        }
        // Threat arrows are as wide as best-move arrows.
        let mut probe = arrow(
            null.parse_uci("h5f7").expect("legal"),
            "h5f7".to_owned(),
            None,
            ArrowClass::Threat,
            None,
        );
        probe.has_head = true;
        assert!((probe.width() - ARROW_BEST_WIDTH).abs() < 1e-6);

        // No lines, or an illegal top move (stale output), draws nothing.
        let empty = analysis(EngineKind::AlphaBeta, Vec::new());
        assert!(
            threat_arrow_path(
                &empty,
                &null,
                ArrowStyle::Minimal,
                KnightArrowStyle::Straight,
                false
            )
            .is_none()
        );
        let stale = analysis(EngineKind::AlphaBeta, vec![line("e7e5", 1, Some(0), None)]);
        assert!(
            threat_arrow_path(
                &stale,
                &null,
                ArrowStyle::Minimal,
                KnightArrowStyle::Straight,
                false
            )
            .is_none()
        );
    }
}
