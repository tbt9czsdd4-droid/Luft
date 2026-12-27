//! Headless UI tests, grouped by feature, and the fakes they share.

mod animations;
mod annotations;
mod assets;
mod board_editor;
mod engine;
mod engine_setup;
mod game_analysis;
mod games;
mod perf;
mod preferences;
mod retry;
mod search_focus;
mod shortcuts;
mod vision;
mod windows;

use super::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luft::{
    Action, AnimationTick, ArrowStyle, DEFAULT_PIECE_SET, EngineKindOverride, Key, KeyChord,
    MAX_VISIBLE_LOG_ROWS, MoveAnimation, MoveRowKind, OpeningNamePosition, PathPickTarget,
    PreferenceUpdate, ScorePov, SearchFocusBannerKind, UciOptionValue, VisionImageSource,
    project_move_list, square_to_grid,
};
use luft_core::{CastlingMode, Color, EngineKind};
use luft_engine::{UciOptionKind, WakePriority};
use luft_vision::{BoardRect, PostprocessOptions, RecognitionResult};
use slint::platform::Key as SlintKey;
use slint::{Keys, Model};

use crate::ui::MenuBarRow;

use crate::controller::{
    BANNER_DURATION, BOARD_SWATCH_MAX_PX, build_board_squares, downsample_texture_swatch,
    key_chord_to_slint_keys, load_piece_images, slint_text_to_key,
};
use crate::wiring::{
    wire_board_editor_callbacks, wire_engine_log_callbacks, wire_preferences_callbacks,
};
use luft::ArrowClass;
use std::path::PathBuf;

/// Every row of the menu bar as `window` shows it, with the title of its menu or submenu.
fn menu_rows(window: &MainWindow) -> Vec<(String, MenuBarRow)> {
    let mut rows = Vec::new();
    for menu in window.get_menu_bar().iter() {
        for group in menu.groups.iter() {
            rows.extend(group.rows.iter().map(|row| (menu.title.to_string(), row)));
            for submenu in group.submenus.iter() {
                let title = submenu.title.to_string();
                rows.extend(submenu.rows.iter().map(|row| (title.clone(), row)));
            }
        }
    }
    rows
}

fn menu_row(window: &MainWindow, id: &str) -> MenuBarRow {
    let mut rows = menu_rows(window).into_iter().map(|(_, row)| row);
    let row = rows.find(|row| row.id == id);
    row.unwrap_or_else(|| panic!("no menu entry {id}"))
}

/// Titles with a check mark in the menu or submenu `title`.
fn checked_titles(window: &MainWindow, title: &str) -> Vec<String> {
    let rows = menu_rows(window).into_iter();
    rows.filter(|(menu, row)| menu == title && row.checked)
        .map(|(_, row)| row.title.to_string())
        .collect()
}

fn locate_piece_set_dir(id: &str) -> Option<PathBuf> {
    let dir = luft::locate_bundled_assets()?.join("pieces").join(id);
    dir.is_dir().then_some(dir)
}

struct HeadlessPlatform {
    window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
}

impl slint::platform::Platform for HeadlessPlatform {
    fn create_window_adapter(
        &self,
    ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(Rc::clone(&self.window) as Rc<dyn slint::platform::WindowAdapter>)
    }
}

#[derive(Default)]
struct RecordingClipboard {
    writes: Rc<RefCell<Vec<String>>>,
    next_read: Rc<RefCell<Option<String>>>,
    read_count: Rc<RefCell<usize>>,
    next_image: Rc<RefCell<Option<RgbaImage>>>,
    image_read_count: Rc<RefCell<usize>>,
    next_files: Rc<RefCell<Vec<PathBuf>>>,
}

impl ClipboardSink for RecordingClipboard {
    fn set_text(&mut self, text: &str) -> Result<()> {
        self.writes.borrow_mut().push(text.to_string());
        *self.next_read.borrow_mut() = Some(text.to_string());
        *self.next_image.borrow_mut() = None;
        self.next_files.borrow_mut().clear();
        Ok(())
    }

