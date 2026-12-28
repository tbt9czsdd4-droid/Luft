//! Analysis panel, arrows, eval bar, and eval graph.

use std::rc::Rc;

use luft::{
    ARROW_VIEWBOX_SIZE, Action, AnalysisContextCommand, EvalBarSide, EvalGraphView, HeadLabel,
    LineHover, NodeAnalysis, SearchFocusBannerKind, StyledArrowPath, arrow_layer_styled,
    eval_bar_view, format_accuracy, format_catch_up_progress, format_progress, format_uci_san,
    hover_is_valid, hovered_preview, project_analysis_rows, project_eval_graph,
    project_user_drawings, threat_arrow_path, threat_banner_label, threat_position,
};
use luft_core::{EngineKind, GameReport, SideReport};
use slint::{ModelRc, SharedString, VecModel};

use super::update_model_in_place;
use crate::UiController;
use crate::ui::{
    AnalysisRow, ArrowHeadLabel, BoardArrow, EvalBar, EvalGraph, EvalGraphMarkerItem,
    EvalGraphTickItem, MainWindow, PvMove, SideReportLine,
};

#[allow(clippy::cast_possible_truncation)]
fn slint_report_line(side: &SideReport) -> SideReportLine {
    let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    SideReportLine {
        accuracy_share: (side.accuracy.unwrap_or(0.0) / 100.0) as f32,
        accuracy: SharedString::from(format_accuracy(side.accuracy)),
        inaccuracies: count(side.inaccuracies),
        mistakes: count(side.mistakes),
        blunders: count(side.blunders),
    }
}

/// Most analysis lines of an alpha-beta engine shown in the panel, unless `MultiPV` is higher.
const MAX_ANALYSIS_ROWS: usize = 12;

/// Fewest moves of each principal variation put into the panel (cut off at its edge).
pub(super) const MIN_PV_MOVES: usize = 12;
/// Most moves of each principal variation put into a wide panel.
const MAX_PV_MOVES: usize = 40;
/// Row width beside the moves (score, stat, and quick buttons) in logical pixels.
const PV_ROW_CHROME_PX: f32 = 152.0;
/// Width of a short move in logical pixels, so that enough moves are shown to fill a row.
const PV_MOVE_MIN_PX: f32 = 28.0;

/// Moves of each principal variation needed to fill a panel of `panel_width` logical pixels.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pv_moves_for_panel_width(panel_width: f32) -> usize {
    let moves = ((panel_width - PV_ROW_CHROME_PX) / PV_MOVE_MIN_PX).ceil();
    (moves.max(0.0) as usize).clamp(MIN_PV_MOVES, MAX_PV_MOVES)
}

impl UiController {
    /// Active analysis entry to display for the current position (transient restricted slot while
    /// a `searchmoves` Focus/Exclude filter is active, normal cache slot otherwise). None during a
    /// retry session, so that no arrow, evaluation, or engine move gives the answer away.
    fn current_node_analysis(&self) -> Option<&NodeAnalysis> {
        if self.state.retry().is_some() {
            return None;
        }
        let current = self.state.current_node_id();
        if self.state.search_focus().is_active() {
            if self.state.search_focus_all_excluded() {
                None
            } else {
                self.analysis.restricted(current)
            }
        } else {
            self.analysis.get(current)
        }
    }

