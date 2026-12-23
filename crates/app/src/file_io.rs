//! Non-blocking PGN file dialogs (`rfd`) and disk I/O worker thread.
//!
//! All native file dialogs and filesystem reads/writes run on a dedicated
//! background thread communicating over `std::sync::mpsc` channels so the Slint
//! UI thread never blocks.

use std::collections::VecDeque;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use anyhow::{Context, Result};
use luft_core::{GameTree, ParsedGames, SkippedGames, parse_pgn_bytes};

use crate::atomic_write::write_atomically;
use crate::pgn_store::SaveToken;

/// Target field for an off-UI-thread native file or folder picker in Preferences -> Engines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathPickTarget {
    EngineBinary { profile_id: String },
    EngineWeightsFile { profile_id: String },
    EngineSyzygyPath { profile_id: String },
}

/// Work request dispatched from the UI thread to [`FileIoWorker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileIoRequest {
    /// Open an OS file chooser dialog, read the chosen PGN file, and parse all games.
    OpenPgnDialog { initial_dir: Option<PathBuf> },
    /// Read the PGN file at `path` and parse all games, without showing a dialog.
    ReadPgnFile { path: PathBuf },
    /// Open an OS file chooser dialog to pick a PNG/JPEG/WebP image for board recognition.
    OpenImageDialog { initial_dir: Option<PathBuf> },
    /// Open an OS Save As dialog and write serialized PGN `contents` to the chosen path.
    SavePgnDialog {
        initial_dir: Option<PathBuf>,
        suggested_name: String,
        /// File that must not be chosen, as it holds games that are missing in `contents`.
        partly_read_file: Option<PathBuf>,
        contents: String,
        token: SaveToken,
    },
    /// Write serialized PGN `contents` directly to `path` without showing a dialog.
    WritePgnFile {
        path: PathBuf,
        contents: String,
        token: SaveToken,
    },
    /// Open an OS file or folder chooser dialog for an engine setting (binary, weights, Syzygy).
    PickPath {
        target: PathPickTarget,
        title: String,
        initial_dir: Option<PathBuf>,
        pick_directory: bool,
    },
}

impl FileIoRequest {
    const fn is_dialog(&self) -> bool {
        matches!(
            self,
            Self::OpenPgnDialog { .. }
                | Self::OpenImageDialog { .. }
                | Self::SavePgnDialog { .. }
                | Self::PickPath { .. }
        )
    }

    const fn is_save(&self) -> bool {
        matches!(self, Self::SavePgnDialog { .. } | Self::WritePgnFile { .. })
    }
}

/// Result emitted back to the UI thread when a [`FileIoRequest`] completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileIoEvent {
    /// A single- or multi-game PGN file was read and at least one of its games parsed.
    Opened {
        path: PathBuf,
        games: Vec<GameTree>,
        skipped: Option<SkippedGames>,
    },
    /// An image file (PNG/JPEG/WebP) was selected for offline board recognition.
    ImagePathPicked { path: PathBuf },
    /// The PGN store captured as `token` was written to `path`.
    Saved { path: PathBuf, token: SaveToken },
    /// A file or folder path was chosen for an engine profile field.
    PathPicked {
        target: PathPickTarget,
        path: PathBuf,
    },
    /// The user dismissed the native file dialog without selecting a path.
    Cancelled,
    /// A filesystem or PGN parsing error occurred.
    Failed(String),
}

struct WorkerReply {
    from_dialog: bool,
    from_save: bool,
    event: FileIoEvent,
}

/// Lazily spawned single-thread worker for native `rfd` dialogs and PGN disk I/O.
pub struct FileIoWorker {
    tx: Option<Sender<FileIoRequest>>,
    rx: Option<Receiver<WorkerReply>>,
    pending_events: VecDeque<FileIoEvent>,
    dialog_in_flight: bool,
    in_flight: usize,
    saves_in_flight: usize,
}

impl Default for FileIoWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl FileIoWorker {
    /// Create a new worker handle without spawning a thread until the first request arrives.
    pub const fn new() -> Self {
        Self {
            tx: None,
            rx: None,
            pending_events: VecDeque::new(),
            dialog_in_flight: false,
            in_flight: 0,
            saves_in_flight: 0,
        }
    }

    /// True if a native Open/Save dialog is currently open on the worker thread.
    pub const fn is_dialog_in_flight(&self) -> bool {
        self.dialog_in_flight
    }

    /// True while at least one request is in flight on the worker thread or an undrained event
    /// is queued locally.
    pub fn has_pending_work(&self) -> bool {
        self.in_flight > 0 || !self.pending_events.is_empty()
    }

    /// True while a PGN save (including its Save As dialog) has not reported its result yet.
    pub const fn save_in_flight(&self) -> bool {
        self.saves_in_flight > 0
    }

