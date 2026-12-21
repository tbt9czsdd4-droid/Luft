//! Offline, transposition-aware ECO opening classification backed by
//! `shakmaty`'s Polyglot-compatible 64-bit Zobrist hashing (`EnPassantMode::Legal`).
//!
//! Designed to load the bundled CC0 Lichess `chess-openings` TSV files (`a.tsv`–`e.tsv`)
//! without any database, threading, UI, or network dependencies.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use shakmaty::san::SanPlus;
use shakmaty::zobrist::Zobrist64;
use shakmaty::{CastlingMode, Chess, EnPassantMode, Position};
use thiserror::Error;

use crate::chess::PositionState;
use crate::tree::{GameTree, NodeId};

/// A classified ECO chess opening entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningInfo {
    /// ECO classification code (e.g. `"C65"`).
    pub eco: String,
    /// Human-readable opening name (e.g. `"Ruy Lopez: Berlin Defense"`).
    pub name: String,
    /// Canonical PGN move sequence from the dataset (e.g. `"1. e4 e5 2. Nf3 Nc6 3. Bb5 Nf6"`).
    pub pgn: String,
}

impl fmt::Display for OpeningInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} · {}", self.eco, self.name)
    }
}

/// Summary of rows processed when loading one or more ECO TSV sources.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OpeningLoadStats {
    /// Number of new opening positions inserted into the index.
    pub loaded: usize,
    /// Number of valid rows whose target Zobrist position was already indexed.
    pub duplicates: usize,
    /// Number of malformed or unparseable rows skipped.
    pub skipped: usize,
}

impl OpeningLoadStats {
    fn merge(&mut self, other: Self) {
        self.loaded += other.loaded;
        self.duplicates += other.duplicates;
        self.skipped += other.skipped;
    }
}

/// Errors returned when loading ECO opening TSV datasets from disk or parsing strictly.
#[derive(Debug, Error)]
pub enum OpeningError {
    #[error("failed to read opening dataset `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("no `.tsv` opening files found in `{path}`")]
    NoTsvFiles { path: PathBuf },

    #[error("line {line}: {reason}")]
    MalformedLine { line: usize, reason: String },
}

/// Compute the Polyglot-compatible 64-bit Zobrist hash (`EnPassantMode::Legal`)
/// for a [`PositionState`].
#[must_use]
pub fn position_zobrist(position: &PositionState) -> Zobrist64 {
    position.as_chess().zobrist_hash(EnPassantMode::Legal)
}

/// Pure, transposition-aware ECO opening index keyed by `shakmaty::zobrist::Zobrist64`
/// (`EnPassantMode::Legal`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OpeningIndex {
    entries: HashMap<Zobrist64, OpeningInfo>,
}

impl OpeningIndex {
    /// Create an empty opening index.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    /// Number of unique indexed opening positions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the index contains no opening positions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Parse and insert opening entries from a TSV string (`eco\tname\tpgn`, with optional
    /// trailing columns such as `uci`/`epd`).
    ///
    /// Blank lines and an optional `eco\tname\tpgn` header row are ignored. Malformed rows
    /// (missing columns, empty fields, or illegal/unparseable SAN moves) are skipped and
    /// counted in [`OpeningLoadStats::skipped`]. When multiple rows reach the same position,
    /// the first entry inserted is preserved and subsequent entries are counted in
    /// [`OpeningLoadStats::duplicates`].
    pub fn load_tsv_str(&mut self, tsv: &str) -> OpeningLoadStats {
        let mut stats = OpeningLoadStats::default();

        for (idx, raw_line) in tsv.lines().enumerate() {
            let line = raw_line.trim_end_matches('\r');
            let line = if idx == 0 {
                line.trim_start_matches('\u{feff}')
            } else {
                line
            };
            if line.trim().is_empty() {
                continue;
            }
            if is_header_line(line) {
                continue;
            }

            match parse_tsv_line(idx + 1, line) {
                Ok((hash, info)) => {
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        self.entries.entry(hash)
                    {
                        slot.insert(info);
                        stats.loaded += 1;
                    } else {
                        stats.duplicates += 1;
                    }
                }
                Err(_) => {
                    stats.skipped += 1;
                }
            }
        }

        stats
    }

