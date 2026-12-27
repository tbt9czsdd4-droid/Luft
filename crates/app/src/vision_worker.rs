//! Off-thread 2D chessboard vision worker (`std::thread` + `mpsc`).
//!
//! Keeps the Slint UI thread responsive during image decoding, lazy `.lvis`
//! model loading, Stage 1 board localization, Stage 2 CNN inference, and
//! Stage 3 orientation/legality post-processing. Neither the worker thread nor
//! the bundled CNN weights are loaded until the first image recognition request.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use luft_vision::{
    BoardRect, LazyPieceClassifier, PostprocessOptions, RecognitionResult, RgbaImage, VisionError,
};

use crate::file_io::describe_io_error;
use crate::themes::{AssetRoots, DEFAULT_VISION_MODEL_FILENAME, locate_vision_model};

/// Where an image submitted for board recognition originated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionImageSource {
    /// Raw RGBA bitmap read directly from the OS clipboard.
    Clipboard,
    /// Image file loaded from disk (via Smart Paste path/`file://` URI or file picker).
    File(PathBuf),
    /// Picture downloaded from a pasted link; `host` is the website.
    Link { host: String },
}

impl VisionImageSource {
    /// Short human-readable label for status banners and error messages.
    #[must_use]
    pub fn display_label(&self) -> String {
        match self {
            Self::Clipboard => "clipboard image".to_owned(),
            Self::File(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .map_or_else(|| path.display().to_string(), str::to_owned),
            Self::Link { host } => format!("{host} picture"),
        }
    }
}

/// Work request dispatched from the UI thread to [`VisionWorker`].
#[derive(Debug, Clone, PartialEq)]
pub enum VisionRequest {
    /// Run full Stages 1–3 recognition on an in-memory RGBA bitmap.
    RecognizeImage {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
    },
    /// Read and decode a PNG/JPEG/WebP image file off-thread, then run Stages 1–3 recognition.
    RecognizeFile { path: PathBuf },
    /// Decode the PNG/JPEG/WebP picture from a copied text off-thread, then run Stages 1–3.
    RecognizeEncoded { bytes: Arc<[u8]> },
    /// Re-run Stages 2–3 recognition on an explicit board crop rectangle inside `image`.
    RecognizeCrop {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        rect: BoardRect,
        options: PostprocessOptions,
    },
}

impl VisionRequest {
    /// Origin metadata for this request.
    #[must_use]
    pub fn source(&self) -> VisionImageSource {
        match self {
            Self::RecognizeImage { source, .. } | Self::RecognizeCrop { source, .. } => {
                source.clone()
            }
            Self::RecognizeFile { path } => VisionImageSource::File(path.clone()),
            Self::RecognizeEncoded { .. } => VisionImageSource::Clipboard,
        }
    }

    /// Initial non-blocking status message shown immediately upon submission.
    #[must_use]
    pub fn initial_status(&self) -> String {
        match self {
            Self::RecognizeCrop { .. } => "Recognizing cropped chessboard...".to_owned(),
            _ => {
                let label = self.source().display_label();
                format!("Recognizing chessboard from {label}...")
            }
        }
    }
}

/// Event emitted from [`VisionWorker`] back to the UI thread.
#[derive(Debug, Clone, PartialEq)]
pub enum VisionEvent {
    /// Intermediate status message while model loading or recognition is running.
    Progress { request_id: u64, message: String },
    /// Board recognition succeeded and produced a ready-to-review [`RecognitionResult`].
    Recognized {
        request_id: u64,
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        result: Box<RecognitionResult>,
    },
    /// The picture shows several boards, given in reading order.
    RecognizedSeveral {
        request_id: u64,
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        results: Vec<RecognitionResult>,
    },
    /// Image decoding, model loading, or board localization failed.
    Failed {
        request_id: u64,
        source: VisionImageSource,
        /// Decoded image if available (e.g. when Stage 1 localization failed and manual crop
        /// fallback can still be offered).
        image: Option<Arc<RgbaImage>>,
        /// True when the image decoded cleanly but Stage 1 could not auto-detect an 8×8 board.
        board_not_found: bool,
        error: String,
    },
}

struct WorkerCommand {
    request_id: u64,
    request: VisionRequest,
}

type ModelPathResolver = Box<dyn FnMut() -> Option<PathBuf> + Send + 'static>;

/// Lazily spawned single-thread background worker for offline 2D board vision.
///
/// Supports request-ID cancellation so superseding or cancelling an in-flight
/// recognition skips stale queued work and prevents late results from clobbering
/// newer requests.
pub struct VisionWorker {
    tx: Option<Sender<WorkerCommand>>,
    rx: Option<Receiver<VisionEvent>>,
    pending_events: VecDeque<VisionEvent>,
    next_request_id: u64,
    active_request_id: Option<u64>,
    latest_request_id: Arc<AtomicU64>,
    model_resolver: Option<ModelPathResolver>,
}

impl Default for VisionWorker {
    fn default() -> Self {
        Self::with_bundled_assets()
    }
}

impl VisionWorker {
    /// Create a worker handle resolving `models/chess_piece_cnn_v1.lvis` from `assets` lazily
    /// on the first recognition request (zero disk I/O or thread spawn at startup).
    #[must_use]
    pub fn new(assets: AssetRoots) -> Self {
        Self::with_model_resolver(Box::new(move || {
            assets
                .vision_model_path(DEFAULT_VISION_MODEL_FILENAME)
                .or_else(locate_vision_model)
        }))
    }