    /// Analysis panel: name, state, progress, active filter pill, quick MultiPV stepper, and ranked lines.
    pub(crate) fn sync_analysis_view(&mut self, window: &MainWindow) {
        let position = self.state.current_position();
        let focus = self.state.search_focus();
        let focus_active = focus.is_active();
        let all_excluded = focus.all_legal_moves_excluded(position);
        let banner_kind = focus.banner_kind(position);
        let banner_label = focus.banner_label(position);
        let displayed_analysis = self.current_node_analysis().cloned();
        // The running search is still shallower than the displayed earlier analysis.
        let catching_up = self
            .analysis
            .catching_up(self.state.current_node_id())
            .filter(|_| !focus_active);
        let threat_active = self.state.show_threat();
        let threat_label = if threat_active {
            threat_banner_label(
                self.analysis.threat(self.state.current_node_id()),
                position,
                self.state.display_score_color(),
            )
        } else {
            String::new()
        };

        let header_status = if self.state.retry().is_some() {
            None
        } else if let Some(session) = &self.engine {
            let state_label = match session.state_label() {
                "analysing" if threat_active => "threat search",
                _ if all_excluded && !threat_active => "paused",
                "analysing" if catching_up.is_some() => "catching up",
                label => label,
            };
            Some(format!("{} · {state_label}", session.display_name()))
        } else if let Some(batch) = &self.active_batch {
            let state = if batch.cancelling {
                "cancelling"
            } else {
                "analysing game"
            };
            Some(format!("{} · {state}", batch.engine_name))
        } else if let Some(name) = self.last_analysis_engine_name.as_deref()
            && (displayed_analysis.is_some() || focus_active)
        {
            Some(format!("{name} · cached"))
        } else if focus_active {
            Some("Engine · filtered".to_owned())
        } else {
            None
        };

        let Some(mut status) = header_status else {
            window.set_engine_visible(false);
            window.set_threat_active(false);
            window.set_threat_label(SharedString::new());
            window.set_search_focus_active(false);
            window.set_search_focus_kind(SearchFocusBannerKind::None.code());
            window.set_search_focus_label(SharedString::new());
            window.set_analysis_empty_text(SharedString::from("No analysis for this position"));
            window.set_engine_multipv_visible(false);
            window.set_engine_multipv_can_decrease(false);
            window.set_engine_multipv_can_increase(false);
            self.analysis_rows.clear();
            update_model_in_place(&self.analysis_rows_model, []);
            self.sync_menu(window);
            self.sync_line_preview(window);
            return;
        };
        window.set_engine_visible(true);
        window.set_threat_active(threat_active);
        window.set_threat_label(SharedString::from(threat_label));
        window.set_search_focus_active(focus_active);
        window.set_search_focus_kind(banner_kind.code());
        window.set_search_focus_label(SharedString::from(banner_label));
        let empty_text = if threat_active && !self.state.analysis_enabled() {
            "Showing the opponent's threat — press Space to analyse"
        } else if all_excluded {
            "All legal moves are excluded — click Clear to resume"
        } else if focus_active && !self.state.analysis_enabled() {
            "Move filter active — press Space to analyse"
        } else if self.state.analysis_enabled() {
            "Waiting for engine output…"
        } else {
            "No analysis for this position"
        };
        window.set_analysis_empty_text(SharedString::from(empty_text));

        match self.active_line_count() {
            Some(lines) => {
                window.set_engine_multipv_visible(true);
                window.set_engine_multipv_value(i32::try_from(lines.current).unwrap_or(i32::MAX));
                window.set_engine_multipv_can_decrease(lines.current > lines.min);
                window.set_engine_multipv_can_increase(lines.current < lines.max);
            }
            None => {
                window.set_engine_multipv_visible(false);
                window.set_engine_multipv_can_decrease(false);
                window.set_engine_multipv_can_increase(false);
            }
        }
        let row_limit = match &displayed_analysis {
            // Lc0 reports every legal move.
            Some(analysis) if analysis.kind == EngineKind::Mcts => {
                usize::try_from(self.state.analysis_config().mcts_lines).unwrap_or(1)
            }
            _ => self
                .active_multipv()
                .map_or(MAX_ANALYSIS_ROWS, |n| MAX_ANALYSIS_ROWS.max(n)),
        };
        self.analysis_rows.clear();
        if let Some(analysis) = &displayed_analysis {
            // While the threat search runs, the threat pill carries the live progress instead.
            let progress = match catching_up {
                _ if threat_active => String::new(),
                Some(newer) => format_catch_up_progress(analysis, newer),
                None => format_progress(analysis),
            };
            if !progress.is_empty() {
                status.push_str(" · ");
                status.push_str(&progress);
            }
            self.analysis_rows = project_analysis_rows(
                analysis,
                position,
                row_limit,
                self.pv_move_limit,
                self.state.analysis_config().show_lc0_stats,
                self.state.display_score_color(),
            );
        }
        while self.pv_models.len() < self.analysis_rows.len() {
            self.pv_models.push(Rc::new(VecModel::default()));
        }
        let rows: Vec<AnalysisRow> = self
            .analysis_rows
            .iter()
            .zip(&self.pv_models)
            .map(|(row, moves)| {
                update_model_in_place(
                    moves,
                    row.moves.iter().map(|m| PvMove {
                        text: SharedString::from(m.text.as_str()),
                    }),
                );
                AnalysisRow {
                    uci: SharedString::from(row.uci.as_str()),
                    score: SharedString::from(row.score.as_str()),
                    stat: SharedString::from(row.stat.as_str()),
                    moves: ModelRc::from(Rc::clone(moves)),
                    stats: SharedString::from(row.stats.as_str()),
                    is_focused: focus.is_sole_focus(position, &row.uci),
                }
            })
            .collect();
        update_model_in_place(&self.analysis_rows_model, rows);
        self.sync_menu(window);
        window.set_engine_status(SharedString::from(status));
        self.sync_line_preview(window);
    }

