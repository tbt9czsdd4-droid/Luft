//! The position on the board that was read from a picture and loaded without the Board Editor.

use std::sync::Arc;

use luft_core::Color;
use luft_vision::{RecognitionResult, RgbaImage, SideToMoveInference};

use crate::vision_worker::VisionImageSource;

/// What is needed to check the position after loading it. [`crate::state::AppState`] keeps it until
/// the game changes.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadPicture {
    pub(crate) source: VisionImageSource,
    pub(crate) image: Arc<RgbaImage>,
    pub(crate) result: Box<RecognitionResult>,
    /// The side to move that the user chose instead of the assumed one.
    pub(crate) chosen_side: Option<Color>,
}

impl ReadPicture {
    /// The other side to move, if the picture does not tell which one is right.
    #[must_use]
    pub fn other_side(&self) -> Option<Color> {
        match self.result.side_to_move {
            SideToMoveInference::AssumedFromBottom(side) => Some(!self.chosen_side.unwrap_or(side)),
            _ => None,
        }
    }

    pub(crate) fn message(&self) -> String {
        let loaded = format!("Loaded position from {}", self.source.display_label());
        let name = |side: Color| side.fold_wb("White", "Black");
        match (self.chosen_side, self.result.side_to_move) {
            (Some(side), _) => format!("{loaded} — {} to move", name(side)),
            (None, SideToMoveInference::AssumedFromBottom(side)) => {
                format!("{loaded} — side to move not shown, assuming {}", name(side))
            }
            _ => loaded,
        }
    }
}
