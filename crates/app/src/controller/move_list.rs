//! Move list, its context menu, and the opening strip.

use std::rc::Rc;

use luft::{
    Action, MoveContextCommand, MoveRowKind, OpeningNamePosition, project_move_context_menu,
    project_move_list, project_running_text,
};
use luft_core::{CastlingMode, OpeningIndex};
use slint::{Model, ModelRc, SharedString, VecModel};

use crate::UiController;
use crate::ui::{MainWindow, MoveListRow, MoveToken, RunningMove};

fn build_move_list_row(row: &luft::MoveListRowView, zebra: bool) -> MoveListRow {
    match &row.kind {
        MoveRowKind::MainPair {
            move_number,
            white_text,
            white_node,
            white_active,
            white_has_comment,
            black_text,
            black_node,
            black_active,
            black_has_comment,
        } => MoveListRow {
            is_variation: false,
            y_px: row.y_px,
            height_px: row.height_px,
            zebra,
            move_number: SharedString::from(move_number.as_str()),
            white_text: SharedString::from(white_text.as_str()),
            white_node_id: white_node
                .and_then(|id| i32::try_from(id.raw()).ok())
                .unwrap_or(-1),
            white_active: *white_active,
            white_has_comment: *white_has_comment,
            black_text: SharedString::from(black_text.as_str()),
            black_node_id: black_node
                .and_then(|id| i32::try_from(id.raw()).ok())
                .unwrap_or(-1),
            black_active: *black_active,
            black_has_comment: *black_has_comment,
            indent_level: 0,
            tokens: ModelRc::default(),
        },
        MoveRowKind::VariationLine {
            indent_level,
            tokens,
        } => {
            let slint_tokens: Vec<MoveToken> = tokens
                .iter()
                .map(|tok| MoveToken {
                    node_id: tok.raw_id,
                    text: SharedString::from(tok.text.as_str()),
                    is_active: tok.is_active,
                    has_comment: tok.has_comment,
                })
                .collect();
            MoveListRow {
                is_variation: true,
                y_px: row.y_px,
                height_px: row.height_px,
                zebra: false,
                move_number: SharedString::new(),
                white_text: SharedString::new(),
                white_node_id: -1,
                white_active: false,
                white_has_comment: false,
                black_text: SharedString::new(),
                black_node_id: -1,
                black_active: false,
                black_has_comment: false,
                indent_level: i32::from(*indent_level),
                tokens: ModelRc::from(Rc::new(VecModel::from(slint_tokens))),
            }
        }
    }
}

impl UiController {
    /// Fills the list of the Classic layout, where each move pair has a row.
    fn sync_move_rows(&mut self, rows: &[luft::MoveListRowView]) {
        super::clear_model(&self.running_moves_model);
        let mut new_main_pair_idx = 0usize;
        let mut old_main_pair_idx = 0usize;
        for (i, row) in rows.iter().enumerate() {
            let is_main = matches!(row.kind, MoveRowKind::MainPair { .. });
            let new_zebra = is_main && new_main_pair_idx % 2 == 1;
            if is_main {
                new_main_pair_idx += 1;
            }
            let old_row = if self.move_rows_initialized {
                self.move_list.rows.get(i)
            } else {
                None
            };
            let old_is_main =
                old_row.is_some_and(|r| matches!(r.kind, MoveRowKind::MainPair { .. }));
            let old_zebra = old_is_main && old_main_pair_idx % 2 == 1;
            if old_is_main {
                old_main_pair_idx += 1;
            }

            if old_row == Some(row)
                && new_zebra == old_zebra
                && i < self.move_rows_model.row_count()
            {
                continue;
            }
            let slint_row = build_move_list_row(row, new_zebra);
            if i < self.move_rows_model.row_count() {
                self.move_rows_model.set_row_data(i, slint_row);
            } else {
                self.move_rows_model.push(slint_row);
            }
        }
        while self.move_rows_model.row_count() > rows.len() {
            self.move_rows_model
                .remove(self.move_rows_model.row_count() - 1);
        }
        self.move_rows_initialized = true;
    }