    /// Create a worker handle resolving the bundled vision model lazily on first request.
    #[must_use]
    pub fn with_bundled_assets() -> Self {
        Self::with_model_resolver(Box::new(locate_vision_model))
    }

    fn with_model_resolver(resolver: ModelPathResolver) -> Self {
        Self {
            tx: None,
            rx: None,
            pending_events: VecDeque::new(),
            next_request_id: 1,
            active_request_id: None,
            latest_request_id: Arc::new(AtomicU64::new(0)),
            model_resolver: Some(resolver),
        }
    }

    /// Queue a non-blocking recognition request on the background thread and return its `request_id`.
    ///
    /// Any previously queued or in-flight request is automatically superseded.
    pub fn submit(&mut self, request: VisionRequest) -> u64 {
        let request_id = self.allocate_request_id();
        self.latest_request_id.store(request_id, Ordering::Release);

        if self.tx.is_none()
            && let Err(err) = self.spawn_worker()
        {
            self.active_request_id = None;
            let (source, image) = match &request {
                VisionRequest::RecognizeImage { source, image }
                | VisionRequest::RecognizeCrop { source, image, .. } => {
                    (source.clone(), Some(Arc::clone(image)))
                }
                VisionRequest::RecognizeFile { .. } | VisionRequest::RecognizeEncoded { .. } => {
                    (request.source(), None)
                }
            };
            self.pending_events.push_back(VisionEvent::Failed {
                request_id,
                source,
                image,
                board_not_found: false,
                error: format!("Failed to start board-vision worker ({err})"),
            });
            return request_id;
        }

        if let Some(tx) = &self.tx {
            self.active_request_id = Some(request_id);
            let fallback_source = request.source();
            let fallback_image = match &request {
                VisionRequest::RecognizeImage { image, .. }
                | VisionRequest::RecognizeCrop { image, .. } => Some(Arc::clone(image)),
                VisionRequest::RecognizeFile { .. } | VisionRequest::RecognizeEncoded { .. } => {
                    None
                }
            };
            if tx
                .send(WorkerCommand {
                    request_id,
                    request,
                })
                .is_err()
            {
                self.active_request_id = None;
                self.tx = None;
                self.rx = None;
                self.pending_events.push_back(VisionEvent::Failed {
                    request_id,
                    source: fallback_source,
                    image: fallback_image,
                    board_not_found: false,
                    error: "Board-vision worker thread stopped unexpectedly".to_owned(),
                });
            }
        }

        request_id
    }

    /// Cancel any in-flight recognition request so stale queued work is skipped and late
    /// results are ignored.
    pub fn cancel(&mut self) {
        let sentinel = self.allocate_request_id();
        self.latest_request_id.store(sentinel, Ordering::Release);
        self.active_request_id = None;
    }

    /// Drain all queued [`VisionEvent`]s without blocking the UI thread.
    pub fn drain_events(&mut self) -> Vec<VisionEvent> {
        let mut events: Vec<VisionEvent> = self.pending_events.drain(..).collect();

        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        match &event {
                            VisionEvent::Recognized { request_id, .. }
                            | VisionEvent::RecognizedSeveral { request_id, .. }
                            | VisionEvent::Failed { request_id, .. }
                                if self.active_request_id == Some(*request_id) =>
                            {
                                self.active_request_id = None;
                            }
                            _ => {}
                        }
                        events.push(event);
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
            self.active_request_id = None;
            self.tx = None;
            self.rx = None;
        }

