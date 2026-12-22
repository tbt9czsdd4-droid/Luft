//! The retry session in the main window: its card and the solution arrow.

use luft::{Action, ArrowClass, RetryFeedback, StyledArrowPath, project_retry_card};
use luft_core::Color;
use slint::SharedString;

use crate::UiController;
use crate::ui::{MainWindow, RetryCard};

impl UiController {
    /// Starts retrying the mistakes of `side` with the best lines analysed so far.
    pub(super) fn start_retry(&mut self, side: Color, window: &MainWindow) {
        let analysed = self
            .state
            .tree()
            .main_line()
            .into_iter()
            .filter_map(|id| Some((id, self.analysis.get(id)?.best_line()?.pv.clone())))
            .collect();
        self.dispatch(window, Action::StartRetry { side, analysed });
    }

    /// Takes the next step of the session, like the analysis key.
    pub(crate) fn continue_retry(&mut self, window: &MainWindow) {
        if let Some(action) = self.state.retry().map(luft::RetrySession::next_step) {
            self.dispatch(window, action);
        }
    }

    /// Card in place of the engine lines and move list.
    pub(super) fn sync_retry_card(&self, window: &MainWindow) {
        let Some(session) = self.state.retry() else {
            // The move list was last updated for the move displayed before the session.
            window.set_retry_restores_scroll(
                self.last_comment_node == Some(self.state.current_node_id()),
            );
            window.set_retry_active(false);
            return;
        };
        if !window.get_retry_active() {
            window.invoke_remember_move_scroll();
        }
        let card = project_retry_card(session, self.state.tree());
        let next_key = self
            .keymap
            .chord_for(&Action::ToggleAnalysis)
            .map(|chord| chord.display_label(cfg!(target_os = "macos")))
            .unwrap_or_default();
        window.set_retry_card(RetryCard {
            title: SharedString::from(card.title),
            prompt: SharedString::from(card.prompt),
            feedback_kind: match card.feedback_kind {
                RetryFeedback::None => 0,
                RetryFeedback::Wrong => 1,
                RetryFeedback::Found => 2,
                RetryFeedback::Shown => 3,
            },
            feedback: SharedString::from(card.feedback),
            solution: SharedString::from(card.solution),
            next_label: SharedString::from(card.next_label),
            next_key: SharedString::from(next_key),
            is_open: session.is_open(),
            is_finished: session.mistake().is_none(),
        });
        window.set_retry_active(true);
    }

    /// Arrow of the solution, shown even when engine arrows are switched off.
    pub(super) fn retry_solution_arrow(&self) -> Option<StyledArrowPath> {
        let uci = self.state.retry()?.solution()?.first()?;
        luft::single_arrow_path(
            uci,
            self.state.current_position(),
            ArrowClass::Best,
            self.state.arrow_style(),
            self.state.knight_arrow_style(),
            self.state.board_flipped(),
        )
    }
}