    fn get_text(&mut self) -> Result<Option<String>> {
        *self.read_count.borrow_mut() += 1;
        Ok(self.next_read.borrow().clone())
    }

    fn get_image(&mut self) -> Result<Option<RgbaImage>> {
        *self.image_read_count.borrow_mut() += 1;
        Ok(self.next_image.borrow().clone())
    }

    fn get_files(&mut self) -> Result<Vec<PathBuf>> {
        Ok(self.next_files.borrow().clone())
    }
}

struct RecordingVision {
    next_id: u64,
    requests: Rc<RefCell<Vec<(u64, VisionRequest)>>>,
    events: Rc<RefCell<Vec<VisionEvent>>>,
    cancel_count: Rc<RefCell<usize>>,
}

impl RecordingVision {
    fn new(
        requests: Rc<RefCell<Vec<(u64, VisionRequest)>>>,
        events: Rc<RefCell<Vec<VisionEvent>>>,
        cancel_count: Rc<RefCell<usize>>,
    ) -> Self {
        Self {
            next_id: 1,
            requests,
            events,
            cancel_count,
        }
    }
}

impl VisionSink for RecordingVision {
    fn submit(&mut self, request: VisionRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.requests.borrow_mut().push((id, request));
        id
    }

    fn cancel(&mut self) {
        *self.cancel_count.borrow_mut() += 1;
    }

    fn drain_events(&mut self) -> Vec<VisionEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

/// Default finder in tests: never searches the real computer.
pub(crate) struct NoEngineFinder;

impl EngineFinderSink for NoEngineFinder {
    fn start(&mut self, _find_engines: bool) -> bool {
        false
    }

    fn drain(&mut self) -> Vec<EngineSearchResult> {
        Vec::new()
    }
}

struct RecordingFileIo {
    requests: Rc<RefCell<Vec<FileIoRequest>>>,
    events: Rc<RefCell<Vec<FileIoEvent>>>,
}

impl FileIoSink for RecordingFileIo {
    fn submit(&mut self, request: FileIoRequest) {
        self.requests.borrow_mut().push(request);
    }

    fn drain_events(&mut self) -> Vec<FileIoEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

struct RecordingLinkImport {
    next_id: u64,
    requests: Rc<RefCell<Vec<(u64, ChessLink)>>>,
    pictures: Rc<RefCell<Vec<(u64, PictureLink)>>>,
    events: Rc<RefCell<Vec<LinkImportEvent>>>,
}

impl RecordingLinkImport {
    fn new(
        requests: Rc<RefCell<Vec<(u64, ChessLink)>>>,
        events: Rc<RefCell<Vec<LinkImportEvent>>>,
    ) -> Self {
        Self {
            next_id: 1,
            requests,
            pictures: Rc::default(),
            events,
        }
    }
}

impl LinkImportSink for RecordingLinkImport {
    fn submit(&mut self, link: ChessLink) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.requests.borrow_mut().push((id, link));
        id
    }

    fn submit_picture(&mut self, picture: PictureLink) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pictures.borrow_mut().push((id, picture));
        id
    }

