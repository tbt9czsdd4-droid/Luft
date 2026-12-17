//! Temporary M0.3 input & drawing spike (`--spike-draw`).
//!
//! Captures right-button drag on the board and redraws 20 Slint `Path` arrows
//! at 10 Hz via a `slint::Timer`, tracking per-tick generation latency and timer
//! interval jitter. Isolated behind `--spike-draw` so the default app shell
//! stays clean for M1.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::ui::{BoardArrow, MainWindow};

pub const VIEWBOX_SIZE: f32 = 800.0;
const SQUARE_SIZE: f32 = VIEWBOX_SIZE / 8.0;
const SPIKE_ARROW_COUNT: usize = 20;
const SPIKE_TICK_INTERVAL: Duration = Duration::from_millis(100); // 10 Hz

/// Board square coordinate (`col` = 0..8 for a..h, `row` = 0..8 for rank 8..1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SquareCoord {
    pub col: u8,
    pub row: u8,
}

impl SquareCoord {
    pub fn from_normalized(x: f32, y: f32) -> Option<Self> {
        if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
            return None;
        }
        let col = (x * 8.0).floor().clamp(0.0, 7.0) as u8;
        let row = (y * 8.0).floor().clamp(0.0, 7.0) as u8;
        Some(Self { col, row })
    }

    pub fn center(self) -> (f32, f32) {
        (
            (f32::from(self.col) + 0.5) * SQUARE_SIZE,
            (f32::from(self.row) + 0.5) * SQUARE_SIZE,
        )
    }

    pub fn algebraic(self) -> String {
        let file = (b'a' + self.col) as char;
        let rank = (b'8' - self.row) as char;
        format!("{file}{rank}")
    }
}

/// Build an SVG path (`M ... L ... Z`) for a chess arrow in 800x800 viewbox coordinates.
///
/// Returns `None` when `from == to` (caller should draw a square ring instead).
pub fn arrow_path_commands(from: SquareCoord, to: SquareCoord, width_scale: f32) -> Option<String> {
    if from == to {
        return None;
    }

    let (x1, y1) = from.center();
    let (x2, y2) = to.center();
    let dx = x2 - x1;
    let dy = y2 - y1;
    let dist = dx.hypot(dy);
    if dist < 1.0 {
        return None;
    }

    // Unit direction vector (ux, uy) and perpendicular (-uy, ux).
    let ux = dx / dist;
    let uy = dy / dist;
    let px = -uy;
    let py = ux;

    let scale = width_scale.clamp(0.4, 1.4);
    let shaft_half = 8.5 * scale;
    let head_half = 23.0 * scale;
    let head_len = (34.0 * scale).min(dist * 0.45);

    // Start slightly away from origin center and stop slightly short of target edge.
    let start_offset = (16.0 * scale).min(dist * 0.2);
    let tip_inset = (10.0 * scale).min(dist * 0.15);

    let sx = x1 + ux * start_offset;
    let sy = y1 + uy * start_offset;
    let tx = x2 - ux * tip_inset;
    let ty = y2 - uy * tip_inset;
    let bx = tx - ux * head_len;
    let by = ty - uy * head_len;

    let p1x = sx + px * shaft_half;
    let p1y = sy + py * shaft_half;
    let p2x = bx + px * shaft_half;
    let p2y = by + py * shaft_half;
    let p3x = bx + px * head_half;
    let p3y = by + py * head_half;
    let p5x = bx - px * head_half;
    let p5y = by - py * head_half;
    let p6x = bx - px * shaft_half;
    let p6y = by - py * shaft_half;
    let p7x = sx - px * shaft_half;
    let p7y = sy - py * shaft_half;

    Some(format!(
        "M {p1x:.1} {p1y:.1} L {p2x:.1} {p2y:.1} L {p3x:.1} {p3y:.1} L {tx:.1} {ty:.1} L {p5x:.1} {p5y:.1} L {p6x:.1} {p6y:.1} L {p7x:.1} {p7y:.1} Z"
    ))
}

