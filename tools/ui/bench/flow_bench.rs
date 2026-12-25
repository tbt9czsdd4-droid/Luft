//! Cost of a step in a big game, Classic and Nibbler.
use super::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use std::time::Instant;
struct P(Rc<MinimalSoftwareWindow>);
impl slint::platform::Platform for P {
    fn create_window_adapter(&self) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> { Ok(self.0.clone()) }
}
fn big_game(plies: usize, every: usize) -> Vec<Action> {
    let main = ["Nf3", "Nf6", "Ng1", "Ng8"];
    let side = [["Nc3", "Nc6", "Nb1"], ["Nc6", "Nc3", "Nb8"], ["Nc3", "Nc6", "Nb1"], ["Nc6", "Nc3", "Nb8"]];
    let mut out = Vec::new();
    for ply in 0..plies {
        if every > 0 && ply % every == 0 && ply + 1 < plies {
            for m in side[ply % 4] { out.push(Action::PlaySanMove(m.into())); }
            for _ in 0..3 { out.push(Action::PrevMove); }
        }
        out.push(Action::PlaySanMove(main[ply % 4].into()));
    }
    out
}
/// The same games as text, with an evaluation after every move of the main line.
fn evaluated(plies: usize, every: usize) -> String {
    let main = ["Nf3", "Nf6", "Ng1", "Ng8"];
    let side = [["Nc3", "Nc6", "Nb1"], ["Nc6", "Nc3", "Nb8"], ["Nc3", "Nc6", "Nb1"], ["Nc6", "Nc3", "Nb8"]];
    let number = |ply: usize| format!("{}{}", ply / 2 + 1, if ply % 2 == 0 { "." } else { "..." });
    let mut out = String::new();
    for ply in 0..plies {
        out += &format!("{} {} {{ [%eval {}] }} ", number(ply), main[ply % 4], (ply % 13) as f32 / 10.0);
        if every > 0 && ply % every == 0 && ply + 1 < plies {
            let s = side[ply % 4];
            out += &format!("({} {} {} {} {} {}) ", number(ply), s[0], number(ply + 1), s[1], number(ply + 2), s[2]);
        }
    }
    out + "*"
}
#[test]
#[ignore = "bench"]
fn flow_bench() {
    let win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    win.set_size(slint::PhysicalSize::new(1400, 900));
    let _ = slint::platform::set_platform(Box::new(P(win.clone())));
    let mut fb = vec![PremultipliedRgbaColor::default(); 1400 * 900];
    let mut draw = || { let t = Instant::now(); win.draw_if_needed(|r| { r.render(&mut fb, 1400); }); t.elapsed().as_secs_f64() * 1e3 };
    for (plies, every, evals) in [(88, 0, false), (240, 2, false), (240, 2, true)] {
        for nibbler in [false, true] {
            let dir = make_temp_test_dir("flow_bench");
            let config = ConfigStore::load_from_path(dir.join("config.toml"));
            let roots = AssetRoots::discover(config.path());
            let mut w = Vec::new();
            let pieces = load_configured_pieces(&roots, DEFAULT_PIECE_SET, &mut w).expect("pieces");
            let mut ctrl = UiController::with_startup_assets(pieces, config, roots.clone(), resolve_board_theme(&roots, "brown").0);
            let window = MainWindow::new().expect("window");
            window.set_nibbler_layout(nibbler);
            window.show().expect("show");
            if evals { ctrl.state.apply(Action::ApplySmartPaste(evaluated(plies, every))); ctrl.state.apply(Action::LastMove); } else { for a in big_game(plies, every) { ctrl.state.apply(a); } }
            let t = Instant::now();
            ctrl.sync_all(&window);
            slint::platform::update_timers_and_animations();
            let first = t.elapsed().as_secs_f64() * 1e3 + draw();
            let mut times = Vec::new();
            for i in 0..60 {
                let t = Instant::now();
                ctrl.dispatch(&window, if i % 2 == 0 { Action::PrevMove } else { Action::NextMove });
                slint::platform::update_timers_and_animations();
                times.push(t.elapsed().as_secs_f64() * 1e3 + draw());
            }
            times.sort_by(f64::total_cmp);
            let t = Instant::now();
            ctrl.dispatch(&window, Action::SetComment("x".into()));
            slint::platform::update_timers_and_animations();
            let edit = t.elapsed().as_secs_f64() * 1e3 + draw();
            println!("graph={} moves={:4} nibbler={nibbler} first={first:6.1} ms  step median={:5.2} ms  worst={:5.2} ms  edit={edit:5.1} ms", window.get_eval_graph().visible, ctrl.state.tree().len() - 1, times[30], times[59]);
            window.hide().expect("hide");
        }
    }
}
