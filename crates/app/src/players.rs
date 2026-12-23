//! Player lines above and below the board: name, rating, result, and clock at the displayed node.

use luft_core::{Color, GameTree, NodeId};

use crate::pgn_store::clean_header;
use crate::state::AppState;

/// Below this many seconds the clock also shows tenths, if the PGN has them.
const TENTHS_BELOW_SECS: u64 = 20;

/// Presentational line for one player. Missing details are empty strings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerLineView {
    pub name: String,
    pub rating: String,
    /// Points scored in a finished game: `1`, `0`, or `½`.
    pub score: String,
    pub clock: String,
}

/// The lines at the top and bottom of the board, following its orientation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerLinesView {
    pub top: PlayerLineView,
    pub bottom: PlayerLineView,
}

/// Project both player lines, or `None` when they are turned off or the game names no player.
///
/// Visibility depends on the game only, never on the node, so the board keeps its size while
/// stepping through moves.
pub fn project_player_lines(state: &AppState) -> Option<PlayerLinesView> {
    let tree = state.tree();
    if !state.general_config().show_players || !has_player_data(tree) {
        return None;
    }
    let node = state.current_node_id();
    let white = player_line(tree, node, Color::White);
    let black = player_line(tree, node, Color::Black);
    Some(if state.board_flipped() {
        PlayerLinesView {
            top: white,
            bottom: black,
        }
    } else {
        PlayerLinesView {
            top: black,
            bottom: white,
        }
    })
}

fn has_player_data(tree: &GameTree) -> bool {
    [Color::White, Color::Black]
        .into_iter()
        .any(|color| name(tree, color).is_some() || rating(tree, color).is_some())
}

fn name(tree: &GameTree, color: Color) -> Option<&str> {
    clean_header(tree, color.fold_wb("White", "Black"))
}

fn rating(tree: &GameTree, color: Color) -> Option<&str> {
    clean_header(tree, color.fold_wb("WhiteElo", "BlackElo"))
        .filter(|elo| !matches!(*elo, "-" | "0"))
}

fn player_line(tree: &GameTree, node: NodeId, color: Color) -> PlayerLineView {
    PlayerLineView {
        name: name(tree, color)
            .unwrap_or(color.fold_wb("White", "Black"))
            .to_owned(),
        rating: rating(tree, color).unwrap_or_default().to_owned(),
        score: score(tree, color).to_owned(),
        clock: clock_at(tree, node, color)
            .and_then(format_clock)
            .unwrap_or_default(),
    }
}

fn score(tree: &GameTree, color: Color) -> &'static str {
    let result = clean_header(tree, "Result")
        .filter(|result| *result != "*")
        .map(str::to_owned)
        .or_else(|| tree.result().map(|outcome| outcome.to_string()));
    match result.as_deref() {
        Some("1-0") => color.fold_wb("1", "0"),
        Some("0-1") => color.fold_wb("0", "1"),
        Some("1/2-1/2") => "½",
        _ => "",
    }
}

/// `[%clk]` of `color`'s latest move at `node`: the move leading to `node` or the one before it.
///
/// Never looks further back, so moves without a clock (e.g. in an analysed variation) show none
/// instead of an outdated one.
fn clock_at(tree: &GameTree, node: NodeId, color: Color) -> Option<&str> {
    let mut id = node;
    for _ in 0..2 {
        let current = tree.node(id)?;
        current.incoming()?;
        if current.position().turn() != color {
            return tree.annotations(id).ok()?.clock.as_deref();
        }
        id = tree.parent(id).ok()??;
    }
    None
}

