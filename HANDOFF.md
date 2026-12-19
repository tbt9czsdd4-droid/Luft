# Handoff: 2026-12-19, after M12.4

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**, **M12.2**, **M12.3**, and **M12.4** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.4 landed
- **`crates/core/src/draft.rs`**: added `PositionDraft::rotate_180(&mut self)` rotating every piece 180° (`a1 <-> h8`, `e1 <-> d8`, preserving piece colors, turn, castling mode, and clocks while pruning stale castling rights and en passant state), with unit test coverage.
- **`crates/vision`**: added local `luft-core` dependency (still zero-UI, zero-thread, zero new external crates), `PieceClass::to_piece`/`from_piece`, and full Stage 3 post-processing in **`crates/vision/src/postprocess.rs`**:
  - **Orientation inference**: `BoardOrientation` (`WhiteBottom` / `BlackBottom`), `OrientationEstimate`, symmetric pawn-rank and back-rank/king/queen priors, calibrated confidence, ambiguous endgame flagging (with stricter pawnless gate and `WhiteBottom` near-tie default), and optional `orientation_override`.
  - **Constrained log-probability legality repair**: forbids rank-1/8 pawns, runs an exact global `64 × 64` maximum-likelihood search for 1 White King + 1 Black King on distinct non-adjacent squares, caps pawns at `<= 8` per color, and tags every changed square with `RepairReason` (`BackrankPawn`, `MissingKingAdded`, `ExtraKingRemoved`, `ExcessPawnRemoved`).
  - **Check-based side-to-move deduction & castling**: deduces turn from `Board::attacks_to` (`DefaultWhite`, `DeducedFromCheck(Color)`, `BothKingsInCheck`) and enables only available Standard castling rights via `PositionDraft::set_standard_castling`.
  - **Per-square flags & end-to-end helpers**: `SquareRecognition` (`raw_class`, `final_class`, `confidence`, `margin`, `repaired`, `repair_reason`, `low_confidence`, `needs_review`), `RecognitionResult` (`draft`, `orientation`, `side_to_move`, `squares`, `overall_confidence`, `localization`, `board_rect`), `postprocess_classification(_with_options)`, `recognize_image(_with_options)`, `recognize_crop`, and `LazyPieceClassifier::recognize_image`/`recognize_crop`.
- **Verification in `crates/vision/tests/postprocessing.rs`**: unit tests for orientation, ambiguous endgames, forced override, back-rank pawns, missing/duplicate/adjacent/same-square kings, excess pawns, zero-prob empty board, check-deduced turn, castling pruning, confidence thresholds, plus full 3-stage pipeline passing all 5 real fixtures in both White-bottom and Black-bottom perspectives (`10/10` exact FENs, 0 repairs).

## Next
- Start **M12.5**: enable `arboard`'s `image-data` feature alongside `wayland-data-control`, extend `ClipboardSink` (`get_image()`) and `RecordingClipboard`, extend Smart Paste (`Ctrl+V`) priority (text FEN/PGN/URL -> local image file path / `file://` URI -> clipboard RGBA bitmap), add `File -> Import Position from Image...` (PNG/JPEG/WebP via `rfd`), and run recognition off-thread on a dedicated `VisionWorker` (`std::thread` + `mpsc`, lazy model load, request-ID cancellation) drained by the UI timer with non-blocking status feedback.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-vision --release -- --ignored --nocapture`
