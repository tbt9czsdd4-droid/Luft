//! Pure-Rust single-ply piece move transition planner and lightweight animation state.
//!
//! Kept headless inside `luft` lib so transition detection, Chess960 castling geometry,
//! ease-out interpolation, instant preemption, and snap rules are unit-tested without
//! opening a Slint window.

use std::time::{Duration, Instant};

use luft_core::{
    CastlingSide, File, GameTree, Move, NodeId, Piece, PositionState, Square,
    standard_castle_king_dest,
};

use crate::board::square_to_grid;

/// Maximum simultaneous piece sprites in a single-ply transition (king + rook for castling).
pub const MAX_ANIMATED_PIECES: usize = 2;

/// Default snappy flight duration for fast single-ply piece moves (100 ms).
pub const DEFAULT_MOVE_ANIMATION_DURATION: Duration = Duration::from_millis(100);

/// Direction of a single-ply tree transition between adjacent nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionDirection {
    /// Stepping from a parent node to one of its direct child nodes.
    Forward,
    /// Stepping from a child node back to its direct parent node.
    Backward,
}

/// Trigger policy describing whether a board change is eligible to animate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationPolicy {
    /// Animate if the transition is a direct 1-ply forward or backward step in the same tree.
    AnimateSinglePly,
    /// Never animate this change (e.g., drag-and-drop move, board flip, hover preview,
    /// promotion picker, or game reload); cancel any in-flight animation instead.
    Snap,
}

/// Outcome of reconciling [`BoardAnimationState`] with a board transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationChange {
    /// Animation state did not change.
    Unchanged,
    /// A new 1-ply animation started (or preempted a previous in-flight animation).
    Started,
    /// A previously active animation was cancelled; static landing squares should unhide.
    Cancelled,
}

/// Result of advancing [`BoardAnimationState`] to a new timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationTick {
    /// No animation is running.
    Idle,
    /// Animation is still in flight; update only the 1–2 transient sprites.
    InFlight,
    /// Animation finished on this tick; clear sprites and unhide the 1–2 landing squares.
    Finished,
}

/// One piece gliding linearly from `from` to `to` during a single-ply transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimatedPiece {
    /// Piece rendered on the transient sprite (matches the piece resting on `to` after the step).
    pub piece: Piece,
    /// Visual starting square of the glide.
    pub from: Square,
    /// Visual landing square of the glide (whose static square piece is hidden while in flight).
    pub to: Square,
}

/// Zero-allocation planned single-ply piece transition (1 sprite normally, up to 2 for castling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveTransition {
    pub direction: TransitionDirection,
    count: u8,
    pieces: [Option<AnimatedPiece>; MAX_ANIMATED_PIECES],
}

impl MoveTransition {
    fn from_pieces(
        direction: TransitionDirection,
        first: Option<AnimatedPiece>,
        second: Option<AnimatedPiece>,
    ) -> Option<Self> {
        let mut pieces = [None; MAX_ANIMATED_PIECES];
        let mut count = 0_u8;
        if let Some(p) = first {
            pieces[usize::from(count)] = Some(p);
            count += 1;
        }
        if let Some(p) = second {
            pieces[usize::from(count)] = Some(p);
            count += 1;
        }
        if count == 0 {
            None
        } else {
            Some(Self {
                direction,
                count,
                pieces,
            })
        }
    }

    /// Number of moving sprites in this transition (`1` or `2`).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.count as usize
    }

    /// Always `false` for constructed transitions (empty transitions are represented by `None`).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Fixed-capacity array of active sprites in paint order (for castling: rook first, king on top).
    #[must_use]
    pub const fn slots(&self) -> [Option<AnimatedPiece>; MAX_ANIMATED_PIECES] {
        self.pieces
    }

    /// Iterate over active moving sprites in paint order.
    pub fn iter(&self) -> impl Iterator<Item = AnimatedPiece> + '_ {
        self.pieces.into_iter().flatten()
    }

    /// True if `square` is a landing square whose static piece should be hidden while in flight.
    #[must_use]
    pub fn hides_square(&self, square: Square) -> bool {
        self.pieces
            .iter()
            .flatten()
            .any(|sprite| sprite.to == square)
    }

    /// The 1–2 landing squares hidden while this transition is in flight.
    #[must_use]
    pub fn hidden_squares(&self) -> [Option<Square>; MAX_ANIMATED_PIECES] {
        [self.pieces[0].map(|p| p.to), self.pieces[1].map(|p| p.to)]
    }
}