    fn drain_events(&mut self) -> Vec<LinkImportEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

#[derive(Clone, Default)]
struct RecordingLink(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl RecordingLink {
    fn take(&self) -> Vec<String> {
        self.0
            .lock()
            .map(|mut sent| std::mem::take(&mut *sent))
            .unwrap_or_default()
    }
}

impl luft::EngineLink for RecordingLink {
    fn send_line(&self, line: String) -> std::result::Result<(), luft_engine::EngineError> {
        self.0
            .lock()
            .map_err(|_| luft_engine::EngineError::WorkerGone)?
            .push(line);
        Ok(())
    }
}

/// A main window with an engine profile (`MultiPV` 1) whose engine is played by the test.
struct EngineRig {
    window: MainWindow,
    controller: Rc<RefCell<UiController>>,
    link: RecordingLink,
    launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<luft_engine::EngineEvent>>>>,
    config_dir: PathBuf,
}

impl EngineRig {
    fn new(name: &str) -> Self {
        init_headless_slint_platform();
        let config_dir = make_temp_test_dir(name);
        let mut config = ConfigStore::load_from_path(config_dir.join("config.toml"));
        config
            .upsert_engine_profile(EngineProfile {
                id: "eng".to_owned(),
                name: "Engine".to_owned(),
                path: PathBuf::from("/fake/engine"),
                uci_options: BTreeMap::from([("MultiPV".to_owned(), luft::UciOptionValue::Int(1))]),
                ..EngineProfile::default()
            })
            .expect("add engine");
        config
            .update(|c| c.active_engine = Some("eng".to_owned()))
            .expect("set active");
        let link = RecordingLink::default();
        let launched = Rc::new(RefCell::new(Vec::new()));
        let (link_for_factory, launched_for_factory) = (link.clone(), Rc::clone(&launched));
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                config,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        Self {
            window,
            controller,
            link,
            launched,
            config_dir,
        }
    }

    fn dispatch(&self, action: Action) {
        self.controller.borrow_mut().dispatch(&self.window, action);
    }

    fn answer(&self, uci: &str) {
        self.dispatch(Action::AnswerRetry(uci.to_owned()));
    }

    /// Passes an event of the engine launched last to the UI.
    fn event(&self, event: luft_engine::EngineEvent) {
        let tx = self.launched.borrow().last().expect("engine").clone();
        tx.send(event).expect("send");
        self.controller.borrow_mut().poll_engine(&self.window);
    }

    fn output(&self, line: &str) {
        self.event(luft_engine::EngineEvent::Line(luft_engine::parse_line(
            line,
        )));
    }

    fn ready(&self, kind: EngineKind) {
        let option =
            luft_engine::parse_line("option name MultiPV type spin default 1 min 1 max 256");
        let luft_engine::EngineLine::Option(option) = option else {
            panic!("not an option: {option:?}");
        };
        self.event(luft_engine::EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Engine".to_owned()),
                author: None,
                kind,
                options: vec![option],
                show_hidden: kind == EngineKind::Mcts,
                skipped_options: Vec::new(),
            },
        });
    }

    fn feedback(&self) -> String {
        self.window.get_retry_card().feedback.to_string()
    }
}

impl Drop for EngineRig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.config_dir);
    }
}

