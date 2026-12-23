//! Board squares, scroll-wheel navigation, and move animations.

use std::rc::Rc;
use std::time::{Duration, Instant};

use luft::{
    Action, AnimationChange, AnimationPolicy, AnimationTick, AppState, BoardAnimationState,
    BoardCoordinates, BoardPointerController, BoardPreview, MAX_ANIMATED_PIECES, PlayerLineView,
    outside_coordinate_labels, piece_asset_code, project_player_lines, project_promotion_choices,
    project_squares, square_to_grid,
};
use slint::{Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::update_model_in_place;
use crate::ui::{BoardSquare, MainWindow, PlayerLine, PromotionChoice};
use crate::{PieceAtlas, UiController};

/// On-demand board piece animation tick (~125 Hz); runs strictly while a 1-ply glide is active.
const BOARD_ANIMATION_TICK_INTERVAL: Duration = Duration::from_millis(8);

/// Logical-pixel threshold before smooth trackpad deltas step one move.
const SCROLL_WHEEL_THRESHOLD_PX: f32 = 20.0;

/// Idle gap after which accumulated partial trackpad scroll deltas reset.
const SCROLL_WHEEL_RESET_WINDOW: Duration = Duration::from_millis(250);

pub(crate) fn build_board_squares(
    state: &AppState,
    pointer: &BoardPointerController,
    preview: Option<&BoardPreview>,
    animation: Option<&BoardAnimationState>,
    pieces: &PieceAtlas,
) -> Vec<BoardSquare> {
    project_squares(state, pointer, preview, animation)
        .into_iter()
        .map(|sq| {
            let piece_image = sq
                .piece
                .and_then(|piece| pieces.get(piece_asset_code(piece)).cloned());
            BoardSquare {
                col: i32::from(sq.col),
                row: i32::from(sq.row),
                is_light: sq.is_light,
                is_last_move: sq.is_last_move,
                is_selected: sq.is_selected,
                is_check: sq.is_check,
                is_legal_target: sq.is_legal_target,
                is_drag_target: sq.is_drag_target,
                has_piece: piece_image.is_some(),
                hide_piece: sq.hide_piece,
                piece: piece_image.unwrap_or_default(),
                rank_label: sq
                    .rank_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
                file_label: sq
                    .file_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
            }
        })
        .collect()
}

fn slint_player_line(line: PlayerLineView) -> PlayerLine {
    PlayerLine {
        name: line.name.into(),
        rating: line.rating.into(),
        score: line.score.into(),
        clock: line.clock.into(),
    }
}

impl UiController {
    /// Player lines around the board; the texts stay as they are while the lines are hidden.
    fn sync_player_lines(&self, window: &MainWindow) {
        let lines = project_player_lines(&self.state);
        window.set_players_visible(lines.is_some());
        if let Some(lines) = lines {
            window.set_top_player(slint_player_line(lines.top));
            window.set_bottom_player(slint_player_line(lines.bottom));
        }
    }

    pub(crate) fn handle_board_wheel_scroll(&mut self, delta_y: f32, window: &MainWindow) {
        if !self.config.config().general.scroll_wheel_navigation
            || !delta_y.is_finite()
            || delta_y == 0.0
        {
            return;
        }
        let now = Instant::now();
        if self
            .wheel_scroll_last
            .is_some_and(|prev| now.duration_since(prev) > SCROLL_WHEEL_RESET_WINDOW)
            || (self.wheel_scroll_accum != 0.0
                && self.wheel_scroll_accum.signum() != delta_y.signum())
        {
            self.wheel_scroll_accum = 0.0;
        }
        self.wheel_scroll_last = Some(now);

        let step = if delta_y.abs() >= SCROLL_WHEEL_THRESHOLD_PX {
            self.wheel_scroll_accum = 0.0;
            Some(delta_y)
        } else {
            self.wheel_scroll_accum += delta_y;
            if self.wheel_scroll_accum.abs() >= SCROLL_WHEEL_THRESHOLD_PX {
                let total = self.wheel_scroll_accum;
                self.wheel_scroll_accum = 0.0;
                Some(total)
            } else {
                None
            }
        };

        if let Some(dir) = step {
            let action = if dir < 0.0 {
                Action::NextMove
            } else {
                Action::PrevMove
            };
            self.dispatch(window, action);
        }
    }

    fn ensure_board_animation_timer_running(&mut self) {
        if !self.board_anim.is_active() {
            return;
        }
        if self.board_anim_timer.as_ref().is_some_and(Timer::running) {
            return;
        }
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let win_weak = host.main_window;
        let ctrl_weak = host.controller;
        let timer = self.board_anim_timer.get_or_insert_with(Timer::default);
        timer.start(
            TimerMode::Repeated,
            BOARD_ANIMATION_TICK_INTERVAL,
            move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let Some(ctrl_rc) = ctrl_weak.upgrade() else {
                    return;
                };
                if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                    ctrl.tick_board_animation(&win, Instant::now());
                }
            },
        );
    }

    pub(super) fn stop_board_animation_timer(&mut self) {
        if let Some(timer) = &self.board_anim_timer {
            timer.stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn is_board_animation_timer_running(&self) -> bool {
        self.board_anim_timer.as_ref().is_some_and(Timer::running)
    }

    fn sync_board_animation_sprites(&self, window: &MainWindow, update_images: bool) {
        let sprites = self.board_anim.sprites(self.state.board_flipped());

        match sprites[0] {
            Some(s0) => {
                if update_images {
                    let img = self
                        .pieces
                        .get(piece_asset_code(s0.piece))
                        .cloned()
                        .unwrap_or_default();
                    window.set_anim_0_piece(img);
                }
                window.set_anim_0_col(s0.col);
                window.set_anim_0_row(s0.row);
                if !window.get_anim_0_active() {
                    window.set_anim_0_active(true);
                }
            }
            None => {
                if window.get_anim_0_active() {
                    window.set_anim_0_active(false);
                }
            }
        }

        match sprites[1] {
            Some(s1) => {
                if update_images {
                    let img = self
                        .pieces
                        .get(piece_asset_code(s1.piece))
                        .cloned()
                        .unwrap_or_default();
                    window.set_anim_1_piece(img);
                }
                window.set_anim_1_col(s1.col);
                window.set_anim_1_row(s1.row);
                if !window.get_anim_1_active() {
                    window.set_anim_1_active(true);
                }
            }
            None => {
                if window.get_anim_1_active() {
                    window.set_anim_1_active(false);
                }
            }
        }
    }

    /// Unhide only the 1–2 landing squares in `squares_model` in place without rebuilding all 64.
    fn unhide_animated_squares(&mut self) {
        let flipped = self.state.board_flipped();
        let drag_origin = self.pointer.dragging_from();
        let hidden = std::mem::replace(&mut self.board_anim_hidden, [None; MAX_ANIMATED_PIECES]);
        for sq in hidden.into_iter().flatten() {
            if drag_origin == Some(sq) {
                continue;
            }
            let (col, row) = square_to_grid(sq, flipped);
            let idx = usize::from(row) * 8 + usize::from(col);
            if let Some(mut cell) = self.squares_model.row_data(idx)
                && cell.hide_piece
            {
                cell.hide_piece = false;
                self.squares_model.set_row_data(idx, cell);
            }
        }
    }

    pub(crate) fn cancel_board_animation(&mut self, window: &MainWindow, unhide_squares: bool) {
        let was_active = self.board_anim.cancel();
        self.stop_board_animation_timer();
        if unhide_squares {
            self.unhide_animated_squares();
        } else {
            self.board_anim_hidden = [None; MAX_ANIMATED_PIECES];
        }
        if was_active || window.get_anim_0_active() || window.get_anim_1_active() {
            self.sync_board_animation_sprites(window, false);
        }
    }

    pub(crate) fn tick_board_animation(
        &mut self,
        window: &MainWindow,
        now: Instant,
    ) -> AnimationTick {
        let tick = self.board_anim.advance(now);
        match tick {
            AnimationTick::Idle => {
                self.stop_board_animation_timer();
                if window.get_anim_0_active() || window.get_anim_1_active() {
                    self.sync_board_animation_sprites(window, false);
                }
            }
            AnimationTick::InFlight => {
                self.sync_board_animation_sprites(window, false);
            }
            AnimationTick::Finished => {
                self.stop_board_animation_timer();
                self.unhide_animated_squares();
                self.sync_board_animation_sprites(window, false);
            }
        }
        tick
    }

    pub(crate) fn reconcile_board_animation(
        &mut self,
        window: &MainWindow,
        policy: AnimationPolicy,
        now: Instant,
    ) {
        let prev_node = self.last_board_node;
        let next_node = self.state.current_node_id();
        let flipped = self.state.board_flipped();
        let flipped_changed = flipped != self.last_board_flipped;
        self.last_board_node = next_node;
        self.last_board_flipped = flipped;

        let must_snap = policy == AnimationPolicy::Snap
            || flipped_changed
            || self.preview.is_some()
            || self.state.pending_promotion().is_some()
            || self.pointer.dragging_from().is_some();

        let effective_policy = if must_snap {
            AnimationPolicy::Snap
        } else {
            AnimationPolicy::AnimateSinglePly
        };

        let duration = self.state.board_config().move_animation.duration();
        let change = self.board_anim.sync_transition(
            self.state.tree(),
            prev_node,
            next_node,
            effective_policy,
            duration,
            now,
        );
        match change {
            AnimationChange::Started => {
                self.board_anim_hidden = self.board_anim.hidden_squares();
                self.sync_board_animation_sprites(window, true);
                self.ensure_board_animation_timer_running();
            }
            AnimationChange::Cancelled => {
                self.stop_board_animation_timer();
                self.board_anim_hidden = [None; MAX_ANIMATED_PIECES];
                self.sync_board_animation_sprites(window, false);
            }
            AnimationChange::Unchanged => {
                self.board_anim_hidden = self.board_anim.hidden_squares();
            }
        }
    }

    pub(crate) fn sync_drag_ghost(&self, window: &MainWindow) {
        if let Some(ghost) = self.pointer.drag_ghost() {
            if let Some(img) = self.pieces.get(piece_asset_code(ghost.piece)) {
                window.set_drag_piece(img.clone());
            }
            window.set_drag_x(ghost.x_norm);
            window.set_drag_y(ghost.y_norm);
            window.set_drag_active(true);
        } else {
            window.set_drag_active(false);
        }
    }

    pub(super) fn sync_board_only(&mut self, window: &MainWindow) {
        let squares = build_board_squares(
            &self.state,
            &self.pointer,
            self.preview.as_ref(),
            Some(&self.board_anim),
            &self.pieces,
        );
        update_model_in_place(&self.squares_model, squares);
        self.sync_player_lines(window);
        let show_outside = self.state.board_config().coordinates == BoardCoordinates::Outside;
        if window.get_show_outside_coords() != show_outside {
            window.set_show_outside_coords(show_outside);
        }
        if show_outside {
            let (ranks, files) = outside_coordinate_labels(self.state.board_flipped());
            let rank_items: Vec<SharedString> = ranks
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            let file_items: Vec<SharedString> = files
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            window.set_outside_rank_labels(ModelRc::new(VecModel::from(rank_items)));
            window.set_outside_file_labels(ModelRc::new(VecModel::from(file_items)));
        }
        self.sync_drag_ghost(window);
        self.sync_user_drawings(window);

        if let Some(pending) = self.state.pending_promotion() {
            let choices: Vec<PromotionChoice> =
                project_promotion_choices(pending, self.state.board_flipped())
                    .into_iter()
                    .enumerate()
                    .map(|(idx, choice)| PromotionChoice {
                        col: i32::from(choice.col),
                        row: i32::from(choice.row),
                        role_index: idx as i32,
                        piece: self
                            .pieces
                            .get(piece_asset_code(choice.piece))
                            .cloned()
                            .unwrap_or_default(),
                    })
                    .collect();
            window.set_promotion_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
            window.set_promotion_active(true);
        } else if window.get_promotion_active() {
            window.set_promotion_active(false);
        }
    }

    pub(crate) fn sync_board(&mut self, window: &MainWindow) {
        self.sync_board_only(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
    }
}