/// Board-grid floating piece sprite ready for Slint rendering at a point in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimatedSpriteView {
    pub piece: Piece,
    /// Column position in board-grid units (`0.0..=7.0`, left to right).
    pub col: f32,
    /// Row position in board-grid units (`0.0..=7.0`, top to bottom).
    pub row: f32,
}

/// Fast cubic ease-out curve (`1 - (1 - t)^3`), clamped to `[0.0, 1.0]`.
#[must_use]
pub fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    1.0 - inv * inv * inv
}

/// Compute the rook's landing square (`f1`/`d1` or `f8`/`d8`) for Standard and Chess960 castling.
#[must_use]
pub fn castle_rook_dest(king: Square, rook: Square) -> Square {
    let rank = king.rank();
    let side = CastlingSide::from_queen_side(rook < king);
    match side {
        CastlingSide::KingSide => Square::from_coords(File::F, rank),
        CastlingSide::QueenSide => Square::from_coords(File::D, rank),
    }
}

/// Plan a single-ply animation if `prev_node` and `next_node` are direct parent/child neighbours
/// in `tree`.
///
/// Returns `None` (instant snap) for identical nodes, missing/deleted nodes, multi-ply jumps
/// (`Home`/`End`, distant move-list or eval-graph clicks, branch jumps), or sibling variation
/// switches (`Up`/`Down`).
#[must_use]
pub fn plan_node_transition(
    tree: &GameTree,
    prev_node: NodeId,
    next_node: NodeId,
) -> Option<MoveTransition> {
    if prev_node == next_node {
        return None;
    }
    let prev = tree.node(prev_node)?;
    let next = tree.node(next_node)?;

    if next.parent() == Some(prev_node) {
        let mv = next.incoming()?.mv;
        plan_move_transition(mv, next.position(), TransitionDirection::Forward)
    } else if prev.parent() == Some(next_node) {
        let mv = prev.incoming()?.mv;
        plan_move_transition(mv, next.position(), TransitionDirection::Backward)
    } else {
        None
    }
}

/// Build the 1–2 [`AnimatedPiece`] sprites for a single move in either direction.
///
/// `target_pos` is the destination position now displayed on the board (post-move for
/// [`TransitionDirection::Forward`], pre-move for [`TransitionDirection::Backward`]).
fn plan_move_transition(
    mv: Move,
    target_pos: &PositionState,
    direction: TransitionDirection,
) -> Option<MoveTransition> {
    match mv {
        Move::Normal { from, to, .. } | Move::EnPassant { from, to } => {
            if from == to {
                return None;
            }
            let (visual_from, visual_to) = match direction {
                TransitionDirection::Forward => (from, to),
                TransitionDirection::Backward => (to, from),
            };
            let piece = target_pos.piece_at(visual_to)?;
            MoveTransition::from_pieces(
                direction,
                Some(AnimatedPiece {
                    piece,
                    from: visual_from,
                    to: visual_to,
                }),
                None,
            )
        }
        Move::Castle { king, rook } => {
            let king_dest = standard_castle_king_dest(king, rook);
            let rook_dest = castle_rook_dest(king, rook);
            let ((rook_from, rook_to), (king_from, king_to)) = match direction {
                TransitionDirection::Forward => ((rook, rook_dest), (king, king_dest)),
                TransitionDirection::Backward => ((rook_dest, rook), (king_dest, king)),
            };

            // Paint rook first and king second so the king passes visually on top of the rook.
            // In Chess960 either piece may already sit on its target square; skip stationary pieces.
            let rook_sprite = if rook_from != rook_to {
                target_pos.piece_at(rook_to).map(|piece| AnimatedPiece {
                    piece,
                    from: rook_from,
                    to: rook_to,
                })
            } else {
                None
            };
            let king_sprite = if king_from != king_to {
                target_pos.piece_at(king_to).map(|piece| AnimatedPiece {
                    piece,
                    from: king_from,
                    to: king_to,
                })
            } else {
                None
            };

            MoveTransition::from_pieces(direction, rook_sprite, king_sprite)
        }
        Move::Put { .. } => None,
    }
}