        events
    }

    fn allocate_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    fn spawn_worker(&mut self) -> std::io::Result<()> {
        let (req_tx, req_rx) = mpsc::channel::<WorkerCommand>();
        let (ev_tx, ev_rx) = mpsc::channel::<VisionEvent>();
        let latest = Arc::clone(&self.latest_request_id);
        let resolver = self
            .model_resolver
            .take()
            .unwrap_or_else(|| Box::new(locate_vision_model));

        thread::Builder::new()
            .name("luft-vision".to_owned())
            .spawn(move || worker_loop(req_rx, ev_tx, latest, resolver))?;

        self.tx = Some(req_tx);
        self.rx = Some(ev_rx);
        Ok(())
    }
}

fn is_stale(latest: &AtomicU64, request_id: u64) -> bool {
    latest.load(Ordering::Acquire) != request_id
}

fn worker_loop(
    req_rx: Receiver<WorkerCommand>,
    ev_tx: Sender<VisionEvent>,
    latest: Arc<AtomicU64>,
    mut model_resolver: ModelPathResolver,
) {
    let mut classifier: Option<LazyPieceClassifier> = None;

    while let Ok(command) = req_rx.recv() {
        let request_id = command.request_id;
        if is_stale(&latest, request_id) {
            continue;
        }

        let event = execute_command(
            request_id,
            command.request,
            &ev_tx,
            &latest,
            &mut classifier,
            &mut model_resolver,
        );

        let Some(event) = event else {
            continue;
        };

        if is_stale(&latest, request_id) {
            continue;
        }

        if ev_tx.send(event).is_err() {
            break;
        }
    }
}

fn execute_command(
    request_id: u64,
    request: VisionRequest,
    ev_tx: &Sender<VisionEvent>,
    latest: &AtomicU64,
    classifier: &mut Option<LazyPieceClassifier>,
    model_resolver: &mut ModelPathResolver,
) -> Option<VisionEvent> {
    let source = request.source();

    // 1. Acquire / decode the RGBA image off-thread before loading weights so unreadable files
    //    or unsupported formats fail fast with a clear message.
    let decoded = match &request {
        VisionRequest::RecognizeImage { image, .. }
        | VisionRequest::RecognizeCrop { image, .. } => Ok(Arc::clone(image)),
        VisionRequest::RecognizeFile { path } => {
            let label = source.display_label();
            let _ = ev_tx.send(VisionEvent::Progress {
                request_id,
                message: format!("Reading {label}..."),
            });
            RgbaImage::from_file(path).map(Arc::new)
        }
        VisionRequest::RecognizeEncoded { bytes } => {
            RgbaImage::from_encoded_bytes(bytes).map(Arc::new)
        }
    };
    let image = match decoded {
        Ok(image) => image,
        Err(err) => {
            return Some(VisionEvent::Failed {
                request_id,
                source: source.clone(),
                image: None,
                board_not_found: false,
                error: format_vision_error(&err, &source),
            });
        }
    };

    if is_stale(latest, request_id) {
        return None;
    }

    // 2. Lazily locate & load the bundled `.lvis` CNN model once on the worker thread.
    if classifier.is_none() {
        let Some(model_path) = model_resolver() else {
            return Some(VisionEvent::Failed {
                request_id,
                source,
                image: Some(image),
                board_not_found: false,
                error: format!(
                    "Board-vision model ({DEFAULT_VISION_MODEL_FILENAME}) was not found in bundled assets"
                ),
            });
        };
        *classifier = Some(LazyPieceClassifier::new(model_path));
    }

    let lazy = classifier.as_mut()?;

    if !lazy.is_loaded() {
        let _ = ev_tx.send(VisionEvent::Progress {
            request_id,
            message: "Loading board-vision model...".to_owned(),
        });
        if let Err(err) = lazy.ensure_loaded() {
            // Reset so a repaired/replaced file can be retried on a subsequent paste.
            *classifier = None;
            return Some(VisionEvent::Failed {
                request_id,
                source: source.clone(),
                image: Some(image),
                board_not_found: false,
                error: format_vision_error(&err, &source),
            });
        }
    }

    if is_stale(latest, request_id) {
        return None;
    }

    // 3. Run the recognition pipeline.
    let progress_msg = match &request {
        VisionRequest::RecognizeCrop { .. } => "Recognizing cropped chessboard...".to_owned(),
        _ => format!("Recognizing chessboard from {}...", source.display_label()),
    };
    let _ = ev_tx.send(VisionEvent::Progress {
        request_id,
        message: progress_msg,
    });

    let result = match request {
        VisionRequest::RecognizeCrop { rect, options, .. } => lazy
            .recognize_crop(&image, rect, options)
            .map(|result| vec![result]),
        _ => lazy.recognize_boards(&image),
    };

    if is_stale(latest, request_id) {
        return None;
    }

    match result {
        Ok(mut results) => Some(
            if results.len() == 1
                && let Some(only) = results.pop()
            {
                VisionEvent::Recognized {
                    request_id,
                    source,
                    image,
                    result: Box::new(only),
                }
            } else {
                VisionEvent::RecognizedSeveral {
                    request_id,
                    source,
                    image,
                    results,
                }
            },
        ),
        Err(err) => {
            let board_not_found = matches!(err, VisionError::BoardNotFound { .. });
            Some(VisionEvent::Failed {
                request_id,
                source: source.clone(),
                image: Some(image),
                board_not_found,
                error: format_vision_error(&err, &source),
            })
        }
    }
}