    /// The side panel or the rows of an engine line changed: show as many line moves as now fit.
    pub(crate) fn on_side_panel_resized(&mut self, window: &MainWindow) {
        let limit = pv_moves_for_panel_width(window.get_panel_width())
            * usize::try_from(window.get_engine_line_rows()).unwrap_or(1);
        if limit != self.pv_move_limit {
            self.pv_move_limit = limit;
            self.sync_analysis_view(window);
        }
    }

    /// Hover over the analysis panel moved to `hover` (`None` = left it).
    pub(crate) fn set_line_hover(&mut self, hover: Option<LineHover>, window: &MainWindow) {
        self.line_hover = hover;
        self.sync_line_preview(window);
    }

    /// Recomputes the line preview from the hover and the shown rows, or from the answer of a
    /// retry session; redraws the board on change.
    fn sync_line_preview(&mut self, window: &MainWindow) {
        self.line_hover = self
            .line_hover
            .filter(|&hover| hover_is_valid(&self.analysis_rows, hover));
        let preview = self.retry_preview().or_else(|| {
            hovered_preview(
                &self.analysis_rows,
                self.line_hover,
                self.state.current_position(),
                self.state.tree().castling_mode(),
            )
        });
        if preview != self.preview {
            self.preview = preview;
            if self.preview.is_some() {
                self.cancel_board_animation(window, false);
            }
            self.sync_board(window);
        }
    }

    /// Plays the line of panel row `row` up to move `plies`.
    pub(crate) fn play_shown_line(&mut self, row: usize, plies: usize, window: &MainWindow) {
        if let Some(moves) = self
            .analysis_rows
            .get(row)
            .map(|r| r.uci_prefix(plies))
            .filter(|moves| !moves.is_empty())
        {
            self.dispatch(window, Action::PlayUciLine(moves));
        }
    }

    /// Plays the first move of the current node's displayed analysis line of 0-based `rank`, if any.
    pub(super) fn play_engine_line(&mut self, rank: usize, window: &MainWindow) {
        let first_move = self.current_node_analysis().and_then(|analysis| {
            analysis
                .ranked_lines()
                .get(rank)
                .map(|l| l.first_move.clone())
        });
        if let Some(uci) = first_move {
            self.dispatch(window, Action::PlayUciLine(vec![uci]));
        }
    }

    /// Excludes the top ranked move of the current node's displayed analysis, if any.
    pub(super) fn exclude_top_search_move(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let top_move = self.current_node_analysis().and_then(|analysis| {
            analysis
                .ranked_lines()
                .first()
                .map(|l| l.first_move.clone())
        });
        if let Some(uci) = top_move {
            self.dispatch(window, Action::ExcludeSearchMove(uci));
        }
    }

