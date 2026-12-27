//! In-memory multi-game PGN store and game-picker summary projection.
//!
//! Keeps all games loaded from a single- or multi-game PGN file in memory so
//! editing one game and saving (`Ctrl+S`) preserves every other game in the
//! collection without loss.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use luft_core::{Color, GameTree, serialize_pgn_games};
use luft_vision::{RecognitionResult, RgbaImage};

use crate::picture_list::{self, PictureEntry, PictureList};
use crate::vision_worker::VisionImageSource;

/// Display metadata for one game inside [`PgnStore`], projected for the game picker dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameSummary {
    /// 0-based index into [`PgnStore::games`].
    pub index: usize,
    /// 1-based display number (e.g. `"1"`).
    pub number_label: String,
    /// Primary label (e.g. `"Carlsen vs Nakamura"`, study chapter `Event`, `"Game 1"`, or
    /// `"Position 2, Black to move"`).
    pub title: String,
    /// Secondary metadata (event/opening, date, and move count joined with `" · "`).
    pub subtitle: String,
    /// Game result marker (`"1-0"`, `"0-1"`, `"1/2-1/2"`, or `"*"`).
    pub result: String,
    /// Number of half-moves (plies) along the game's main line.
    pub main_line_plies: usize,
    /// True if this game is currently selected in the store.
    pub is_active: bool,
    /// True if the position was read from a picture and still has to be checked by the user.
    pub needs_check: bool,
}

/// Identifies which loaded [`PgnStore`] and which edit of it a background save captured.
///
/// Saves complete asynchronously, so the store may have been replaced (New Game, Open, paste, ...)
/// or edited further by the time the completion arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveToken {
    /// Identity of the store that was serialized; unique per store loaded in a session.
    pub store_id: u64,
    /// Edit revision that was serialized.
    pub revision: u64,
}

/// Non-empty in-memory collection of PGN games with an active game cursor and optional file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgnStore {
    games: Vec<GameTree>,
    active_index: usize,
    file_path: Option<PathBuf>,
    /// The opened file, if it also holds games that could not be read. It must not be overwritten.
    partly_read_file: Option<PathBuf>,
    /// Where the positions come from, if they were read from a picture with several boards.
    pictures: Option<PictureList>,
}

impl Default for PgnStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PgnStore {
    /// Create a fresh store containing a single empty standard chess game.
    pub fn new() -> Self {
        Self::from_tree(GameTree::new())
    }

    /// Create a single-game store from an existing [`GameTree`].
    pub fn from_tree(tree: GameTree) -> Self {
        Self {
            games: vec![tree],
            active_index: 0,
            file_path: None,
            partly_read_file: None,
            pictures: None,
        }
    }

    /// Create a store from a non-empty list of games and optional source file path.
    ///
    /// Returns `None` if `games` is empty.
    pub fn from_games(games: Vec<GameTree>, file_path: Option<PathBuf>) -> Option<Self> {
        if games.is_empty() {
            return None;
        }
        Some(Self {
            games,
            active_index: 0,
            file_path,
            partly_read_file: None,
            pictures: None,
        })
    }

    /// Create a store from the boards of one picture. The first position that needs no check is
    /// the active one.
    ///
    /// Returns `None` if `results` is empty.
    pub fn from_picture(
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        results: Vec<RecognitionResult>,
    ) -> Option<Self> {
        let pictures = PictureList::new(source, image, results);
        let mut store = Self::from_games(pictures.games(), None)?;
        store.active_index = (0..store.len())
            .find(|&index| !pictures.needs_check(index))
            .unwrap_or(0);
        store.pictures = Some(pictures);
        Some(store)
    }

    /// The picture that the positions were read from, if there is one.
    pub const fn pictures(&self) -> Option<&PictureList> {
        self.pictures.as_ref()
    }

    /// What is known about the position at `index`, if it was read from a picture.
    pub fn picture_entry(&self, index: usize) -> Option<PictureEntry> {
        self.pictures.as_ref()?.entry(index)
    }

    pub(crate) fn set_picture_entry(&mut self, index: usize, entry: PictureEntry) {
        if let Some(pictures) = &mut self.pictures {
            pictures.set_entry(index, entry);
        }
    }

