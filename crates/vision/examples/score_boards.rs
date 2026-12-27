//! Measures whole boards with the real recognition code. `tools/train_vision/board_test.py`
//! draws the pictures, writes the list, and starts this program:
//!
//! ```text
//! score_boards LIST MODEL [DETAILS]
//! ```
//!
//! Each line of LIST has seven fields with tabs between them: the picture (relative to the list),
//! its group, piece set, and kind, `read` or `unsure`, the board as `x,y,width,height` or `-`, and
//! the boards that count as right, as `pieces side` with `;` between them (`?` for an unknown side).
//! `unsure` marks pictures nobody can read completely: they only must not be rated as sure.
//! With several boards, their order counts too. DETAILS gets one line per board.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use luft_vision::{
    BoardRect, PieceClassifier, RecognitionResult, RgbaImage, SideToMoveInference, recognize_boards,
};

/// Pictures measured one at a time at the end, because all cores at once slow each other down.
const TIMED_PICTURES: usize = 32;
/// A board counts as found if it shares at least this much of its area with the real one.
const SAME_PLACE: f64 = 0.8;

/// A square as `(right, read)`, with the letters of a FEN and `.` for an empty square.
type MixUp = (char, char);

struct Case {
    picture: String,
    path: PathBuf,
    group: String,
    set: String,
    kind: String,
    readable: bool,
    rect: Option<BoardRect>,
    boards: Vec<Board>,
}

struct Board {
    squares: [char; 64],
    turn: char,
}

/// What was read from one picture.
struct Reading {
    /// One for each board of the list. A picture nobody can read has at most one: its worst.
    boards: Vec<Outcome>,
    /// Places that were taken for a board, but are none in the list.
    extra: usize,
    in_order: bool,
}

enum Outcome {
    NotFound(String),
    Found {
        /// Wrong squares, compared with the board of the list.
        wrong: Vec<MixUp>,
        /// The board was read from the wrong side.
        turned: bool,
        elsewhere: bool,
        sure: bool,
        /// `None` if the picture does not tell the side to move.
        turn_right: Option<bool>,
        turn_from: SideToMoveInference,
        fen: String,
    },
}