fn generate_thousand_game_pgn(count: usize) -> String {
    // Realistic ~40-move (80-ply) annotated game with [%eval], [%clk], and a variation.
    const SAMPLE_MOVES: &str = "\
1. e4 { [%eval 0.25] [%clk 0:10:00] } 1... c5 { [%eval 0.32] [%clk 0:09:58] } \
2. Nf3 { [%eval 0.28] [%clk 0:09:55] } 2... d6 { [%eval 0.35] [%clk 0:09:53] } \
3. d4 { [%eval 0.30] [%clk 0:09:50] } 3... cxd4 { [%eval 0.31] [%clk 0:09:49] } \
4. Nxd4 { [%eval 0.30] [%clk 0:09:47] } 4... Nf6 { [%eval 0.32] [%clk 0:09:45] } \
5. Nc3 { [%eval 0.30] [%clk 0:09:42] } 5... a6 { [%eval 0.35] [%clk 0:09:40] } \
(5... Nc6 6. Bg5 e6 7. Qd2 a6 8. O-O-O) \
6. Be3 { [%eval 0.28] [%clk 0:09:35] } 6... e5 { [%eval 0.30] [%clk 0:09:33] } \
7. Nb3 { [%eval 0.25] [%clk 0:09:30] } 7... Be6 { [%eval 0.27] [%clk 0:09:28] } \
8. f3 { [%eval 0.24] [%clk 0:09:25] } 8... Be7 { [%eval 0.26] [%clk 0:09:22] } \
9. Qd2 { [%eval 0.22] [%clk 0:09:18] } 9... O-O { [%eval 0.25] [%clk 0:09:15] } \
10. O-O-O { [%eval 0.20] [%clk 0:09:10] } 10... Nbd7 { [%eval 0.23] [%clk 0:09:05] } \
11. g4 { [%eval 0.30] [%clk 0:09:00] } 11... b5 { [%eval 0.28] [%clk 0:08:55] } \
12. g5 { [%eval 0.35] [%clk 0:08:50] } 12... b4 { [%eval 0.32] [%clk 0:08:45] } \
13. Ne2 { [%eval 0.25] [%clk 0:08:40] } 13... Ne8 { [%eval 0.22] [%clk 0:08:35] } \
14. f4 { [%eval 0.20] [%clk 0:08:30] } 14... a5 { [%eval 0.18] [%clk 0:08:25] } \
15. f5 { [%eval 0.22] [%clk 0:08:20] } 15... a4 { [%eval 0.15] [%clk 0:08:15] } \
16. Nbd4 { [%eval 0.10] [%clk 0:08:10] } 16... exd4 { [%eval 0.12] [%clk 0:08:05] } \
17. Nxd4 { [%eval 0.08] [%clk 0:08:00] } 17... Bxa2 { [%eval 0.25] [%clk 0:07:55] } \
18. Nc6 { [%eval 0.40] [%clk 0:07:50] } 18... Qc7 { [%eval 0.45] [%clk 0:07:45] } \
19. Nxe7+ { [%eval 0.50] [%clk 0:07:40] } 19... Kh8 { [%eval 0.48] [%clk 0:07:35] } \
20. g6 { [%eval 0.65] [%clk 0:07:30] } 20... Nef6 { [%eval 0.70] [%clk 0:07:25] } \
21. gxh7 { [%eval 0.75] [%clk 0:07:20] } 21... Rfe8 { [%eval 0.80] [%clk 0:07:15] } \
22. Nd5 { [%eval 0.85] [%clk 0:07:10] } 22... Bxd5 { [%eval 0.90] [%clk 0:07:05] } \
23. exd5 { [%eval 0.88] [%clk 0:07:00] } 23... a3 { [%eval 0.95] [%clk 0:06:55] } \
24. Kb1 { [%eval 1.00] [%clk 0:06:50] } 24... axb2 { [%eval 1.05] [%clk 0:06:45] } \
25. Kxb2 { [%eval 1.10] [%clk 0:06:40] } 25... Qa5 { [%eval 1.15] [%clk 0:06:35] } \
26. Bc4 { [%eval 1.20] [%clk 0:06:30] } 26... Qa3+ { [%eval 1.25] [%clk 0:06:25] } \
27. Kb1 { [%eval 1.30] [%clk 0:06:20] } 27... Qa1# 0-1";

    let mut out = String::with_capacity(count * (SAMPLE_MOVES.len() + 180));
    for i in 1..=count {
        if i > 1 {
            out.push_str("\n\n");
        }
        use std::fmt::Write as _;
        let _ = write!(
            out,
            "[Event \"Rated Blitz game #{i}\"]\n\
                 [Site \"https://lichess.org/game{i:04}\"]\n\
                 [Date \"2026.12.17\"]\n\
                 [White \"PlayerW{i}\"]\n\
                 [Black \"PlayerB{i}\"]\n\
                 [Result \"0-1\"]\n\
                 [Opening \"Sicilian Defense: Najdorf Variation\"]\n\n\
                 {SAMPLE_MOVES}"
        );
    }
    out
}

fn init_headless_slint_platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct MultiWindowPlatform;
    impl slint::platform::Platform for MultiWindowPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));
}

fn make_temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "luft_{prefix}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}