    /// User-drawn arrows and circles on Layer 4 (beneath engine arrows), hidden during line preview
    /// and retry sessions, where drawings saved in the game may show the answer.
    pub(crate) fn sync_user_drawings(&self, _window: &MainWindow) {
        let paths: Vec<BoardArrow> = if self.preview.is_some() || self.state.retry().is_some() {
            Vec::new()
        } else {
            project_user_drawings(
                &self.state.current_annotations().drawings,
                self.pointer.active_drawing_preview(),
                self.state.board_flipped(),
            )
            .into_iter()
            .map(|drawing| BoardArrow {
                fill: slint::Color::from_argb_encoded(drawing.argb()),
                commands: SharedString::from(drawing.commands),
                stroke: slint::Color::from_argb_encoded(0),
                stroke_width_ratio: 0.0,
            })
            .collect()
        };
        update_model_in_place(&self.user_drawings_model, paths);
    }

    pub(super) fn styled_arrow_to_slint(path: StyledArrowPath) -> BoardArrow {
        BoardArrow {
            commands: SharedString::from(path.commands),
            fill: slint::Color::from_argb_encoded(path.fill_argb),
            stroke: slint::Color::from_argb_encoded(path.stroke_argb),
            stroke_width_ratio: path.stroke_width / ARROW_VIEWBOX_SIZE,
        }
    }

    pub(super) fn head_label_to_slint(label: HeadLabel) -> ArrowHeadLabel {
        ArrowHeadLabel {
            x: label.x,
            y: label.y,
            text: SharedString::from(label.text),
            fill: slint::Color::from_argb_encoded(label.fill_argb),
            text_color: slint::Color::from_argb_encoded(label.text_argb),
            border_color: slint::Color::from_argb_encoded(label.border_argb),
            border_width: label.border_width,
            scale: label.scale,
            bare: label.bare,
        }
    }

    /// Engine arrows (outlines and head labels) of the current node's displayed analysis.
    pub(crate) fn sync_engine_arrows(&mut self, _window: &MainWindow) {
        let active_multipv = self.active_multipv();
        // A line preview shows another position: the arrows of the current one would mislead.
        let layer = self
            .current_node_analysis()
            .filter(|_| self.state.analysis_config().show_arrows && self.preview.is_none())
            .map(|analysis| {
                let mut options = self
                    .config
                    .config()
                    .analysis
                    .arrow_options(self.state.next_move_for_arrows());
                options.alpha_beta_max_arrows = active_multipv;
                arrow_layer_styled(
                    analysis,
                    self.state.current_position(),
                    &options,
                    self.state.analysis_config().arrow_label,
                    self.state.analysis_config().arrow_style,
                    self.state.analysis_config().knight_arrows,
                    self.state.display_score_color(),
                    self.state.board_flipped(),
                )
            })
            .unwrap_or_default();
        let mut paths: Vec<BoardArrow> = layer
            .paths
            .into_iter()
            .map(Self::styled_arrow_to_slint)
            .collect();
        // The crimson threat arrow is drawn above the engine arrows, even when those are hidden.
        if let Some(threat) = self.current_threat_arrow() {
            paths.push(Self::styled_arrow_to_slint(threat));
        }
        paths.extend(self.retry_solution_arrow().map(Self::styled_arrow_to_slint));
        let labels: Vec<ArrowHeadLabel> = layer
            .labels
            .into_iter()
            .map(Self::head_label_to_slint)
            .collect();
        update_model_in_place(&self.engine_arrows_model, paths);
        update_model_in_place(&self.engine_arrow_labels_model, labels);
        self.head_moves = layer.head_moves;
    }

    /// Crimson "Show Threat" arrow for the displayed position (none during a line preview).
    fn current_threat_arrow(&self) -> Option<StyledArrowPath> {
        if !self.state.show_threat() || self.preview.is_some() {
            return None;
        }
        let threat = self.analysis.threat(self.state.current_node_id())?;
        let null = threat_position(self.state.current_position())?;
        threat_arrow_path(
            threat,
            &null,
            self.state.analysis_config().arrow_style,
            self.state.analysis_config().knight_arrows,
            self.state.board_flipped(),
        )
    }

