# UCI transcripts

Raw engine stdout (GUI commands not included), recorded 2026-12-16 for the parser tests in
`crates/engine/src/parse.rs`. Trailing whitespace is part of the recordings; keep it.

- `stockfish19_multipv.txt`: Stockfish 19, full output. Commands: `uci`,
  `setoption UCI_ShowWDL true`, `MultiPV 3`, `position startpos moves e2e4` + `go depth 22`
  (Black to move); `MultiPV 1`, `position fen 6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1` + `go depth 8`
  (mate in 1); `position fen 3R2k1/5ppp/8/8/8/8/5PPP/6K1 b - - 0 1` + `go depth 5` (checkmated:
  `score mate 0`, `bestmove (none)`).
- `stockfish19_lowerbound.txt`: Stockfish 19, last lines of `go movetime 5000` with Black to move
  in `r1bq1rk1/pp2bppp/2n1pn2/3p4/2PP4/2N1PN2/PP1B1PPP/R2QKB1R w KQ - 0 8 moves c4d5`
  (contains a `lowerbound` line).
- `lc0_v033_verbose.txt`: Lc0 v0.33.0-rc0 (`--show-hidden`, BT4 net, CUDA), trimmed to the
  handshake plus the last iteration of two searches. Options: `VerboseMoveStats`, `LogLiveStats`,
  `UCI_ShowWDL` = true, `ScoreType WDL_mu`, `MultiPV 500`, `SmartPruningFactor 0`,
  `MoveOverheadMs 0`. Searches: `position startpos moves e2e4` + `go nodes 1500` (Black to move),
  then the mate-in-1 FEN above + `go nodes 200` (`(T)` terminal marker). The `WeightsFile`
  default path was replaced with `/path/to/nets/`.
  `VerboseMoveStats` values (WL, Q, V, ...) are from the root side-to-move's point of view,
  including the `node` line (e.g. Black's `g7g5` shows `WL -0.71551`).
- `stockfish19_searchmoves_threat.txt` / `lc0_v033_searchmoves_threat.txt`: recorded 2026-12-20
  for the M15 replay test in `crates/app/src/main.rs`; `id name` plus the output of two searches
  (handshake trimmed). Both start in `position startpos moves e2e4 e7e5 d1h5 b8c6 f1c4` (Black to
  move) restricted with `searchmoves g7g6 d8e7 g8h6`, then search the null-move threat position
  `position fen r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 4` (`h5f7` mate 1).
  Stockfish: `UCI_ShowWDL true`, `MultiPV 3`, `go depth 12` / `go depth 8`. Lc0 (BT4 net, CUDA):
  `VerboseMoveStats`, `UCI_ShowWDL` = true, `MultiPV 3`, `SmartPruningFactor 0`, `go nodes 400` /
  `go nodes 100`; its verbose stats still list the unfocused moves with `N: 0`.
- `stockfish19_retry_compare.txt` / `lc0_v033_retry_compare.txt`: recorded 2026-12-22 for the retry
  tests (M19.5) in `crates/app/src/tests/retry.rs`; `id name` plus the output of two searches in the
  same position after `f1c4` as above, each comparing one answer with the best move `g7g6`:
  `go movetime 1000 searchmoves d8e7 g7g6` (good enough) and `searchmoves d7d5 g7g6` (too weak).
  Options as above, but `MultiPV 2`. Stockfish ends with a bound for one of the two moves, as its time
  runs out within an iteration. Lc0 is trimmed to its last iteration.
