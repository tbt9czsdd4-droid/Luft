//! Stage 1: Classical 2D chessboard localization from screenshots and diagrams.
//!
//! Pipeline:
//! 1. Grayscale conversion + aspect-preserving downscale (capped at 1024 px on the long edge)
//!    with an O(1) integral image and Sobel gradient maps (`|gx|`, `|gy|`).
//! 2. Multi-cue 1D periodic 7-line grid proposals over full-image and band projections of both
//!    Sobel edges and 2D X-junction saddle responses, plus tight-crop proposals and single-axis
//!    square reconstruction.
//! 3. Piece-resistant corner-patch checkerboard scoring (112 signed adjacent-square transitions,
//!    trimmed light/dark parity separation, internal 7x7 grid sharpness), 1-tile parity repair,
//!    sub-grid extent arbitration, and pixel-level boundary refinement.

use crate::{BoardRect, MIN_IMAGE_SIDE, RgbaImage, VisionError};

const MAX_WORK_SIDE: u32 = 1024;
const MIN_SQUARE_PX: f32 = 8.0;
const MAX_ASPECT_RATIO: f32 = 1.15;
const MIN_ACCEPT_CONFIDENCE: f32 = 0.45;
/// Most boards read from one picture.
const MAX_BOARDS: usize = 30;
/// Boards smaller than this part of the largest one in the picture are only previews.
const MIN_SAME_SIZE: f32 = 0.7;
/// Part of a board that may lie on another one, for borders that are a little too wide.
const MAX_SHARED_PART: f32 = 0.05;

/// Detected luminance parity of the top-left square (`a8` when White is at bottom, `h1` when Black is).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckerboardPolarity {
    /// Standard chessboard parity: top-left square is lighter than its orthogonal neighbors.
    LightTopLeft,
    /// Inverted parity: top-left square is darker than its orthogonal neighbors.
    DarkTopLeft,
}

/// Scored localization candidate in original image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoardCandidate {
    pub rect: BoardRect,
    pub confidence: f32,
    pub polarity: CheckerboardPolarity,
}

/// Output of Stage 1 board localization.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalizationResult {
    /// Best localized 8x8 board rectangle in original image coordinates.
    pub rect: BoardRect,
    /// Confidence score in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Detected checkerboard parity of the top-left square.
    pub polarity: CheckerboardPolarity,
    /// Runner-up non-overlapping candidates (for diagnostics/debugging).
    pub alternates: Vec<BoardCandidate>,
}

/// Locate an axis-aligned 2D 8x8 chessboard inside `image`.
pub fn localize_board(image: &RgbaImage) -> Result<LocalizationResult, VisionError> {
    let work = WorkImage::for_search(image)?;
    let unique = search(&work, &[]);
    let best = accept_best(&unique)?;
    let alternates = unique
        .iter()
        .skip(1)
        .take(3)
        .filter(|c| c.final_confidence >= 0.30)
        .map(|c| c.in_original(&work, image))
        .collect();
    let BoardCandidate {
        rect,
        confidence,
        polarity,
    } = best.in_original(&work, image);
    Ok(LocalizationResult {
        rect,
        confidence,
        polarity,
        alternates,
    })
}

/// Locate every chessboard in `image`, in reading order.
///
/// Each has to pass the same checks as in [`localize_board`]. Only boards of about the size of the
/// largest one count, so that small previews beside a board do not.
pub fn localize_boards(image: &RgbaImage) -> Result<Vec<BoardCandidate>, VisionError> {
    let mut work = WorkImage::for_search(image)?;
    let mut candidates = search(&work, &[]);
    let mut boards = vec![accept_best(&candidates)?];
    let mut hidden = 0;
    loop {
        for candidate in candidates {
            let fits = |board: ScoredBox| board.is_board() && !board.rect.touches_any(&boards);
            if boards.len() < MAX_BOARDS && fits(candidate) {
                let settled = settle(&work, candidate);
                if fits(settled) {
                    boards.push(settled);
                }
            }
        }
        if hidden == boards.len() || boards.len() == MAX_BOARDS {
            break;
        }
        // What is found hides weaker boards, so look again without it.
        for board in &boards[hidden..] {
            work.hide(board.rect);
        }
        hidden = boards.len();
        candidates = search(&work, &boards);
    }
    let largest = boards.iter().map(|board| board.rect.w).fold(0.0, f32::max);
    let mut boards: Vec<BoardCandidate> = boards
        .iter()
        .filter(|board| board.rect.w >= MIN_SAME_SIZE * largest)
        .map(|board| board.in_original(&work, image))
        .collect();
    sort_for_reading(&mut boards);
    Ok(boards)
}

/// The most likely places of boards that do not touch those in `found`, the best one first.
fn search(work: &WorkImage, found: &[ScoredBox]) -> Vec<ScoredBox> {
    let mut scored: Vec<ScoredBox> = propose_candidates(work)
        .into_iter()
        .filter(|rect| !rect.touches_any(found))
        .filter_map(|rect| evaluate_box(work, rect))
        .collect();

    // Sort descending by raw score and deduplicate before expensive local refinement.
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut seeds: Vec<ScoredBox> = Vec::new();
    for ev in scored {
        if seeds.len() >= 14 {
            break;
        }
        if seeds
            .iter()
            .all(|existing| existing.rect.iou(ev.rect) < 0.72)
        {
            seeds.push(ev);
        }
    }

    // Refine top seeds: 1-tile parity repair, sub-grid extent arbitration, and pixel polish.
    let mut refined: Vec<ScoredBox> = seeds
        .into_iter()
        .map(|seed| refine_candidate(work, seed))
        .collect();
    refined.sort_by(|a, b| b.final_confidence.total_cmp(&a.final_confidence));

    // Deduplicate refined candidates.
    let mut unique: Vec<ScoredBox> = Vec::new();
    for ev in refined {
        if unique.iter().all(|u| u.rect.iou(ev.rect) < 0.55) {
            unique.push(ev);
        }
    }
    unique
}

/// The first of the sorted `candidates`, if it is a board.
fn accept_best(candidates: &[ScoredBox]) -> Result<ScoredBox, VisionError> {
    match candidates.first() {
        Some(best) if best.is_board() => Ok(*best),
        best => Err(VisionError::BoardNotFound {
            best_score: best.map_or(0.0, |best| best.final_confidence),
        }),
    }
}

/// Sort boards as a reader goes through them.
///
/// Boards side by side at the same height are a grid and are read row by row. Otherwise they stand
/// in columns of text, which are read one after the other.
fn sort_for_reading(boards: &mut [BoardCandidate]) {
    let same_column = |a: BoardRect, b: BoardRect| a.x.abs_diff(b.x) * 2 < a.width.min(b.width);
    let same_row = |a: BoardRect, b: BoardRect| a.y.abs_diff(b.y) * 5 < a.height.min(b.height);
    let rects: Vec<BoardRect> = boards.iter().map(|board| board.rect).collect();
    let with_neighbour = rects
        .iter()
        .filter(|a| {
            rects
                .iter()
                .any(|b| same_row(**a, *b) && !same_column(**a, *b))
        })
        .count();
    let grid = with_neighbour * 2 >= rects.len();

    // Sorting by the first board of a row or column keeps small shifts from mixing them up.
    boards.sort_by_key(|board| if grid { board.rect.y } else { board.rect.x });
    let mut start = 0;
    while start < boards.len() {
        let head = boards[start].rect;
        let len = boards[start..]
            .iter()
            .take_while(|board| {
                if grid {
                    same_row(head, board.rect)
                } else {
                    same_column(head, board.rect)
                }
            })
            .count()
            .max(1);
        boards[start..start + len].sort_by_key(
            |board| {
                if grid { board.rect.x } else { board.rect.y }
            },
        );
        start += len;
    }
}