#[derive(Debug, Clone, Copy)]
struct ActiveBoardAnimation {
    transition: MoveTransition,
    started_at: Instant,
    duration: Duration,
    progress: f32,
}

/// Lightweight, non-blocking board piece animation controller.
///
/// Tracks at most one active 1-ply transition at a time. Starting a new transition
/// immediately preempts any in-flight glide, and when idle it requires zero timers
/// or per-frame work.
#[derive(Debug, Clone, Default)]
pub struct BoardAnimationState {
    active: Option<ActiveBoardAnimation>,
}

impl BoardAnimationState {
    /// Create an idle animation controller.
    #[must_use]
    pub const fn new() -> Self {
        Self { active: None }
    }

    /// True while a single-ply glide is currently in flight.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Currently active transition, if any.
    #[must_use]
    pub fn active_transition(&self) -> Option<MoveTransition> {
        self.active.map(|a| a.transition)
    }

    /// Linear progress in `[0.0, 1.0)` of the active animation, or `None` when idle.
    #[must_use]
    pub fn progress(&self) -> Option<f32> {
        self.active.map(|a| a.progress)
    }

    /// Start (or immediately preempt) an animation for `transition`.
    ///
    /// If `duration` is zero or `transition` is empty, clears any active animation and returns `false`.
    pub fn start(&mut self, transition: MoveTransition, duration: Duration, now: Instant) -> bool {
        if duration.is_zero() || transition.is_empty() {
            self.active = None;
            return false;
        }
        self.active = Some(ActiveBoardAnimation {
            transition,
            started_at: now,
            duration,
            progress: 0.0,
        });
        true
    }

    /// Immediately cancel any in-flight animation, returning `true` if one was active.
    pub fn cancel(&mut self) -> bool {
        self.active.take().is_some()
    }

    /// Reconcile animation state with a board position change from `prev_node` to `next_node`.
    ///
    /// - Under [`AnimationPolicy::Snap`] or a zero duration, any active animation is cancelled.
    /// - Under [`AnimationPolicy::AnimateSinglePly`], direct 1-ply forward/backward edges start
    ///   (or preempt) a glide, while multi-ply jumps, sibling variation switches, and deleted
    ///   nodes cancel any active animation and snap immediately.
    pub fn sync_transition(
        &mut self,
        tree: &GameTree,
        prev_node: NodeId,
        next_node: NodeId,
        policy: AnimationPolicy,
        duration: Duration,
        now: Instant,
    ) -> AnimationChange {
        if policy == AnimationPolicy::Snap || duration.is_zero() {
            return if self.cancel() {
                AnimationChange::Cancelled
            } else {
                AnimationChange::Unchanged
            };
        }

        if prev_node == next_node {
            return AnimationChange::Unchanged;
        }

        if let Some(transition) = plan_node_transition(tree, prev_node, next_node)
            && self.start(transition, duration, now)
        {
            return AnimationChange::Started;
        }

        if self.cancel() {
            AnimationChange::Cancelled
        } else {
            AnimationChange::Unchanged
        }
    }

    /// Advance the active animation to `now`.
    pub fn advance(&mut self, now: Instant) -> AnimationTick {
        let Some(anim) = self.active.as_mut() else {
            return AnimationTick::Idle;
        };

        let elapsed = now.saturating_duration_since(anim.started_at);
        let total_secs = anim.duration.as_secs_f32();
        if total_secs <= 0.0 || elapsed >= anim.duration {
            self.active = None;
            return AnimationTick::Finished;
        }

        anim.progress = (elapsed.as_secs_f32() / total_secs).clamp(0.0, 1.0);
        AnimationTick::InFlight
    }

    /// True if `square`'s static piece should be hidden because an in-flight sprite lands on it.
    #[must_use]
    pub fn hides_square(&self, square: Square) -> bool {
        self.active
            .is_some_and(|anim| anim.transition.hides_square(square))
    }