    /// Fills the running text of the Nibbler layout.
    fn sync_running_text(&mut self) {
        super::clear_model(&self.move_rows_model);
        self.move_rows_initialized = false;
        let moves = project_running_text(self.state.tree());
        super::update_model_in_place(
            &self.running_moves_model,
            moves.into_iter().map(|m| RunningMove {
                node_id: m.raw_id,
                text: m.text.into(),
                opening: m.opening.into(),
                closing: m.closing.into(),
                is_main: m.is_main,
                has_comment: m.has_comment,
            }),
        );
    }

    pub(super) fn sync_move_list_only(&mut self, window: &MainWindow) {
        if self.state.retry().is_some() {
            // The card covers the move list, which keeps its scroll position for the way back.
            window.set_move_can_go_back(false);
            window.set_move_can_go_forward(false);
            self.sync_opening_strip(window);
            return;
        }
        let view = project_move_list(&self.state);
        let (scroll_y, scroll_h) = view.active_scroll_target();
        let current_node = self.state.current_node_id();
        let root_raw_id = i32::try_from(self.state.tree().root().raw()).unwrap_or(0);

        let running_text = window.get_nibbler_layout();
        if running_text {
            self.sync_running_text();
        } else {
            self.sync_move_rows(&view.rows);
        }

        window.set_move_list_content_height(view.total_height_px);
        window.set_move_status_title(SharedString::from(view.status_title.as_str()));
        window.set_move_status_subtitle(SharedString::from(view.status_subtitle.as_str()));
        window.set_move_is_at_root(view.is_at_root);
        window.set_move_root_node_id(root_raw_id);
        window.set_current_move_id(if view.is_at_root {
            -1
        } else {
            i32::try_from(current_node.raw()).unwrap_or(-1)
        });
        window.set_move_can_go_back(view.can_go_back);
        window.set_move_can_go_forward(view.can_go_forward);
        window.set_current_move_nag(view.current_move_nag.map_or(0, |nag| i32::from(nag.0)));

        let switched_node = self.last_comment_node != Some(current_node);
        if switched_node || window.get_comment_text().as_str() != view.current_comment.as_str() {
            if window.get_comment_text().as_str() != view.current_comment.as_str() {
                window.set_comment_text(SharedString::from(view.current_comment.as_str()));
            }
            if switched_node {
                window.invoke_reset_comment_scroll();
            }
        }
        self.last_comment_node = Some(current_node);

        if !running_text || view.is_at_root {
            window.invoke_ensure_move_visible(scroll_y, scroll_h);
        } else if !switched_node {
            // Only the running text knows where its moves are, and shows a new current move itself.
            window.invoke_show_current_move();
        }

        self.move_list = view;
        self.sync_opening_strip(window);
    }