    /// Evaluation bar of the current node's displayed analysis (neutral without one).
    pub(crate) fn sync_eval_bar(&mut self, window: &MainWindow) {
        let view = eval_bar_view(self.current_node_analysis(), self.state.board_flipped());
        let bar = EvalBar {
            visible: self.state.show_eval_bar(),
            left: self.state.eval_bar_side() == EvalBarSide::Left,
            bottom_share: view.bottom_share,
            bottom_is_white: view.bottom_is_white,
            text: SharedString::from(view.text),
            text_at_bottom: view.text_at_bottom,
        };
        if self.last_eval_bar.as_ref() != Some(&bar) {
            window.set_eval_bar(bar.clone());
            self.last_eval_bar = Some(bar);
        }
    }

    /// Recomputes and pushes the main-line evaluation graph (`E` across the main line).
    pub(super) fn sync_eval_graph(&mut self, window: &MainWindow) {
        let view = project_eval_graph(
            self.state.tree(),
            self.state.current_node_id(),
            &self.analysis,
        );
        self.sync_report_strip(&view, window);
        if self.eval_graph_initialized && view == self.eval_graph {
            return;
        }
        if !view.visible
            || self
                .eval_graph_hover
                .is_some_and(|idx| idx >= view.points.len())
        {
            self.eval_graph_hover = None;
        }
        let markers: Vec<EvalGraphMarkerItem> = view
            .markers
            .iter()
            .map(|m| EvalGraphMarkerItem {
                x: m.x,
                y: m.y,
                kind: m.kind.code(),
            })
            .collect();
        let ticks: Vec<EvalGraphTickItem> = view
            .ticks
            .iter()
            .map(|t| EvalGraphTickItem {
                x: t.x,
                label: SharedString::from(t.label.as_str()),
            })
            .collect();
        self.eval_graph = view;
        self.eval_graph_initialized = true;
        update_model_in_place(&self.eval_graph_markers_model, markers);
        update_model_in_place(&self.eval_graph_ticks_model, ticks);
        self.push_eval_graph_struct(window);
    }

    /// Shows or hides the report strip above the graph.
    ///
    /// A move played at the end of the game has no evaluation until the running engine sends its
    /// first result. The previous report stays up for that moment, so the panel does not jump
    /// with every move.
    fn sync_report_strip(&mut self, view: &EvalGraphView, window: &MainWindow) {
        let awaits_engine = self.state.analysis_enabled() && view.lacks_only_active_end();
        let report = view
            .report
            .or_else(|| self.shown_report.filter(|_| awaits_engine));
        if report == self.shown_report {
            return;
        }
        self.shown_report = report;
        if let Some(GameReport { white, black }) = report {
            window.set_report_white(slint_report_line(&white));
            window.set_report_black(slint_report_line(&black));
        }
        window.set_report_visible(report.is_some());
    }

