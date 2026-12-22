//! Node annotations: comments, Numeric Annotation Glyphs (NAGs), and board drawings.

use shakmaty::Square;

use crate::annotate::MoveClassification;

/// Standard PGN Numeric Annotation Glyph (`$1`..`$255`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Nag(pub u8);

impl Nag {
    /// `$1` (`!`): good move.
    pub const GOOD: Self = Self(1);
    /// `$2` (`?`): mistake.
    pub const MISTAKE: Self = Self(2);
    /// `$3` (`!!`): brilliant move.
    pub const BRILLIANT: Self = Self(3);
    /// `$4` (`??`): blunder.
    pub const BLUNDER: Self = Self(4);
    /// `$5` (`!?`): interesting / speculative move.
    pub const INTERESTING: Self = Self(5);
    /// `$6` (`?!`): dubious / questionable move.
    pub const DUBIOUS: Self = Self(6);
    /// `$10` (`=`): drawish / equal position.
    pub const EQUAL: Self = Self(10);
    /// `$14` (`+=`): slight advantage for White.
    pub const WHITE_SLIGHT: Self = Self(14);
    /// `$15` (`=+`): slight advantage for Black.
    pub const BLACK_SLIGHT: Self = Self(15);
    /// `$16` (`±`): moderate advantage for White.
    pub const WHITE_MODERATE: Self = Self(16);
    /// `$17` (`∓`): moderate advantage for Black.
    pub const BLACK_MODERATE: Self = Self(17);
    /// `$18` (`+-`): decisive advantage for White.
    pub const WHITE_DECISIVE: Self = Self(18);
    /// `$19` (`-+`): decisive advantage for Black.
    pub const BLACK_DECISIVE: Self = Self(19);

    /// Returns true if this NAG is a move-assessment glyph (`$1`–`$6`).
    pub const fn is_move_assessment(self) -> bool {
        self.0 >= 1 && self.0 <= 6
    }

    /// Standard display symbol for common NAGs.
    pub const fn symbol(self) -> Option<&'static str> {
        match self.0 {
            1 => Some("!"),
            2 => Some("?"),
            3 => Some("!!"),
            4 => Some("??"),
            5 => Some("!?"),
            6 => Some("?!"),
            10 => Some("="),
            14 => Some("+="),
            15 => Some("=+"),
            16 => Some("±"),
            17 => Some("∓"),
            18 => Some("+-"),
            19 => Some("-+"),
            _ => None,
        }
    }
}

/// User board drawing colour matching Lichess / PGN `[%cal]` & `[%csl]` tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawingColor {
    Green,
    Red,
    Yellow,
    Blue,
}

impl DrawingColor {
    /// Single-letter PGN `[%cal]`/`[%csl]` colour prefix.
    pub const fn pgn_code(self) -> char {
        match self {
            Self::Green => 'G',
            Self::Red => 'R',
            Self::Yellow => 'Y',
            Self::Blue => 'B',
        }
    }

    /// Parse a single-letter PGN `[%cal]`/`[%csl]` colour prefix.
    pub const fn from_pgn_code(ch: char) -> Option<Self> {
        match ch {
            'G' | 'g' => Some(Self::Green),
            'R' | 'r' => Some(Self::Red),
            'Y' | 'y' => Some(Self::Yellow),
            'B' | 'b' => Some(Self::Blue),
            _ => None,
        }
    }
}

/// User-drawn board annotation stored on a game-tree node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardDrawing {
    Arrow {
        color: DrawingColor,
        from: Square,
        to: Square,
    },
    Circle {
        color: DrawingColor,
        square: Square,
    },
}

impl BoardDrawing {
    /// Construct an arrow if `from != to`, or a circle if `from == to`.
    pub const fn from_squares(color: DrawingColor, from: Square, to: Square) -> Self {
        if from as u8 == to as u8 {
            Self::Circle {
                color,
                square: from,
            }
        } else {
            Self::Arrow { color, from, to }
        }
    }

