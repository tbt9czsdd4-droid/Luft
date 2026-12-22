//! Filter and keyboard selection of the game picker dialog.

use crate::pgn_store::{GameSummary, PgnStore, clean_header};

const RESULTS: [&str; 4] = ["1-0", "0-1", "1/2-1/2", "*"];

#[derive(Debug, Clone)]
struct Entry {
    summary: GameSummary,
    /// Lowercase players (or the title shown instead of them), event, and date.
    search_text: String,
}

/// The games of an open picker: summarised once when it opens, then only filtered.
#[derive(Debug, Clone)]
pub struct GamePicker {
    entries: Vec<Entry>,
    /// Positions in `entries` that match the filter, in file order.
    visible: Vec<usize>,
    /// Selected row within `visible`.
    selected_row: usize,
}

impl GamePicker {
    /// List every game of `store`, with the active game selected.
    #[must_use]
    pub fn new(store: &PgnStore) -> Self {
        let entries: Vec<Entry> = store
            .summaries()
            .into_iter()
            .zip(store.games())
            .map(|(summary, tree)| {
                let event = clean_header(tree, "Event").unwrap_or_default();
                let date = clean_header(tree, "Date")
                    .or_else(|| clean_header(tree, "UTCDate"))
                    .unwrap_or_default();
                let search_text = format!("{}\n{event}\n{date}", summary.title).to_lowercase();
                Entry {
                    summary,
                    search_text,
                }
            })
            .collect();
        let mut picker = Self {
            entries,
            visible: Vec::new(),
            selected_row: 0,
        };
        picker.set_filter("");
        picker
    }

    /// Show only games that contain every word of `filter`, ignoring case.
    ///
    /// Selects the first match, or the active game when the filter is empty. A complete result
    /// such as `1-0` matches only the result, never a part of a date or an event name.
    pub fn set_filter(&mut self, filter: &str) {
        let filter = filter.to_lowercase();
        let words: Vec<&str> = filter.split_whitespace().collect();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| words.iter().all(|word| entry.matches(word)))
            .map(|(position, _)| position)
            .collect();
        self.selected_row = if words.is_empty() {
            self.entries
                .iter()
                .position(|entry| entry.summary.is_active)
                .unwrap_or(0)
        } else {
            0
        };
    }

    /// Move the selection by `rows`, stopping at the first and last visible game.
    pub fn move_selection(&mut self, rows: isize) {
        self.selected_row = self
            .selected_row
            .saturating_add_signed(rows)
            .min(self.visible.len().saturating_sub(1));
    }

    /// The games that match the filter, in file order.
    pub fn visible_games(&self) -> impl ExactSizeIterator<Item = &GameSummary> {
        self.visible
            .iter()
            .map(|&position| &self.entries[position].summary)
    }

    /// Number of games in the file, whether they match the filter or not.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.entries.len()
    }

    /// Row of the selected game among [`Self::visible_games`], or `None` when nothing matches.
    #[must_use]
    pub fn selected_row(&self) -> Option<usize> {
        (self.selected_row < self.visible.len()).then_some(self.selected_row)
    }

    /// Index of the selected game in the [`PgnStore`], or `None` when nothing matches.
    #[must_use]
    pub fn selected_game(&self) -> Option<usize> {
        self.visible
            .get(self.selected_row)
            .map(|&position| self.entries[position].summary.index)
    }
}

impl Entry {
    fn matches(&self, word: &str) -> bool {
        if RESULTS.contains(&word) {
            return self.summary.result == word;
        }
        self.search_text.contains(word) || self.summary.result.contains(word)
    }
}

#[cfg(test)]
mod tests {
    use luft_core::parse_pgn_games;

    use super::*;

    fn picker(active: usize) -> GamePicker {
        let pgn = "\
[Event \"Candidates\"]
[White \"Carlsen, Magnus\"]
[Black \"Müller\"]
[Date \"2021.01.05\"]
[Result \"1/2-1/2\"]

1. e4 1/2-1/2

[Event \"World Cup 11-01\"]
[White \"Nakamura\"]
[Black \"Carlsen, Magnus\"]
[Date \"2023.08.10\"]
[Result \"0-1\"]

1. d4 0-1

[Event \"Study: Najdorf\"]
[UTCDate \"2023.09.01\"]
[Result \"*\"]

1. e4 c5 *

[Event \"?\"]
[White \"Carlsen, Magnus\"]
[Black \"Nakamura\"]
[Date \"????.??.??\"]
[Result \"1-0\"]

1. c4 1-0
";
        let games = parse_pgn_games(pgn).expect("valid PGN");
        let mut store = PgnStore::from_games(games, None).expect("non-empty");
        store.select_game(active).expect("active game");
        GamePicker::new(&store)
    }

    fn matches(filter: &str) -> Vec<usize> {
        let mut picker = picker(0);
        picker.set_filter(filter);
        picker.visible_games().map(|game| game.index).collect()
    }

    #[test]
    fn filter_matches_players_event_date_and_result() {
        assert_eq!(matches(""), [0, 1, 2, 3]);
        assert_eq!(matches("  "), [0, 1, 2, 3]);
        assert_eq!(matches("carlsen"), [0, 1, 3]);
        assert_eq!(matches("MÜLLER"), [0]);
        assert_eq!(matches("najdorf"), [2]);
        assert_eq!(matches("2023."), [1, 2]);

        // Every word must match, in any order and field.
        assert_eq!(matches("naka carl"), [1, 3]);
        assert_eq!(matches("2023 magnus cup"), [1]);
        assert_eq!(matches("carlsen najdorf"), [0usize; 0]);

        // A complete result is no part of an event such as "11-01".
        assert_eq!(matches("1-0"), [3]);
        assert_eq!(matches("0-1"), [1]);
        assert_eq!(matches("1/2-1/2"), [0]);
        assert_eq!(matches("1/2"), [0]);
        assert_eq!(matches("*"), [2]);
        assert_eq!(matches("carlsen 1-0"), [3]);
    }

    #[test]
    fn selection_follows_the_filter_and_stays_within_the_matches() {
        let mut picker = picker(2);
        assert_eq!(picker.selected_game(), Some(2));
        picker.move_selection(-1);
        assert_eq!(picker.selected_game(), Some(1));
        picker.move_selection(-7);
        assert_eq!(picker.selected_game(), Some(0));
        picker.move_selection(7);
        assert_eq!(picker.selected_game(), Some(3));

        // Typing selects the first match, even when the active game matches too.
        picker.set_filter("nakamura");
        assert_eq!(
            (picker.selected_row(), picker.selected_game()),
            (Some(0), Some(1))
        );
        picker.move_selection(1);
        assert_eq!(
            (picker.selected_row(), picker.selected_game()),
            (Some(1), Some(3))
        );

        picker.set_filter("nobody");
        picker.move_selection(1);
        assert_eq!(
            (picker.selected_row(), picker.selected_game()),
            (None, None)
        );
        assert_eq!((picker.visible_games().len(), picker.total()), (0, 4));

        picker.set_filter("");
        assert_eq!(picker.selected_game(), Some(2));
    }
}