#[derive(Default)]
struct Tally {
    boards: usize,
    right: usize,
    wrong_squares: usize,
    not_found: usize,
    elsewhere: usize,
    turned: usize,
    sure_wrong: usize,
    sure_right: usize,
    turn_known: usize,
    turn_right: usize,
    /// Read from a check or the marked last move, not only assumed.
    turn_told: usize,
    turn_told_wrong: usize,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (list, model) = match args.as_slice() {
        [list, model] | [list, model, _] => (Path::new(list), Path::new(model)),
        _ => return Err("usage: score_boards LIST MODEL [DETAILS]".into()),
    };
    let folder = list.parent().unwrap_or(Path::new("."));
    let cases = std::fs::read_to_string(list)?
        .lines()
        .enumerate()
        .map(|(n, line)| read_case(folder, line).map_err(|e| format!("line {}: {e}", n + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    let classifier = PieceClassifier::from_file(model)?;

    let started = Instant::now();
    let readings = score_all(&cases, &classifier)?;
    let scoring = started.elapsed();

    print_readable(&cases, &readings);
    print_unsure(&cases, &readings);
    print_several(&cases, &readings);
    print_mix_ups(&cases, &readings);
    print_times(&cases, &classifier)?;
    println!("{} pictures in {:.1} s", cases.len(), scoring.as_secs_f32());
    if let Some(details) = args.get(2) {
        std::fs::write(details, details_table(&cases, &readings)?)?;
        println!("Every picture: {details}");
    }
    Ok(())
}

fn read_case(folder: &Path, line: &str) -> Result<Case, String> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [picture, group, set, kind, reading, rect, boards] = fields.as_slice() else {
        return Err(format!("{} fields instead of 7", fields.len()));
    };
    Ok(Case {
        picture: (*picture).to_owned(),
        path: folder.join(picture),
        group: (*group).to_owned(),
        set: (*set).to_owned(),
        kind: (*kind).to_owned(),
        readable: match *reading {
            "read" => true,
            "unsure" => false,
            other => return Err(format!("unknown word {other:?}")),
        },
        rect: read_rect(rect)?,
        boards: boards
            .split(';')
            .filter(|board| !board.is_empty())
            .map(read_board)
            .collect::<Result<_, _>>()?,
    })
}

fn read_rect(text: &str) -> Result<Option<BoardRect>, String> {
    if text == "-" {
        return Ok(None);
    }
    let numbers: Result<Vec<u32>, _> = text.split(',').map(str::parse).collect();
    match numbers.as_deref() {
        Ok(&[x, y, width, height]) => Ok(Some(BoardRect {
            x,
            y,
            width,
            height,
        })),
        _ => Err(format!("unreadable rectangle {text:?}")),
    }
}

/// Reads `pieces side`. Further fields of a FEN are ignored.
fn read_board(text: &str) -> Result<Board, String> {
    let mut fields = text.split_whitespace();
    let (Some(pieces), Some(turn)) = (fields.next(), fields.next()) else {
        return Err(format!("unreadable board {text:?}"));
    };
    let mut squares = Vec::with_capacity(64);
    for c in pieces.chars().filter(|&c| c != '/') {
        match c.to_digit(10) {
            Some(empty) => squares.extend(std::iter::repeat_n('.', empty as usize)),
            None => squares.push(c),
        }
    }
    Ok(Board {
        squares: squares
            .try_into()
            .map_err(|_| format!("not 64 squares: {pieces}"))?,
        turn: turn.chars().next().unwrap_or('?'),
    })
}

fn score_all(cases: &[Case], classifier: &PieceClassifier) -> Result<Vec<Reading>, Box<dyn Error>> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut scored = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut scored = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(case) = cases.get(index) else {
                            return Ok(scored);
                        };
                        scored.push((index, score(case, classifier)?));
                    }
                })
            })
            .collect();
        let mut all = Vec::with_capacity(cases.len());
        for worker in workers {
            let scored: Result<Vec<_>, String> =
                worker.join().map_err(|_| "a thread stopped early")?;
            all.extend(scored?);
        }
        Ok::<_, Box<dyn Error>>(all)
    })?;
    scored.sort_by_key(|(index, _)| *index);
    Ok(scored.into_iter().map(|(_, reading)| reading).collect())
}

fn score(case: &Case, classifier: &PieceClassifier) -> Result<Reading, String> {
    // A picture that cannot be opened is a mistake of the test, not of the recognition.
    let image =
        RgbaImage::from_file(&case.path).map_err(|error| format!("{}: {error}", case.picture))?;
    let (results, error) = match recognize_boards(&image, classifier) {
        Ok(results) => (results, String::new()),
        Err(error) => (Vec::new(), error.to_string()),
    };
    if !case.readable {
        let mut all: Vec<Outcome> = results
            .iter()
            .map(|result| {
                case.boards
                    .iter()
                    .map(|board| compare(case, board, result))
                    .min_by_key(Outcome::wrong_squares)
                    .unwrap_or_else(|| compare(case, &Board::unknown(), result))
            })
            .collect();
        let worst = all.iter().position(|outcome| outcome.is_sure_mistake(case));
        return Ok(Reading {
            boards: match worst {
                Some(worst) => vec![all.swap_remove(worst)],
                None if all.is_empty() => vec![Outcome::NotFound(error)],
                None => vec![all.swap_remove(0)],
            },
            extra: 0,
            in_order: true,
        });
    }

    // Each board of the list gets the reading that fits best.
    let mut pairs: Vec<(usize, usize, Outcome)> = Vec::new();
    for (n, board) in case.boards.iter().enumerate() {
        for (m, result) in results.iter().enumerate() {
            pairs.push((n, m, compare(case, board, result)));
        }
    }
    pairs.sort_by_key(|(_, _, outcome)| outcome.wrong_squares());
    let mut boards: Vec<Option<(usize, Outcome)>> = case.boards.iter().map(|_| None).collect();
    let mut taken = vec![false; results.len()];
    for (n, m, outcome) in pairs {
        if boards[n].is_none() && !taken[m] {
            boards[n] = Some((m, outcome));
            taken[m] = true;
        }
    }
    Ok(Reading {
        in_order: boards.iter().flatten().is_sorted_by_key(|(m, _)| *m),
        extra: taken.iter().filter(|taken| !**taken).count(),
        boards: boards
            .into_iter()
            .map(|found| found.map_or(Outcome::NotFound(error.clone()), |(_, outcome)| outcome))
            .collect(),
    })
}