/// Format a [`VisionError`] into a concise, user-facing diagnostic message.
#[must_use]
pub fn format_vision_error(err: &VisionError, source: &VisionImageSource) -> String {
    match err {
        VisionError::BoardNotFound { .. } => format!(
            "No chessboard detected in {} — try a clearer screenshot or use Setup Position",
            source.display_label()
        ),
        VisionError::ImageTooSmall {
            width,
            height,
            min_side,
        } => format!(
            "Image is too small ({width}×{height} px; need at least {min_side}×{min_side} px)"
        ),
        VisionError::Io { path, source: io } => {
            format!(
                "Failed to read `{}` ({})",
                path.display(),
                describe_io_error(io)
            )
        }
        VisionError::Decode(detail) => {
            format!("Could not decode image ({detail}) — supported formats: PNG, JPEG, WebP")
        }
        VisionError::ModelIo { path, source: io } => format!(
            "Failed to read board-vision model `{}` ({})",
            path.display(),
            describe_io_error(io)
        ),
        VisionError::InvalidModel(detail) => {
            format!("Board-vision model is invalid ({detail})")
        }
        other => other.to_string(),
    }
}

/// Format a concise status summary for a completed [`RecognitionResult`] opened in Board Editor.
#[must_use]
pub fn format_recognition_summary(
    source: &VisionImageSource,
    result: &RecognitionResult,
) -> String {
    let flagged = result.flagged_squares().len();
    let label = source.display_label();
    if flagged > 0 {
        let noun = if flagged == 1 { "square" } else { "squares" };
        format!(
            "Recognized position from {label} ({flagged} {noun} flagged) — review in Board Editor"
        )
    } else if result.orientation.ambiguous {
        format!("Recognized position from {label} (orientation uncertain) — review in Board Editor")
    } else if !result.is_high_confidence() {
        let pct = (result.overall_confidence * 100.0).round() as u32;
        format!("Recognized position from {label} ({pct}% confidence) — review in Board Editor")
    } else {
        format!("Recognized position from {label} — review in Board Editor")
    }
}