    /// Pushes scalar/path/readout fields of `self.eval_graph` (also used for O(1) hover updates).
    fn push_eval_graph_struct(&self, window: &MainWindow) {
        let readout = self.eval_graph.readout(self.eval_graph_hover);
        let hover_point = self
            .eval_graph_hover
            .and_then(|idx| self.eval_graph.points.get(idx));
        window.set_eval_graph(EvalGraph {
            visible: self.eval_graph.visible,
            white_area_commands: SharedString::from(self.eval_graph.white_area_commands.as_str()),
            black_area_commands: SharedString::from(self.eval_graph.black_area_commands.as_str()),
            line_commands: SharedString::from(self.eval_graph.line_commands.as_str()),
            midline_y: self.eval_graph.midline_y,
            guide_75_visible: self.eval_graph.guide_75_y.is_some(),
            guide_75_y: self.eval_graph.guide_75_y.unwrap_or(0.25),
            guide_25_visible: self.eval_graph.guide_25_y.is_some(),
            guide_25_y: self.eval_graph.guide_25_y.unwrap_or(0.75),
            cursor_x: self.eval_graph.cursor_x,
            cursor_has_y: self.eval_graph.cursor_y.is_some(),
            cursor_y: self
                .eval_graph
                .cursor_y
                .unwrap_or(self.eval_graph.midline_y),
            cursor_on_main_line: self.eval_graph.cursor_on_main_line,
            hover_active: hover_point.is_some(),
            hover_x: hover_point.map_or(0.0, |p| p.x),
            hover_has_y: hover_point.and_then(|p| p.y).is_some(),
            hover_y: hover_point
                .and_then(|p| p.y)
                .unwrap_or(self.eval_graph.midline_y),
            header_left: SharedString::from(readout.left),
            header_right: SharedString::from(readout.right),
        });
    }

    pub(crate) fn handle_eval_graph_click(&mut self, x_norm: f32, window: &MainWindow) {
        if let Some(node_id) = self.eval_graph.node_at_x(x_norm)
            && self.state.current_node_id() != node_id
        {
            self.dispatch(window, Action::SelectNode(node_id));
        }
    }

    pub(crate) fn handle_eval_graph_hover(&mut self, x_norm: f32, window: &MainWindow) {
        let idx = self.eval_graph.index_for_x(x_norm);
        if self.eval_graph_hover != idx {
            self.eval_graph_hover = idx;
            self.push_eval_graph_struct(window);
        }
    }

    pub(crate) fn handle_eval_graph_unhover(&mut self, window: &MainWindow) {
        if self.eval_graph_hover.take().is_some() {
            self.push_eval_graph_struct(window);
        }
    }

    pub(crate) fn prepare_analysis_context_menu(&self, row: usize, window: &MainWindow) {
        if self.active_batch.is_none()
            && let Some(entry) = self.analysis_rows.get(row)
            && !entry.uci.is_empty()
        {
            let position = self.state.current_position();
            let focus = self.state.search_focus();
            let san = format_uci_san(position, &entry.uci);
            window.set_analysis_context_uci(SharedString::from(entry.uci.as_str()));
            window.set_analysis_context_san(SharedString::from(san));
            window.set_analysis_context_can_focus(!focus.is_sole_focus(position, &entry.uci));
            window.set_analysis_context_can_exclude(true);
            window.set_analysis_context_has_filter(focus.is_active());
        } else {
            window.set_analysis_context_uci(SharedString::new());
            window.set_analysis_context_san(SharedString::new());
            window.set_analysis_context_can_focus(false);
            window.set_analysis_context_can_exclude(false);
            window.set_analysis_context_has_filter(self.state.search_focus().is_active());
        }
    }

    pub(crate) fn handle_analysis_context_action(
        &mut self,
        uci: &str,
        command_id: &str,
        window: &MainWindow,
    ) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(cmd) = AnalysisContextCommand::from_id(command_id) else {
            return;
        };
        if uci.is_empty() && !matches!(cmd, AnalysisContextCommand::ClearFilter) {
            return;
        }
        self.dispatch(window, cmd.to_action(uci.to_owned()));
    }

    pub(crate) fn handle_analysis_row_focus_click(&mut self, row: usize, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(uci) = self.analysis_rows.get(row).map(|r| r.uci.clone()) else {
            return;
        };
        if self
            .state
            .search_focus()
            .is_sole_focus(self.state.current_position(), &uci)
        {
            self.dispatch(window, Action::ClearSearchFocus);
        } else {
            self.dispatch(window, Action::FocusSearchMove(uci));
        }
    }

    pub(crate) fn handle_analysis_row_exclude_click(&mut self, row: usize, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(uci) = self.analysis_rows.get(row).map(|r| r.uci.clone()) else {
            return;
        };
        self.dispatch(window, Action::ExcludeSearchMove(uci));
    }
}
