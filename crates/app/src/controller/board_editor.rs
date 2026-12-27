//! Board Editor window and position recognition.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use luft::{
    Action, BoardCoordinates, BoardEditorState, EditorTool, Key, Modifiers, PictureEntryId,
    VisionEvent, VisionImageSource, VisionRequest, has_supported_image_extension,
    no_usable_file_message, outside_coordinate_labels, parse_file_paste, piece_asset_code,
};
use luft_core::Color;
use luft_vision::{BoardRect, RecognitionResult, RgbaImage};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

use super::menu::slint_text_to_key;
use super::{slint_color, update_model_in_place};
use crate::ui::{
    BoardEditorWindow, EditorBoardSquare, EditorCastlingOption, EditorPaletteItem, MainWindow,
};
use crate::wiring::wire_board_editor_callbacks_borrowed;
use crate::{ActiveVision, BannerAction, UiController};

/// Crop (optionally) and box-downsample a vision [`RgbaImage`] into a Slint [`Image`] bounded
/// by `max_side` on its longest edge so thumbnails and Adjust Crop previews stay fast and
/// memory-light even for 4K screenshots.
#[allow(clippy::cast_possible_truncation)]
pub(super) fn rgba_image_region_to_slint(
    image: &RgbaImage,
    region: Option<BoardRect>,
    max_side: u32,
) -> Image {
    let img_w = image.width();
    let img_h = image.height();
    if img_w == 0 || img_h == 0 || max_side == 0 {
        return Image::default();
    }

    let (rx, ry, rw, rh) = match region {
        Some(rect) if rect.width > 0 && rect.height > 0 && rect.x < img_w && rect.y < img_h => {
            let rw = rect.width.min(img_w - rect.x);
            let rh = rect.height.min(img_h - rect.y);
            (rect.x, rect.y, rw, rh)
        }
        _ => (0, 0, img_w, img_h),
    };
    if rw == 0 || rh == 0 {
        return Image::default();
    }

    if rx == 0 && ry == 0 && rw == img_w && rh == img_h && rw <= max_side && rh <= max_side {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            image.as_rgba(),
            rw,
            rh,
        );
        return Image::from_rgba8(buf);
    }

    let (dw, dh) = if rw <= max_side && rh <= max_side {
        (rw, rh)
    } else if rw >= rh {
        (
            max_side,
            ((u64::from(rh) * u64::from(max_side)) / u64::from(rw)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(rw) * u64::from(max_side)) / u64::from(rh)).max(1) as u32,
            max_side,
        )
    };

    let src = image.as_rgba();
    let stride = img_w as usize;
    let mut dst = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(dw, dh);
    let dst_px = dst.make_mut_slice();

    for y in 0..dh {
        let sy0 = ry + (u64::from(y) * u64::from(rh) / u64::from(dh)) as u32;
        let sy1 = (ry + ((u64::from(y + 1) * u64::from(rh)) / u64::from(dh)) as u32)
            .max(sy0 + 1)
            .min(ry + rh);
        for x in 0..dw {
            let sx0 = rx + (u64::from(x) * u64::from(rw) / u64::from(dw)) as u32;
            let sx1 = (rx + ((u64::from(x + 1) * u64::from(rw)) / u64::from(dw)) as u32)
                .max(sx0 + 1)
                .min(rx + rw);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            let step_y = ((sy1 - sy0) / 4).max(1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut sy = sy0;
            while sy < sy1 {
                let row = sy as usize * stride;
                let mut sx = sx0;
                while sx < sx1 {
                    let base = (row + sx as usize) * 4;
                    r += u64::from(src[base]);
                    g += u64::from(src[base + 1]);
                    b += u64::from(src[base + 2]);
                    a += u64::from(src[base + 3]);
                    count += 1;
                    sx += step_x;
                }
                sy += step_y;
            }
            let count = count.max(1);
            dst_px[(y * dw + x) as usize] = slint::Rgba8Pixel::new(
                (r / count) as u8,
                (g / count) as u8,
                (b / count) as u8,
                (a / count) as u8,
            );
        }
    }

    Image::from_rgba8(dst)
}