    /// Landing squares currently hidden by an in-flight animation.
    #[must_use]
    pub fn hidden_squares(&self) -> [Option<Square>; MAX_ANIMATED_PIECES] {
        self.active.map_or([None; MAX_ANIMATED_PIECES], |anim| {
            anim.transition.hidden_squares()
        })
    }

    /// Project the 0–2 in-flight piece sprites into board-grid coordinates for `flipped`.
    #[must_use]
    pub fn sprites(&self, flipped: bool) -> [Option<AnimatedSpriteView>; MAX_ANIMATED_PIECES] {
        let Some(anim) = self.active else {
            return [None; MAX_ANIMATED_PIECES];
        };

        let eased = ease_out_cubic(anim.progress);
        let mut out = [None; MAX_ANIMATED_PIECES];
        for (slot, sprite) in out.iter_mut().zip(anim.transition.slots()) {
            *slot = sprite.map(|item| {
                let (from_col, from_row) = square_to_grid(item.from, flipped);
                let (to_col, to_row) = square_to_grid(item.to, flipped);
                let fc = f32::from(from_col);
                let fr = f32::from(from_row);
                let tc = f32::from(to_col);
                let tr = f32::from(to_row);
                AnimatedSpriteView {
                    piece: item.piece,
                    col: fc + (tc - fc) * eased,
                    row: fr + (tr - fr) * eased,
                }
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use luft_core::{CastlingMode, Color, Role};

    use super::*;

    fn play_uci(tree: &mut GameTree, parent: NodeId, uci: &str) -> NodeId {
        let mv = tree
            .node(parent)
            .expect("parent node")
            .position()
            .parse_uci(uci)
            .expect("legal UCI move");
        tree.add_move(parent, mv).expect("add move")
    }

    fn collect_sprites(transition: MoveTransition) -> Vec<AnimatedPiece> {
        transition.iter().collect()
    }

    #[test]
    fn normal_move_and_capture_plan_forward_and_backward() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = play_uci(&mut tree, root, "e2e4");
        let d5 = play_uci(&mut tree, e4, "d7d5");
        let exd5 = play_uci(&mut tree, d5, "e4d5");

        // Forward normal move: White pawn e2 -> e4.
        let fwd = plan_node_transition(&tree, root, e4).expect("forward 1-ply");
        assert_eq!(fwd.direction, TransitionDirection::Forward);
        assert_eq!(
            collect_sprites(fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::E2,
                to: Square::E4,
            }]
        );
        assert!(fwd.hides_square(Square::E4));
        assert!(!fwd.hides_square(Square::E2));

        // Forward capture: White pawn e4 -> d5 (captured Black pawn disappears on d5).
        let cap_fwd = plan_node_transition(&tree, d5, exd5).expect("forward capture");
        assert_eq!(
            collect_sprites(cap_fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::E4,
                to: Square::D5,
            }]
        );
        assert!(cap_fwd.hides_square(Square::D5));

        // Backward capture: White pawn slides d5 -> e4, hiding e4 while captured Black pawn sits on d5.
        let cap_back = plan_node_transition(&tree, exd5, d5).expect("backward capture");
        assert_eq!(cap_back.direction, TransitionDirection::Backward);
        assert_eq!(
            collect_sprites(cap_back),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::D5,
                to: Square::E4,
            }]
        );
        assert!(cap_back.hides_square(Square::E4));
        assert!(!cap_back.hides_square(Square::D5));
    }

    #[test]
    fn en_passant_and_promotion_plan_cleanly_in_both_directions() {
        // En passant position: White pawn on e5 captures Black pawn d5 en passant onto d6.
        let mut ep_tree = GameTree::from_fen(
            "rnbqkbnr/ppp1pppp/8/3pP3/8/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 3",
            CastlingMode::Standard,
        )
        .expect("valid EP FEN");
        let root = ep_tree.root();
        let ep = play_uci(&mut ep_tree, root, "e5d6");

        let ep_fwd = plan_node_transition(&ep_tree, root, ep).expect("forward EP");
        assert_eq!(
            collect_sprites(ep_fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::E5,
                to: Square::D6,
            }]
        );
        let ep_back = plan_node_transition(&ep_tree, ep, root).expect("backward EP");
        assert_eq!(
            collect_sprites(ep_back),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::D6,
                to: Square::E5,
            }]
        );

        // Promotion position: White pawn on e7 promotes to Knight on e8.
        let mut promo_tree =
            GameTree::from_fen("k7/4P3/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("valid promo FEN");
        let p_root = promo_tree.root();
        let promo = play_uci(&mut promo_tree, p_root, "e7e8n");

        // Forward: promoted Knight glides e7 -> e8 so there is no pop when static e8 unhides.
        let promo_fwd = plan_node_transition(&promo_tree, p_root, promo).expect("forward promo");
        assert_eq!(
            collect_sprites(promo_fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Knight,
                },
                from: Square::E7,
                to: Square::E8,
            }]
        );
        // Backward: restored Pawn glides e8 -> e7 so there is no pop when static e7 unhides.
        let promo_back = plan_node_transition(&promo_tree, promo, p_root).expect("backward promo");
        assert_eq!(
            collect_sprites(promo_back),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
                from: Square::E8,
                to: Square::E7,
            }]
        );
    }

    #[test]
    fn standard_castling_animates_rook_under_king_forward_and_backward() {
        let mut tree = GameTree::from_fen(
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .expect("castling FEN");
        let root = tree.root();
        let oo = play_uci(&mut tree, root, "e1g1");
        let ooo = play_uci(&mut tree, oo, "e8c8");

        // White kingside forward: rook h1->f1 first, king e1->g1 on top.
        let w_fwd = plan_node_transition(&tree, root, oo).expect("white O-O forward");
        assert_eq!(w_fwd.len(), 2);
        assert_eq!(
            collect_sprites(w_fwd),
            vec![
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::Rook,
                    },
                    from: Square::H1,
                    to: Square::F1,
                },
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::King,
                    },
                    from: Square::E1,
                    to: Square::G1,
                },
            ]
        );
        assert!(w_fwd.hides_square(Square::F1));
        assert!(w_fwd.hides_square(Square::G1));
        assert!(!w_fwd.hides_square(Square::E1));
        assert!(!w_fwd.hides_square(Square::H1));

        // White kingside backward: rook f1->h1, king g1->e1.
        let w_back = plan_node_transition(&tree, oo, root).expect("white O-O backward");
        assert_eq!(
            collect_sprites(w_back),
            vec![
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::Rook,
                    },
                    from: Square::F1,
                    to: Square::H1,
                },
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::King,
                    },
                    from: Square::G1,
                    to: Square::E1,
                },
            ]
        );

        // Black queenside forward: rook a8->d8, king e8->c8.
        let b_fwd = plan_node_transition(&tree, oo, ooo).expect("black O-O-O forward");
        assert_eq!(
            collect_sprites(b_fwd),
            vec![
                AnimatedPiece {
                    piece: Piece {
                        color: Color::Black,
                        role: Role::Rook,
                    },
                    from: Square::A8,
                    to: Square::D8,
                },
                AnimatedPiece {
                    piece: Piece {
                        color: Color::Black,
                        role: Role::King,
                    },
                    from: Square::E8,
                    to: Square::C8,
                },
            ]
        );
    }

    #[test]
    fn chess960_castling_handles_swap_and_stationary_king_or_rook() {
        // Case 1: King on f1, Rook on g1 -> swap squares (king f1->g1, rook g1->f1).
        let mut swap_tree =
            GameTree::from_fen("4k3/8/8/8/8/8/8/R4KR1 w AG - 0 1", CastlingMode::Chess960)
                .expect("960 swap FEN");
        let s_root = swap_tree.root();
        let s_oo = play_uci(&mut swap_tree, s_root, "f1g1");
        let swap_fwd = plan_node_transition(&swap_tree, s_root, s_oo).expect("960 swap fwd");
        assert_eq!(
            collect_sprites(swap_fwd),
            vec![
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::Rook,
                    },
                    from: Square::G1,
                    to: Square::F1,
                },
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::King,
                    },
                    from: Square::F1,
                    to: Square::G1,
                },
            ]
        );
        let swap_back = plan_node_transition(&swap_tree, s_oo, s_root).expect("960 swap back");
        assert_eq!(
            collect_sprites(swap_back),
            vec![
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::Rook,
                    },
                    from: Square::F1,
                    to: Square::G1,
                },
                AnimatedPiece {
                    piece: Piece {
                        color: Color::White,
                        role: Role::King,
                    },
                    from: Square::G1,
                    to: Square::F1,
                },
            ]
        );

        // Case 2: King already on g1, Rook on h1 -> only Rook glides h1->f1; King stays static.
        let mut static_king_tree =
            GameTree::from_fen("4k3/8/8/8/8/8/8/R5KR w AH - 0 1", CastlingMode::Chess960)
                .expect("960 static-king FEN");
        let k_root = static_king_tree.root();
        let k_oo = play_uci(&mut static_king_tree, k_root, "g1h1");
        let k_fwd = plan_node_transition(&static_king_tree, k_root, k_oo).expect("960 rook-only");
        assert_eq!(k_fwd.len(), 1);
        assert_eq!(
            collect_sprites(k_fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::Rook,
                },
                from: Square::H1,
                to: Square::F1,
            }]
        );
        assert!(k_fwd.hides_square(Square::F1));
        assert!(!k_fwd.hides_square(Square::G1));

        // Case 3: Rook already on d1, King on e1 -> queenside castle glides only King e1->c1.
        let mut static_rook_tree =
            GameTree::from_fen("4k3/8/8/8/8/8/8/3RK2R w DH - 0 1", CastlingMode::Chess960)
                .expect("960 static-rook FEN");
        let r_root = static_rook_tree.root();
        let r_ooo = play_uci(&mut static_rook_tree, r_root, "e1d1");
        let r_fwd = plan_node_transition(&static_rook_tree, r_root, r_ooo).expect("960 king-only");
        assert_eq!(r_fwd.len(), 1);
        assert_eq!(
            collect_sprites(r_fwd),
            vec![AnimatedPiece {
                piece: Piece {
                    color: Color::White,
                    role: Role::King,
                },
                from: Square::E1,
                to: Square::C1,
            }]
        );
        assert!(r_fwd.hides_square(Square::C1));
        assert!(!r_fwd.hides_square(Square::D1));
    }

    #[test]
    fn multi_ply_jumps_sibling_switches_and_deleted_nodes_snap_immediately() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = play_uci(&mut tree, root, "e2e4");
        let e5 = play_uci(&mut tree, e4, "e7e5");
        let nf3 = play_uci(&mut tree, e5, "g1f3");
        let d4 = play_uci(&mut tree, root, "d2d4");

        // Same node -> None.
        assert_eq!(plan_node_transition(&tree, e4, e4), None);
        // 2-ply and 3-ply jumps forward/backward -> None.
        assert_eq!(plan_node_transition(&tree, root, e5), None);
        assert_eq!(plan_node_transition(&tree, root, nf3), None);
        assert_eq!(plan_node_transition(&tree, nf3, root), None);
        assert_eq!(plan_node_transition(&tree, nf3, e4), None);
        // Sibling variation switch (e4 <-> d4) -> None.
        assert_eq!(plan_node_transition(&tree, e4, d4), None);
        assert_eq!(plan_node_transition(&tree, d4, e4), None);
        // Cross-branch jump (nf3 -> d4) -> None.
        assert_eq!(plan_node_transition(&tree, nf3, d4), None);

        // Deleted node -> None.
        tree.delete_subtree(d4).expect("delete variation");
        assert_eq!(plan_node_transition(&tree, d4, root), None);
        assert_eq!(plan_node_transition(&tree, root, d4), None);
    }

    #[test]
    fn interpolation_preemption_snap_policy_and_flip_projection_work() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = play_uci(&mut tree, root, "e2e4");
        let e5 = play_uci(&mut tree, e4, "e7e5");
        let nf3 = play_uci(&mut tree, e5, "g1f3");

        let mut anim = BoardAnimationState::new();
        let t0 = Instant::now();
        let dur = Duration::from_millis(100);

        assert!(!anim.is_active());
        assert_eq!(anim.advance(t0), AnimationTick::Idle);
        assert_eq!(anim.sprites(false), [None, None]);

        // Start 1-ply forward animation e2 -> e4.
        assert_eq!(
            anim.sync_transition(&tree, root, e4, AnimationPolicy::AnimateSinglePly, dur, t0),
            AnimationChange::Started
        );
        assert!(anim.is_active());
        assert!(anim.hides_square(Square::E4));
        assert_eq!(anim.hidden_squares(), [Some(Square::E4), None]);

        // At t = 0 ms, sprite starts exactly on e2: unflipped (4, 6), flipped (3, 1).
        let s0 = anim.sprites(false)[0].expect("active sprite");
        assert!((s0.col - 4.0).abs() < 1e-5);
        assert!((s0.row - 6.0).abs() < 1e-5);
        let s0_flip = anim.sprites(true)[0].expect("active flipped sprite");
        assert!((s0_flip.col - 3.0).abs() < 1e-5);
        assert!((s0_flip.row - 1.0).abs() < 1e-5);

        // At t = 50 ms, cubic ease-out is 1 - 0.5^3 = 0.875 of the way from row 6 -> row 4.
        assert_eq!(
            anim.advance(t0 + Duration::from_millis(50)),
            AnimationTick::InFlight
        );
        let s50 = anim.sprites(false)[0].expect("mid-flight sprite");
        assert!((s50.col - 4.0).abs() < 1e-5);
        assert!((s50.row - (6.0 - 2.0 * 0.875)).abs() < 1e-4);

        // Rapid preemption mid-flight: step to e5 immediately replaces e2->e4 with e7->e5 at t=0.
        let t1 = t0 + Duration::from_millis(55);
        assert_eq!(
            anim.sync_transition(&tree, e4, e5, AnimationPolicy::AnimateSinglePly, dur, t1),
            AnimationChange::Started
        );
        assert!(!anim.hides_square(Square::E4));
        assert!(anim.hides_square(Square::E5));
        assert_eq!(anim.progress(), Some(0.0));

        // Multi-ply jump mid-flight cancels cleanly and snaps.
        assert_eq!(
            anim.sync_transition(&tree, e5, root, AnimationPolicy::AnimateSinglePly, dur, t1),
            AnimationChange::Cancelled
        );
        assert!(!anim.is_active());
        assert_eq!(anim.sprites(false), [None, None]);

        // Snap policy (drag-drop / flip / reload) never starts an animation and cancels active ones.
        assert_eq!(
            anim.sync_transition(&tree, root, e4, AnimationPolicy::Snap, dur, t1),
            AnimationChange::Unchanged
        );
        assert!(!anim.is_active());
        assert_eq!(
            anim.sync_transition(&tree, e4, e5, AnimationPolicy::AnimateSinglePly, dur, t1),
            AnimationChange::Started
        );
        assert_eq!(
            anim.sync_transition(&tree, e5, nf3, AnimationPolicy::Snap, dur, t1),
            AnimationChange::Cancelled
        );
        assert!(!anim.is_active());

        // Zero duration disables animation completely.
        assert_eq!(
            anim.sync_transition(
                &tree,
                root,
                e4,
                AnimationPolicy::AnimateSinglePly,
                Duration::ZERO,
                t1,
            ),
            AnimationChange::Unchanged
        );
        assert!(!anim.is_active());

        // Completing past duration transitions to Finished and returns to Idle.
        assert_eq!(
            anim.sync_transition(&tree, root, e4, AnimationPolicy::AnimateSinglePly, dur, t1),
            AnimationChange::Started
        );
        assert_eq!(anim.advance(t1 + dur), AnimationTick::Finished);
        assert!(!anim.is_active());
        assert_eq!(
            anim.advance(t1 + dur + Duration::from_millis(16)),
            AnimationTick::Idle
        );
    }

    #[test]
    fn ease_out_cubic_is_monotone_and_clamped() {
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert!((ease_out_cubic(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert!(ease_out_cubic(0.25) < ease_out_cubic(0.5));
        assert!(ease_out_cubic(0.5) < ease_out_cubic(0.75));
    }
}