    fn start_opening_index_load(&mut self) {
        if self.opening_index.is_some() || self.opening_index_rx.is_some() {
            return;
        }
        let Some(dir) = self.asset_roots.openings_dir() else {
            eprintln!("luft: bundled ECO openings directory not found");
            self.opening_index = Some(None);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.opening_index_rx = Some(rx);
        let spawn = std::thread::Builder::new()
            .name("luft-openings-load".to_owned())
            .spawn(move || {
                let loaded = match OpeningIndex::load_from_dir(&dir) {
                    Ok((index, stats)) => {
                        if stats.skipped > 0 {
                            eprintln!(
                                "luft: loaded {} ECO openings from {} ({} malformed rows skipped)",
                                stats.loaded,
                                dir.display(),
                                stats.skipped
                            );
                        }
                        Some(index)
                    }
                    Err(err) => {
                        eprintln!(
                            "luft: failed to load ECO openings from {}: {err}",
                            dir.display()
                        );
                        None
                    }
                };
                let _ = tx.send(loaded);
            });
        if spawn.is_err() {
            self.opening_index_rx = None;
            self.opening_index = Some(None);
        } else {
            self.sync_background_poll_timer();
        }
    }

    pub(super) fn poll_opening_index(&mut self, window: &MainWindow) -> bool {
        let Some(rx) = &self.opening_index_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.opening_index_rx = None;
                self.opening_index = Some(loaded);
                self.sync_opening_strip(window);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.opening_index_rx = None;
                self.opening_index = Some(None);
                false
            }
        }
    }

    fn sync_opening_strip(&mut self, window: &MainWindow) {
        window.set_opening_below_moves(
            self.state.general_config().opening_name_position == OpeningNamePosition::BelowMoves,
        );

        let clear = |w: &MainWindow| {
            if !w.get_opening_eco().is_empty() {
                w.set_opening_eco(SharedString::new());
            }
            if !w.get_opening_name().is_empty() {
                w.set_opening_name(SharedString::new());
            }
        };

        if !self.state.general_config().show_opening_name {
            clear(window);
            return;
        }

        let tree = self.state.tree();
        let node = self.state.current_node_id();
        // Fast exit before lazy disk load: Chess960 games and the unplayed standard start
        // position never match an ECO entry, keeping startup I/O at zero.
        if tree.castling_mode() != CastlingMode::Standard
            || (node == tree.root() && tree.root_fen().is_none())
        {
            clear(window);
            return;
        }

        if self.opening_index.is_none() {
            self.start_opening_index_load();
            clear(window);
            return;
        }

        let matched = self
            .opening_index
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|index| index.lookup_tree(self.state.tree(), node))
            .map(|info| (info.eco.clone(), info.name.clone()));

        match matched {
            Some((eco, name)) => {
                if window.get_opening_eco().as_str() != eco.as_str() {
                    window.set_opening_eco(SharedString::from(eco));
                }
                if window.get_opening_name().as_str() != name.as_str() {
                    window.set_opening_name(SharedString::from(name));
                }
            }
            None => clear(window),
        }
    }

    pub(crate) fn sync_move_list(&mut self, window: &MainWindow) {
        self.sync_move_list_only(window);
        self.sync_eval_graph(window);
    }

    pub(crate) fn prepare_move_context_menu(&self, raw_id: i32, window: &MainWindow) {
        if let Some(node_id) = self.move_list.resolve_raw_id(raw_id)
            && let Some(ctx) = project_move_context_menu(self.state.tree(), node_id)
        {
            window.set_context_menu_node_id(raw_id);
            window.set_context_menu_can_promote(ctx.can_promote);
            window.set_context_menu_can_delete(ctx.can_delete);
            window.set_context_menu_can_set_nag(ctx.can_set_nag);
            window.set_context_menu_nag(ctx.move_nag.map_or(0, |nag| i32::from(nag.0)));
        } else {
            window.set_context_menu_node_id(-1);
            window.set_context_menu_can_promote(false);
            window.set_context_menu_can_delete(false);
            window.set_context_menu_can_set_nag(false);
            window.set_context_menu_nag(0);
        }
    }

    pub(crate) fn handle_move_context_action(
        &mut self,
        raw_id: i32,
        command_id: &str,
        window: &MainWindow,
    ) {
        let Some(node_id) = self.move_list.resolve_raw_id(raw_id) else {
            return;
        };
        let Some(cmd) = MoveContextCommand::from_id(command_id) else {
            return;
        };
        if self.state.current_node_id() != node_id {
            self.dispatch(window, Action::SelectNode(node_id));
        }
        match cmd {
            MoveContextCommand::EditComment => {
                window.invoke_focus_comment_editor();
            }
            other => {
                if let Some(action) = other.to_action() {
                    self.dispatch(window, action);
                }
            }
        }
    }
}