impl Outcome {
    fn wrong_squares(&self) -> usize {
        match self {
            Self::NotFound(_) => 64,
            Self::Found { wrong, .. } => wrong.len(),
        }
    }

    /// Whether a picture that nobody can read completely was rated as sure.
    fn is_sure_mistake(&self, case: &Case) -> bool {
        match self {
            Self::NotFound(_) => false,
            // A picture can show a second board that is complete.
            Self::Found {
                sure,
                wrong,
                turned,
                ..
            } => *sure && (case.boards.is_empty() || !wrong.is_empty() || *turned),
        }
    }
}

impl Board {
    const fn unknown() -> Self {
        Self {
            squares: ['?'; 64],
            turn: '?',
        }
    }
}

fn compare(case: &Case, board: &Board, result: &RecognitionResult) -> Outcome {
    let fen = result.draft.to_fen();
    // INVARIANT: a FEN written by `PositionDraft` always has 64 squares and a side to move.
    let read = read_board(&fen).unwrap_or(Board::unknown());
    let (upright, around) = (mix_ups(board, &read, false), mix_ups(board, &read, true));
    // Clearly better, because a board that is mostly wrong fits both ways equally badly.
    let turned = around.len() * 2 < upright.len();
    let elsewhere = match (case.rect, result.board_rect) {
        (Some(real), Some(found)) => shared_area(real, found) < SAME_PLACE,
        _ => false,
    };
    Outcome::Found {
        wrong: if turned { around } else { upright },
        turned,
        elsewhere,
        sure: result.is_high_confidence(),
        turn_right: (board.turn != '?').then_some(board.turn == read.turn),
        turn_from: result.side_to_move,
        fen,
    }
}

/// The squares that differ, if `read` is turned by 180 degrees first or not.
fn mix_ups(right: &Board, read: &Board, turned: bool) -> Vec<MixUp> {
    let mut squares = read.squares;
    if turned {
        squares.reverse();
    }
    std::iter::zip(right.squares, squares)
        .filter(|(right, read)| right != read)
        .collect()
}

/// Shared area of two rectangles as a part of the area that both cover together.
fn shared_area(a: BoardRect, b: BoardRect) -> f64 {
    let width = a.right().min(b.right()).saturating_sub(a.x.max(b.x));
    let height = a.bottom().min(b.bottom()).saturating_sub(a.y.max(b.y));
    let shared = f64::from(width) * f64::from(height);
    let area = |r: BoardRect| f64::from(r.width) * f64::from(r.height);
    shared / (area(a) + area(b) - shared)
}

impl Tally {
    fn add(&mut self, outcome: &Outcome) {
        self.boards += 1;
        match outcome {
            Outcome::NotFound(_) => self.not_found += 1,
            Outcome::Found {
                wrong,
                turned,
                elsewhere,
                sure,
                turn_right,
                turn_from,
                ..
            } => {
                let right = wrong.is_empty() && !turned;
                self.wrong_squares += wrong.len();
                self.elsewhere += usize::from(*elsewhere);
                self.turned += usize::from(*turned);
                if right {
                    self.right += 1;
                    self.sure_right += usize::from(*sure);
                    self.turn_known += usize::from(turn_right.is_some());
                    self.turn_right += usize::from(*turn_right == Some(true));
                    if !matches!(turn_from, SideToMoveInference::AssumedFromBottom(_)) {
                        self.turn_told += usize::from(turn_right.is_some());
                        self.turn_told_wrong += usize::from(*turn_right == Some(false));
                    }
                } else {
                    self.sure_wrong += usize::from(*sure);
                }
            }
        }
    }