    /// Returns true if two drawings occupy the exact same square(s), regardless of colour.
    pub const fn same_geometry(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Arrow {
                    from: f1, to: t1, ..
                },
                Self::Arrow {
                    from: f2, to: t2, ..
                },
            ) => f1 as u8 == f2 as u8 && t1 as u8 == t2 as u8,
            (Self::Circle { square: s1, .. }, Self::Circle { square: s2, .. }) => {
                s1 as u8 == s2 as u8
            }
            _ => false,
        }
    }
}

/// A PGN `[%name value]` comment command preserved on a game-tree node.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CommentCommand {
    pub name: String,
    pub value: String,
}

impl CommentCommand {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// Per-node annotations attached to a `GameNode`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeAnnotations {
    /// Post-move prose comment (or root comment for the root node), with `[%...]` commands extracted.
    pub comment: String,
    /// Optional comment appearing before this move/variation in PGN.
    pub pre_comment: String,
    /// Ordered, deduplicated Numeric Annotation Glyphs on this node.
    pub nags: Vec<Nag>,
    /// User-drawn board arrows and square highlight circles (`[%cal]`/`[%csl]`).
    pub drawings: Vec<BoardDrawing>,
    /// Preserved `[%clk ...]` clock value (e.g. `"0:09:58.7"`), if present.
    pub clock: Option<String>,
    /// Preserved `[%eval ...]` evaluation value (e.g. `"0.18"`, `"#3"`), if present.
    pub eval: Option<String>,
    /// Any other `[%key value]` comment commands (e.g. `[%emt ...]`, `[%wdl ...]`) preserved in order.
    pub extra_commands: Vec<CommentCommand>,
}

impl NodeAnnotations {
    pub fn is_empty(&self) -> bool {
        self.comment.is_empty()
            && self.pre_comment.is_empty()
            && self.nags.is_empty()
            && self.drawings.is_empty()
            && self.clock.is_none()
            && self.eval.is_none()
            && self.extra_commands.is_empty()
    }

    pub fn set_comment(&mut self, comment: impl Into<String>) {
        self.comment = comment.into();
    }

    pub fn set_pre_comment(&mut self, pre_comment: impl Into<String>) {
        self.pre_comment = pre_comment.into();
    }

    pub fn set_clock(&mut self, clock: Option<String>) {
        self.clock = clock;
    }

    pub fn set_eval(&mut self, eval: Option<String>) {
        self.eval = eval;
    }

    pub fn push_extra_command(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.extra_commands.push(CommentCommand::new(name, value));
    }

    /// Add a NAG if not already present.
    pub fn add_nag(&mut self, nag: Nag) {
        if !self.nags.contains(&nag) {
            self.nags.push(nag);
        }
    }

    /// Remove a specific NAG if present. Returns true if removed.
    pub fn remove_nag(&mut self, nag: Nag) -> bool {
        if let Some(pos) = self.nags.iter().position(|existing| *existing == nag) {
            self.nags.remove(pos);
            true
        } else {
            false
        }
    }

    /// Return the first move-assessment NAG (`$1`–`$6`) on this node, if any.
    pub fn move_nag(&self) -> Option<Nag> {
        self.nags
            .iter()
            .copied()
            .find(|nag| nag.is_move_assessment())
    }

    /// How this move is criticised (`?!`, `?`, or `??`), if at all; the first such NAG wins.
    ///
    /// Mistake jumps, the evaluation graph, and the game report all use this one definition.
    #[must_use]
    pub fn marked_mistake(&self) -> Option<MoveClassification> {
        self.nags
            .iter()
            .find_map(|nag| MoveClassification::from_nag_code(nag.0))
    }

    /// Replace any existing move-assessment NAG (`$1`–`$6`) with `nag`, or clear it if `None`,
    /// while preserving positional NAGs (`$10+`).
    ///
    /// If `nag` is already set as the move-assessment NAG, passing the same `Some(nag)` toggles it off
    /// when `toggle_if_same` is true.
    pub fn set_move_nag(&mut self, nag: Option<Nag>, toggle_if_same: bool) {
        let already_present = nag.is_some_and(|n| self.nags.contains(&n));
        self.nags.retain(|existing| !existing.is_move_assessment());
        if let Some(new_nag) = nag
            && !(toggle_if_same && already_present)
        {
            self.nags.insert(0, new_nag);
        }
    }