    /// Submit a non-blocking file dialog or disk I/O request.
    ///
    /// Duplicate Open/Save dialog requests while a dialog is already open are ignored
    /// to avoid stacking native OS file dialogs.
    pub fn submit(&mut self, request: FileIoRequest) {
        let is_dialog = request.is_dialog();
        let is_save = request.is_save();
        if is_dialog && self.dialog_in_flight {
            return;
        }

        if self.tx.is_none()
            && let Err(err) = self.spawn_worker()
        {
            self.pending_events
                .push_back(FileIoEvent::Failed(format!("{err:#}")));
            return;
        }

        if let Some(tx) = &self.tx {
            if is_dialog {
                self.dialog_in_flight = true;
            }
            if tx.send(request).is_err() {
                if is_dialog {
                    self.dialog_in_flight = false;
                }
                self.in_flight = 0;
                self.saves_in_flight = 0;
                self.tx = None;
                self.rx = None;
                self.pending_events.push_back(FileIoEvent::Failed(
                    "File I/O worker thread stopped unexpectedly".to_string(),
                ));
            } else {
                self.in_flight += 1;
                self.saves_in_flight += usize::from(is_save);
            }
        }
    }

    /// Drain all completed [`FileIoEvent`]s without blocking the UI thread.
    pub fn drain_events(&mut self) -> Vec<FileIoEvent> {
        let mut events: Vec<FileIoEvent> = self.pending_events.drain(..).collect();

        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(reply) => {
                        if reply.from_dialog {
                            self.dialog_in_flight = false;
                        }
                        self.in_flight = self.in_flight.saturating_sub(1);
                        self.saves_in_flight = self
                            .saves_in_flight
                            .saturating_sub(usize::from(reply.from_save));
                        events.push(reply.event);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        if disconnected {
            self.dialog_in_flight = false;
            self.in_flight = 0;
            self.saves_in_flight = 0;
            self.tx = None;
            self.rx = None;
        }

        events
    }

    fn spawn_worker(&mut self) -> Result<()> {
        let (req_tx, req_rx) = mpsc::channel::<FileIoRequest>();
        let (ev_tx, ev_rx) = mpsc::channel::<WorkerReply>();

        thread::Builder::new()
            .name("luft-file-io".to_string())
            .spawn(move || worker_loop(req_rx, ev_tx))
            .context("failed to spawn file I/O worker thread")?;

        self.tx = Some(req_tx);
        self.rx = Some(ev_rx);
        Ok(())
    }
}

fn worker_loop(req_rx: Receiver<FileIoRequest>, ev_tx: Sender<WorkerReply>) {
    while let Ok(request) = req_rx.recv() {
        let from_dialog = request.is_dialog();
        let from_save = request.is_save();
        let event = execute_request(request);
        let reply = WorkerReply {
            from_dialog,
            from_save,
            event,
        };
        if ev_tx.send(reply).is_err() {
            break;
        }
    }
}

fn execute_request(request: FileIoRequest) -> FileIoEvent {
    match request {
        FileIoRequest::OpenPgnDialog { initial_dir } => {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Open PGN")
                .add_filter("PGN Files", &["pgn", "PGN"])
                .add_filter("All Files", &["*"]);
            if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.pick_file() else {
                return FileIoEvent::Cancelled;
            };
            open_pgn_file(path)
        }
        FileIoRequest::ReadPgnFile { path } => open_pgn_file(path),
        FileIoRequest::OpenImageDialog { initial_dir } => {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Import Position from Image")
                .add_filter(
                    "Images (PNG, JPEG, WebP)",
                    &["png", "PNG", "jpg", "JPG", "jpeg", "JPEG", "webp", "WEBP"],
                )
                .add_filter("All Files", &["*"]);
            if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            match dialog.pick_file() {
                Some(path) => FileIoEvent::ImagePathPicked { path },
                None => FileIoEvent::Cancelled,
            }
        }
        FileIoRequest::SavePgnDialog {
            initial_dir,
            suggested_name,
            partly_read_file,
            contents,
            token,
        } => {
            let title = if partly_read_file.is_some() {
                "Save Readable Games as New File"
            } else {
                "Save PGN"
            };
            let mut dialog = rfd::FileDialog::new()
                .set_title(title)
                .add_filter("PGN Files", &["pgn"])
                .add_filter("All Files", &["*"])
                .set_file_name(&suggested_name);
            if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else {
                return FileIoEvent::Cancelled;
            };
            save_to_chosen_file(path, partly_read_file.as_deref(), &contents, token)
        }
        FileIoRequest::WritePgnFile {
            path,
            contents,
            token,
        } => save_pgn_file(path, &contents, token),
        FileIoRequest::PickPath {
            target,
            title,
            initial_dir,
            pick_directory,
        } => {
            let mut dialog = rfd::FileDialog::new().set_title(&title);
            if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let picked = if pick_directory {
                dialog.pick_folder()
            } else {
                dialog.pick_file()
            };
            match picked {
                Some(path) => FileIoEvent::PathPicked { target, path },
                None => FileIoEvent::Cancelled,
            }
        }
    }
}

fn open_pgn_file(path: PathBuf) -> FileIoEvent {
    match read_and_parse_pgn_file(&path) {
        Ok(ParsedGames { games, skipped }) => FileIoEvent::Opened {
            path,
            games,
            skipped,
        },
        Err(err) => FileIoEvent::Failed(format!("{err:#}")),
    }
}

fn save_pgn_file(path: PathBuf, contents: &str, token: SaveToken) -> FileIoEvent {
    match write_pgn_file(&path, contents) {
        Ok(()) => FileIoEvent::Saved { path, token },
        Err(err) => FileIoEvent::Failed(format!("{err:#}")),
    }
}

/// Save to the file chosen in the Save As dialog, unless it is `partly_read_file`.
fn save_to_chosen_file(
    path: PathBuf,
    partly_read_file: Option<&Path>,
    contents: &str,
    token: SaveToken,
) -> FileIoEvent {
    if partly_read_file.is_some_and(|original| is_same_file(original, &path)) {
        return FileIoEvent::Failed(format!(
            "`{}` also contains games that could not be read, and saving would delete them — \
             choose another file name",
            path.display()
        ));
    }
    save_pgn_file(path, contents, token)
}

/// True if both paths name the same file, also through links or with another spelling.
fn is_same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Format a filesystem [`std::io::Error`] into a concise, user-friendly phrase.
#[must_use]
pub fn describe_io_error(err: &std::io::Error) -> String {
    match err.kind() {
        ErrorKind::NotFound => "file or folder not found".to_owned(),
        ErrorKind::PermissionDenied => "permission denied".to_owned(),
        ErrorKind::IsADirectory => "path is a folder, not a file".to_owned(),
        ErrorKind::ReadOnlyFilesystem => "drive or folder is read-only".to_owned(),
        ErrorKind::StorageFull => "disk is full".to_owned(),
        ErrorKind::InvalidInput => "invalid path".to_owned(),
        _ => err.to_string(),
    }
}

/// Read raw PGN bytes from `path` (supporting UTF-8 and ISO-8859-1 fallback) and parse the
/// readable games.
pub fn read_and_parse_pgn_file(path: &Path) -> Result<ParsedGames> {
    let bytes = fs::read(path).map_err(|err| {
        anyhow::anyhow!(
            "failed to read `{}`: {}",
            path.display(),
            describe_io_error(&err)
        )
    })?;
    parse_pgn_bytes(&bytes).with_context(|| format!("failed to parse PGN `{}`", path.display()))
}

/// Write `contents` to `path` so that a failed write cannot damage an existing PGN file.
///
/// Follows symbolic links and keeps the file's permissions.
pub fn write_pgn_file(path: &Path, contents: &str) -> Result<()> {
    write_atomically(path, contents).map_err(|err| {
        anyhow::anyhow!(
            "failed to save `{}` ({}) — try Save PGN As…",
            path.display(),
            describe_io_error(&err)
        )
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use luft_core::serialize_pgn_games;

    use super::*;

    fn unique_temp_path(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("luft_m24_test_{}_{seq}_{name}", std::process::id()))
    }

    #[test]
    fn read_and_write_pgn_file_round_trip_multi_game_fixtures_and_report_errors() {
        let fixture_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_study.pgn");
        let loaded = read_and_parse_pgn_file(&fixture_path).expect("fixture must parse");
        assert_eq!((loaded.games.len(), &loaded.skipped), (2, &None));

        let serialized = serialize_pgn_games(&loaded.games);
        let out_path = unique_temp_path("roundtrip.pgn");
        write_pgn_file(&out_path, &serialized).expect("write_pgn_file must succeed");

        let reloaded = read_and_parse_pgn_file(&out_path).expect("saved PGN must re-parse");
        assert_eq!(reloaded, loaded);

        // Clean up temp file.
        let _ = fs::remove_file(&out_path);

        // Missing file produces a clear error naming the path.
        let missing = unique_temp_path("does_not_exist.pgn");
        let err = read_and_parse_pgn_file(&missing).expect_err("missing file must fail");
        let msg = format!("{err:#}");
        assert!(msg.contains("failed to read"), "unexpected error: {msg}");

        // Invalid PGN file produces a clear parse error.
        let bad_path = unique_temp_path("corrupt.pgn");
        write_pgn_file(&bad_path, "1. e4 e5 2. Kxe8").expect("write corrupt test file");
        let err = read_and_parse_pgn_file(&bad_path).expect_err("illegal move must fail");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("failed to parse PGN") && msg.contains("illegal move"),
            "unexpected error: {msg}"
        );
        let _ = fs::remove_file(&bad_path);
    }

    #[test]
    fn a_partly_read_file_opens_and_cannot_be_chosen_for_saving() {
        let dir = unique_temp_path("partly_read");
        fs::create_dir_all(&dir).expect("create folder");
        let original = dir.join("club.pgn");
        let contents = "[White \"A\"]\n\n1. Ke3 *\n\n[White \"B\"]\n\n1. d4 *\n";
        fs::write(&original, contents).expect("write original");

        let FileIoEvent::Opened { games, skipped, .. } = open_pgn_file(original.clone()) else {
            panic!("a file with one readable game must open");
        };
        assert_eq!(games.len(), 1);
        assert_eq!(skipped.map(|skipped| skipped.count), Some(1));

        let token = SaveToken {
            store_id: 1,
            revision: 1,
        };
        let save = |path: &Path| {
            save_to_chosen_file(path.to_path_buf(), Some(&original), "1. d4 *\n", token)
        };
        // Another spelling of the same path must not get around it.
        for same_file in [original.clone(), dir.join(".").join("club.pgn")] {
            let FileIoEvent::Failed(message) = save(&same_file) else {
                panic!("saving over the original must fail");
            };
            assert!(message.contains("choose another file name"), "{message}");
        }
        assert_eq!(fs::read_to_string(&original).expect("read"), contents);

        let copy = dir.join("club_readable.pgn");
        assert_eq!(
            save(&copy),
            FileIoEvent::Saved {
                path: copy.clone(),
                token
            }
        );
        assert_eq!(fs::read_to_string(&copy).expect("read copy"), "1. d4 *\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_writes_pgn_file_off_ui_thread_and_reports_saved_event() {
        let mut worker = FileIoWorker::new();
        assert!(!worker.has_pending_work() && !worker.save_in_flight());
        let out_path = unique_temp_path("worker_write.pgn");
        let contents = "1. e4 e5 2. Nf3 Nc6 *\n".to_string();
        let token = SaveToken {
            store_id: 3,
            revision: 7,
        };

        worker.submit(FileIoRequest::WritePgnFile {
            path: out_path.clone(),
            contents: contents.clone(),
            token,
        });
        assert!(!worker.is_dialog_in_flight());
        assert!(worker.has_pending_work() && worker.save_in_flight());

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut received = Vec::new();
        while Instant::now() < deadline && received.is_empty() {
            received.extend(worker.drain_events());
            if received.is_empty() {
                thread::sleep(Duration::from_millis(10));
            }
        }

        assert!(!worker.has_pending_work() && !worker.save_in_flight());
        assert_eq!(
            received,
            vec![FileIoEvent::Saved {
                path: out_path.clone(),
                token,
            }]
        );
        let on_disk = fs::read_to_string(&out_path).expect("saved file must exist");
        assert_eq!(on_disk, contents);
        let _ = fs::remove_file(&out_path);
    }

    #[cfg(unix)]
    #[test]
    fn saving_a_linked_pgn_file_changes_the_file_it_points_to() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = unique_temp_path("linked");
        fs::create_dir_all(dir.join("cloud")).expect("create folder");
        let original = dir.join("cloud/games.pgn");
        let link = dir.join("games.pgn");
        fs::write(&original, "1. e4 *\n").expect("write original");
        fs::set_permissions(&original, fs::Permissions::from_mode(0o640)).expect("set mode");
        symlink("cloud/games.pgn", &link).expect("link game");

        write_pgn_file(&link, "1. d4 *\n").expect("save through the link");
        assert_eq!(
            fs::read_to_string(&original).expect("read original"),
            "1. d4 *\n"
        );
        let mode = fs::metadata(&original).expect("metadata").permissions();
        assert_eq!(mode.mode() & 0o777, 0o640);
        assert!(link.is_symlink());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_pgn_file_error_hides_internal_temp_filename_and_uses_friendly_io_messages() {
        let missing_dir = unique_temp_path("no_such_parent").join("game.pgn");
        let err = write_pgn_file(&missing_dir, "1. e4 *\n").expect_err("missing dir must fail");
        let msg = format!("{err:#}");
        assert!(
            !msg.contains("luft-tmp"),
            "user error must not leak internal temp path: {msg}"
        );
        assert!(
            msg.contains("file or folder not found") && msg.contains("Save PGN As"),
            "unexpected write error: {msg}"
        );
        assert_eq!(
            describe_io_error(&std::io::Error::from(ErrorKind::PermissionDenied)),
            "permission denied"
        );
    }
}