    fn row(&self, name: &str) -> String {
        let read = (self.boards - self.not_found) * 64;
        format!(
            "{name:<30}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}",
            self.boards,
            percent(self.right, self.boards),
            percent(self.wrong_squares, read),
            self.not_found,
            self.elsewhere,
            self.turned,
            self.sure_wrong,
            percent(self.sure_right, self.right),
            percent(self.turn_right, self.turn_known),
            percent(self.turn_told, self.turn_known),
            self.turn_told_wrong,
        )
    }
}

fn percent(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "-".to_owned();
    }
    format!("{:.1}%", 100.0 * part as f64 / whole as f64)
}

fn print_readable(cases: &[Case], readings: &[Reading]) {
    let mut groups: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut sets: BTreeMap<String, Tally> = BTreeMap::new();
    let mut kinds: BTreeMap<String, Tally> = BTreeMap::new();
    for (case, reading) in std::iter::zip(cases, readings) {
        if !case.readable {
            continue;
        }
        for outcome in &reading.boards {
            groups.entry(&case.group).or_default().add(outcome);
            let set = format!("{}: {}", case.group, case.set);
            sets.entry(set).or_default().add(outcome);
            if case.kind != "-" {
                let kind = format!("{}: {}", case.group, case.kind);
                kinds.entry(kind).or_default().add(outcome);
            }
        }
    }
    let header = format!(
        "{:<30}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}",
        "",
        "boards",
        "right",
        "squares",
        "not",
        "wrong",
        "wrong",
        "sure,",
        "sure of",
        "side",
        "side",
        "told,"
    );
    let header2 = format!(
        "{:<30}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}{:>8}{:>9}{:>7}{:>7}{:>7}",
        "", "", "", "wrong", "found", "place", "way up", "wrong", "right", "right", "told", "wrong"
    );
    println!("{header}\n{header2}");
    for (name, tally) in &groups {
        println!("{}", tally.row(name));
    }
    println!("\nBy picture");
    for (name, tally) in &kinds {
        println!("{}", tally.row(name));
    }
    println!("\nBy piece set");
    for (name, tally) in &sets {
        println!("{}", tally.row(name));
    }
}

fn print_unsure(cases: &[Case], readings: &[Reading]) {
    let mut groups: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    for (case, reading) in std::iter::zip(cases, readings) {
        let (false, Some(outcome)) = (case.readable, reading.boards.first()) else {
            continue;
        };
        let counts = groups
            .entry(format!("{}: {}", case.group, case.kind))
            .or_default();
        counts[0] += 1;
        counts[match outcome {
            Outcome::NotFound(_) => 1,
            outcome if outcome.is_sure_mistake(case) => 3,
            Outcome::Found { .. } => 2,
        }] += 1;
    }
    println!("\nPictures that nobody can read completely");
    println!(
        "{:<30}{:>7}{:>11}{:>9}{:>7}",
        "", "boards", "not found", "unsure", "sure"
    );
    for (name, [all, not_found, unsure, sure]) in &groups {
        println!("{name:<30}{all:>7}{not_found:>11}{unsure:>9}{sure:>7}");
    }
}