    /// Toggle a board drawing:
    /// - If the exact same drawing (geometry + colour) exists, remove it.
    /// - If the same geometry exists with a different colour, replace it with the new colour.
    /// - Otherwise append it.
    pub fn toggle_drawing(&mut self, drawing: BoardDrawing) {
        if let Some(pos) = self
            .drawings
            .iter()
            .position(|existing| existing.same_geometry(drawing))
        {
            if self.drawings[pos] == drawing {
                self.drawings.remove(pos);
            } else {
                self.drawings[pos] = drawing;
            }
        } else {
            self.drawings.push(drawing);
        }
    }

    pub fn clear_drawings(&mut self) {
        self.drawings.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nag_symbols_and_move_assessment_replacement() {
        assert_eq!(Nag::GOOD.symbol(), Some("!"));
        assert_eq!(Nag::BLUNDER.symbol(), Some("??"));
        assert_eq!(Nag::DUBIOUS.symbol(), Some("?!"));
        assert_eq!(Nag::WHITE_DECISIVE.symbol(), Some("+-"));
        assert_eq!(Nag(200).symbol(), None);

        let mut ann = NodeAnnotations::default();
        assert!(ann.is_empty());

        ann.add_nag(Nag::WHITE_SLIGHT);
        ann.add_nag(Nag::WHITE_SLIGHT); // deduplicated
        assert_eq!(ann.nags, vec![Nag::WHITE_SLIGHT]);

        // Setting move assessment NAG keeps positional NAGs intact.
        assert_eq!(ann.move_nag(), None);
        ann.set_move_nag(Some(Nag::GOOD), true);
        assert_eq!(ann.nags, vec![Nag::GOOD, Nag::WHITE_SLIGHT]);
        assert_eq!(ann.move_nag(), Some(Nag::GOOD));

        // Replacing move assessment NAG swaps only $1..$6.
        ann.set_move_nag(Some(Nag::MISTAKE), true);
        assert_eq!(ann.nags, vec![Nag::MISTAKE, Nag::WHITE_SLIGHT]);
        assert_eq!(ann.move_nag(), Some(Nag::MISTAKE));

        // Toggling the same move NAG removes it while preserving positional NAGs.
        ann.set_move_nag(Some(Nag::MISTAKE), true);
        assert_eq!(ann.nags, vec![Nag::WHITE_SLIGHT]);
        assert_eq!(ann.move_nag(), None);

        assert!(ann.remove_nag(Nag::WHITE_SLIGHT));
        assert!(!ann.remove_nag(Nag::WHITE_SLIGHT));
        assert!(ann.is_empty());
    }

    #[test]
    fn board_drawings_toggle_recolor_and_clear() {
        assert_eq!(DrawingColor::from_pgn_code('G'), Some(DrawingColor::Green));
        assert_eq!(DrawingColor::from_pgn_code('r'), Some(DrawingColor::Red));
        assert_eq!(DrawingColor::Blue.pgn_code(), 'B');
        assert_eq!(DrawingColor::from_pgn_code('X'), None);

        let mut ann = NodeAnnotations::default();
        let arrow_g = BoardDrawing::from_squares(DrawingColor::Green, Square::E2, Square::E4);
        let arrow_r = BoardDrawing::from_squares(DrawingColor::Red, Square::E2, Square::E4);
        let circle_y = BoardDrawing::from_squares(DrawingColor::Yellow, Square::D4, Square::D4);

        assert!(matches!(arrow_g, BoardDrawing::Arrow { .. }));
        assert!(matches!(circle_y, BoardDrawing::Circle { .. }));

        ann.toggle_drawing(arrow_g);
        ann.toggle_drawing(circle_y);
        assert_eq!(ann.drawings, vec![arrow_g, circle_y]);

        // Redrawing same arrow with a different colour recolours in place.
        ann.toggle_drawing(arrow_r);
        assert_eq!(ann.drawings, vec![arrow_r, circle_y]);

        // Redrawing identical arrow toggles it off.
        ann.toggle_drawing(arrow_r);
        assert_eq!(ann.drawings, vec![circle_y]);

        ann.clear_drawings();
        assert!(ann.drawings.is_empty());
    }
}