impl UiController {
    pub(crate) fn set_board_editor_window(&mut self, editor_win: &BoardEditorWindow) {
        editor_win.set_squares(ModelRc::from(Rc::clone(&self.board_editor_squares_model)));
        editor_win.set_top_palette(ModelRc::from(Rc::clone(
            &self.board_editor_top_palette_model,
        )));
        editor_win.set_bottom_palette(ModelRc::from(Rc::clone(
            &self.board_editor_bottom_palette_model,
        )));
        editor_win.set_white_castling(ModelRc::from(Rc::clone(
            &self.board_editor_white_castling_model,
        )));
        editor_win.set_black_castling(ModelRc::from(Rc::clone(
            &self.board_editor_black_castling_model,
        )));
        editor_win.set_ep_options(ModelRc::from(Rc::clone(
            &self.board_editor_ep_options_model,
        )));
        self.board_editor_window = Some(editor_win.as_weak());
    }

    fn ensure_board_editor_window(&mut self) -> Option<BoardEditorWindow> {
        if let Some(editor_win) = self
            .board_editor_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            return Some(editor_win);
        }
        let host = self.ui_host.as_ref()?;
        let main_win = host.main_window.upgrade()?;
        let ctrl_rc = host.controller.upgrade()?;
        let secondary_rc = host.secondary_windows.as_ref()?.upgrade()?;
        let editor_win = match BoardEditorWindow::new() {
            Ok(win) => win,
            Err(err) => {
                eprintln!("luft: failed to create Board Editor window: {err}");
                return None;
            }
        };
        wire_board_editor_callbacks_borrowed(&main_win, &editor_win, self, ctrl_rc);
        secondary_rc.borrow_mut().board_editor = Some(editor_win.clone_strong());
        Some(editor_win)
    }

    pub(super) fn open_board_editor(&mut self) {
        if !self.board_editor_visible {
            let entry = self.state.replaceable_picture_entry();
            // A position from a picture that is not checked yet needs its picture beside it.
            if let Some(entry) = entry
                && self.state.store().needs_check(entry.index)
                && let Some(pictures) = self.state.store().pictures()
                && let Some(result) = pictures.result(entry.index).cloned()
            {
                let (source, image) = (pictures.source().clone(), Arc::clone(pictures.image()));
                self.open_recognized_position(&source, &image, &result, Some(entry), None);
                return;
            }
            self.board_editor_state = BoardEditorState::from_position(
                self.state.current_position(),
                self.state.board_flipped(),
            );
            self.board_editor_state.set_picture_entry(entry);
            self.board_editor_vision_image_gen = 0;
            self.board_editor_vision_thumbnail = Image::default();
            self.board_editor_crop_image = Image::default();
        }
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    pub(super) fn open_recognized_position(
        &mut self,
        source: &VisionImageSource,
        image: &Arc<RgbaImage>,
        result: &RecognitionResult,
        entry: Option<PictureEntryId>,
        chosen_side: Option<Color>,
    ) {
        // After "Adjust Crop", the board still belongs to the same position of the list.
        let shown = self.board_editor_state.vision_source_image();
        let entry = match shown {
            Some((shown, _)) if self.board_editor_visible && Arc::ptr_eq(shown, image) => {
                entry.or(self.board_editor_state.picture_entry())
            }
            _ => entry,
        };
        if !self.board_editor_visible {
            self.board_editor_state =
                BoardEditorState::from_recognition(source.clone(), Arc::clone(image), result);
            self.board_editor_vision_image_gen = 0;
        } else {
            self.board_editor_state
                .apply_recognition(source.clone(), Arc::clone(image), result);
        }
        if let Some(side) = chosen_side {
            self.board_editor_state.set_turn(side);
        }
        self.board_editor_state.set_picture_entry(entry);
        if let Some(entry) = entry {
            self.board_editor_state
                .extend_notice(&format!("position {} of the list", entry.index + 1));
        }
        self.note_files_left_out_in_editor(source);
        self.refresh_board_editor_vision_images();
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    pub(super) fn open_board_editor_for_crop(
        &mut self,
        source: &VisionImageSource,
        image: &Arc<RgbaImage>,
        error: &str,
    ) {
        if !self.board_editor_visible {
            self.board_editor_state = BoardEditorState::from_board_not_found(
                source.clone(),
                Arc::clone(image),
                error.to_owned(),
            );
            self.board_editor_vision_image_gen = 0;
        } else {
            self.board_editor_state.apply_board_not_found(
                source.clone(),
                Arc::clone(image),
                error.to_owned(),
            );
        }
        self.note_files_left_out_in_editor(source);
        self.refresh_board_editor_vision_images();
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    fn show_files_left_out_of(&mut self, opened: &VisionImageSource, window: &MainWindow) {
        if let VisionImageSource::File(path) = opened {
            self.show_files_left_out(path, window);
        }
    }

    /// The editor covers the main window, whose message says the same.
    fn note_files_left_out_in_editor(&mut self, source: &VisionImageSource) {
        if let VisionImageSource::File(path) = source
            && let Some(note) = self.files_left_out_note(path)
        {
            self.board_editor_state.extend_notice(&note);
        }
    }

    pub(crate) fn refresh_board_editor_vision_images(&mut self) {
        let generation = self.board_editor_state.vision_image_generation();
        if generation == self.board_editor_vision_image_gen {
            return;
        }
        self.board_editor_vision_image_gen = generation;
        if let Some((img, rect)) = self.board_editor_state.vision_source_image() {
            self.board_editor_vision_thumbnail = rgba_image_region_to_slint(img, rect, 160);
            self.board_editor_crop_image = rgba_image_region_to_slint(img, None, 1280);
        } else {
            self.board_editor_vision_thumbnail = Image::default();
            self.board_editor_crop_image = Image::default();
        }
    }

    pub(super) fn sync_board_editor_if_visible(&self) {
        if !self.board_editor_visible {
            return;
        }
        if let Some(editor_win) = self
            .board_editor_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            self.sync_board_editor(&editor_win);
        }
    }

    fn sync_board_editor(&self, editor_win: &BoardEditorWindow) {
        self.sync_board_editor_theme(editor_win);
        self.sync_board_editor_board(editor_win);
        self.sync_board_editor_tools(editor_win);
        self.sync_board_editor_drag(editor_win);
        self.sync_board_editor_metadata(editor_win);
        self.sync_board_editor_vision(editor_win);
    }

    fn sync_board_editor_theme(&self, editor_win: &BoardEditorWindow) {
        editor_win.set_light_square_color(slint_color(self.active_theme.light));
        editor_win.set_dark_square_color(slint_color(self.active_theme.dark));
        editor_win.set_board_textured(self.active_theme_texture.is_some());
        editor_win.set_board_texture(self.active_theme_texture.clone().unwrap_or_default());
    }

    pub(crate) fn sync_board_editor_board(&self, editor_win: &BoardEditorWindow) {
        let coords = self.state.board_config().coordinates;
        let projected = self.board_editor_state.project_squares(coords);
        let squares: Vec<EditorBoardSquare> = projected
            .into_iter()
            .map(|sq| {
                let piece_img = sq
                    .piece
                    .and_then(|p| self.pieces.get(piece_asset_code(p)).cloned())
                    .unwrap_or_default();
                EditorBoardSquare {
                    col: i32::from(sq.col),
                    row: i32::from(sq.row),
                    is_light: sq.is_light,
                    is_drag_target: sq.is_drag_target,
                    is_low_confidence: sq.is_low_confidence,
                    is_repaired: sq.is_repaired,
                    has_piece: sq.piece.is_some(),
                    hide_piece: sq.hide_piece,
                    piece: piece_img,
                    rank_label: sq
                        .rank_label
                        .map(|c| SharedString::from(c.to_string()))
                        .unwrap_or_default(),
                    file_label: sq
                        .file_label
                        .map(|c| SharedString::from(c.to_string()))
                        .unwrap_or_default(),
                }
            })
            .collect();
        update_model_in_place(&self.board_editor_squares_model, squares);

        let show_outside = coords == BoardCoordinates::Outside;
        if editor_win.get_show_outside_coords() != show_outside {
            editor_win.set_show_outside_coords(show_outside);
        }
        if show_outside {
            let (ranks, files) = outside_coordinate_labels(self.board_editor_state.flipped());
            let rank_items: Vec<SharedString> = ranks
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            let file_items: Vec<SharedString> = files
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            editor_win.set_outside_rank_labels(ModelRc::new(VecModel::from(rank_items)));
            editor_win.set_outside_file_labels(ModelRc::new(VecModel::from(file_items)));
        }
    }

    pub(crate) fn sync_board_editor_tools(&self, editor_win: &BoardEditorWindow) {
        let (top_color, bottom_color) = if self.board_editor_state.flipped() {
            (Color::White, Color::Black)
        } else {
            (Color::Black, Color::White)
        };
        let to_palette = |color: Color| -> Vec<EditorPaletteItem> {
            self.board_editor_state
                .project_palette(color)
                .into_iter()
                .map(|item| EditorPaletteItem {
                    code: SharedString::from(item.code),
                    piece: self.pieces.get(item.code).cloned().unwrap_or_default(),
                    is_selected: item.is_selected,
                })
                .collect()
        };
        update_model_in_place(&self.board_editor_top_palette_model, to_palette(top_color));
        update_model_in_place(
            &self.board_editor_bottom_palette_model,
            to_palette(bottom_color),
        );

        let tool_kind = match self.board_editor_state.tool() {
            EditorTool::Pointer => 0,
            EditorTool::Trash => 1,
            EditorTool::Piece(_) => 2,
        };
        editor_win.set_active_tool_kind(tool_kind);
        editor_win.set_active_tool_label(SharedString::from(
            self.board_editor_state.active_tool_label(),
        ));
    }

    pub(crate) fn sync_board_editor_drag(&self, editor_win: &BoardEditorWindow) {
        let ghost = self.board_editor_state.drag_ghost();
        editor_win.set_drag_active(ghost.active);
        editor_win.set_drag_x(ghost.x);
        editor_win.set_drag_y(ghost.y);
        if let Some(piece) = ghost.piece {
            if let Some(img) = self.pieces.get(piece_asset_code(piece)) {
                editor_win.set_drag_piece(img.clone());
            }
        } else {
            editor_win.set_drag_piece(Image::default());
        }
    }

    pub(crate) fn sync_board_editor_metadata(&self, editor_win: &BoardEditorWindow) {
        let meta = self.board_editor_state.project_metadata();
        editor_win.set_turn_is_white(meta.turn_is_white);
        editor_win.set_is_chess960(meta.is_chess960);
        if editor_win.get_sp_text().as_str() != meta.sp_text {
            editor_win.set_sp_text(SharedString::from(meta.sp_text));
        }
        editor_win.set_sp_error(SharedString::from(meta.sp_error));

        let white_castling: Vec<EditorCastlingOption> = meta
            .white_castling
            .into_iter()
            .map(|opt| EditorCastlingOption {
                is_white: opt.is_white,
                rook_square: SharedString::from(opt.rook_square),
                label: SharedString::from(opt.label),
                available: opt.available,
                enabled: opt.enabled,
            })
            .collect();
        let black_castling: Vec<EditorCastlingOption> = meta
            .black_castling
            .into_iter()
            .map(|opt| EditorCastlingOption {
                is_white: opt.is_white,
                rook_square: SharedString::from(opt.rook_square),
                label: SharedString::from(opt.label),
                available: opt.available,
                enabled: opt.enabled,
            })
            .collect();
        update_model_in_place(&self.board_editor_white_castling_model, white_castling);
        update_model_in_place(&self.board_editor_black_castling_model, black_castling);

        let ep_items: Vec<SharedString> = meta
            .ep_options
            .into_iter()
            .map(SharedString::from)
            .collect();
        update_model_in_place(&self.board_editor_ep_options_model, ep_items);
        editor_win.set_ep_current_index(i32::try_from(meta.ep_current_index).unwrap_or(0));
        editor_win.set_ep_current_label(SharedString::from(meta.ep_current_label));

        if editor_win.get_halfmove_text().as_str() != meta.halfmove_text {
            editor_win.set_halfmove_text(SharedString::from(meta.halfmove_text));
        }
        if editor_win.get_fullmove_text().as_str() != meta.fullmove_text {
            editor_win.set_fullmove_text(SharedString::from(meta.fullmove_text));
        }
        if editor_win.get_fen_text().as_str() != meta.fen_text {
            editor_win.set_fen_text(SharedString::from(meta.fen_text));
        }
        editor_win.set_fen_has_error(meta.fen_has_error);
        editor_win.set_position_valid(meta.validation.is_valid);
        editor_win.set_validation_is_error(meta.validation.is_error);
        editor_win.set_validation_is_notice(meta.validation.is_notice);
        editor_win.set_validation_message(SharedString::from(meta.validation.message));
    }

    pub(crate) fn sync_board_editor_vision(&self, editor_win: &BoardEditorWindow) {
        let review = self.board_editor_state.project_vision_review();
        editor_win.set_vision_review_active(review.active);
        editor_win.set_vision_source_label(SharedString::from(review.source_label));
        editor_win.set_vision_board_not_found(review.board_not_found);
        editor_win.set_vision_orientation_label(SharedString::from(review.orientation_label));
        editor_win.set_vision_orientation_ambiguous(review.orientation_ambiguous);
        editor_win.set_vision_summary_line(SharedString::from(review.summary_line));
        editor_win.set_vision_detail_line(SharedString::from(review.detail_line));
        editor_win.set_vision_turn_source(SharedString::from(review.turn_source));
        editor_win.set_vision_low_confidence_count(
            i32::try_from(review.low_confidence_count).unwrap_or(i32::MAX),
        );
        editor_win
            .set_vision_repaired_count(i32::try_from(review.repaired_count).unwrap_or(i32::MAX));
        editor_win.set_vision_can_rotate(review.can_rotate);
        editor_win.set_vision_can_adjust_crop(review.can_adjust_crop);
        editor_win.set_vision_busy(review.busy);
        editor_win.set_vision_busy_message(SharedString::from(review.busy_message));
        editor_win.set_vision_thumbnail(self.board_editor_vision_thumbnail.clone());

        let crop = self.board_editor_state.project_crop_overlay();
        editor_win.set_crop_overlay_open(crop.active);
        editor_win.set_crop_source_label(SharedString::from(crop.source_label));
        editor_win.set_crop_source_image(self.board_editor_crop_image.clone());
        editor_win.set_crop_image_width(crop.image_width.max(1) as f32);
        editor_win.set_crop_image_height(crop.image_height.max(1) as f32);
        editor_win.set_crop_has_selection(crop.has_selection);
        editor_win.set_crop_x(crop.x);
        editor_win.set_crop_y(crop.y);
        editor_win.set_crop_w(crop.width);
        editor_win.set_crop_h(crop.height);
        editor_win.set_crop_can_recognize(crop.can_recognize);
        editor_win.set_crop_status_text(SharedString::from(crop.status_text));
        editor_win.set_crop_status_warning(crop.is_warning);
    }

    pub(crate) fn copy_board_editor_fen(&mut self, editor_win: &BoardEditorWindow) {
        let fen = self.board_editor_state.fen_for_copy();
        match self.clipboard.set_text(&fen) {
            Ok(()) => self
                .board_editor_state
                .set_notice("Copied FEN to clipboard", false),
            Err(err) => {
                eprintln!("luft: {err:#}");
                self.board_editor_state
                    .set_notice("Failed to copy FEN to clipboard", true);
            }
        }
        self.sync_board_editor_metadata(editor_win);
    }

    fn paste_board_editor_clipboard(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
    ) {
        let files = self.copied_files();
        if !files.is_empty() {
            self.paste_files_into_board_editor(&files, main_win, editor_win);
            return;
        }
        match self.clipboard.get_text() {
            Ok(Some(text)) => {
                // Priority 1: paths / `file://` URIs of local files.
                if let Some(files) = parse_file_paste(&text) {
                    self.paste_files_into_board_editor(&files, main_win, editor_win);
                    return;
                }
                // Priority 2: FEN text.
                if self.board_editor_state.paste_fen(&text).is_ok() {
                    self.refresh_board_editor_vision_images();
                    self.sync_board_editor_board(editor_win);
                    self.sync_board_editor_drag(editor_win);
                    self.sync_board_editor_metadata(editor_win);
                    self.sync_board_editor_vision(editor_win);
                    return;
                }
                // Priority 3: browser "Copy Image" places alt-text/URL alongside an RGBA bitmap.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                    return;
                }
                self.sync_board_editor_metadata(editor_win);
            }
            Ok(None) => match self.clipboard.get_image() {
                Ok(Some(image)) => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                }
                Ok(None) => {
                    self.board_editor_state.set_notice(
                        "Clipboard is empty or does not contain a FEN or image",
                        true,
                    );
                    self.sync_board_editor_metadata(editor_win);
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    self.board_editor_state
                        .set_notice("Failed to read image from system clipboard", true);
                    self.sync_board_editor_metadata(editor_win);
                }
            },
            Err(text_err) => {
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                } else {
                    eprintln!("luft: {text_err:#}");
                    self.board_editor_state
                        .set_notice("Failed to read system clipboard", true);
                    self.sync_board_editor_metadata(editor_win);
                }
            }
        }
    }

    /// Recognize the first picture among pasted files.
    fn paste_files_into_board_editor(
        &mut self,
        files: &[PathBuf],
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
    ) {
        let picture = files
            .iter()
            .find(|path| has_supported_image_extension(path));
        let Some(path) = picture else {
            self.board_editor_state
                .set_notice(no_usable_file_message(files, "a picture"), true);
            self.sync_board_editor_metadata(editor_win);
            return;
        };
        let request = VisionRequest::RecognizeFile { path: path.clone() };
        self.start_vision_recognition(request, main_win, true);
        if files.len() > 1 {
            self.files_left_out = Some((path.clone(), files.len() - 1));
        }
        self.sync_board_editor_vision(editor_win);
    }

    pub(crate) fn submit_board_editor_crop(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
    ) {
        let Some(VisionRequest::RecognizeCrop {
            source,
            image,
            rect,
            ..
        }) = self.board_editor_state.build_crop_request()
        else {
            return;
        };
        self.board_editor_state.close_crop_overlay();
        self.board_editor_state
            .set_vision_busy(Some("Recognizing cropped chessboard...".to_owned()));
        self.sync_board_editor_vision(editor_win);
        self.dispatch(
            main_win,
            Action::RecognizeImageCrop {
                source,
                image,
                rect,
            },
        );
    }

    pub(crate) fn close_board_editor(&mut self, editor_win: &BoardEditorWindow) {
        self.board_editor_visible = false;
        let _ = self.board_editor_state.pointer_cancel();
        let _ = self.board_editor_state.crop_pointer_cancel();
        self.board_editor_state.close_crop_overlay();
        self.board_editor_state.set_vision_busy(None);
        if self.active_vision.as_ref().is_some_and(|v| v.from_editor) {
            self.active_vision = None;
            self.vision.cancel();
            self.sync_background_poll_timer();
        }
        let _ = editor_win.hide();
    }

    pub(crate) fn commit_board_editor(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
        analyze: bool,
    ) {
        let flipped = self.board_editor_state.flipped();
        let replaces = self.board_editor_state.picture_entry();
        match self.board_editor_state.validate_for_load() {
            Ok(position) => {
                self.close_board_editor(editor_win);
                self.dispatch(
                    main_win,
                    Action::LoadSetupPosition {
                        position,
                        analyze,
                        flipped,
                        replaces,
                    },
                );
            }
            Err(_) => {
                self.sync_board_editor_metadata(editor_win);
            }
        }
    }

    pub(crate) fn handle_board_editor_key(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
        text: &str,
        mods: Modifiers,
        ctrl_or_meta: bool,
        text_focused: bool,
    ) -> bool {
        let Some(key) = slint_text_to_key(text, ctrl_or_meta) else {
            return false;
        };

        if self.board_editor_state.is_crop_overlay_open() {
            if key == Key::Escape {
                let _ = self.board_editor_state.crop_pointer_cancel();
                self.board_editor_state.close_crop_overlay();
                self.sync_board_editor_vision(editor_win);
                return true;
            }
            if key == Key::Enter && !ctrl_or_meta && !mods.alt {
                if self.board_editor_state.project_crop_overlay().can_recognize {
                    self.submit_board_editor_crop(main_win, editor_win);
                }
                return true;
            }
            if key == Key::Char('v') && mods.primary && !mods.alt && !mods.shift {
                self.paste_board_editor_clipboard(main_win, editor_win);
                return true;
            }
            return false;
        }

        if key == Key::Escape && !text_focused {
            if self.board_editor_state.is_dragging() {
                let update = self.board_editor_state.pointer_cancel();
                if update.board_changed {
                    self.sync_board_editor_board(editor_win);
                }
                if update.ghost_changed {
                    self.sync_board_editor_drag(editor_win);
                }
            } else {
                self.close_board_editor(editor_win);
            }
            return true;
        }

        if text_focused {
            return false;
        }

        if key == Key::Char('f') && !ctrl_or_meta && !mods.alt {
            self.board_editor_state.flip();
            self.sync_board_editor_board(editor_win);
            self.sync_board_editor_tools(editor_win);
            self.sync_board_editor_drag(editor_win);
            return true;
        }

        if key == Key::Char('c') && mods.primary && !mods.alt && !mods.shift {
            self.copy_board_editor_fen(editor_win);
            return true;
        }

        if key == Key::Char('v') && mods.primary && !mods.alt && !mods.shift {
            self.paste_board_editor_clipboard(main_win, editor_win);
            return true;
        }

        false
    }

    pub(super) fn start_vision_recognition(
        &mut self,
        request: VisionRequest,
        window: &MainWindow,
        from_editor: bool,
    ) {
        let initial_status = request.initial_status();
        self.files_left_out = None;
        let request_id = self.vision.submit(request);
        self.active_vision = Some(ActiveVision {
            request_id,
            from_editor,
        });
        if self.board_editor_visible {
            self.board_editor_state
                .set_vision_busy(Some(initial_status.clone()));
            if let Some(editor_win) = self
                .board_editor_window
                .as_ref()
                .and_then(slint::Weak::upgrade)
            {
                self.sync_board_editor_vision(&editor_win);
            }
        }
        self.set_banner_with_action(
            window,
            &initial_status,
            false,
            BannerAction::CancelImageRecognition,
        );
        self.sync_background_poll_timer();
    }

    pub(super) fn cancel_vision_recognition(&mut self, window: &MainWindow) {
        if self.active_vision.take().is_some() {
            self.vision.cancel();
            self.board_editor_state.set_vision_busy(None);
            if self.board_editor_visible
                && let Some(editor_win) = self
                    .board_editor_window
                    .as_ref()
                    .and_then(slint::Weak::upgrade)
            {
                self.sync_board_editor_vision(&editor_win);
            }
            self.set_banner(window, "Image recognition cancelled", false);
            self.sync_background_poll_timer();
        }
    }

    pub(crate) fn poll_vision(&mut self, window: &MainWindow) {
        let events = self.vision.drain_events();
        for event in events {
            match event {
                VisionEvent::Progress {
                    request_id,
                    message,
                } => {
                    if self
                        .active_vision
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        if self.board_editor_visible {
                            self.board_editor_state
                                .set_vision_busy(Some(message.clone()));
                            if let Some(editor_win) = self
                                .board_editor_window
                                .as_ref()
                                .and_then(slint::Weak::upgrade)
                            {
                                self.sync_board_editor_vision(&editor_win);
                            }
                        }
                        self.set_banner_with_action(
                            window,
                            &message,
                            false,
                            BannerAction::CancelImageRecognition,
                        );
                    }
                }
                VisionEvent::Recognized {
                    request_id,
                    source,
                    image,
                    result,
                } => {
                    if let Some(from_editor) = self
                        .active_vision
                        .as_ref()
                        .filter(|active| active.request_id == request_id)
                        .map(|active| active.from_editor)
                    {
                        self.active_vision = None;
                        self.board_editor_state.set_vision_busy(None);
                        let opened = source.clone();
                        self.dispatch(
                            window,
                            Action::ImageRecognitionCompleted {
                                source,
                                image,
                                result,
                                allow_fast_paste: !from_editor,
                            },
                        );
                        self.show_files_left_out_of(&opened, window);
                    }
                }
                VisionEvent::RecognizedSeveral {
                    request_id,
                    source,
                    image,
                    mut results,
                } => {
                    let Some(active) = self
                        .active_vision
                        .take_if(|active| active.request_id == request_id)
                    else {
                        continue;
                    };
                    self.board_editor_state.set_vision_busy(None);
                    let opened = source.clone();
                    let count = results.len();
                    if active.from_editor && count > 0 {
                        // The editor holds one position. The list is opened from the main window.
                        self.dispatch(
                            window,
                            Action::ImageRecognitionCompleted {
                                source,
                                image,
                                result: Box::new(results.swap_remove(0)),
                                allow_fast_paste: false,
                            },
                        );
                        self.board_editor_state.extend_notice(&format!(
                            "first of {count} boards, paste the picture in the main window for all"
                        ));
                        self.sync_board_editor_if_visible();
                    } else {
                        self.dispatch(
                            window,
                            Action::PictureBoardsRecognized {
                                source,
                                image,
                                results,
                            },
                        );
                    }
                    self.show_files_left_out_of(&opened, window);
                }
                VisionEvent::Failed {
                    request_id,
                    source,
                    image,
                    board_not_found,
                    error,
                } => {
                    if self
                        .active_vision
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_vision = None;
                        self.board_editor_state.set_vision_busy(None);
                        let opened = source.clone();
                        if board_not_found && let Some(decoded) = image {
                            self.dispatch(
                                window,
                                Action::ImageBoardNotFound {
                                    source,
                                    image: decoded,
                                    error,
                                },
                            );
                        } else {
                            if self.board_editor_visible {
                                self.board_editor_state.set_notice(error.clone(), true);
                                if let Some(editor_win) = self
                                    .board_editor_window
                                    .as_ref()
                                    .and_then(slint::Weak::upgrade)
                                {
                                    self.sync_board_editor_metadata(&editor_win);
                                    self.sync_board_editor_vision(&editor_win);
                                }
                            }
                            self.dispatch(window, Action::ImageRecognitionFailed(error));
                        }
                        self.show_files_left_out_of(&opened, window);
                    }
                }
            }
        }
    }
}