/// Build an SVG path for a square highlight ring (two concentric circles via even-odd / opposite winding).
pub fn circle_ring_commands(square: SquareCoord) -> String {
    let (cx, cy) = square.center();
    let outer = 44.0_f32;
    let inner = 35.0_f32;
    format!(
        "M {ox1:.1} {cy:.1} A {outer:.1} {outer:.1} 0 1 0 {ox2:.1} {cy:.1} A {outer:.1} {outer:.1} 0 1 0 {ox1:.1} {cy:.1} Z \
         M {ix1:.1} {cy:.1} A {inner:.1} {inner:.1} 0 1 1 {ix2:.1} {cy:.1} A {inner:.1} {inner:.1} 0 1 1 {ix1:.1} {cy:.1} Z",
        ox1 = cx - outer,
        ox2 = cx + outer,
        ix1 = cx - inner,
        ix2 = cx + inner,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserShape {
    Arrow { from: SquareCoord, to: SquareCoord },
    Circle { square: SquareCoord },
}

#[derive(Debug, Default)]
pub struct SpikeDrawState {
    shapes: Vec<UserShape>,
    drag_start: Option<SquareCoord>,
    drag_current: Option<SquareCoord>,
    last_drag_label: String,
    move_events_while_dragging: u64,
}

impl SpikeDrawState {
    pub fn on_right_down(&mut self, sq: SquareCoord) {
        self.drag_start = Some(sq);
        self.drag_current = Some(sq);
        self.last_drag_label = format!("dragging from {}", sq.algebraic());
    }

    pub fn on_pointer_move(&mut self, sq: SquareCoord) -> bool {
        if self.drag_start.is_none() {
            return false;
        }
        self.move_events_while_dragging += 1;
        let changed = self.drag_current != Some(sq);
        self.drag_current = Some(sq);
        if let Some(start) = self.drag_start {
            self.last_drag_label = format!("dragging {} -> {}", start.algebraic(), sq.algebraic());
        }
        changed
    }

    pub fn on_right_up(&mut self, sq: Option<SquareCoord>) {
        let Some(start) = self.drag_start.take() else {
            return;
        };
        let end = sq.or(self.drag_current).unwrap_or(start);
        self.drag_current = None;

        let shape = if start == end {
            self.last_drag_label = format!("circle {}", start.algebraic());
            UserShape::Circle { square: start }
        } else {
            self.last_drag_label = format!("arrow {} -> {}", start.algebraic(), end.algebraic());
            UserShape::Arrow {
                from: start,
                to: end,
            }
        };

        if let Some(pos) = self.shapes.iter().position(|existing| *existing == shape) {
            self.shapes.remove(pos);
        } else {
            self.shapes.push(shape);
        }
    }

    pub fn on_right_cancel(&mut self) {
        self.drag_start = None;
        self.drag_current = None;
        self.last_drag_label = "drag cancelled".to_string();
    }

    pub fn on_left_down(&mut self) {
        self.shapes.clear();
        self.drag_start = None;
        self.drag_current = None;
        self.last_drag_label = "cleared".to_string();
    }

    pub fn to_board_arrows(&self) -> Vec<BoardArrow> {
        let committed_color = Color::from_argb_u8(200, 21, 120, 27);
        let preview_color = Color::from_argb_u8(150, 230, 145, 0);

        let mut out = Vec::with_capacity(self.shapes.len() + 1);
        for shape in &self.shapes {
            if let Some(commands) = shape_to_commands(*shape) {
                out.push(BoardArrow {
                    commands: SharedString::from(commands),
                    fill: committed_color,
                });
            }
        }

        if let (Some(from), Some(to)) = (self.drag_start, self.drag_current) {
            let preview = if from == to {
                UserShape::Circle { square: from }
            } else {
                UserShape::Arrow { from, to }
            };
            if let Some(commands) = shape_to_commands(preview) {
                out.push(BoardArrow {
                    commands: SharedString::from(commands),
                    fill: preview_color,
                });
            }
        }

        out
    }

    pub fn status_fragment(&self) -> String {
        if self.last_drag_label.is_empty() {
            "right-drag to draw, left-click to clear".to_string()
        } else {
            format!(
                "{} (saved: {}, moves: {})",
                self.last_drag_label,
                self.shapes.len(),
                self.move_events_while_dragging
            )
        }
    }
}

fn shape_to_commands(shape: UserShape) -> Option<String> {
    match shape {
        UserShape::Arrow { from, to } => arrow_path_commands(from, to, 1.0),
        UserShape::Circle { square } => Some(circle_ring_commands(square)),
    }
}

/// Deterministic set of 20 varied board arrows for tick `tick`, ordered longest-first
/// so shorter arrows render on top (matching M4.1 layering).
pub fn generate_spike_engine_arrows(tick: u64) -> Vec<BoardArrow> {
    // Palette mirroring Nibbler E-loss buckets (best blue, good green, bad amber, terrible red).
    let palette = [
        Color::from_argb_u8(185, 59, 130, 246),
        Color::from_argb_u8(170, 34, 197, 94),
        Color::from_argb_u8(165, 245, 158, 11),
        Color::from_argb_u8(160, 239, 68, 68),
    ];

    let mut specs = Vec::with_capacity(SPIKE_ARROW_COUNT);
    for i in 0..SPIKE_ARROW_COUNT {
        let idx = i as u64;
        let from_sq = ((idx * 7 + tick) % 64) as u8;
        let step = ((idx * 13 + tick * 3 + 9) % 63 + 1) as u8;
        let to_sq = (from_sq + step) % 64;

        let from = SquareCoord {
            col: from_sq % 8,
            row: from_sq / 8,
        };
        let to = SquareCoord {
            col: to_sq % 8,
            row: to_sq / 8,
        };

        let dx = f32::from(to.col) - f32::from(from.col);
        let dy = f32::from(to.row) - f32::from(from.row);
        let dist_sq = dx * dx + dy * dy;
        let width_scale = if i == 0 {
            1.1
        } else if i < 5 {
            0.9
        } else {
            0.72
        };
        let fill = palette[i.min(palette.len() - 1)];
        specs.push((dist_sq, from, to, width_scale, fill));
    }

    // Longest arrows underneath, shortest on top.
    specs.sort_by(|a, b| b.0.total_cmp(&a.0));

    specs
        .into_iter()
        .filter_map(|(_, from, to, scale, fill)| {
            let commands = arrow_path_commands(from, to, scale)?;
            Some(BoardArrow {
                commands: SharedString::from(commands),
                fill,
            })
        })
        .collect()
}

struct Metrics {
    tick: u64,
    last_tick_at: Option<Instant>,
    last_dt_ms: f64,
    last_gen_us: u128,
    max_gen_us: u128,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            tick: 0,
            last_tick_at: None,
            last_dt_ms: 0.0,
            last_gen_us: 0,
            max_gen_us: 0,
        }
    }
}