/// Format a concise status summary when Fast Image Paste loads a high-confidence position
/// directly onto the main board.
#[must_use]
pub fn format_fast_paste_summary(source: &VisionImageSource, result: &RecognitionResult) -> String {
    let label = source.display_label();
    let pct = (result.overall_confidence * 100.0).round() as u32;
    format!("Loaded position from {label} ({pct}% confidence)")
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::*;

    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/vision")
            .join(name)
    }

    fn wait_for_terminal(worker: &mut VisionWorker, timeout: Duration) -> Vec<VisionEvent> {
        let deadline = Instant::now() + timeout;
        let mut all = Vec::new();
        while Instant::now() < deadline {
            let drained = worker.drain_events();
            let done = drained.iter().any(|ev| {
                matches!(
                    ev,
                    VisionEvent::Recognized { .. }
                        | VisionEvent::RecognizedSeveral { .. }
                        | VisionEvent::Failed { .. }
                )
            });
            all.extend(drained);
            if done {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        all
    }

    /// Puts pictures below each other, on white.
    fn stacked(pictures: &[RgbaImage]) -> RgbaImage {
        let width = pictures.iter().map(RgbaImage::width).max().unwrap_or(0) + 40;
        let mut rgba = Vec::new();
        for picture in pictures {
            rgba.extend(vec![255; width as usize * 4 * 40]);
            for row in picture.as_rgba().chunks(picture.width() as usize * 4) {
                rgba.extend([255; 20 * 4]);
                rgba.extend(row);
                rgba.extend(vec![255; (width - picture.width() - 20) as usize * 4]);
            }
        }
        let height = rgba.len() as u32 / 4 / width;
        RgbaImage::from_rgba(width, height, rgba).expect("stacked pictures")
    }

    #[test]
    fn worker_reads_every_board_of_a_picture_in_order() {
        let first = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("png");
        let page = RgbaImage::from_file(fixture_path("book_diagram_hatched.png")).expect("png");
        let mut worker = VisionWorker::with_bundled_assets();
        let id = worker.submit(VisionRequest::RecognizeImage {
            source: VisionImageSource::Clipboard,
            image: Arc::new(stacked(&[first, page])),
        });
        let events = wait_for_terminal(&mut worker, Duration::from_secs(15));
        let Some(VisionEvent::RecognizedSeveral {
            request_id,
            results,
            ..
        }) = events.last()
        else {
            panic!("expected two boards: {events:?}");
        };
        assert_eq!(*request_id, id);
        assert!(worker.active_request_id.is_none());
        let fens: Vec<String> = results.iter().map(|result| result.draft.to_fen()).collect();
        assert_eq!(
            fens,
            [
                "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
                "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 w - - 0 1",
            ]
        );
    }

    #[test]
    fn worker_stays_idle_until_first_request_then_recognizes_fixture_file_and_bitmap() {
        let mut worker = VisionWorker::with_bundled_assets();
        assert!(worker.active_request_id.is_none());
        assert!(worker.tx.is_none(), "worker thread must spawn lazily");

        // 1. File recognition (first call lazily loads the bundled `.lvis` model).
        let file = fixture_path("cropped_brown_startpos.png");
        let req1 = worker.submit(VisionRequest::RecognizeFile { path: file.clone() });
        assert!(worker.active_request_id.is_some());
        assert_eq!(worker.active_request_id, Some(req1));

        let events1 = wait_for_terminal(&mut worker, Duration::from_secs(15));
        assert!(worker.active_request_id.is_none());
        assert!(
            events1.iter().any(|ev| matches!(
                ev,
                VisionEvent::Progress { request_id, message }
                    if *request_id == req1 && message.contains("Loading board-vision model")
            )),
            "first request should report lazy model loading: {events1:?}"
        );
        let recognized1 = events1.iter().find_map(|ev| match ev {
            VisionEvent::Recognized {
                request_id,
                source,
                result,
                ..
            } if *request_id == req1 => Some((source, result)),
            _ => None,
        });
        let (source1, res1) = recognized1.expect("startpos fixture should recognize cleanly");
        assert_eq!(source1, &VisionImageSource::File(file.clone()));
        assert_eq!(
            res1.draft.to_fen(),
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
        );

        // 2. Subsequent in-memory clipboard RGBA bitmap skips model load and reuses cached weights.
        let rgba = Arc::new(RgbaImage::from_file(&file).expect("fixture image must decode"));
        let req2 = worker.submit(VisionRequest::RecognizeImage {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&rgba),
        });
        let events2 = wait_for_terminal(&mut worker, Duration::from_secs(15));
        assert!(
            !events2.iter().any(|ev| matches!(
                ev,
                VisionEvent::Progress { message, .. } if message.contains("Loading board-vision model")
            )),
            "second request should reuse already-loaded weights: {events2:?}"
        );
        let res2 = events2
            .iter()
            .find_map(|ev| match ev {
                VisionEvent::Recognized {
                    request_id, result, ..
                } if *request_id == req2 => Some(result),
                _ => None,
            })
            .expect("clipboard bitmap should recognize cleanly");
        assert_eq!(res2.draft.to_fen(), res1.draft.to_fen());

        // 3. The picture from a copied text is decoded on the worker thread.
        let bytes: Arc<[u8]> = std::fs::read(&file).expect("fixture").into();
        worker.submit(VisionRequest::RecognizeEncoded { bytes });
        let events3 = wait_for_terminal(&mut worker, Duration::from_secs(15));
        let Some(VisionEvent::Recognized { source, result, .. }) = events3.last() else {
            panic!("embedded picture should recognize cleanly: {events3:?}");
        };
        assert_eq!(source, &VisionImageSource::Clipboard);
        assert_eq!(result.draft.to_fen(), res1.draft.to_fen());
    }

    #[test]
    fn worker_reports_missing_file_non_board_image_and_missing_model_cleanly() {
        let mut worker = VisionWorker::with_bundled_assets();

        // Missing file fails cleanly without crashing the worker.
        let missing = std::env::temp_dir().join("luft_vision_does_not_exist_m125.png");
        let req_missing = worker.submit(VisionRequest::RecognizeFile { path: missing });
        let events = wait_for_terminal(&mut worker, Duration::from_secs(5));
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                VisionEvent::Failed {
                    request_id,
                    board_not_found: false,
                    image: None,
                    error,
                    ..
                } if *request_id == req_missing && error.contains("Failed to read")
            )),
            "expected readable I/O failure, got {events:?}"
        );

        // Solid non-board image returns `board_not_found: true` with decoded image retained.
        let solid = Arc::new(
            RgbaImage::from_rgba(128, 128, vec![200u8; 128 * 128 * 4]).expect("valid solid image"),
        );
        let req_solid = worker.submit(VisionRequest::RecognizeImage {
            source: VisionImageSource::Clipboard,
            image: solid,
        });
        let events = wait_for_terminal(&mut worker, Duration::from_secs(15));
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                VisionEvent::Failed {
                    request_id,
                    board_not_found: true,
                    image: Some(_),
                    error,
                    ..
                } if *request_id == req_solid && error.contains("No chessboard detected")
            )),
            "expected BoardNotFound with image retained, got {events:?}"
        );

        // So does a picture of another kind inside a copied text.
        worker.submit(VisionRequest::RecognizeEncoded {
            bytes: b"GIF89a".as_slice().into(),
        });
        let events = wait_for_terminal(&mut worker, Duration::from_secs(5));
        assert!(
            matches!(
                events.last(),
                Some(VisionEvent::Failed { image: None, error, .. })
                    if error.contains("supported formats: PNG, JPEG, WebP")
            ),
            "expected decode failure, got {events:?}"
        );

        // Missing model path reports a clear model error.
        let mut missing_model_worker = VisionWorker::with_model_resolver(Box::new(|| {
            Some(PathBuf::from("/nonexistent/chess_piece_cnn_v1.lvis"))
        }));
        let req_model = missing_model_worker.submit(VisionRequest::RecognizeFile {
            path: fixture_path("cropped_brown_startpos.png"),
        });
        let events = wait_for_terminal(&mut missing_model_worker, Duration::from_secs(5));
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                VisionEvent::Failed {
                    request_id,
                    error,
                    ..
                } if *request_id == req_model && error.contains("board-vision model")
            )),
            "expected missing model failure, got {events:?}"
        );
    }

    #[test]
    fn worker_request_id_cancellation_skips_superseded_and_cancelled_requests() {
        let mut worker = VisionWorker::with_bundled_assets();
        let file = fixture_path("cropped_brown_startpos.png");

        // Submit and immediately cancel: worker clears active_request_id and skips stale result.
        let cancelled_id = worker.submit(VisionRequest::RecognizeFile { path: file.clone() });
        assert_eq!(worker.active_request_id, Some(cancelled_id));
        worker.cancel();
        assert!(worker.active_request_id.is_none());
        assert_eq!(worker.active_request_id, None);

        // Immediately submit a fresh request; only the newer request_id should complete.
        let active_id = worker.submit(VisionRequest::RecognizeFile { path: file });
        assert_ne!(active_id, cancelled_id);
        let events = wait_for_terminal(&mut worker, Duration::from_secs(15));
        assert!(
            !events.iter().any(|ev| matches!(
                ev,
                VisionEvent::Recognized { request_id, .. }
                | VisionEvent::Failed { request_id, .. }
                    if *request_id == cancelled_id
            )),
            "cancelled request must not emit a terminal event: {events:?}"
        );
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                VisionEvent::Recognized { request_id, .. } if *request_id == active_id
            )),
            "latest request must succeed: {events:?}"
        );
    }
}
