//! The retry session in the main window: its card, the answer on the board, and the solution arrow.

use luft::{
    Action, ArrowClass, BoardPreview, MIN_ANALYSED_VISITS, MIN_COMPARED_VISITS, RetryFeedback,
    RetrySession, StyledArrowPath, analysed_lines, preview_after, project_retry_card,
};
use luft_core::Color;
use luft_engine::{SearchLimit, SearchRequest};
use slint::SharedString;

use crate::UiController;
use crate::ui::{MainWindow, RetryCard};

/// Time for one search of a retry session.
const RETRY_SEARCH_MS: u64 = 1_000;

impl UiController {
    /// Starts retrying the mistakes of `side` with the lines analysed so far.
    pub(super) fn start_retry(&mut self, side: Color, window: &MainWindow) {
        let tree = self.state.tree();
        let analysed = tree
            .main_line()
            .into_iter()
            .filter(|id| {
                tree.node(*id)
                    .is_some_and(|node| node.position().turn() == side)
            })
            .filter_map(|id| {
                let analysis = self.analysis.get(id)?;
                Some((id, analysed_lines(analysis, side, MIN_ANALYSED_VISITS)))
            })
            .collect();
        let has_engine = self.engine.is_some()
            || self
                .config
                .config()
                .active_engine_profile()
                .is_some_and(|profile| !profile.path.as_os_str().is_empty());
        self.dispatch(
            window,
            Action::StartRetry {
                side,
                analysed,
                has_engine,
            },
        );
    }

    /// Whether the session waits for a search of its own.
    pub(super) fn awaits_retry_search(&self) -> bool {
        self.state
            .retry()
            .is_some_and(|session| session.wanted_search().is_some())
    }

    /// The short search the session waits for. Both moves of a comparison need a line of their
    /// own.
    pub(super) fn retry_search_request(&self) -> Option<SearchRequest> {
        let search = self.state.retry()?.wanted_search()?;
        let request = SearchRequest::for_node_with_searchmoves(
            self.state.tree(),
            search.position_id,
            SearchLimit::MoveTimeMs(RETRY_SEARCH_MS),
            &search.moves,
        );
        match request {
            Ok(request) => Some(request?.with_min_multipv(2)),
            Err(err) => {
                eprintln!("luft: cannot search this position: {err}");
                None
            }
        }
    }

    /// Hands the finished search to the session.
    pub(super) fn finish_retry_search(&mut self, window: &MainWindow) {
        let mover = self.state.current_position().turn();
        let node = self.state.current_node_id();
        let analysis = self.retry_analysis.as_ref().unwrap_or(&self.analysis);
        let lines = analysis
            .restricted(node)
            .map(|analysis| analysed_lines(analysis, mover, MIN_COMPARED_VISITS))
            .unwrap_or_default();
        let effects = self.state.finish_retry_search(lines);
        self.apply_effects(&effects, window);
    }

    /// Lets the session go on after the engine has failed or could not be started.
    pub(super) fn go_on_without_retry_engine(&mut self, window: &MainWindow) {
        let effects = self.state.retry_engine_lost();
        self.apply_effects(&effects, window);
    }

    /// Shuts down an engine that was only started for the session which has just ended.
    pub(super) fn stop_retry_engine(&mut self) {
        if self.retry_analysis.take().is_some()
            && let Some(session) = self.engine.take()
        {
            session.shutdown_in_background();
            self.sync_engine_log_window(false);
        }
    }

    /// Takes the next step of the session, like the analysis key.
    pub(crate) fn continue_retry(&mut self, window: &MainWindow) {
        if let Some(action) = self.state.retry().map(RetrySession::next_step) {
            self.dispatch(window, action);
        }
    }

    /// The key that starts the analysis, as shown to the user; empty without one.
    pub(super) fn analysis_key_label(&self) -> SharedString {
        self.keymap
            .chord_for(&Action::ToggleAnalysis)
            .map(|chord| chord.display_label(cfg!(target_os = "macos")))
            .unwrap_or_default()
            .into()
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
        window.set_retry_card(RetryCard {
            title: SharedString::from(card.title),
            prompt: SharedString::from(card.prompt),
            note: SharedString::from(card.note),
            feedback_kind: match card.feedback_kind {
                RetryFeedback::None => 0,
                RetryFeedback::Wrong => 1,
                RetryFeedback::Found => 2,
                RetryFeedback::Shown | RetryFeedback::Busy => 3,
            },
            feedback: SharedString::from(card.feedback),
            solution: SharedString::from(card.solution),
            next_label: SharedString::from(card.next_label),
            next_key: self.analysis_key_label(),
            is_open: session.accepts_answer(),
            is_finished: session.mistake().is_none(),
        });
        window.set_retry_active(true);
    }

    /// The board with the answer played on it, while it is checked and once it is correct. The game
    /// itself stays at the position before the mistake.
    pub(super) fn retry_preview(&self) -> Option<BoardPreview> {
        let answer = self.state.retry()?.shown_answer()?.to_owned();
        preview_after(
            self.state.current_position(),
            self.state.tree().castling_mode(),
            &[answer],
        )
    }

    /// Arrow of a solution the user asked for, shown even when engine arrows are switched off. A
    /// correct answer is on the board already.
    pub(super) fn retry_solution_arrow(&self) -> Option<StyledArrowPath> {
        let session = self.state.retry()?;
        if session.shown_answer().is_some() {
            return None;
        }
        let uci = session.solution()?.first()?;
        luft::single_arrow_path(
            uci,
            self.state.current_position(),
            ArrowClass::Best,
            self.state.analysis_config().arrow_style,
            self.state.analysis_config().knight_arrows,
            self.state.board_flipped(),
        )
    }
}