fn print_several(cases: &[Case], readings: &[Reading]) {
    let mut groups: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    let mut problems = Vec::new();
    for (case, reading) in std::iter::zip(cases, readings) {
        let missing = reading
            .boards
            .iter()
            .filter(|outcome| matches!(outcome, Outcome::NotFound(_)))
            .count();
        if case.boards.len() > 1 && case.readable {
            let counts = groups
                .entry(format!("{}: {}", case.group, case.set))
                .or_default();
            counts[0] += 1;
            counts[1] += case.boards.len();
            counts[2] += case.boards.len() - missing;
            counts[3] += usize::from(!reading.in_order);
            if missing > 0 || !reading.in_order {
                let order = if reading.in_order {
                    ""
                } else {
                    ", wrong order"
                };
                problems.push(format!("{}: {missing} missing{order}", case.picture));
            }
        }
        if reading.extra > 0 {
            problems.push(format!("{}: {} too many", case.picture, reading.extra));
        }
    }
    println!("\nPictures with several boards");
    println!(
        "{:<30}{:>8}{:>8}{:>7}{:>13}",
        "", "pictures", "boards", "found", "wrong order"
    );
    for (name, [pictures, boards, found, order]) in &groups {
        println!("{name:<30}{pictures:>8}{boards:>8}{found:>7}{order:>13}");
    }
    let extra: usize = readings.iter().map(|reading| reading.extra).sum();
    println!("Taken for a board, but none: {extra} (all pictures)");
    for problem in problems {
        println!("  {problem}");
    }
}

fn print_mix_ups(cases: &[Case], readings: &[Reading]) {
    let mut groups: BTreeMap<&str, BTreeMap<MixUp, usize>> = BTreeMap::new();
    for (case, reading) in std::iter::zip(cases, readings) {
        for outcome in &reading.boards {
            if let (true, Outcome::Found { wrong, .. }) = (case.readable, outcome) {
                let counts = groups.entry(&case.group).or_default();
                for pair in wrong {
                    *counts.entry(*pair).or_default() += 1;
                }
            }
        }
    }
    println!("\nMost common mistakes (right>read, . is an empty square)");
    for (group, counts) in &groups {
        let mut counts: Vec<_> = counts.iter().collect();
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
        let line: Vec<String> = counts
            .iter()
            .take(12)
            .map(|((right, read), count)| format!("{right}>{read} {count}"))
            .collect();
        println!("{group}: {}", line.join(", "));
    }
}

/// Times pictures from the whole list, one after the other, without opening the file.
fn print_times(cases: &[Case], classifier: &PieceClassifier) -> Result<(), Box<dyn Error>> {
    let step = cases.len().div_ceil(TIMED_PICTURES).max(1);
    let mut times: Vec<Duration> = Vec::new();
    for case in cases.iter().step_by(step) {
        let image = RgbaImage::from_file(&case.path)?;
        let started = Instant::now();
        // Not finding a board takes time too.
        let _ = recognize_boards(&image, classifier);
        times.push(started.elapsed());
    }
    times.sort_unstable();
    if let (Some(middle), Some(slowest)) = (times.get(times.len() / 2), times.last()) {
        println!(
            "\nTime per picture, one at a time: {} ms (middle of {}), {} ms (slowest)",
            middle.as_millis(),
            times.len(),
            slowest.as_millis()
        );
    }
    Ok(())
}

fn details_table(cases: &[Case], readings: &[Reading]) -> Result<String, std::fmt::Error> {
    let mut table =
        String::from("picture\tgroup\tset\tkind\tresult\tsure\twrong squares\tread\tside from\n");
    let all = std::iter::zip(cases, readings)
        .flat_map(|(case, reading)| reading.boards.iter().map(move |outcome| (case, outcome)));
    for (case, outcome) in all {
        write!(
            table,
            "{}\t{}\t{}\t{}\t",
            case.picture, case.group, case.set, case.kind
        )?;
        match outcome {
            Outcome::NotFound(error) => writeln!(table, "not found\t-\t-\t{error}\t-")?,
            Outcome::Found {
                wrong,
                turned,
                elsewhere,
                sure,
                fen,
                turn_from,
                ..
            } => {
                let result = match (case.boards.is_empty(), *elsewhere, *turned) {
                    (true, ..) => "read",
                    (_, true, _) => "wrong place",
                    (_, _, true) => "wrong way up",
                    _ if wrong.is_empty() => "right",
                    _ => "wrong",
                };
                let wrong: Vec<String> = wrong.iter().map(|(a, b)| format!("{a}>{b}")).collect();
                let wrong = wrong.join(" ");
                writeln!(table, "{result}\t{sure}\t{wrong}\t{fen}\t{turn_from:?}")?;
            }
        }
    }
    Ok(table)
}