fn format_hud(metrics: &Metrics, draw: &SpikeDrawState) -> SharedString {
    SharedString::from(format!(
        "M0.3 spike | 10 Hz | {} arrows | tick #{} | dt {:.1} ms | gen {} µs (max {} µs) | {}",
        SPIKE_ARROW_COUNT,
        metrics.tick,
        metrics.last_dt_ms,
        metrics.last_gen_us,
        metrics.max_gen_us,
        draw.status_fragment()
    ))
}

/// Attach the M0.3 spike callbacks and 10 Hz arrow timer to `window`.
///
/// Returns the running `Timer` so the caller keeps it alive for the duration of `window.run()`.
pub fn attach(window: &MainWindow) -> Timer {
    window.set_spike_draw_enabled(true);

    let draw_state = Rc::new(RefCell::new(SpikeDrawState::default()));
    let metrics = Rc::new(RefCell::new(Metrics::default()));

    let sync_user_drawings = {
        let win_weak = window.as_weak();
        let draw_state = Rc::clone(&draw_state);
        let metrics = Rc::clone(&metrics);
        move || {
            if let Some(win) = win_weak.upgrade() {
                let state = draw_state.borrow();
                let arrows = state.to_board_arrows();
                win.set_user_drawings(ModelRc::from(Rc::new(VecModel::from(arrows))));
                win.set_spike_status(format_hud(&metrics.borrow(), &state));
            }
        }
    };

    {
        let draw_state = Rc::clone(&draw_state);
        let sync = sync_user_drawings.clone();
        window.on_board_right_down(move |x, y, _ctrl, _meta, _alt, _shift| {
            if let Some(sq) = SquareCoord::from_normalized(x, y) {
                draw_state.borrow_mut().on_right_down(sq);
                sync();
            }
        });
    }

    {
        let draw_state = Rc::clone(&draw_state);
        let sync = sync_user_drawings.clone();
        window.on_board_pointer_move(move |x, y| {
            if let Some(sq) = SquareCoord::from_normalized(x, y)
                && draw_state.borrow_mut().on_pointer_move(sq)
            {
                sync();
            }
        });
    }

    {
        let draw_state = Rc::clone(&draw_state);
        let sync = sync_user_drawings.clone();
        window.on_board_right_up(move |x, y| {
            let sq = SquareCoord::from_normalized(x, y);
            draw_state.borrow_mut().on_right_up(sq);
            sync();
        });
    }

    {
        let draw_state = Rc::clone(&draw_state);
        let sync = sync_user_drawings.clone();
        window.on_board_right_cancel(move || {
            draw_state.borrow_mut().on_right_cancel();
            sync();
        });
    }

    {
        let draw_state = Rc::clone(&draw_state);
        let sync = sync_user_drawings.clone();
        window.on_board_left_down(move |_x, _y, _plain| {
            draw_state.borrow_mut().on_left_down();
            sync();
        });
    }

    // Populate initial frame immediately.
    let initial_arrows = generate_spike_engine_arrows(0);
    window.set_engine_arrows(ModelRc::from(Rc::new(VecModel::from(initial_arrows))));
    window.set_spike_status(format_hud(&metrics.borrow(), &draw_state.borrow()));

    // 10 Hz timer regenerating all 20 Path arrows every 100 ms.
    let timer = Timer::default();
    let win_weak = window.as_weak();
    let draw_state_timer = Rc::clone(&draw_state);
    let metrics_timer = Rc::clone(&metrics);
    timer.start(TimerMode::Repeated, SPIKE_TICK_INTERVAL, move || {
        let Some(win) = win_weak.upgrade() else {
            return;
        };

        let now = Instant::now();
        let start = Instant::now();
        let next_tick = {
            let mut m = metrics_timer.borrow_mut();
            m.tick += 1;
            if let Some(prev) = m.last_tick_at {
                m.last_dt_ms = prev.elapsed().as_secs_f64() * 1000.0;
            }
            m.last_tick_at = Some(now);
            m.tick
        };

        let arrows = generate_spike_engine_arrows(next_tick);
        win.set_engine_arrows(ModelRc::from(Rc::new(VecModel::from(arrows))));

        let elapsed_us = start.elapsed().as_micros();
        {
            let mut m = metrics_timer.borrow_mut();
            m.last_gen_us = elapsed_us;
            if elapsed_us > m.max_gen_us {
                m.max_gen_us = elapsed_us;
            }
            win.set_spike_status(format_hud(&m, &draw_state_timer.borrow()));
        }
    });

    timer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_coords_map_to_expected_squares() {
        assert_eq!(
            SquareCoord::from_normalized(0.01, 0.01),
            Some(SquareCoord { col: 0, row: 0 })
        );
        assert_eq!(
            SquareCoord::from_normalized(0.99, 0.99),
            Some(SquareCoord { col: 7, row: 7 })
        );
        assert_eq!(SquareCoord::from_normalized(-0.01, 0.5), None);
        assert_eq!(SquareCoord::from_normalized(0.5, 1.0), None);
    }

    #[test]
    fn arrow_geometry_handles_distinct_and_identical_squares() {
        let e2 = SquareCoord { col: 4, row: 6 };
        let e4 = SquareCoord { col: 4, row: 4 };
        assert!(arrow_path_commands(e2, e2, 1.0).is_none());

        let path = arrow_path_commands(e2, e4, 1.0).expect("distinct squares produce arrow path");
        assert!(path.starts_with("M "));
        assert!(path.ends_with(" Z"));

        let ring = circle_ring_commands(e2);
        assert!(ring.contains(" A "));
    }

    #[test]
    fn right_drag_toggles_arrows_circles_and_clears_on_left_click() {
        let mut state = SpikeDrawState::default();
        let e2 = SquareCoord { col: 4, row: 6 };
        let e4 = SquareCoord { col: 4, row: 4 };

        // Right-drag e2 -> e4 adds an arrow and shows preview during move.
        state.on_right_down(e2);
        assert!(state.on_pointer_move(e4));
        assert_eq!(state.to_board_arrows().len(), 1);
        state.on_right_up(Some(e4));
        assert_eq!(state.to_board_arrows().len(), 1);

        // Redrawing the exact same arrow toggles it off.
        state.on_right_down(e2);
        state.on_right_up(Some(e4));
        assert_eq!(state.to_board_arrows().len(), 0);

        // Right-clicking same square draws a circle; left-click clears.
        state.on_right_down(e2);
        state.on_right_up(Some(e2));
        assert_eq!(state.to_board_arrows().len(), 1);
        state.on_left_down();
        assert_eq!(state.to_board_arrows().len(), 0);
    }

    #[test]
    fn spike_generates_20_distinct_engine_arrows_per_tick() {
        let t0 = generate_spike_engine_arrows(0);
        let t1 = generate_spike_engine_arrows(1);
        assert_eq!(t0.len(), SPIKE_ARROW_COUNT);
        assert_eq!(t1.len(), SPIKE_ARROW_COUNT);
        assert_ne!(t0[0].commands, t1[0].commands);
    }
}