/// Floating-point bounding box in working-resolution pixel coordinates.
#[derive(Debug, Clone, Copy)]
struct FRect {
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
}

impl FRect {
    fn x1(self) -> f32 {
        self.x0 + self.w
    }

    fn y1(self) -> f32 {
        self.y0 + self.h
    }

    fn iou(self, other: Self) -> f32 {
        let ix0 = self.x0.max(other.x0);
        let iy0 = self.y0.max(other.y0);
        let ix1 = self.x1().min(other.x1());
        let iy1 = self.y1().min(other.y1());
        let iw = (ix1 - ix0).max(0.0);
        let ih = (iy1 - iy0).max(0.0);
        let inter = iw * ih;
        if inter <= 0.0 {
            return 0.0;
        }
        let union = self.w * self.h + other.w * other.h - inter;
        if union <= 0.0 { 0.0 } else { inter / union }
    }

    /// Whether more than a small edge lies on one of `boards`.
    fn touches_any(self, boards: &[ScoredBox]) -> bool {
        boards.iter().any(|board| {
            let other = board.rect;
            let width = self.x1().min(other.x1()) - self.x0.max(other.x0);
            let height = self.y1().min(other.y1()) - self.y0.max(other.y0);
            let smaller = (self.w * self.h).min(other.w * other.h);
            width > 0.0 && height > 0.0 && width * height > MAX_SHARED_PART * smaller
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct ScoredBox {
    rect: FRect,
    /// Pre-penalty structural score used during search/polishing.
    score: f32,
    /// Final calibrated confidence in `[0.0, 1.0]`.
    final_confidence: f32,
    polarity: CheckerboardPolarity,
    passes_gates: bool,
}

impl ScoredBox {
    fn is_board(&self) -> bool {
        self.passes_gates && self.final_confidence >= MIN_ACCEPT_CONFIDENCE
    }

    fn in_original(&self, work: &WorkImage, image: &RgbaImage) -> BoardCandidate {
        BoardCandidate {
            rect: map_to_original(work, self.rect, image.width(), image.height()),
            confidence: self.final_confidence,
            polarity: self.polarity,
        }
    }
}

/// Precomputed grayscale working image, integral image, Sobel maps, and X-junction saddle map.
struct WorkImage {
    width: usize,
    height: usize,
    scale_x: f32,
    scale_y: f32,
    /// Integral image of `luma` with stride `width + 1` and `(height + 1)` rows.
    integral: Vec<f64>,
    abs_gx: Vec<f32>,
    abs_gy: Vec<f32>,
    saddle: Vec<f32>,
}

impl WorkImage {
    fn for_search(image: &RgbaImage) -> Result<Self, VisionError> {
        if image.width() < MIN_IMAGE_SIDE || image.height() < MIN_IMAGE_SIDE {
            return Err(VisionError::ImageTooSmall {
                width: image.width(),
                height: image.height(),
                min_side: MIN_IMAGE_SIDE,
            });
        }
        Ok(Self::from_rgba(image))
    }

    /// Remove the lines of a board that was found, so that they propose no more places.
    fn hide(&mut self, rect: FRect) {
        // The border of the board is just outside.
        let margin = rect.w / 32.0;
        let x0 = (rect.x0 - margin).max(0.0) as usize;
        let y0 = (rect.y0 - margin).max(0.0) as usize;
        let x1 = ((rect.x1() + margin).ceil() as usize).min(self.width);
        let y1 = ((rect.y1() + margin).ceil() as usize).min(self.height);
        for map in [&mut self.abs_gx, &mut self.abs_gy, &mut self.saddle] {
            for row in map.chunks_exact_mut(self.width).take(y1).skip(y0) {
                row[x0..x1].fill(0.0);
            }
        }
    }

    fn from_rgba(image: &RgbaImage) -> Self {
        let orig_w = image.width();
        let orig_h = image.height();
        let long_side = orig_w.max(orig_h);

        let (work_w, work_h) = if long_side <= MAX_WORK_SIDE {
            (orig_w as usize, orig_h as usize)
        } else {
            let scale = MAX_WORK_SIDE as f32 / long_side as f32;
            (
                ((orig_w as f32 * scale).round() as usize).max(MIN_IMAGE_SIDE as usize),
                ((orig_h as f32 * scale).round() as usize).max(MIN_IMAGE_SIDE as usize),
            )
        };

        let scale_x = orig_w as f32 / work_w as f32;
        let scale_y = orig_h as f32 / work_h as f32;
        let mut luma = vec![0.0_f32; work_w * work_h];
        let rgba = image.as_rgba();

        if work_w == orig_w as usize && work_h == orig_h as usize {
            for (dst, px) in luma.iter_mut().zip(rgba.as_chunks::<4>().0.iter()) {
                *dst = rgba_to_luma(px[0], px[1], px[2], px[3]);
            }
        } else {
            // Area-average downsample directly into luma buffer.
            for wy in 0..work_h {
                let oy0 = ((wy as f32 * scale_y).floor() as usize).min(orig_h as usize - 1);
                let oy1 =
                    (((wy + 1) as f32 * scale_y).ceil() as usize).clamp(oy0 + 1, orig_h as usize);
                for wx in 0..work_w {
                    let ox0 = ((wx as f32 * scale_x).floor() as usize).min(orig_w as usize - 1);
                    let ox1 = (((wx + 1) as f32 * scale_x).ceil() as usize)
                        .clamp(ox0 + 1, orig_w as usize);
                    let mut acc = 0.0_f32;
                    let mut count = 0_u32;
                    for oy in oy0..oy1 {
                        let row_off = oy * orig_w as usize;
                        for ox in ox0..ox1 {
                            let idx = (row_off + ox) * 4;
                            acc += rgba_to_luma(
                                rgba[idx],
                                rgba[idx + 1],
                                rgba[idx + 2],
                                rgba[idx + 3],
                            );
                            count += 1;
                        }
                    }
                    luma[wy * work_w + wx] = acc / count.max(1) as f32;
                }
            }
        }

        // Build integral image (width + 1) x (height + 1).
        let stride = work_w + 1;
        let mut integral = vec![0.0_f64; stride * (work_h + 1)];
        for y in 0..work_h {
            let mut row_sum = 0.0_f64;
            for x in 0..work_w {
                row_sum += f64::from(luma[y * work_w + x]);
                integral[(y + 1) * stride + (x + 1)] = integral[y * stride + (x + 1)] + row_sum;
            }
        }

        // Compute Sobel |gx| and |gy|.
        let mut abs_gx = vec![0.0_f32; work_w * work_h];
        let mut abs_gy = vec![0.0_f32; work_w * work_h];
        for y in 1..work_h.saturating_sub(1) {
            let rm = (y - 1) * work_w;
            let r0 = y * work_w;
            let rp = (y + 1) * work_w;
            for x in 1..work_w.saturating_sub(1) {
                let gx = (luma[rm + x + 1] + 2.0 * luma[r0 + x + 1] + luma[rp + x + 1])
                    - (luma[rm + x - 1] + 2.0 * luma[r0 + x - 1] + luma[rp + x - 1]);
                let gy = (luma[rp + x - 1] + 2.0 * luma[rp + x] + luma[rp + x + 1])
                    - (luma[rm + x - 1] + 2.0 * luma[rm + x] + luma[rm + x + 1]);
                abs_gx[r0 + x] = gx.abs() * 0.25;
                abs_gy[r0 + x] = gy.abs() * 0.25;
            }
        }

        // Compute 2D X-junction saddle response via O(1) integral lookups at radii 4 and 7.
        let mut saddle = vec![0.0_f32; work_w * work_h];
        let radii = [4_usize, 7_usize];
        for &r in &radii {
            if work_w <= 2 * r + 2 || work_h <= 2 * r + 2 {
                continue;
            }
            let area = (r * r) as f64;
            for y in r..(work_h - r) {
                for x in r..(work_w - r) {
                    let tl = integral_sum(&integral, stride, x - r, y - r, x, y);
                    let tr = integral_sum(&integral, stride, x, y - r, x + r, y);
                    let bl = integral_sum(&integral, stride, x - r, y, x, y + r);
                    let br = integral_sum(&integral, stride, x, y, x + r, y + r);
                    let resp = ((tl + br - tr - bl) / area).abs() as f32;
                    let idx = y * work_w + x;
                    if resp > saddle[idx] {
                        saddle[idx] = resp;
                    }
                }
            }
        }

        Self {
            width: work_w,
            height: work_h,
            scale_x,
            scale_y,
            integral,
            abs_gx,
            abs_gy,
            saddle,
        }
    }

    #[inline]
    fn rect_mean(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        let cx0 = x0.min(self.width);
        let cx1 = x1.min(self.width);
        let cy0 = y0.min(self.height);
        let cy1 = y1.min(self.height);
        if cx1 <= cx0 || cy1 <= cy0 {
            return 0.0;
        }
        let sum = integral_sum(&self.integral, self.width + 1, cx0, cy0, cx1, cy1);
        let area = ((cx1 - cx0) * (cy1 - cy0)) as f64;
        (sum / area) as f32
    }
}

#[inline]
fn rgba_to_luma(r: u8, g: u8, b: u8, a: u8) -> f32 {
    let raw = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if a == 255 {
        raw
    } else {
        let alpha = f32::from(a) / 255.0;
        raw * alpha + 128.0 * (1.0 - alpha)
    }
}

#[inline]
fn integral_sum(
    integral: &[f64],
    stride: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> f64 {
    integral[y1 * stride + x1] - integral[y0 * stride + x1] - integral[y1 * stride + x0]
        + integral[y0 * stride + x0]
}

#[derive(Debug, Clone, Copy)]
struct Grid1D {
    start: f32,
    step: f32,
    score: f32,
}

fn propose_candidates(work: &WorkImage) -> Vec<FRect> {
    let w = work.width as f32;
    let h = work.height as f32;
    let mut boxes: Vec<FRect> = Vec::new();

    // 1. Tight-crop whole-image candidates (and small border-inset variants) when nearly square.
    let img_aspect = w / h;
    if (1.0 / MAX_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&img_aspect) {
        for inset_frac in [0.0_f32, 0.015, 0.03, 0.05] {
            let ix = w * inset_frac;
            let iy = h * inset_frac;
            let bw = w - 2.0 * ix;
            let bh = h - 2.0 * iy;
            if bw >= 8.0 * MIN_SQUARE_PX && bh >= 8.0 * MIN_SQUARE_PX {
                boxes.push(FRect {
                    x0: ix,
                    y0: iy,
                    w: bw,
                    h: bh,
                });
            }
        }
    }

    // 2. Collect 1D periodic 7-line grid proposals across full-image and regional bands.
    let x_bands: [(f32, f32); 4] = [(0.0, 1.0), (0.0, 0.58), (0.21, 0.79), (0.42, 1.0)];
    let y_bands: [(f32, f32); 4] = [(0.0, 1.0), (0.0, 0.58), (0.21, 0.79), (0.42, 1.0)];

    let mut x_grids: Vec<Grid1D> = Vec::new();
    let mut y_grids: Vec<Grid1D> = Vec::new();

    for (fy0, fy1) in x_bands {
        let ry0 = (fy0 * h).round() as usize;
        let ry1 = (fy1 * h).round() as usize;
        if ry1 <= ry0 + 16 {
            continue;
        }
        let prof_sobel = project_x(&work.abs_gx, work.width, ry0, ry1);
        let prof_saddle = project_x(&work.saddle, work.width, ry0, ry1);
        x_grids.extend(find_1d_grids(&prof_saddle, 4));
        x_grids.extend(find_1d_grids(&prof_sobel, 4));
    }

    for (fx0, fx1) in y_bands {
        let rx0 = (fx0 * w).round() as usize;
        let rx1 = (fx1 * w).round() as usize;
        if rx1 <= rx0 + 16 {
            continue;
        }
        let prof_sobel = project_y(&work.abs_gy, work.width, work.height, rx0, rx1);
        let prof_saddle = project_y(&work.saddle, work.width, work.height, rx0, rx1);
        y_grids.extend(find_1d_grids(&prof_saddle, 4));
        y_grids.extend(find_1d_grids(&prof_sobel, 4));
    }

    let x_grids = dedup_1d_grids(x_grids, 14);
    let y_grids = dedup_1d_grids(y_grids, 14);

    // 3. Pair compatible X and Y 1D grids.
    for gx in &x_grids {
        for gy in &y_grids {
            let ratio = gx.step / gy.step;
            if (1.0 / MAX_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&ratio) {
                let bw = gx.step * 8.0;
                let bh = gy.step * 8.0;
                if gx.start >= -0.5 * gx.step
                    && gy.start >= -0.5 * gy.step
                    && gx.start + bw <= w + 0.5 * gx.step
                    && gy.start + bh <= h + 0.5 * gy.step
                {
                    boxes.push(clamp_frect(
                        FRect {
                            x0: gx.start,
                            y0: gy.start,
                            w: bw,
                            h: bh,
                        },
                        w,
                        h,
                    ));
                }
            }
        }
    }

    // 4. Single-axis square reconstruction: reconstruct Y from top X grids and X from top Y grids.
    for gx in x_grids.iter().take(6) {
        if let Some(reconstructed) = reconstruct_y_from_x(work, gx.start, gx.step) {
            boxes.push(reconstructed);
        }
    }
    for gy in y_grids.iter().take(6) {
        if let Some(reconstructed) = reconstruct_x_from_y(work, gy.start, gy.step) {
            boxes.push(reconstructed);
        }
    }

    // 5. Coarse saddle-hotspot localization fallback (catches small boards in big cluttered screens).
    if let Some(hotspot_boxes) = propose_saddle_hotspots(work) {
        boxes.extend(hotspot_boxes);
    }

    boxes
}

fn project_x(map: &[f32], width: usize, y0: usize, y1: usize) -> Vec<f32> {
    let mut prof = vec![0.0_f32; width];
    let rows = (y1 - y0).max(1) as f32;
    for y in y0..y1 {
        let row = &map[y * width..(y + 1) * width];
        for (dst, &v) in prof.iter_mut().zip(row.iter()) {
            *dst += v;
        }
    }
    for v in &mut prof {
        *v /= rows;
    }
    smooth_1d(&prof)
}

fn project_y(map: &[f32], width: usize, height: usize, x0: usize, x1: usize) -> Vec<f32> {
    let mut prof = vec![0.0_f32; height];
    let cols = (x1 - x0).max(1) as f32;
    for (y, dst) in prof.iter_mut().enumerate() {
        let row = &map[y * width..(y + 1) * width];
        let mut sum = 0.0_f32;
        for &v in &row[x0..x1] {
            sum += v;
        }
        *dst = sum / cols;
    }
    smooth_1d(&prof)
}

fn smooth_1d(src: &[f32]) -> Vec<f32> {
    let n = src.len();
    if n < 3 {
        return src.to_vec();
    }
    let mut out = vec![0.0_f32; n];
    out[0] = 0.75 * src[0] + 0.25 * src[1];
    for i in 1..(n - 1) {
        out[i] = 0.25 * src[i - 1] + 0.50 * src[i] + 0.25 * src[i + 1];
    }
    out[n - 1] = 0.25 * src[n - 2] + 0.75 * src[n - 1];
    out
}

/// Find top periodic 7-internal-line sequences `(start, step)` in a 1D profile.
fn find_1d_grids(profile: &[f32], max_results: usize) -> Vec<Grid1D> {
    let len = profile.len();
    let max_step = len as f32 / 8.0;
    if max_step < MIN_SQUARE_PX {
        return Vec::new();
    }

    let mean = profile.iter().copied().sum::<f32>() / len.max(1) as f32;
    if mean <= 1e-4 {
        return Vec::new();
    }

    let mut raw: Vec<Grid1D> = Vec::new();
    let mut step = MIN_SQUARE_PX;
    while step <= max_step + 0.5 {
        let s = step.min(max_step);
        let board_span = 8.0 * s;
        let max_start = (len as f32 - board_span).max(0.0);
        let stride = (s * 0.10).clamp(1.0, 4.0);

        let mut best_for_step = Grid1D {
            start: 0.0,
            step: s,
            score: 0.0,
        };

        let mut start = 0.0_f32;
        while start <= max_start + 0.5 {
            let st = start.min(max_start);
            let sc = score_1d_comb(profile, st, s);
            if sc > best_for_step.score {
                best_for_step = Grid1D {
                    start: st,
                    step: s,
                    score: sc,
                };
            }
            if max_start <= 0.5 {
                break;
            }
            start += stride;
        }

        if best_for_step.score > 0.15 {
            raw.push(best_for_step);
        }

        let next_step = s * 1.022;
        step = if next_step - s < 0.5 {
            s + 0.5
        } else {
            next_step
        };
        if s >= max_step {
            break;
        }
    }

    raw.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Refine top distinct 1D grids locally.
    let mut refined: Vec<Grid1D> = Vec::new();
    for cand in raw {
        if refined.len() >= max_results * 2 {
            break;
        }
        let overlaps = refined.iter().any(|existing| {
            (existing.start - cand.start).abs() < 0.45 * existing.step.max(cand.step)
                && (existing.step - cand.step).abs() / existing.step.max(cand.step) < 0.08
        });
        if overlaps {
            continue;
        }
        let polished = refine_1d_grid(profile, cand);
        refined.push(polished);
    }

    refined.sort_by(|a, b| b.score.total_cmp(&a.score));
    refined.truncate(max_results);
    refined
}

fn score_1d_comb(profile: &[f32], start: f32, step: f32) -> f32 {
    let n = profile.len();
    let mut lines = [0.0_f32; 7];
    let mut mids = [0.0_f32; 8];

    for (k, slot) in lines.iter_mut().enumerate() {
        let pos = (start + (k + 1) as f32 * step).round() as isize;
        let lo = (pos - 1).clamp(0, n as isize - 1) as usize;
        let hi = (pos + 1).clamp(0, n as isize - 1) as usize;
        let mut local_max = 0.0_f32;
        for &v in &profile[lo..=hi] {
            if v > local_max {
                local_max = v;
            }
        }
        *slot = local_max;
    }

    for (k, slot) in mids.iter_mut().enumerate() {
        let pos = (start + (k as f32 + 0.5) * step).round() as isize;
        let idx = pos.clamp(0, n as isize - 1) as usize;
        *slot = profile[idx];
    }

    // Cap outlier peaks at 2x median of the 7 internal lines so one giant UI border cannot spoof 7 lines.
    let mut sorted_lines = lines;
    sorted_lines.sort_by(f32::total_cmp);
    let med_line = sorted_lines[3];
    if med_line <= 1e-4 {
        return 0.0;
    }
    let cap = med_line * 2.0;
    let capped_line_mean = lines.iter().map(|&v| v.min(cap)).sum::<f32>() / 7.0;

    let mut sorted_mids = mids;
    sorted_mids.sort_by(f32::total_cmp);
    let med_mid = 0.5 * (sorted_mids[3] + sorted_mids[4]);

    let contrast = (capped_line_mean - 0.60 * med_mid).max(0.0);
    let ratio = capped_line_mean / (med_mid + 0.35 * med_line + 1e-4);

    // Require at least 5 of 7 internal lines to be significantly above midpoint level.
    let active_lines = lines.iter().filter(|&&v| v > med_mid * 1.15).count() as f32 / 7.0;
    contrast * ratio.min(4.0) * active_lines
}

fn refine_1d_grid(profile: &[f32], seed: Grid1D) -> Grid1D {
    let max_step = profile.len() as f32 / 8.0;
    let mut best = seed;

    for ds in [-0.75_f32, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75] {
        let s = (seed.step + ds).clamp(MIN_SQUARE_PX, max_step);
        let max_start = (profile.len() as f32 - 8.0 * s).max(0.0);
        for dx in [-2.0_f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0] {
            let st = (seed.start + dx).clamp(0.0, max_start);
            let sc = score_1d_comb(profile, st, s);
            if sc > best.score {
                best = Grid1D {
                    start: st,
                    step: s,
                    score: sc,
                };
            }
        }
    }

    best
}

fn dedup_1d_grids(mut grids: Vec<Grid1D>, limit: usize) -> Vec<Grid1D> {
    grids.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out: Vec<Grid1D> = Vec::new();
    for g in grids {
        if out.len() >= limit {
            break;
        }
        let dup = out.iter().any(|existing| {
            (existing.start - g.start).abs() < 0.35 * existing.step.max(g.step)
                && (existing.step - g.step).abs() / existing.step.max(g.step) < 0.05
        });
        if !dup {
            out.push(g);
        }
    }
    out
}

/// Single-axis square reconstruction: given a clean X grid `(x0, step)`, slide `y0` to locate the board.
fn reconstruct_y_from_x(work: &WorkImage, x0: f32, step: f32) -> Option<FRect> {
    let board = 8.0 * step;
    if board > work.height as f32 + 0.5 * step || board > work.width as f32 + 0.5 * step {
        return None;
    }
    let max_y = (work.height as f32 - board).max(0.0);
    let stride = (step * 0.20).clamp(2.0, 8.0);

    let mut best_y = 0.0_f32;
    let mut best_score = 0.0_f32;

    let mut y = 0.0_f32;
    while y <= max_y + 0.5 {
        let cy = y.min(max_y);
        let rect = clamp_frect(
            FRect {
                x0,
                y0: cy,
                w: board,
                h: board,
            },
            work.width as f32,
            work.height as f32,
        );
        let sc = quick_checkerboard_score(work, rect);
        if sc > best_score {
            best_score = sc;
            best_y = cy;
        }
        if max_y <= 0.5 {
            break;
        }
        y += stride;
    }

    if best_score < 0.20 {
        return None;
    }

    // Fine sweep around best_y.
    let mut refined_y = best_y;
    for dy in (-4..=4).map(|k| k as f32 * (stride * 0.25).max(1.0)) {
        let cy = (best_y + dy).clamp(0.0, max_y);
        let rect = clamp_frect(
            FRect {
                x0,
                y0: cy,
                w: board,
                h: board,
            },
            work.width as f32,
            work.height as f32,
        );
        let sc = quick_checkerboard_score(work, rect);
        if sc > best_score {
            best_score = sc;
            refined_y = cy;
        }
    }

    Some(clamp_frect(
        FRect {
            x0,
            y0: refined_y,
            w: board,
            h: board,
        },
        work.width as f32,
        work.height as f32,
    ))
}

/// Single-axis square reconstruction: given a clean Y grid `(y0, step)`, slide `x0` to locate the board.
fn reconstruct_x_from_y(work: &WorkImage, y0: f32, step: f32) -> Option<FRect> {
    let board = 8.0 * step;
    if board > work.width as f32 + 0.5 * step || board > work.height as f32 + 0.5 * step {
        return None;
    }
    let max_x = (work.width as f32 - board).max(0.0);
    let stride = (step * 0.20).clamp(2.0, 8.0);

    let mut best_x = 0.0_f32;
    let mut best_score = 0.0_f32;

    let mut x = 0.0_f32;
    while x <= max_x + 0.5 {
        let cx = x.min(max_x);
        let rect = clamp_frect(
            FRect {
                x0: cx,
                y0,
                w: board,
                h: board,
            },
            work.width as f32,
            work.height as f32,
        );
        let sc = quick_checkerboard_score(work, rect);
        if sc > best_score {
            best_score = sc;
            best_x = cx;
        }
        if max_x <= 0.5 {
            break;
        }
        x += stride;
    }

    if best_score < 0.20 {
        return None;
    }

    let mut refined_x = best_x;
    for dx in (-4..=4).map(|k| k as f32 * (stride * 0.25).max(1.0)) {
        let cx = (best_x + dx).clamp(0.0, max_x);
        let rect = clamp_frect(
            FRect {
                x0: cx,
                y0,
                w: board,
                h: board,
            },
            work.width as f32,
            work.height as f32,
        );
        let sc = quick_checkerboard_score(work, rect);
        if sc > best_score {
            best_score = sc;
            refined_x = cx;
        }
    }

    Some(clamp_frect(
        FRect {
            x0: refined_x,
            y0,
            w: board,
            h: board,
        },
        work.width as f32,
        work.height as f32,
    ))
}

/// Locate dense X-junction saddle clusters to catch smaller boards inside busy full-screen shots.
fn propose_saddle_hotspots(work: &WorkImage) -> Option<Vec<FRect>> {
    let cell = 16_usize;
    let gw = work.width / cell;
    let gh = work.height / cell;
    if gw < 6 || gh < 6 {
        return None;
    }

    let mut grid = vec![0.0_f32; gw * gh];
    let mut max_val = 0.0_f32;
    for gy in 0..gh {
        for gx in 0..gw {
            let mut sum = 0.0_f32;
            for dy in 0..cell {
                let row = (gy * cell + dy) * work.width;
                for dx in 0..cell {
                    sum += work.saddle[row + gx * cell + dx];
                }
            }
            let avg = sum / (cell * cell) as f32;
            grid[gy * gw + gx] = avg;
            if avg > max_val {
                max_val = avg;
            }
        }
    }
    if max_val < 4.0 {
        return None;
    }

    // Threshold cells above 35% of max saddle density and extract the bounding box of active cells
    // around the highest-energy 4x4 window.
    let mut best_wx = 0_usize;
    let mut best_wy = 0_usize;
    let mut best_win = 0.0_f32;
    for gy in 0..=(gh - 4) {
        for gx in 0..=(gw - 4) {
            let mut s = 0.0_f32;
            for dy in 0..4 {
                for dx in 0..4 {
                    s += grid[(gy + dy) * gw + (gx + dx)];
                }
            }
            if s > best_win {
                best_win = s;
                best_wx = gx;
                best_wy = gy;
            }
        }
    }

    let thresh = (best_win / 16.0) * 0.35;
    let mut min_x = best_wx;
    let mut max_x = best_wx + 3;
    let mut min_y = best_wy;
    let mut max_y = best_wy + 3;

    // Grow region greedily from the peak window.
    let mut changed = true;
    while changed {
        changed = false;
        if min_x > 0 && (min_y..=max_y).any(|y| grid[y * gw + (min_x - 1)] >= thresh) {
            min_x -= 1;
            changed = true;
        }
        if max_x + 1 < gw && (min_y..=max_y).any(|y| grid[y * gw + (max_x + 1)] >= thresh) {
            max_x += 1;
            changed = true;
        }
        if min_y > 0 && (min_x..=max_x).any(|x| grid[(min_y - 1) * gw + x] >= thresh) {
            min_y -= 1;
            changed = true;
        }
        if max_y + 1 < gh && (min_x..=max_x).any(|x| grid[(max_y + 1) * gw + x] >= thresh) {
            max_y += 1;
            changed = true;
        }
    }

    // Pad slightly so outer 1-square margins (which have no outer saddle corners!) are included,
    // then run local 1D projections strictly inside this region.
    let rx0 = (min_x * cell).saturating_sub(cell * 2);
    let ry0 = (min_y * cell).saturating_sub(cell * 2);
    let rx1 = ((max_x + 1) * cell + cell * 2).min(work.width);
    let ry1 = ((max_y + 1) * cell + cell * 2).min(work.height);
    if rx1 <= rx0 + 64 || ry1 <= ry0 + 64 {
        return None;
    }

    let sub_x = project_x(&work.saddle, work.width, ry0, ry1);
    let sub_y = project_y(&work.saddle, work.width, work.height, rx0, rx1);
    let gx_list = find_1d_grids(&sub_x[rx0..rx1], 3);
    let gy_list = find_1d_grids(&sub_y[ry0..ry1], 3);

    let mut out = Vec::new();
    for gx in &gx_list {
        for gy in &gy_list {
            let ratio = gx.step / gy.step;
            if (1.0 / MAX_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&ratio) {
                out.push(clamp_frect(
                    FRect {
                        x0: rx0 as f32 + gx.start,
                        y0: ry0 as f32 + gy.start,
                        w: gx.step * 8.0,
                        h: gy.step * 8.0,
                    },
                    work.width as f32,
                    work.height as f32,
                ));
            }
        }
    }
    for gx in gx_list.iter().take(2) {
        if let Some(r) = reconstruct_y_from_x(work, rx0 as f32 + gx.start, gx.step) {
            out.push(r);
        }
    }
    for gy in gy_list.iter().take(2) {
        if let Some(r) = reconstruct_x_from_y(work, ry0 as f32 + gy.start, gy.step) {
            out.push(r);
        }
    }
    Some(out)
}

/// Fast checkerboard transition score used during single-axis sliding reconstruction.
fn quick_checkerboard_score(work: &WorkImage, rect: FRect) -> f32 {
    let dx = rect.w / 8.0;
    let dy = rect.h / 8.0;
    if dx < MIN_SQUARE_PX || dy < MIN_SQUARE_PX {
        return 0.0;
    }
    let bg = sample_square_backgrounds(work, rect);
    let (even_mean, odd_mean, _, _) = parity_stats(&bg);
    let diff = even_mean - odd_mean;
    if diff.abs() < 3.0 {
        return 0.0;
    }
    let sign = if diff >= 0.0 { 1.0_f32 } else { -1.0_f32 };
    let trans_agree = adjacent_transition_agreement(&bg, sign);
    let trans_score = ((trans_agree - 0.5) * 2.0).clamp(0.0, 1.0);
    let grid = internal_grid_score(work, rect);
    0.70 * trans_score + 0.30 * grid
}

/// Piece-resistant per-square background luminance using the median of 4 inset corner patches.
fn sample_square_backgrounds(work: &WorkImage, rect: FRect) -> [[f32; 8]; 8] {
    let dx = rect.w / 8.0;
    let dy = rect.h / 8.0;
    let mut bg = [[0.0_f32; 8]; 8];

    let inset_x0 = (dx * 0.08).max(1.0);
    let inset_x1 = (dx * 0.24).max(inset_x0 + 1.0);
    let inset_y0 = (dy * 0.08).max(1.0);
    let inset_y1 = (dy * 0.24).max(inset_y0 + 1.0);

    for (r, row_out) in bg.iter_mut().enumerate() {
        let sy0 = rect.y0 + r as f32 * dy;
        let sy1 = sy0 + dy;
        let ty0 = (sy0 + inset_y0).round().max(0.0) as usize;
        let ty1 = ((sy0 + inset_y1).round().max(ty0 as f32 + 1.0) as usize).min(work.height);
        let by1 = (sy1 - inset_y0).round().max(1.0) as usize;
        let by0 = ((sy1 - inset_y1)
            .round()
            .min(by1.saturating_sub(1) as f32)
            .max(0.0)) as usize;

        for (c, cell_out) in row_out.iter_mut().enumerate() {
            let sx0 = rect.x0 + c as f32 * dx;
            let sx1 = sx0 + dx;
            let lx0 = (sx0 + inset_x0).round().max(0.0) as usize;
            let lx1 = ((sx0 + inset_x1).round().max(lx0 as f32 + 1.0) as usize).min(work.width);
            let rx1 = (sx1 - inset_x0).round().max(1.0) as usize;
            let rx0 = ((sx1 - inset_x1)
                .round()
                .min(rx1.saturating_sub(1) as f32)
                .max(0.0)) as usize;

            let mut corners = [
                work.rect_mean(lx0, ty0, lx1, ty1),
                work.rect_mean(rx0, ty0, rx1, ty1),
                work.rect_mean(lx0, by0, lx1, by1),
                work.rect_mean(rx0, by0, rx1, by1),
            ];
            corners.sort_by(f32::total_cmp);
            // Median of 4 corners resists coordinate text, wide piece bases, and arrows.
            *cell_out = 0.5 * (corners[1] + corners[2]);
        }
    }

    bg
}

/// Trimmed mean and trimmed std-dev of even (`(r+c)%2==0`) and odd (`(r+c)%2==1`) squares.
fn parity_stats(bg: &[[f32; 8]; 8]) -> (f32, f32, f32, f32) {
    let mut even = [0.0_f32; 32];
    let mut odd = [0.0_f32; 32];
    let mut ei = 0;
    let mut oi = 0;
    for (r, row) in bg.iter().enumerate() {
        for (c, &val) in row.iter().enumerate() {
            if (r + c) % 2 == 0 {
                even[ei] = val;
                ei += 1;
            } else {
                odd[oi] = val;
                oi += 1;
            }
        }
    }
    let (em, es) = trimmed_mean_std(&mut even, 4);
    let (om, os) = trimmed_mean_std(&mut odd, 4);
    (em, om, es, os)
}

fn trimmed_mean_std(vals: &mut [f32; 32], trim: usize) -> (f32, f32) {
    vals.sort_by(f32::total_cmp);
    let slice = &vals[trim..(32 - trim)];
    let n = slice.len() as f32;
    let mean = slice.iter().copied().sum::<f32>() / n;
    let var = slice.iter().map(|&v| (v - mean) * (v - mean)).sum::<f32>() / n;
    (mean, var.sqrt())
}

fn adjacent_transition_agreement(bg: &[[f32; 8]; 8], polarity_sign: f32) -> f32 {
    let mut agree = 0_u32;
    let mut total = 0_u32;
    let min_step = 2.0_f32;

    // 56 horizontal adjacent pairs.
    for (r, row) in bg.iter().enumerate() {
        for c in 0..7 {
            let expected = if (r + c) % 2 == 0 {
                polarity_sign
            } else {
                -polarity_sign
            };
            if (row[c] - row[c + 1]) * expected > min_step {
                agree += 1;
            }
            total += 1;
        }
    }

    // 56 vertical adjacent pairs.
    for r in 0..7 {
        for (c, (&top, &bot)) in bg[r].iter().zip(bg[r + 1].iter()).enumerate() {
            let expected = if (r + c) % 2 == 0 {
                polarity_sign
            } else {
                -polarity_sign
            };
            if (top - bot) * expected > min_step {
                agree += 1;
            }
            total += 1;
        }
    }

    agree as f32 / total as f32
}

/// Measure how sharply the 7 internal vertical and 7 internal horizontal lines align with Sobel peaks.
fn internal_grid_score(work: &WorkImage, rect: FRect) -> f32 {
    let dx = rect.w / 8.0;
    let dy = rect.h / 8.0;
    let x0 = rect.x0.round().clamp(0.0, (work.width - 1) as f32) as usize;
    let x1 = rect.x1().round().clamp((x0 + 1) as f32, work.width as f32) as usize;
    let y0 = rect.y0.round().clamp(0.0, (work.height - 1) as f32) as usize;
    let y1 = rect.y1().round().clamp((y0 + 1) as f32, work.height as f32) as usize;

    let offset_x = (dx * 0.22).round().max(2.0) as isize;
    let offset_y = (dy * 0.22).round().max(2.0) as isize;

    let mut line_ratios = 0.0_f32;
    let mut sharp_lines = 0_u32;

    // 7 internal vertical lines.
    for k in 1..=7 {
        let lx = (rect.x0 + k as f32 * dx).round() as isize;
        let peak = column_band_peak(&work.abs_gx, work.width, lx, y0, y1);
        let left_ref = column_band_mean(&work.abs_gx, work.width, lx - offset_x, y0, y1);
        let right_ref = column_band_mean(&work.abs_gx, work.width, lx + offset_x, y0, y1);
        let bg = 0.5 * (left_ref + right_ref);
        let ratio = peak / (bg + 1.5);
        if peak > 2.5 && ratio > 1.20 {
            sharp_lines += 1;
        }
        line_ratios += ((ratio - 1.0) / 2.2).clamp(0.0, 1.0);
    }

    // 7 internal horizontal lines.
    for k in 1..=7 {
        let ly = (rect.y0 + k as f32 * dy).round() as isize;
        let peak = row_band_peak(&work.abs_gy, work.width, work.height, ly, x0, x1);
        let top_ref = row_band_mean(&work.abs_gy, work.width, work.height, ly - offset_y, x0, x1);
        let bot_ref = row_band_mean(&work.abs_gy, work.width, work.height, ly + offset_y, x0, x1);
        let bg = 0.5 * (top_ref + bot_ref);
        let ratio = peak / (bg + 1.5);
        if peak > 2.5 && ratio > 1.20 {
            sharp_lines += 1;
        }
        line_ratios += ((ratio - 1.0) / 2.2).clamp(0.0, 1.0);
    }

    let mean_ratio_score = line_ratios / 14.0;
    let coverage = sharp_lines as f32 / 14.0;
    0.55 * mean_ratio_score + 0.45 * coverage
}

fn column_band_peak(map: &[f32], width: usize, x: isize, y0: usize, y1: usize) -> f32 {
    let mut best = 0.0_f32;
    for dx in -1..=1 {
        let v = column_band_mean(map, width, x + dx, y0, y1);
        if v > best {
            best = v;
        }
    }
    best
}

fn column_band_mean(map: &[f32], width: usize, x: isize, y0: usize, y1: usize) -> f32 {
    let cx = x.clamp(0, width as isize - 1) as usize;
    let mut sum = 0.0_f32;
    let mut count = 0_u32;
    let step = ((y1 - y0) / 48).max(1);
    let mut y = y0;
    while y < y1 {
        sum += map[y * width + cx];
        count += 1;
        y += step;
    }
    sum / count.max(1) as f32
}

fn row_band_peak(map: &[f32], width: usize, height: usize, y: isize, x0: usize, x1: usize) -> f32 {
    let mut best = 0.0_f32;
    for dy in -1..=1 {
        let v = row_band_mean(map, width, height, y + dy, x0, x1);
        if v > best {
            best = v;
        }
    }
    best
}

fn row_band_mean(map: &[f32], width: usize, height: usize, y: isize, x0: usize, x1: usize) -> f32 {
    let cy = y.clamp(0, height as isize - 1) as usize;
    let row = &map[cy * width..(cy + 1) * width];
    let mut sum = 0.0_f32;
    let mut count = 0_u32;
    let step = ((x1 - x0) / 48).max(1);
    let mut x = x0;
    while x < x1 {
        sum += row[x];
        count += 1;
        x += step;
    }
    sum / count.max(1) as f32
}

/// Evaluate a candidate box with full checkerboard, separation, grid, and outer-ring sub-grid checks.
fn evaluate_box(work: &WorkImage, rect: FRect) -> Option<ScoredBox> {
    let dx = rect.w / 8.0;
    let dy = rect.h / 8.0;
    if dx < MIN_SQUARE_PX || dy < MIN_SQUARE_PX {
        return None;
    }
    let aspect = rect.w / rect.h;
    if !(1.0 / MAX_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&aspect) {
        return None;
    }
    if rect.x0 < -0.5
        || rect.y0 < -0.5
        || rect.x1() > work.width as f32 + 0.5
        || rect.y1() > work.height as f32 + 0.5
    {
        return None;
    }

    let bg = sample_square_backgrounds(work, rect);
    let (even_mean, odd_mean, even_std, odd_std) = parity_stats(&bg);
    let diff = even_mean - odd_mean;
    let abs_diff = diff.abs();
    let polarity = if diff >= 0.0 {
        CheckerboardPolarity::LightTopLeft
    } else {
        CheckerboardPolarity::DarkTopLeft
    };
    let sign = if diff >= 0.0 { 1.0_f32 } else { -1.0_f32 };

    let mid = 0.5 * (even_mean + odd_mean);
    let mut parity_hits = 0_u32;
    for (r, row) in bg.iter().enumerate() {
        for (c, &val) in row.iter().enumerate() {
            let expected_above = ((r + c) % 2 == 0) == (diff >= 0.0);
            if (val >= mid) == expected_above {
                parity_hits += 1;
            }
        }
    }
    let parity_acc = parity_hits as f32 / 64.0;
    let parity_score = ((parity_acc - 0.5) * 2.0).clamp(0.0, 1.0);

    let fisher = abs_diff / (even_std + odd_std + 6.0);
    let sep_score = (fisher / (fisher + 1.1)).clamp(0.0, 1.0);

    let trans_agree = adjacent_transition_agreement(&bg, sign);
    let trans_score = ((trans_agree - 0.5) * 2.0).clamp(0.0, 1.0);

    let grid_score = internal_grid_score(work, rect);

    let raw_score = 0.36 * trans_score + 0.28 * parity_score + 0.18 * sep_score + 0.18 * grid_score;

    // Sub-grid extent check: penalize boxes that sit inside a larger valid checkerboard!
    let outer_continuation = outer_ring_checkerboard_continuation(work, rect, &bg, sign);
    let subgrid_factor = if outer_continuation > 0.60 {
        0.72
    } else if outer_continuation > 0.45 {
        0.86
    } else {
        1.0
    };

    let polarity_factor = match polarity {
        CheckerboardPolarity::LightTopLeft => 1.0,
        CheckerboardPolarity::DarkTopLeft => 0.93,
    };

    let final_confidence = (raw_score * subgrid_factor * polarity_factor).clamp(0.0, 1.0);
    let passes_gates =
        abs_diff >= 6.0 && trans_agree >= 0.72 && parity_acc >= 0.72 && grid_score >= 0.22;

    Some(ScoredBox {
        rect,
        score: raw_score,
        final_confidence,
        polarity,
        passes_gates,
    })
}

/// Check whether the 1-square ring immediately outside `rect` continues the checkerboard pattern.
/// High values (>0.60) strongly indicate `rect` locked onto an internal 6x6/7x7 sub-grid.
fn outer_ring_checkerboard_continuation(
    work: &WorkImage,
    rect: FRect,
    bg: &[[f32; 8]; 8],
    sign: f32,
) -> f32 {
    let dx = rect.w / 8.0;
    let dy = rect.h / 8.0;
    let min_step = 3.0_f32;
    let mut side_scores: Vec<f32> = Vec::with_capacity(4);

    // Left outer strip (col = -1).
    if rect.x0 >= dx * 0.95 {
        let mut hits = 0_u32;
        for (r, row) in bg.iter().enumerate() {
            let ext = sample_single_square_bg(work, rect.x0 - dx, rect.y0 + r as f32 * dy, dx, dy);
            let expected = if r % 2 == 0 { -sign } else { sign };
            if (ext - row[0]) * expected > min_step {
                hits += 1;
            }
        }
        side_scores.push(hits as f32 / 8.0);
    }

    // Right outer strip (col = 8).
    if rect.x1() + dx * 0.95 <= work.width as f32 {
        let mut hits = 0_u32;
        for (r, row) in bg.iter().enumerate() {
            let ext = sample_single_square_bg(work, rect.x1(), rect.y0 + r as f32 * dy, dx, dy);
            let expected = if (r + 7) % 2 == 0 { -sign } else { sign };
            if (ext - row[7]) * expected > min_step {
                hits += 1;
            }
        }
        side_scores.push(hits as f32 / 8.0);
    }

    // Top outer strip (row = -1).
    if rect.y0 >= dy * 0.95 {
        let mut hits = 0_u32;
        for (c, &top_val) in bg[0].iter().enumerate() {
            let ext = sample_single_square_bg(work, rect.x0 + c as f32 * dx, rect.y0 - dy, dx, dy);
            let expected = if c % 2 == 0 { -sign } else { sign };
            if (ext - top_val) * expected > min_step {
                hits += 1;
            }
        }
        side_scores.push(hits as f32 / 8.0);
    }

    // Bottom outer strip (row = 8).
    if rect.y1() + dy * 0.95 <= work.height as f32 {
        let mut hits = 0_u32;
        for (c, &bot_val) in bg[7].iter().enumerate() {
            let ext = sample_single_square_bg(work, rect.x0 + c as f32 * dx, rect.y1(), dx, dy);
            let expected = if (7 + c) % 2 == 0 { -sign } else { sign };
            if (ext - bot_val) * expected > min_step {
                hits += 1;
            }
        }
        side_scores.push(hits as f32 / 8.0);
    }

    if side_scores.is_empty() {
        0.0
    } else {
        side_scores.iter().copied().fold(0.0_f32, f32::max)
    }
}

fn sample_single_square_bg(work: &WorkImage, sx0: f32, sy0: f32, dx: f32, dy: f32) -> f32 {
    let inset_x0 = (dx * 0.12).max(1.0);
    let inset_x1 = (dx * 0.26).max(inset_x0 + 1.0);
    let inset_y0 = (dy * 0.12).max(1.0);
    let inset_y1 = (dy * 0.26).max(inset_y0 + 1.0);

    let sx1 = sx0 + dx;
    let sy1 = sy0 + dy;

    let lx0 = (sx0 + inset_x0).round().max(0.0) as usize;
    let lx1 = ((sx0 + inset_x1).round().max(lx0 as f32 + 1.0) as usize).min(work.width);
    let rx1 = (sx1 - inset_x0).round().max(1.0) as usize;
    let rx0 = ((sx1 - inset_x1)
        .round()
        .min(rx1.saturating_sub(1) as f32)
        .max(0.0)) as usize;

    let ty0 = (sy0 + inset_y0).round().max(0.0) as usize;
    let ty1 = ((sy0 + inset_y1).round().max(ty0 as f32 + 1.0) as usize).min(work.height);
    let by1 = (sy1 - inset_y0).round().max(1.0) as usize;
    let by0 = ((sy1 - inset_y1)
        .round()
        .min(by1.saturating_sub(1) as f32)
        .max(0.0)) as usize;

    let mut corners = [
        work.rect_mean(lx0, ty0, lx1, ty1),
        work.rect_mean(rx0, ty0, rx1, ty1),
        work.rect_mean(lx0, by0, lx1, by1),
        work.rect_mean(rx0, by0, rx1, by1),
    ];
    corners.sort_by(f32::total_cmp);
    0.5 * (corners[1] + corners[2])
}

/// Refine a seed candidate via 1-tile parity repair, sub-grid scale arbitration, and edge polish.
fn refine_candidate(work: &WorkImage, seed: ScoredBox) -> ScoredBox {
    let mut best = seed;
    let dx = best.rect.w / 8.0;
    let dy = best.rect.h / 8.0;

    // 1. 1-tile shift / parity repair (essential if a margin slipped into row/col 0 or 7).
    let shifts = [
        (-dx, 0.0),
        (dx, 0.0),
        (0.0, -dy),
        (0.0, dy),
        (-dx, -dy),
        (dx, dy),
    ];
    for (sx, sy) in shifts {
        let shifted = FRect {
            x0: seed.rect.x0 + sx,
            y0: seed.rect.y0 + sy,
            w: seed.rect.w,
            h: seed.rect.h,
        };
        if let Some(ev) = evaluate_box(work, shifted)
            && ev.final_confidence > best.final_confidence
        {
            best = ev;
        }
    }

    // 2. Sub-grid / super-grid extent arbitration (test 7/8 and 9/8 scale variants anchored on edges/center).
    let base = best.rect;
    let bdx = base.w / 8.0;
    let bdy = base.h / 8.0;
    let extent_variants = [
        // Expand by 1 square in all directions (if locked on 7x7 -> 8x8).
        FRect {
            x0: base.x0,
            y0: base.y0,
            w: base.w + bdx,
            h: base.h + bdy,
        },
        FRect {
            x0: base.x0 - bdx,
            y0: base.y0 - bdy,
            w: base.w + bdx,
            h: base.h + bdy,
        },
        FRect {
            x0: base.x0 - bdx,
            y0: base.y0,
            w: base.w + bdx,
            h: base.h + bdy,
        },
        FRect {
            x0: base.x0,
            y0: base.y0 - bdy,
            w: base.w + bdx,
            h: base.h + bdy,
        },
        // Shrink by 1 square (if locked on 9x9 including border).
        FRect {
            x0: base.x0 + 0.5 * bdx,
            y0: base.y0 + 0.5 * bdy,
            w: base.w - bdx,
            h: base.h - bdy,
        },
    ];
    for variant in extent_variants {
        if let Some(ev) = evaluate_box(work, variant)
            && ev.final_confidence > best.final_confidence + 0.01
        {
            best = ev;
        }
    }

    polish_borders(work, best)
}

/// Move a board by whole squares as long as it fits better there.
///
/// The frame and the coordinates of a printed board can pass for a row of squares.
fn settle(work: &WorkImage, found: ScoredBox) -> ScoredBox {
    let mut best = found;
    for _ in 0..4 {
        let FRect { x0, y0, w, h } = best.rect;
        let better = (-1..=1)
            .flat_map(|column| (-1..=1).map(move |row| (column as f32, row as f32)))
            .filter(|shift| *shift != (0.0, 0.0))
            .filter_map(|(column, row)| {
                let x0 = x0 + column * w / 8.0;
                let y0 = y0 + row * h / 8.0;
                evaluate_box(work, FRect { x0, y0, w, h })
            })
            .map(|moved| polish_borders(work, moved))
            .max_by(|a, b| a.final_confidence.total_cmp(&b.final_confidence))
            .filter(|moved| moved.final_confidence > best.final_confidence);
        match better {
            Some(moved) => best = moved,
            None => break,
        }
    }
    best
}

/// Coordinate-level polish (±3 px then ±1 px) to snap internal lines onto Sobel peaks.
fn polish_borders(work: &WorkImage, mut best: ScoredBox) -> ScoredBox {
    for step in [3.0_f32, 1.0_f32] {
        // Polish X bounds (x0, x1).
        let cur = best.rect;
        for d0 in [-step, 0.0, step] {
            for d1 in [-step, 0.0, step] {
                if d0 == 0.0 && d1 == 0.0 {
                    continue;
                }
                let cand = FRect {
                    x0: cur.x0 + d0,
                    y0: cur.y0,
                    w: cur.w + (d1 - d0),
                    h: cur.h,
                };
                if let Some(ev) = evaluate_box(work, cand)
                    && ev.final_confidence > best.final_confidence
                {
                    best = ev;
                }
            }
        }
        // Polish Y bounds (y0, y1).
        let cur = best.rect;
        for d0 in [-step, 0.0, step] {
            for d1 in [-step, 0.0, step] {
                if d0 == 0.0 && d1 == 0.0 {
                    continue;
                }
                let cand = FRect {
                    x0: cur.x0,
                    y0: cur.y0 + d0,
                    w: cur.w,
                    h: cur.h + (d1 - d0),
                };
                if let Some(ev) = evaluate_box(work, cand)
                    && ev.final_confidence > best.final_confidence
                {
                    best = ev;
                }
            }
        }
    }

    best
}

fn clamp_frect(rect: FRect, max_w: f32, max_h: f32) -> FRect {
    let x0 = rect.x0.clamp(0.0, (max_w - 8.0).max(0.0));
    let y0 = rect.y0.clamp(0.0, (max_h - 8.0).max(0.0));
    let x1 = rect.x1().clamp(x0 + 8.0, max_w);
    let y1 = rect.y1().clamp(y0 + 8.0, max_h);
    FRect {
        x0,
        y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

fn map_to_original(work: &WorkImage, rect: FRect, orig_w: u32, orig_h: u32) -> BoardRect {
    let x0 = ((rect.x0 * work.scale_x).round().max(0.0) as u32).min(orig_w.saturating_sub(8));
    let y0 = ((rect.y0 * work.scale_y).round().max(0.0) as u32).min(orig_h.saturating_sub(8));
    let x1 = ((rect.x1() * work.scale_x).round().max((x0 + 8) as f32) as u32).min(orig_w);
    let y1 = ((rect.y1() * work.scale_y).round().max((y0 + 8) as f32) as u32).min(orig_h);
    BoardRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}