/// Format a `[%clk]` value (`H:MM:SS`, optionally with a fraction) as `1:30:00`, `9:58`, or `0:07.4`.
fn format_clock(raw: &str) -> Option<String> {
    let (whole, fraction) = match raw.trim().split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (raw.trim(), None),
    };
    let fields: Vec<&str> = whole.split(':').collect();
    if fields.len() > 3 {
        return None;
    }
    let mut total: u64 = 0;
    for field in fields {
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total = total
            .checked_mul(60)?
            .checked_add(field.parse::<u64>().ok()?)?;
    }

    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    let mut text = if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    };
    if total < TENTHS_BELOW_SECS
        && let Some(tenth) = fraction
            .and_then(|f| f.chars().next())
            .filter(char::is_ascii_digit)
    {
        text.push('.');
        text.push(tenth);
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use luft_core::parse_pgn;

    use super::*;
    use crate::Action;

    fn state(pgn: &str) -> AppState {
        AppState::from_tree(parse_pgn(pgn).expect("parse PGN"))
    }

    fn lines(state: &AppState) -> PlayerLinesView {
        project_player_lines(state).expect("player lines")
    }

    fn clocks(state: &AppState) -> (String, String) {
        let view = lines(state);
        (view.bottom.clock, view.top.clock)
    }

    const GAME: &str = "\
[White \"Alice\"]
[Black \"Bob\"]
[WhiteElo \"1920\"]
[BlackElo \"1895\"]
[Result \"1-0\"]

1. e4 { [%clk 0:03:00] } 1... e5 { [%clk 0:02:59.7] } \
(1... c5 2. Nf3 { [%clk 0:02:40] }) 2. Nf3 { [%clk 0:02:58] } 1-0";

    #[test]
    fn lines_show_details_and_swap_when_the_board_flips() {
        let mut state = state(GAME);
        let view = lines(&state);
        assert_eq!(
            view.bottom,
            PlayerLineView {
                name: "Alice".to_owned(),
                rating: "1920".to_owned(),
                score: "1".to_owned(),
                clock: String::new(),
            }
        );
        assert_eq!(view.top.name, "Bob");
        assert_eq!(view.top.rating, "1895");
        assert_eq!(view.top.score, "0");

        state.apply(Action::FlipBoard);
        let flipped = lines(&state);
        assert_eq!((flipped.top, flipped.bottom), (view.bottom, view.top));
    }

    #[test]
    fn clocks_follow_the_displayed_node() {
        let mut state = state(GAME);
        let clock = |w: &str, b: &str| (w.to_owned(), b.to_owned());
        assert_eq!(clocks(&state), clock("", ""));
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), clock("3:00", ""));
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), clock("3:00", "2:59"));
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), clock("2:58", "2:59"));

        // Moves without a clock show none, not an earlier one.
        state.apply(Action::PlaySanMove("Nc6".to_owned()));
        assert_eq!(clocks(&state), clock("2:58", ""));
        state.apply(Action::PlaySanMove("Bb5".to_owned()));
        assert_eq!(clocks(&state), clock("", ""));

        // Inside a variation: White's clock comes from the move before the branch.
        state.apply(Action::FirstMove);
        state.apply(Action::NextMove);
        state.apply(Action::PlaySanMove("c5".to_owned()));
        assert_eq!(clocks(&state), clock("3:00", ""));
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), clock("2:40", ""));
    }

    #[test]
    fn clocks_belong_to_the_mover_when_black_starts() {
        let mut state = state(
            "[White \"Alice\"]\n[SetUp \"1\"]\n\
             [FEN \"4k3/4p3/8/8/8/8/4P3/4K3 b - - 0 1\"]\n\n\
             1... e5 { [%clk 1:30:05] } 2. e4 { [%clk 1:29:00] } *",
        );
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), (String::new(), "1:30:05".to_owned()));
        state.apply(Action::NextMove);
        assert_eq!(clocks(&state), ("1:29:00".to_owned(), "1:30:05".to_owned()));
    }

    #[test]
    fn lines_hide_without_player_data_or_when_turned_off() {
        assert_eq!(project_player_lines(&AppState::new()), None);
        assert_eq!(
            project_player_lines(&state(
                "[White \"?\"]\n[Black \"?\"]\n[WhiteElo \"-\"]\n[Result \"1-0\"]\n\n\
                 1. e4 { [%clk 0:15:00] } 1-0"
            )),
            None
        );

        let mut state = state("[Black \"Bob\"]\n[WhiteElo \"?\"]\n[Result \"*\"]\n\n1. e4 *");
        let view = lines(&state);
        assert_eq!(view.top.name, "Bob");
        assert_eq!(
            view.bottom,
            PlayerLineView {
                name: "White".to_owned(),
                ..PlayerLineView::default()
            }
        );
        state.apply(Action::TogglePlayers);
        assert_eq!(project_player_lines(&state), None);
    }

    #[test]
    fn results_become_scores() {
        for (result, expected) in [
            ("1-0", ("1", "0")),
            ("0-1", ("0", "1")),
            ("1/2-1/2", ("½", "½")),
            ("*", ("", "")),
        ] {
            // Once from the header and once from the movetext only.
            for pgn in [
                format!("[White \"Alice\"]\n[Result \"{result}\"]\n\n1. e4 *"),
                format!("[White \"Alice\"]\n\n1. e4 {result}"),
            ] {
                let view = lines(&state(&pgn));
                assert_eq!(
                    (view.bottom.score.as_str(), view.top.score.as_str()),
                    expected,
                    "{pgn}"
                );
            }
        }
    }

    #[test]
    fn clock_values_are_shortened_and_garbage_is_dropped() {
        for (raw, expected) in [
            ("0:09:58.7", Some("9:58")),
            ("1:30:00", Some("1:30:00")),
            ("0:00:07.45", Some("0:07.4")),
            ("0:00:07", Some("0:07")),
            ("0:00:20.9", Some("0:20")),
            (" 05:03 ", Some("5:03")),
            ("42", Some("0:42")),
            ("", None),
            ("soon", None),
            ("0::10", None),
            ("-0:01:00", None),
            ("1:2:3:4", None),
            ("99999999999999999999:00:00", None),
        ] {
            assert_eq!(format_clock(raw).as_deref(), expected, "{raw:?}");
        }
    }
}