    /// Whether the position at `index` was read from a picture and is not checked yet.
    pub fn needs_check(&self, index: usize) -> bool {
        self.pictures
            .as_ref()
            .is_some_and(|pictures| pictures.needs_check(index))
    }

    /// All games currently held in memory.
    pub fn games(&self) -> &[GameTree] {
        &self.games
    }

    /// Number of games in the store (always at least `1`).
    #[allow(clippy::len_without_is_empty)] // Never empty.
    pub const fn len(&self) -> usize {
        self.games.len()
    }

    /// True if the store holds more than one game.
    pub const fn is_multi_game(&self) -> bool {
        self.games.len() > 1
    }

    /// 0-based index of the currently active game.
    pub const fn active_index(&self) -> usize {
        self.active_index
    }

    /// Borrow the currently active [`GameTree`].
    pub fn active_game(&self) -> &GameTree {
        // INVARIANT: `PgnStore` always contains at least one game and `active_index < games.len()`.
        #[allow(clippy::expect_used)]
        self.games
            .get(self.active_index)
            .expect("PgnStore::active_index must always point to a valid game")
    }

    /// Mutably borrow the currently active [`GameTree`].
    pub fn active_game_mut(&mut self) -> &mut GameTree {
        // INVARIANT: `PgnStore` always contains at least one game and `active_index < games.len()`.
        #[allow(clippy::expect_used)]
        self.games
            .get_mut(self.active_index)
            .expect("PgnStore::active_index must always point to a valid game")
    }

    /// Associated PGN file path on disk, if opened from or saved to a file.
    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    /// Update the associated PGN file path on disk.
    pub fn set_file_path(&mut self, path: Option<PathBuf>) {
        self.file_path = path;
    }

    /// Protect the associated file from being overwritten, as it also holds games that could not
    /// be read and are missing here.
    pub fn mark_partly_read(&mut self) {
        self.partly_read_file = self.file_path.clone();
    }

    /// The opened file that must not be overwritten because games of it are missing here.
    pub fn partly_read_file(&self) -> Option<&Path> {
        self.partly_read_file.as_deref()
    }

    /// File that can be saved to without asking for a new one.
    pub fn save_target(&self) -> Option<&Path> {
        self.file_path()
            .filter(|path| Some(*path) != self.partly_read_file())
    }

    /// File name of the associated PGN file, if any.
    pub fn file_name(&self) -> Option<&str> {
        self.file_path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
    }

    /// Switch the active game to `index` (0-based), returning the newly active tree if valid.
    pub fn select_game(&mut self, index: usize) -> Option<&GameTree> {
        if index < self.games.len() {
            self.active_index = index;
            Some(self.active_game())
        } else {
            None
        }
    }

