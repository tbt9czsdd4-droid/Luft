//! Cost of an engine update with new lines, Classic and Nibbler.
use super::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use std::time::Instant;
struct P(Rc<MinimalSoftwareWindow>);
impl slint::platform::Platform for P {
    fn create_window_adapter(&self) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> { Ok(self.0.clone()) }
}
#[test]
#[ignore = "bench"]
fn lines_bench() {
    let win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    win.set_size(slint::PhysicalSize::new(1400, 1000));
    let _ = slint::platform::set_platform(Box::new(P(win.clone())));
    let mut fb = vec![PremultipliedRgbaColor::default(); 1400 * 1000];
    let firsts = ["a2a3", "a2a4", "b2b3", "d2d3", "e2e3", "f2f3", "g2g3", "h2h3", "h2h4", "g2g4", "b2b4", "f2f4"];
    for (count, game) in [(3, false), (12, false), (3, true), (12, true)] {
        for nibbler in [false, true] {
            let rig = EngineRig::new("lines_bench");
            rig.window.show().expect("show");
            rig.window.set_nibbler_layout(nibbler);
            slint::platform::update_timers_and_animations();
            if game { rig.dispatch(Action::ApplySmartPaste(super::windows::bench_game())); rig.dispatch(Action::FirstMove); }
            rig.dispatch(Action::ToggleAnalysis);
            rig.ready(EngineKind::AlphaBeta);
            let mut times = Vec::new();
            for i in 0..80 {
                let rest = [" g8f6 b1c3 f6g8 c3b1", " b8c6 b1c3 c6b8 c3b1"][i % 2].repeat(8);
                for (n, first) in (1..=count).zip(firsts) { rig.output(&format!("info depth {} multipv {n} score cp {} pv {first}{rest}", i + 5, i % 7)); }
                let t = Instant::now();
                rig.controller.borrow_mut().sync_analysis_view(&rig.window);
                slint::platform::update_timers_and_animations();
                win.draw_if_needed(|r| { r.render(&mut fb, 1400); });
                times.push(t.elapsed().as_secs_f64() * 1e3);
            }
            times.drain(..20);
            times.sort_by(f64::total_cmp);
            println!("game={game} lines={count:2} nibbler={nibbler} rows={} moves={} median={:5.2} ms worst={:5.2} ms", rig.window.get_engine_line_rows(), rig.controller.borrow().pv_move_limit, times[30], times[59]);
            rig.window.hide().expect("hide");
            rig.controller.borrow_mut().stop_all_timers();
        }
    }
}