    /// Strictly parse a TSV string into a new [`OpeningIndex`], returning an error on the
    /// first malformed row.
    pub fn from_tsv_str_strict(tsv: &str) -> Result<Self, OpeningError> {
        let mut index = Self::new();

        for (idx, raw_line) in tsv.lines().enumerate() {
            let line = raw_line.trim_end_matches('\r');
            let line = if idx == 0 {
                line.trim_start_matches('\u{feff}')
            } else {
                line
            };
            if line.trim().is_empty() || is_header_line(line) {
                continue;
            }
            let (hash, info) = parse_tsv_line(idx + 1, line)?;
            index.entries.entry(hash).or_insert(info);
        }

        Ok(index)
    }

    /// Load a single `.tsv` file from disk into this index (lenient per-row parsing).
    pub fn load_tsv_file(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<OpeningLoadStats, OpeningError> {
        let path = path.as_ref();
        let contents = fs::read_to_string(path).map_err(|source| OpeningError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(self.load_tsv_str(&contents))
    }

    /// Load all `.tsv` files from a directory in deterministic sorted filename order
    /// (e.g. `a.tsv` through `e.tsv`).
    pub fn load_from_dir(dir: impl AsRef<Path>) -> Result<(Self, OpeningLoadStats), OpeningError> {
        let dir = dir.as_ref();
        let read_dir = fs::read_dir(dir).map_err(|source| OpeningError::Io {
            path: dir.to_path_buf(),
            source,
        })?;

        let mut tsv_paths = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|source| OpeningError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tsv"))
            {
                tsv_paths.push(path);
            }
        }

        tsv_paths.sort();

        if tsv_paths.is_empty() {
            return Err(OpeningError::NoTsvFiles {
                path: dir.to_path_buf(),
            });
        }

        let mut index = Self::new();
        let mut total_stats = OpeningLoadStats::default();
        for path in tsv_paths {
            let stats = index.load_tsv_file(&path)?;
            total_stats.merge(stats);
        }

        Ok((index, total_stats))
    }

    /// Look up an opening directly by its precomputed `Zobrist64` (`EnPassantMode::Legal`) hash.
    #[must_use]
    pub fn lookup_hash(&self, hash: Zobrist64) -> Option<&OpeningInfo> {
        self.entries.get(&hash)
    }

    /// Look up an exact opening match for a single [`PositionState`].
    ///
    /// Always returns `None` for non-standard chess variants such as [`CastlingMode::Chess960`].
    #[must_use]
    pub fn lookup_position(&self, position: &PositionState) -> Option<&OpeningInfo> {
        if position.castling_mode() != CastlingMode::Standard {
            return None;
        }
        self.lookup_hash(position_zobrist(position))
    }

    /// Walk backward from `node_id` to the root of `tree` and return the deepest matching
    /// opening along that line (preserving the last named opening once the game leaves book).
    ///
    /// Returns `None` cleanly for Chess960 games, unmatched custom positions, the unplayed
    /// starting position, or unknown/deleted `NodeId`s.
    #[must_use]
    pub fn lookup_tree(&self, tree: &GameTree, node_id: NodeId) -> Option<&OpeningInfo> {
        self.lookup_tree_with_node(tree, node_id)
            .map(|(_, info)| info)
    }

    /// Same as [`Self::lookup_tree`], also returning the [`NodeId`] at which the deepest
    /// opening match occurred.
    #[must_use]
    pub fn lookup_tree_with_node(
        &self,
        tree: &GameTree,
        node_id: NodeId,
    ) -> Option<(NodeId, &OpeningInfo)> {
        if tree.castling_mode() != CastlingMode::Standard {
            return None;
        }
        let mut curr = tree.node(node_id)?;
        loop {
            if let Some(info) = self.lookup_position(curr.position()) {
                return Some((curr.id(), info));
            }
            let parent_id = curr.parent()?;
            curr = tree.node(parent_id)?;
        }
    }
}

fn is_header_line(line: &str) -> bool {
    let mut cols = line.split('\t');
    let Some(first) = cols.next() else {
        return false;
    };
    let Some(second) = cols.next() else {
        return false;
    };
    let Some(third) = cols.next() else {
        return false;
    };
    first.trim().eq_ignore_ascii_case("eco")
        && second.trim().eq_ignore_ascii_case("name")
        && third.trim().eq_ignore_ascii_case("pgn")
}

fn parse_tsv_line(line_num: usize, line: &str) -> Result<(Zobrist64, OpeningInfo), OpeningError> {
    let mut cols = line.split('\t');
    let eco = cols
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OpeningError::MalformedLine {
            line: line_num,
            reason: "missing ECO column".to_string(),
        })?;
    let name = cols
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OpeningError::MalformedLine {
            line: line_num,
            reason: "missing opening name column".to_string(),
        })?;
    let pgn = cols
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OpeningError::MalformedLine {
            line: line_num,
            reason: "missing PGN moves column".to_string(),
        })?;

    let hash = replay_pgn_to_zobrist(line_num, pgn)?;
    Ok((
        hash,
        OpeningInfo {
            eco: eco.to_string(),
            name: name.to_string(),
            pgn: pgn.to_string(),
        },
    ))
}