    /// Serialize every game in the store to a single PGN string.
    ///
    /// Boards of a picture that were read as an impossible position are left out.
    pub fn serialize_all(&self) -> String {
        match &self.pictures {
            Some(pictures) if (0..self.len()).any(|index| pictures.is_unreadable(index)) => {
                let games: Vec<GameTree> = self
                    .games
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !pictures.is_unreadable(*index))
                    .map(|(_, game)| game.clone())
                    .collect();
                serialize_pgn_games(&games)
            }
            _ => serialize_pgn_games(&self.games),
        }
    }

    /// What to add to the message after saving, if positions of a picture are not checked yet.
    pub fn unchecked_note(&self) -> Option<String> {
        let pictures = self.pictures.as_ref()?;
        let left_out = (0..self.len())
            .filter(|&index| pictures.is_unreadable(index))
            .count();
        let note = match pictures.unchecked() {
            0 => return None,
            1 => "1 position is not checked yet".to_owned(),
            count => format!("{count} positions are not checked yet"),
        };
        Some(match left_out {
            0 => note,
            count => format!("{note}, {count} left out as unreadable"),
        })
    }

    /// Project presentational summaries for all games in the store.
    pub fn summaries(&self) -> Vec<GameSummary> {
        self.games
            .iter()
            .enumerate()
            .map(|(index, tree)| {
                let mut summary = summarize_game(index, tree, index == self.active_index);
                if let Some(pictures) = &self.pictures {
                    pictures.describe(&mut summary);
                }
                summary
            })
            .collect()
    }

    /// Compact badge label for multi-game collections (e.g. `"Game 1/3"`), or empty for single games.
    pub fn game_badge_label(&self) -> String {
        if self.is_multi_game() {
            format!("Game {}/{}", self.active_index + 1, self.games.len())
        } else {
            String::new()
        }
    }

    /// Build a descriptive default filename for the Save As dialog.
    pub fn suggested_filename(&self) -> String {
        if let Some(name) = self.file_name() {
            return if self.save_target().is_some() {
                name.to_string()
            } else {
                let stem = Path::new(name).file_stem().and_then(|s| s.to_str());
                format!("{}_readable.pgn", stem.unwrap_or(name))
            };
        }

        let active = self.active_game();
        let white = clean_header(active, "White");
        let black = clean_header(active, "Black");
        let stem = match (white, black) {
            (Some(w), Some(b)) => format!("{w}_vs_{b}"),
            _ => clean_header(active, "Event")
                .map(str::to_string)
                .unwrap_or_else(|| "game".to_string()),
        };

        let sanitized = sanitize_filename_stem(&stem);
        if sanitized.is_empty() {
            "game.pgn".to_string()
        } else {
            format!("{sanitized}.pgn")
        }
    }

    /// Format the main window title reflecting file name, multi-game position, and dirty state.
    pub fn window_title(&self, dirty: bool) -> String {
        let mut parts = Vec::new();
        if let Some(name) = self
            .file_path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
        {
            parts.push(name.to_string());
        }
        if self.is_multi_game() {
            parts.push(format!(
                "[Game {}/{}]",
                self.active_index + 1,
                self.games.len()
            ));
        }

        let dirty_suffix = if dirty { "*" } else { "" };
        if parts.is_empty() {
            if dirty {
                "Luft — Untitled*".to_string()
            } else {
                "Luft".to_string()
            }
        } else {
            format!("Luft — {}{dirty_suffix}", parts.join(" "))
        }
    }
}

/// Header value, or `None` when it is missing or only a PGN placeholder.
pub(crate) fn clean_header<'a>(tree: &'a GameTree, key: &str) -> Option<&'a str> {
    let val = tree.header(key)?.trim();
    if val.is_empty() || val == "?" || val == "????.??.??" {
        None
    } else {
        Some(val)
    }
}

fn summarize_game(index: usize, tree: &GameTree, is_active: bool) -> GameSummary {
    let white = clean_header(tree, "White");
    let black = clean_header(tree, "Black");
    let event = clean_header(tree, "Event");
    let opening = clean_header(tree, "Opening");
    let date = clean_header(tree, "Date").or_else(|| clean_header(tree, "UTCDate"));

    let (title, used_event_as_title) = if white.is_some() || black.is_some() {
        (
            format!("{} vs {}", white.unwrap_or("?"), black.unwrap_or("?")),
            false,
        )
    } else if let Some(ev) = event {
        (ev.to_string(), true)
    } else if tree.root_fen().is_some() {
        let turn = tree.node(tree.root()).map(|root| root.position().turn());
        let title = picture_list::title(index, turn.unwrap_or(Color::White));
        (title, false)
    } else {
        (format!("Game {}", index + 1), false)
    };

    let main_line_plies = tree.main_line_len().saturating_sub(1);
    let moves_label = if main_line_plies == 0 && tree.root_fen().is_some() {
        "No moves".to_string()
    } else if main_line_plies == 0 {
        "Empty".to_string()
    } else {
        let full_moves = main_line_plies.div_ceil(2);
        if full_moves == 1 {
            "1 move".to_string()
        } else {
            format!("{full_moves} moves")
        }
    };

    let mut meta = Vec::with_capacity(3);
    if !used_event_as_title {
        if let Some(ev) = event {
            meta.push(ev.to_string());
        }
    } else if let Some(op) = opening
        && op != title
    {
        meta.push(op.to_string());
    }
    if let Some(d) = date {
        meta.push(d.to_string());
    }
    meta.push(moves_label);

    let result = clean_header(tree, "Result")
        .map(str::to_string)
        .or_else(|| tree.result().map(|outcome| outcome.to_string()))
        .unwrap_or_else(|| "*".to_string());

    GameSummary {
        index,
        number_label: (index + 1).to_string(),
        title,
        subtitle: meta.join(" · "),
        result,
        main_line_plies,
        is_active,
        needs_check: false,
    }
}

fn sanitize_filename_stem(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;

    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch);
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= 64 {
            break;
        }
    }

    while out.ends_with('_') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use luft_core::parse_pgn_games;

    use super::*;

    #[test]
    fn multi_game_store_preserves_siblings_on_edit_and_serialization() {
        let pgn = "\
[Event \"Round 1\"]
[White \"Alice\"]
[Black \"Bob\"]
[Date \"2026.12.15\"]
[Result \"1-0\"]

1. e4 e5 1-0

[Event \"Opening Repertoire: Najdorf\"]
[Opening \"Sicilian Defense: Najdorf\"]
[UTCDate \"2026.12.14\"]
[Result \"*\"]

1. e4 c5 2. Nf3 d6 *
";
        let games = parse_pgn_games(pgn).expect("valid two-game PGN");
        let mut store = PgnStore::from_games(games, Some(PathBuf::from("/tmp/repertoire.pgn")))
            .expect("non-empty games");

        assert_eq!(store.len(), 2);
        assert!(store.is_multi_game());
        assert_eq!(store.active_index(), 0);
        assert_eq!(store.game_badge_label(), "Game 1/2");
        assert_eq!(
            store.window_title(false),
            "Luft — repertoire.pgn [Game 1/2]"
        );
        assert_eq!(
            store.window_title(true),
            "Luft — repertoire.pgn [Game 1/2]*"
        );
        assert_eq!(store.suggested_filename(), "repertoire.pgn");

        let summaries = store.summaries();
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].title, "Alice vs Bob");
        assert_eq!(summaries[0].subtitle, "Round 1 · 2026.12.15 · 1 move");
        assert_eq!(summaries[0].result, "1-0");
        assert!(summaries[0].is_active);

        assert_eq!(summaries[1].title, "Opening Repertoire: Najdorf");
        assert_eq!(
            summaries[1].subtitle,
            "Sicilian Defense: Najdorf · 2026.12.14 · 2 moves"
        );
        assert_eq!(summaries[1].result, "*");
        assert!(!summaries[1].is_active);

        // Select game 2, append a move, and verify both games serialize back cleanly.
        assert!(store.select_game(1).is_some());
        assert_eq!(store.active_index(), 1);
        assert_eq!(store.game_badge_label(), "Game 2/2");
        let end = store
            .active_game()
            .end_of_line(store.active_game().root())
            .expect("end of line");
        store
            .active_game_mut()
            .add_san_move(end, "d4")
            .expect("3. d4 is legal");

        let reparsed = parse_pgn_games(&store.serialize_all()).expect("round-trip multi-game");
        assert_eq!(reparsed.len(), 2);
        assert_eq!(reparsed[0].header("White"), Some("Alice"));
        assert_eq!(reparsed[1].main_line().len(), 6); // root + 5 plies

        // Out-of-bounds selection is rejected safely.
        assert!(store.select_game(2).is_none());
        assert_eq!(store.active_index(), 1);
    }

    #[test]
    fn empty_game_list_is_rejected_and_suggested_filename_sanitizes_headers() {
        assert!(PgnStore::from_games(Vec::new(), None).is_none());

        let mut tree = GameTree::new();
        tree.set_header("White", "Carlsen, Magnus");
        tree.set_header("Black", "Nakamura / Hikaru");
        let store = PgnStore::from_tree(tree);
        assert_eq!(
            store.suggested_filename(),
            "Carlsen_Magnus_vs_Nakamura_Hikaru.pgn"
        );
        assert_eq!(store.game_badge_label(), "");
        assert_eq!(store.window_title(false), "Luft");
        assert_eq!(store.window_title(true), "Luft — Untitled*");
    }
}