fn replay_pgn_to_zobrist(line_num: usize, pgn: &str) -> Result<Zobrist64, OpeningError> {
    let mut pos = Chess::default();
    let mut played = 0usize;

    for raw_token in pgn.split_ascii_whitespace() {
        let token = strip_move_number(raw_token);
        if token.is_empty() {
            continue;
        }
        let san =
            SanPlus::from_ascii(token.as_bytes()).map_err(|_| OpeningError::MalformedLine {
                line: line_num,
                reason: format!("invalid SAN token `{token}`"),
            })?;
        let mv = san
            .san
            .to_move(&pos)
            .map_err(|_| OpeningError::MalformedLine {
                line: line_num,
                reason: format!("illegal SAN move `{token}`"),
            })?;
        pos.play_unchecked(mv);
        played += 1;
    }

    if played == 0 {
        return Err(OpeningError::MalformedLine {
            line: line_num,
            reason: "opening PGN contains no moves".to_string(),
        });
    }

    Ok(pos.zobrist_hash(EnPassantMode::Legal))
}

fn strip_move_number(token: &str) -> &str {
    let bytes = token.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < bytes.len() && bytes[i] == b'.' {
        while i < bytes.len() && bytes[i] == b'.' {
            i += 1;
        }
        &token[i..]
    } else {
        token
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::pgn::parse_pgn;

    fn bundled_openings_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/openings")
    }

    fn bundled_cc0_license_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/licenses/CC0-1.0.txt")
    }

    fn play_sans(tree: &mut GameTree, mut node: NodeId, moves: &[&str]) -> NodeId {
        for &san in moves {
            node = tree.add_san_move(node, san).expect("legal test move");
        }
        node
    }

    fn play_from_root(tree: &mut GameTree, moves: &[&str]) -> NodeId {
        let root = tree.root();
        play_sans(tree, root, moves)
    }

    #[test]
    fn bundled_lichess_dataset_and_cc0_license_load_cleanly() {
        let dir = bundled_openings_dir();
        assert!(
            dir.join("LICENSE").is_file(),
            "assets/openings/LICENSE must exist"
        );
        let cc0 = fs::read_to_string(bundled_cc0_license_path())
            .expect("assets/licenses/CC0-1.0.txt must exist");
        assert!(cc0.contains("CC0 1.0 Universal"));

        let (index, stats) =
            OpeningIndex::load_from_dir(&dir).expect("bundled openings dataset loads");
        assert_eq!(stats.skipped, 0, "no malformed rows in bundled TSVs");
        assert_eq!(
            stats.duplicates, 0,
            "bundled Lichess ECO dataset should have unique positions"
        );
        assert!(
            stats.loaded >= 3500,
            "expected full Lichess ECO dataset, loaded only {}",
            stats.loaded
        );
        assert_eq!(index.len(), stats.loaded);
        assert!(!index.is_empty());

        // Spot-check classic openings across all 5 ECO volumes (A–E).
        let cases = [
            (&["c4"][..], "A10", "English Opening"),
            (
                &[
                    "e4", "c5", "Nf3", "d6", "d4", "cxd4", "Nxd4", "Nf6", "Nc3", "a6",
                ],
                "B90",
                "Sicilian Defense: Najdorf Variation",
            ),
            (&["e4", "e5", "Nf3", "Nc6", "Bb5"], "C60", "Ruy Lopez"),
            (&["d4", "d5", "c4", "e6"], "D30", "Queen's Gambit Declined"),
            (
                &["d4", "Nf6", "c4", "g6", "Nc3", "Bg7", "e4", "d6"],
                "E70",
                "King's Indian Defense",
            ),
        ];

        for (moves, expected_eco, expected_name) in cases {
            let mut tree = GameTree::new();
            let leaf = play_from_root(&mut tree, moves);
            let info = tree
                .opening(leaf, &index)
                .unwrap_or_else(|| panic!("expected opening for {moves:?}"));
            assert_eq!(info.eco, expected_eco, "ECO mismatch for {moves:?}");
            assert!(
                info.name.starts_with(expected_name),
                "expected name starting with `{expected_name}`, got `{}`",
                info.name
            );
            assert_eq!(info.to_string(), format!("{} · {}", info.eco, info.name));
        }
    }

    #[test]
    fn transposition_and_en_passant_zobrist_matching() {
        let (index, _) = OpeningIndex::load_from_dir(bundled_openings_dir())
            .expect("bundled openings dataset loads");

        // Two Knights Defense reached via two distinct move orders.
        let mut italian_order = GameTree::new();
        let n1 = play_from_root(
            &mut italian_order,
            &["e4", "e5", "Nf3", "Nc6", "Bc4", "Nf6"],
        );
        let mut bishops_order = GameTree::new();
        let n2 = play_from_root(
            &mut bishops_order,
            &["e4", "e5", "Bc4", "Nf6", "Nf3", "Nc6"],
        );

        let pos1 = italian_order.node(n1).expect("n1").position();
        let pos2 = bishops_order.node(n2).expect("n2").position();
        assert_eq!(position_zobrist(pos1), position_zobrist(pos2));
        let opening1 = italian_order.opening(n1, &index).expect("Two Knights");
        let opening2 = bishops_order.opening(n2, &index).expect("transposed");
        assert_eq!(opening1, opening2);
        assert!(opening1.name.contains("Two Knights"));

        // Queen's Gambit Declined transposition via English move order.
        let mut qgd = GameTree::new();
        let q1 = play_from_root(&mut qgd, &["d4", "d5", "c4", "e6", "Nc3", "Nf6"]);
        let mut english_transposition = GameTree::new();
        let q2 = play_from_root(
            &mut english_transposition,
            &["c4", "e6", "Nc3", "d5", "d4", "Nf6"],
        );
        assert_eq!(
            qgd.opening(q1, &index),
            english_transposition.opening(q2, &index)
        );

        // EnPassantMode::Legal: double pawn push without a legal EP capture hashes identically
        // to reaching the same board via single steps (both White to move, castling KQkq).
        let mut direct_e4_e5 = GameTree::new();
        let e5_direct = play_from_root(&mut direct_e4_e5, &["e4", "e5"]);
        let mut slow_e4_e5 = GameTree::new();
        let e5_slow = play_from_root(&mut slow_e4_e5, &["e3", "e6", "e4", "e5"]);
        assert_eq!(
            position_zobrist(direct_e4_e5.node(e5_direct).expect("direct").position()),
            position_zobrist(slow_e4_e5.node(e5_slow).expect("slow").position()),
        );
        assert_eq!(
            direct_e4_e5.opening(e5_direct, &index),
            slow_e4_e5.opening(e5_slow, &index)
        );

        // EnPassantMode::Legal: when an EP capture IS legal (e5 pawn can capture f5 via exf6),
        // the hash MUST differ from the same board & turn reached via single pawn push f6->f5.
        let mut legal_ep = GameTree::new();
        let ep_yes = play_from_root(&mut legal_ep, &["e4", "d5", "e5", "f5"]);
        let mut no_ep = GameTree::new();
        let ep_no = play_from_root(
            &mut no_ep,
            &[
                "e4", "d5", "e5", "f6", "Qe2", "Nc6", "Qg4", "Nb8", "Qd1", "f5",
            ],
        );
        assert_eq!(
            legal_ep
                .node(ep_yes)
                .expect("ep yes")
                .position()
                .as_chess()
                .board(),
            no_ep
                .node(ep_no)
                .expect("ep no")
                .position()
                .as_chess()
                .board(),
        );
        assert_eq!(
            legal_ep.node(ep_yes).expect("ep yes").position().turn(),
            no_ep.node(ep_no).expect("ep no").position().turn(),
        );
        assert_ne!(
            position_zobrist(legal_ep.node(ep_yes).expect("ep yes").position()),
            position_zobrist(no_ep.node(ep_no).expect("ep no").position()),
        );
    }

    #[test]
    fn tree_lookup_preserves_deepest_match_out_of_book_and_respects_variations() {
        let mut index = OpeningIndex::new();
        let stats = index.load_tsv_str(
            "eco\tname\tpgn\n\
             B00\tKing's Pawn Game\t1. e4\n\
             C20\tKing's Pawn Game\t1. e4 e5\n\
             C50\tItalian Game\t1. e4 e5 2. Nf3 Nc6 3. Bc4\n\
             C60\tRuy Lopez\t1. e4 e5 2. Nf3 Nc6 3. Bb5\n",
        );
        assert_eq!(stats.loaded, 4);
        assert_eq!(stats.skipped, 0);

        let mut tree = GameTree::new();
        // Root (starting position) has no opening.
        assert_eq!(index.lookup_tree(&tree, tree.root()), None);

        let n_e4 = play_from_root(&mut tree, &["e4"]);
        assert_eq!(
            index.lookup_tree(&tree, n_e4).map(|o| o.eco.as_str()),
            Some("B00")
        );

        let n_nc6 = play_sans(&mut tree, n_e4, &["e5", "Nf3", "Nc6"]);
        // Ply 3/4 aren't in this tiny index -> falls back to ply 2 (1. e4 e5, C20).
        let (matched_id, matched) = index
            .lookup_tree_with_node(&tree, n_nc6)
            .expect("falls back to C20");
        assert_eq!(matched.eco, "C20");
        assert_eq!(tree.node(matched_id).expect("matched").ply(), 2);

        // Main line plays Ruy Lopez then leaves book with quirky sideline moves.
        let n_bb5 = play_sans(&mut tree, n_nc6, &["Bb5"]);
        let n_out_of_book = play_sans(&mut tree, n_bb5, &["a6", "Ba4", "h5", "h4"]);
        let (deepest_node, deepest_info) = index
            .lookup_tree_with_node(&tree, n_out_of_book)
            .expect("preserves Ruy Lopez out of book");
        assert_eq!(deepest_node, n_bb5);
        assert_eq!(deepest_info.eco, "C60");
        assert_eq!(deepest_info.name, "Ruy Lopez");

        // Variation at move 3 plays Italian Game and leaves book -> never leaks Ruy Lopez.
        let n_bc4 = play_sans(&mut tree, n_nc6, &["Bc4"]);
        let n_var_out = play_sans(&mut tree, n_bc4, &["h6", "a3"]);
        let (var_node, var_info) = index
            .lookup_tree_with_node(&tree, n_var_out)
            .expect("preserves Italian Game in variation");
        assert_eq!(var_node, n_bc4);
        assert_eq!(var_info.eco, "C50");
        assert_eq!(var_info.name, "Italian Game");

        // Deleted node returns None cleanly.
        let _ = tree.delete_subtree(n_var_out).expect("delete leaf");
        assert_eq!(index.lookup_tree(&tree, n_var_out), None);
    }

    #[test]
    fn chess960_and_custom_fen_positions_behave_cleanly() {
        let mut index = OpeningIndex::new();
        index.load_tsv_str(
            "eco\tname\tpgn\n\
             C60\tRuy Lopez\t1. e4 e5 2. Nf3 Nc6 3. Bb5\n\
             B90\tSicilian Defense: Najdorf Variation\t1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 Nf6 5. Nc3 a6\n",
        );

        // 1. Chess960 even when starting from SP 518 (standard back rank) returns None.
        let mut tree_960 = GameTree::from_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            CastlingMode::Chess960,
        )
        .expect("valid 960 tree");
        let leaf_960 = play_from_root(&mut tree_960, &["e4", "e5", "Nf3", "Nc6", "Bb5"]);
        assert_eq!(
            index.lookup_position(tree_960.node(leaf_960).expect("leaf").position()),
            None
        );
        assert_eq!(tree_960.opening(leaf_960, &index), None);

        // 2. Non-standard Chess960 back rank returns None.
        let pgn_960 = "[Variant \"Chess960\"]\n\
                       [FEN \"rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1\"]\n\n\
                       1. e4 e5 *\n";
        let parsed_960 = parse_pgn(pgn_960).expect("valid 960 pgn");
        let last_960 = parsed_960
            .end_of_line(parsed_960.root())
            .expect("end of line");
        assert_eq!(parsed_960.opening(last_960, &index), None);

        // 3. Unmatched custom endgame FEN returns None at root and after moves.
        let mut endgame =
            GameTree::from_fen("8/8/4k3/8/8/4K3/3P4/8 w - - 0 1", CastlingMode::Standard)
                .expect("endgame fen");
        assert_eq!(endgame.opening(endgame.root(), &index), None);
        let after_d4 = play_from_root(&mut endgame, &["d4"]);
        assert_eq!(endgame.opening(after_d4, &index), None);

        // 4. Custom FEN that IS a known opening position is recognized and persists out of book.
        let mut najdorf_fen_tree = GameTree::from_fen(
            "rnbqkb1r/1p2pppp/p2p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 0 6",
            CastlingMode::Standard,
        )
        .expect("najdorf fen");
        let root_match = najdorf_fen_tree
            .opening(najdorf_fen_tree.root(), &index)
            .expect("custom Najdorf FEN recognized");
        assert_eq!(root_match.eco, "B90");
        let after_h3 = play_from_root(&mut najdorf_fen_tree, &["h3"]);
        assert_eq!(
            najdorf_fen_tree
                .opening(after_h3, &index)
                .map(|o| o.eco.as_str()),
            Some("B90")
        );
    }

    #[test]
    fn malformed_tsv_and_directory_error_handling() {
        let tsv = "\
ECO\tName\tPGN\r\n\
\r\n\
C60\tRuy Lopez\t1. e4 e5 2. Nf3 Nc6 3. Bb5\r\n\
C60\tRuy Lopez Duplicate\t1.e4 e5 2.Nf3 Nc6 3.Bb5\textra_uci\textra_epd\n\
B20\tSicilian Defense\t1. e4 c5\n\
ONLY_TWO\tColumns\n\
\tEmpty Eco\t1. d4\n\
A00\t\t1. d4\n\
A00\tEmpty Moves\t   \n\
A00\tOnly Move Number\t1.\n\
A00\tIllegal Move\t1. e4 e5 2. Ke3\n\
A00\tGarbage SAN\t1. Zz9\n";

        let mut index = OpeningIndex::new();
        let stats = index.load_tsv_str(tsv);
        assert_eq!(stats.loaded, 2);
        assert_eq!(stats.duplicates, 1);
        assert_eq!(stats.skipped, 7);
        assert_eq!(index.len(), 2);

        // First entry wins on duplicate position.
        let mut ruy = GameTree::new();
        let leaf = play_from_root(&mut ruy, &["e4", "e5", "Nf3", "Nc6", "Bb5"]);
        assert_eq!(
            ruy.opening(leaf, &index).map(|o| o.name.as_str()),
            Some("Ruy Lopez")
        );

        // Strict parsing reports exact 1-based line number on the first bad row.
        let err =
            OpeningIndex::from_tsv_str_strict("eco\tname\tpgn\nC20\tGood\t1. e4 e5\nBAD_ROW\n")
                .expect_err("strict parser rejects malformed row");
        assert!(
            matches!(err, OpeningError::MalformedLine { line: 3, .. }),
            "unexpected error: {err:?}"
        );

        // Missing directory returns OpeningError::Io.
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let missing = std::env::temp_dir().join(format!("luft_missing_openings_{nonce}"));
        assert!(matches!(
            OpeningIndex::load_from_dir(&missing),
            Err(OpeningError::Io { .. })
        ));

        // Empty directory with no .tsv files returns OpeningError::NoTsvFiles.
        let empty_dir = std::env::temp_dir().join(format!("luft_empty_openings_{nonce}"));
        fs::create_dir_all(&empty_dir).expect("create temp dir");
        fs::write(empty_dir.join("README.txt"), "not a tsv").expect("write non-tsv");
        let empty_res = OpeningIndex::load_from_dir(&empty_dir);
        let _ = fs::remove_dir_all(&empty_dir);
        assert!(matches!(empty_res, Err(OpeningError::NoTsvFiles { .. })));
    }
}
