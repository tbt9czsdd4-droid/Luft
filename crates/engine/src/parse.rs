//! Lenient line parsers for UCI engine output (Stockfish-style and Lc0).
//!
//! Pure functions with no I/O or threads. Every line maps to an [`EngineLine`]; malformed or
//! unknown fields are skipped rather than rejected, so new engine versions degrade gracefully.
//!
//! All scores stay in the engine's convention (side-to-move point of view). Convert them with
//! [`luft_core::UciEval::to_white_pov`] once the searched position is known.

use luft_core::{ScoreBound, UciEval, UciScore, Wdl};

/// One parsed line of engine output.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineLine {
    /// `id name <name>`.
    IdName(String),
    /// `id author <author>`.
    IdAuthor(String),
    UciOk,
    ReadyOk,
    /// `option name ... type ...`.
    Option(UciOption),
    /// `info ...` other than `info string`.
    Info(Info),
    /// Lc0 `VerboseMoveStats` line (`info string <move|node> ... N: ...`).
    VerboseMoveStats(VerboseMoveStats),
    /// Any other `info string <text>`.
    InfoString(String),
    /// `bestmove <move> [ponder <move>]`; `best` is `None` for `(none)` / `0000`.
    BestMove {
        best: Option<String>,
        ponder: Option<String>,
    },
    /// Anything else (banners, blank lines, unknown commands), trimmed.
    Other(String),
}

/// Parses one line of engine stdout.
#[must_use]
pub fn parse_line(line: &str) -> EngineLine {
    let tokens = tokenize(line);
    let other = || EngineLine::Other(line.trim().to_owned());
    let Some(first) = tokens.first() else {
        return other();
    };
    match first.text {
        "id" => match tokens.get(1).map(|t| t.text) {
            Some("name") => EngineLine::IdName(rest_after(line, &tokens, 1).to_owned()),
            Some("author") => EngineLine::IdAuthor(rest_after(line, &tokens, 1).to_owned()),
            _ => other(),
        },
        "uciok" => EngineLine::UciOk,
        "readyok" => EngineLine::ReadyOk,
        "option" => parse_option(line, &tokens).map_or_else(other, EngineLine::Option),
        "info" if tokens.get(1).is_some_and(|t| t.text == "string") => {
            let text = rest_after(line, &tokens, 1);
            match parse_verbose_move_stats(text) {
                Some(stats) => EngineLine::VerboseMoveStats(stats),
                None => EngineLine::InfoString(text.to_owned()),
            }
        }
        "info" => EngineLine::Info(parse_info(line, &tokens)),
        "bestmove" => {
            let best = tokens.get(1).map(|t| t.text).and_then(non_null_move);
            let ponder = tokens
                .iter()
                .position(|t| t.text == "ponder")
                .and_then(|i| tokens.get(i + 1))
                .and_then(|t| non_null_move(t.text));
            EngineLine::BestMove { best, ponder }
        }
        _ => other(),
    }
}

fn non_null_move(text: &str) -> Option<String> {
    match text {
        "(none)" | "0000" => None,
        _ => Some(text.to_owned()),
    }
}

// ---------------------------------------------------------------------------------------------
// Tokenizer

#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    start: usize,
    text: &'a str,
}

impl Token<'_> {
    fn end(&self) -> usize {
        self.start + self.text.len()
    }
}

fn tokenize(line: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                tokens.push(Token {
                    start: s,
                    text: &line[s..i],
                });
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        tokens.push(Token {
            start: s,
            text: &line[s..],
        });
    }
    tokens
}

/// Remainder of `line` after token `index`, trimmed (inner spacing preserved).
fn rest_after<'a>(line: &'a str, tokens: &[Token<'_>], index: usize) -> &'a str {
    tokens
        .get(index)
        .map_or("", |t| line.get(t.end()..).unwrap_or("").trim())
}

/// Raw text spanning `tokens` (inner spacing preserved); empty for no tokens.
fn span_text<'a>(line: &'a str, tokens: &[Token<'_>]) -> &'a str {
    match (tokens.first(), tokens.last()) {
        (Some(first), Some(last)) => line.get(first.start..last.end()).unwrap_or(""),
        _ => "",
    }
}

// ---------------------------------------------------------------------------------------------
// option

/// A UCI option advertised during the `uci` handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UciOption {
    pub name: String,
    pub kind: UciOptionKind,
}

/// Type and limits of a [`UciOption`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UciOptionKind {
    Check {
        default: Option<bool>,
    },
    Spin {
        default: Option<i64>,
        min: Option<i64>,
        max: Option<i64>,
    },
    Combo {
        default: Option<String>,
        vars: Vec<String>,
    },
    Button,
    /// `string`; an empty or `<empty>` default is `""`.
    String {
        default: String,
    },
    /// Unrecognised `type`, kept for display only.
    Unknown {
        type_name: String,
    },
}

const OPTION_VALUE_KEYWORDS: [&str; 4] = ["default", "min", "max", "var"];

fn parse_option(line: &str, tokens: &[Token<'_>]) -> Option<UciOption> {
    if tokens.get(1)?.text != "name" {
        return None;
    }
    // The name may contain spaces and runs until the first `type` token.
    let type_index = tokens.iter().skip(2).position(|t| t.text == "type")? + 2;
    let name = span_text(line, &tokens[2..type_index]).trim();
    if name.is_empty() {
        return None;
    }
    let type_name = tokens.get(type_index + 1)?.text;

    let mut default: Option<&str> = None;
    let mut min = None;
    let mut max = None;
    let mut vars = Vec::new();
    let mut i = type_index + 2;
    while let Some(keyword) = tokens.get(i).map(|t| t.text) {
        let value_start = i + 1;
        let mut value_end = value_start;
        while tokens
            .get(value_end)
            .is_some_and(|t| !OPTION_VALUE_KEYWORDS.contains(&t.text))
        {
            value_end += 1;
        }
        let value = span_text(line, &tokens[value_start.min(value_end)..value_end]);
        match keyword {
            "default" => default = Some(value),
            "min" => min = value.parse().ok(),
            "max" => max = value.parse().ok(),
            "var" => vars.push(value.to_owned()),
            _ => {}
        }
        i = value_end.max(i + 1);
    }

    let kind = match type_name {
        "check" => UciOptionKind::Check {
            default: default.and_then(|d| match d {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }),
        },
        "spin" => UciOptionKind::Spin {
            default: default.and_then(|d| d.parse().ok()),
            min,
            max,
        },
        "combo" => UciOptionKind::Combo {
            default: default.map(str::to_owned),
            vars,
        },
        "button" => UciOptionKind::Button,
        "string" => UciOptionKind::String {
            default: match default {
                None | Some("<empty>") => String::new(),
                Some(d) => d.to_owned(),
            },
        },
        other => UciOptionKind::Unknown {
            type_name: other.to_owned(),
        },
    };
    Some(UciOption {
        name: name.to_owned(),
        kind,
    })
}

// ---------------------------------------------------------------------------------------------
// info

/// A UCI `info` line. Scores and WDL are from the side-to-move's point of view.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Info {
    pub depth: Option<u32>,
    pub seldepth: Option<u32>,
    pub multipv: Option<u32>,
    pub score: Option<UciScore>,
    /// `lowerbound` / `upperbound` (side-to-move POV), `Exact` if neither is present.
    pub bound: ScoreBound,
    pub wdl: Option<Wdl>,
    pub nodes: Option<u64>,
    pub nps: Option<u64>,
    pub time_ms: Option<u64>,
    pub hashfull: Option<u32>,
    pub tbhits: Option<u64>,
    pub currmove: Option<String>,
    pub currmovenumber: Option<u32>,
    /// UCI moves of the principal variation (empty if absent).
    pub pv: Vec<String>,
    /// Text after an embedded `string` token, if any.
    pub string: Option<String>,
}

impl Info {
    /// Side-to-move evaluation (score, bound, WDL), or `None` if neither score nor WDL is present.
    #[must_use]
    pub fn eval(&self) -> Option<UciEval> {
        if self.score.is_none() && self.wdl.is_none() {
            return None;
        }
        Some(UciEval {
            score: self.score,
            bound: self.bound,
            wdl: self.wdl,
            q: None,
        })
    }
}

/// Parses the token after `*i` as `T`, advancing `*i` only on success.
fn next_num<T: std::str::FromStr>(tokens: &[Token<'_>], i: &mut usize) -> Option<T> {
    let value = tokens.get(*i + 1)?.text.parse().ok()?;
    *i += 1;
    Some(value)
}

fn parse_info(line: &str, tokens: &[Token<'_>]) -> Info {
    let mut info = Info::default();
    let mut i = 1;
    while let Some(token) = tokens.get(i) {
        match token.text {
            "depth" => info.depth = next_num(tokens, &mut i),
            "seldepth" => info.seldepth = next_num(tokens, &mut i),
            "multipv" => info.multipv = next_num(tokens, &mut i),
            "nodes" => info.nodes = next_num(tokens, &mut i),
            "nps" => info.nps = next_num(tokens, &mut i),
            "time" => info.time_ms = next_num(tokens, &mut i),
            "hashfull" => info.hashfull = next_num(tokens, &mut i),
            "tbhits" => info.tbhits = next_num(tokens, &mut i),
            "currmovenumber" => info.currmovenumber = next_num(tokens, &mut i),
            "currmove" => {
                info.currmove = tokens.get(i + 1).map(|t| t.text.to_owned());
                i += 1;
            }
            "cp" => info.score = next_num(tokens, &mut i).map(UciScore::Cp),
            "mate" => info.score = next_num(tokens, &mut i).map(UciScore::Mate),
            "lowerbound" => info.bound = ScoreBound::Lower,
            "upperbound" => info.bound = ScoreBound::Upper,
            "wdl" => {
                let values: Option<Vec<u16>> = tokens
                    .get(i + 1..i + 4)
                    .and_then(|ts| ts.iter().map(|t| t.text.parse().ok()).collect());
                if let Some([win, draw, loss]) = values.as_deref() {
                    info.wdl = Some(Wdl {
                        win: *win,
                        draw: *draw,
                        loss: *loss,
                    });
                    i += 3;
                }
            }
            "pv" => {
                info.pv = tokens[i + 1..].iter().map(|t| t.text.to_owned()).collect();
                break;
            }
            "string" => {
                info.string = Some(rest_after(line, tokens, i).to_owned());
                break;
            }
            // `score` is implied by `cp`/`mate`; unknown keys and values are skipped.
            _ => {}
        }
        i += 1;
    }
    info
}

// ---------------------------------------------------------------------------------------------
// Lc0 VerboseMoveStats

/// Subject of a [`VerboseMoveStats`] line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerboseTarget {
    /// Per-move statistics for a root move (UCI notation).
    Move(String),
    /// Summary of the searched node itself.
    Node,
}

/// Proven-result marker at the end of a verbose line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerboseBound {
    /// `(T)`: exact proven result (e.g. mate or tablebase).
    Terminal,
    /// `(W)`: proven at least a draw for the root side to move.
    AtLeastDraw,
    /// `(L)`: proven at most a draw for the root side to move.
    AtMostDraw,
}

/// Lc0 `VerboseMoveStats` line. Values are from the root side-to-move's point of view
/// (Lc0 already flips the `node` line); unknown values (`-.-----`) are `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct VerboseMoveStats {
    pub target: VerboseTarget,
    /// Visit count `N`.
    pub n: u64,
    /// Visits in flight (`(+ k)`).
    pub in_flight: Option<u64>,
    /// Policy prior `P` in percent (`0..=100`).
    pub p_percent: Option<f64>,
    /// Win minus loss `WL` in `[-1, 1]`.
    pub wl: Option<f64>,
    /// Draw probability `D` in `[0, 1]`.
    pub d: Option<f64>,
    /// Moves left estimate `M`.
    pub m: Option<f64>,
    /// `Q` in `[-1, 1]` (WL adjusted by draw score).
    pub q: Option<f64>,
    /// Exploration term `U`.
    pub u: Option<f64>,
    /// Selection score `S = Q + U`.
    pub s: Option<f64>,
    /// Raw network value `V`.
    pub v: Option<f64>,
    pub bound: Option<VerboseBound>,
}

impl VerboseMoveStats {
    /// Side-to-move evaluation from `Q` and a WDL derived from `WL` and `D`.
    ///
    /// Returns `None` if neither `Q` nor both `WL` and `D` are known (unvisited moves).
    #[must_use]
    pub fn eval(&self) -> Option<UciEval> {
        let wdl = match (self.wl, self.d) {
            (Some(wl), Some(d)) => wdl_from_wl_d(wl, d),
            _ => None,
        };
        if wdl.is_none() && self.q.is_none() {
            return None;
        }
        Some(UciEval {
            score: None,
            bound: ScoreBound::Exact,
            wdl,
            q: self.q,
        })
    }
}

/// `W = (1 + WL - D) / 2`, `L = (1 - WL - D) / 2`, rounded to permille summing to 1000.
fn wdl_from_wl_d(wl: f64, d: f64) -> Option<Wdl> {
    if !wl.is_finite() || !d.is_finite() {
        return None;
    }
    let d = d.clamp(0.0, 1.0);
    let w = ((1.0 + wl - d) / 2.0).clamp(0.0, 1.0);
    let to_permille = |x: f64| -> u16 {
        // INVARIANT: x is clamped to [0, 1], so the rounded value fits in 0..=1000.
        (x * 1000.0).round().clamp(0.0, 1000.0) as u16
    };
    let win = to_permille(w);
    let draw = to_permille(d).min(1000 - win);
    Some(Wdl {
        win,
        draw,
        loss: 1000 - win - draw,
    })
}

fn looks_like_uci_move(text: &str) -> bool {
    let b = text.as_bytes();
    let square = |f: u8, r: u8| (b'a'..=b'h').contains(&f) && (b'1'..=b'8').contains(&r);
    match b.len() {
        4 => square(b[0], b[1]) && square(b[2], b[3]),
        5 => square(b[0], b[1]) && square(b[2], b[3]) && b"qrbn".contains(&b[4]),
        _ => false,
    }
}

/// Parses the text after `info string` as an Lc0 verbose stats line, if it is one.
#[must_use]
pub fn parse_verbose_move_stats(text: &str) -> Option<VerboseMoveStats> {
    let text = text.trim();
    let (head, _) = text.split_once(char::is_whitespace)?;
    let target = match head {
        "node" => VerboseTarget::Node,
        mv if looks_like_uci_move(mv) => VerboseTarget::Move(mv.to_owned()),
        _ => return None,
    };
    let (_, after_n) = text.split_once("N:")?;
    let after_n = after_n.trim_start();
    let n_end = after_n
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after_n.len());
    let n = after_n[..n_end].parse().ok()?;

    let mut stats = VerboseMoveStats {
        target,
        n,
        in_flight: None,
        p_percent: None,
        wl: None,
        d: None,
        m: None,
        q: None,
        u: None,
        s: None,
        v: None,
        bound: None,
    };
    let mut rest = &after_n[n_end..];
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let group = rest[open + 1..open + close].trim();
        rest = &rest[open + close + 1..];
        if let Some(k) = group.strip_prefix('+') {
            stats.in_flight = k.trim().parse().ok();
        } else if let Some((key, value)) = group.split_once(':') {
            let value: Option<f64> = value.trim().trim_end_matches('%').parse().ok();
            let value = value.filter(|v| v.is_finite());
            match key.trim() {
                "P" => stats.p_percent = value,
                "WL" => stats.wl = value,
                "D" => stats.d = value,
                "M" => stats.m = value,
                "Q" => stats.q = value,
                "U" => stats.u = value,
                "S" => stats.s = value,
                "V" => stats.v = value,
                _ => {}
            }
        } else {
            match group {
                "T" => stats.bound = Some(VerboseBound::Terminal),
                "W" => stats.bound = Some(VerboseBound::AtLeastDraw),
                "L" => stats.bound = Some(VerboseBound::AtMostDraw),
                _ => {}
            }
        }
    }
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use luft_core::{Color, Score};

    const SF_MULTIPV: &str = include_str!("../../../tests/fixtures/uci/stockfish19_multipv.txt");
    const SF_BOUND: &str = include_str!("../../../tests/fixtures/uci/stockfish19_lowerbound.txt");
    const LC0: &str = include_str!("../../../tests/fixtures/uci/lc0_v033_verbose.txt");

    fn parse_all(text: &str) -> Vec<EngineLine> {
        text.lines().map(parse_line).collect()
    }

    fn options(lines: &[EngineLine]) -> Vec<&UciOption> {
        lines
            .iter()
            .filter_map(|l| match l {
                EngineLine::Option(o) => Some(o),
                _ => None,
            })
            .collect()
    }

    fn option<'a>(lines: &'a [EngineLine], name: &str) -> &'a UciOption {
        options(lines)
            .into_iter()
            .find(|o| o.name == name)
            .unwrap_or_else(|| panic!("option {name} missing"))
    }

    fn infos(lines: &[EngineLine]) -> Vec<&Info> {
        lines
            .iter()
            .filter_map(|l| match l {
                EngineLine::Info(i) => Some(i),
                _ => None,
            })
            .collect()
    }

    fn verbose(lines: &[EngineLine]) -> Vec<&VerboseMoveStats> {
        lines
            .iter()
            .filter_map(|l| match l {
                EngineLine::VerboseMoveStats(v) => Some(v),
                _ => None,
            })
            .collect()
    }

    fn best_moves(lines: &[EngineLine]) -> Vec<(Option<&str>, Option<&str>)> {
        lines
            .iter()
            .filter_map(|l| match l {
                EngineLine::BestMove { best, ponder } => Some((best.as_deref(), ponder.as_deref())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_fixture_line_is_recognised() {
        for text in [SF_MULTIPV, SF_BOUND, LC0] {
            for line in text.lines() {
                if let EngineLine::Other(rest) = parse_line(line) {
                    assert!(
                        rest.is_empty() || rest.starts_with("Stockfish 19 by"),
                        "unrecognised fixture line: {line:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn stockfish_handshake_and_options() {
        let lines = parse_all(SF_MULTIPV);
        assert_eq!(lines[1], EngineLine::IdName("Stockfish 19".into()));
        assert_eq!(
            lines[2],
            EngineLine::IdAuthor("the Stockfish developers (see AUTHORS file)".into())
        );
        assert!(lines.contains(&EngineLine::UciOk));
        assert!(lines.contains(&EngineLine::ReadyOk));
        assert!(matches!(&lines[0], EngineLine::Other(s) if s.starts_with("Stockfish 19")));

        assert_eq!(options(&lines).len(), 19);
        assert_eq!(
            option(&lines, "Move Overhead").kind,
            UciOptionKind::Spin {
                default: Some(10),
                min: Some(0),
                max: Some(5000)
            }
        );
        assert_eq!(option(&lines, "Clear Hash").kind, UciOptionKind::Button);
        assert_eq!(
            option(&lines, "UCI_ShowWDL").kind,
            UciOptionKind::Check {
                default: Some(false)
            }
        );
        assert_eq!(
            option(&lines, "Debug Log File").kind,
            UciOptionKind::String {
                default: String::new()
            }
        );
        assert_eq!(
            option(&lines, "EvalFile").kind,
            UciOptionKind::String {
                default: "nn-1a298aa575a0.nnue".into()
            }
        );
    }

    #[test]
    fn stockfish_multipv_info_lines() {
        let lines = parse_all(SF_MULTIPV);
        let infos = infos(&lines);
        let last_d22: Vec<&&Info> = infos.iter().filter(|i| i.depth == Some(22)).collect();
        assert_eq!(last_d22.len(), 3);
        let first = last_d22[0];
        assert_eq!(first.multipv, Some(1));
        assert_eq!(first.seldepth, Some(38));
        assert_eq!(first.score, Some(UciScore::Cp(-23)));
        assert_eq!(first.bound, ScoreBound::Exact);
        assert_eq!(
            first.wdl,
            Some(Wdl {
                win: 7,
                draw: 948,
                loss: 45
            })
        );
        assert_eq!(first.nodes, Some(2_736_447));
        assert_eq!(first.nps, Some(664_186));
        assert_eq!(first.hashfull, Some(761));
        assert_eq!(first.tbhits, Some(0));
        assert_eq!(first.time_ms, Some(4120));
        assert_eq!(first.pv.first().map(String::as_str), Some("c7c5"));
        assert_eq!(first.pv.len(), 23);
        assert_eq!(last_d22[2].multipv, Some(3));

        // Black to move after 1.e4: -23 for Black is +23 for White.
        let eval = first.eval().map(|e| e.to_white_pov(Color::Black));
        assert_eq!(eval.and_then(|e| e.score), Some(Score::Cp(23)));

        assert!(lines.contains(&EngineLine::InfoString("Using 1 thread".into())));
        assert_eq!(
            best_moves(&lines),
            vec![
                (Some("c7c5"), Some("g1f3")),
                (Some("d1d8"), None),
                (None, None)
            ]
        );
    }

    #[test]
    fn stockfish_mate_scores() {
        let lines = parse_all(SF_MULTIPV);
        let infos = infos(&lines);
        let mate_in_one = infos
            .iter()
            .find(|i| i.depth == Some(8) && i.pv == ["d1d8"])
            .expect("mate-in-1 info line");
        assert_eq!(mate_in_one.score, Some(UciScore::Mate(1)));
        let mated = infos.last().expect("checkmated info line");
        assert_eq!(mated.depth, Some(0));
        assert_eq!(mated.score, Some(UciScore::Mate(0)));
        assert!(mated.pv.is_empty());
        let eval = mated.eval().map(|e| e.to_white_pov(Color::Black));
        assert_eq!(
            eval.and_then(|e| e.score),
            Some(Score::Mate {
                winner: Color::White,
                moves: 0
            })
        );
    }

    #[test]
    fn stockfish_lowerbound_flips_for_black() {
        let lines = parse_all(SF_BOUND);
        let infos = infos(&lines);
        let bounded: Vec<_> = infos
            .iter()
            .filter(|i| i.bound != ScoreBound::Exact)
            .collect();
        assert_eq!(bounded.len(), 1);
        let info = bounded[0];
        assert_eq!(info.score, Some(UciScore::Cp(-116)));
        assert_eq!(info.bound, ScoreBound::Lower);
        assert_eq!(
            info.wdl,
            Some(Wdl {
                win: 0,
                draw: 341,
                loss: 659
            })
        );
        let eval = info.eval().map(|e| e.to_white_pov(Color::Black));
        assert_eq!(eval.map(|e| e.bound), Some(ScoreBound::Upper));
        assert_eq!(eval.and_then(|e| e.score), Some(Score::Cp(116)));
    }

    #[test]
    fn lc0_handshake_and_hidden_options() {
        let lines = parse_all(LC0);
        assert_eq!(lines[0], EngineLine::IdName("Lc0 v0.33.0-rc0".into()));
        assert_eq!(options(&lines).len(), 94);
        assert_eq!(
            option(&lines, "ScoreType").kind,
            UciOptionKind::Combo {
                default: Some("WDL_mu".into()),
                vars: [
                    "centipawn",
                    "centipawn_with_drawscore",
                    "centipawn_2019",
                    "centipawn_2018",
                    "win_percentage",
                    "Q",
                    "W-L",
                    "WDL_mu"
                ]
                .map(String::from)
                .to_vec()
            }
        );
        assert_eq!(
            option(&lines, "LogFile").kind,
            UciOptionKind::String {
                default: String::new()
            }
        );
        assert_eq!(
            option(&lines, "Threads").kind,
            UciOptionKind::Spin {
                default: Some(0),
                min: Some(0),
                max: Some(128)
            }
        );
        // Hidden options only appear with `--show-hidden`.
        assert!(matches!(
            option(&lines, "VerboseMoveStats").kind,
            UciOptionKind::Check {
                default: Some(false)
            }
        ));
        assert!(matches!(
            option(&lines, "LogLiveStats").kind,
            UciOptionKind::Check { .. }
        ));
    }

    #[test]
    fn lc0_info_lines_and_bestmove() {
        let lines = parse_all(LC0);
        let infos = infos(&lines);
        let e5 = infos
            .iter()
            .find(|i| i.multipv == Some(1) && i.nodes == Some(1542))
            .expect("final multipv 1 line");
        assert_eq!(e5.depth, Some(7));
        assert_eq!(e5.score, Some(UciScore::Cp(-3)));
        assert_eq!(
            e5.wdl,
            Some(Wdl {
                win: 170,
                draw: 646,
                loss: 184
            })
        );
        assert_eq!(e5.pv[0], "e7e5");
        assert_eq!(infos.iter().filter(|i| i.nodes == Some(1542)).count(), 20);
        assert!(
            infos
                .iter()
                .any(|i| i.score == Some(UciScore::Mate(1)) && i.pv == ["d1d8"])
        );
        assert_eq!(
            best_moves(&lines),
            vec![(Some("e7e5"), Some("g1f3")), (Some("d1d8"), None)]
        );
    }

    #[test]
    fn lc0_verbose_move_stats() {
        let lines = parse_all(LC0);
        let stats = verbose(&lines);
        // The fixture keeps the last iteration of each of the two searches.
        assert_eq!(
            stats
                .iter()
                .filter(|s| s.target == VerboseTarget::Node)
                .count(),
            2
        );

        let e7e5 = stats
            .iter()
            .find(|s| s.target == VerboseTarget::Move("e7e5".into()))
            .expect("e7e5 stats");
        assert_eq!(e7e5.n, 1447);
        assert_eq!(e7e5.in_flight, Some(129));
        assert_eq!(e7e5.p_percent, Some(67.85));
        assert_eq!(e7e5.wl, Some(-0.01377));
        assert_eq!(e7e5.d, Some(0.646));
        assert_eq!(e7e5.m, Some(195.7));
        assert_eq!(e7e5.q, Some(-0.01377));
        assert_eq!(e7e5.u, Some(0.03189));
        assert_eq!(e7e5.s, Some(0.01820));
        assert_eq!(e7e5.v, Some(-0.0101));
        assert_eq!(e7e5.bound, None);

        let node = stats
            .iter()
            .find(|s| s.target == VerboseTarget::Node)
            .expect("node stats");
        assert_eq!(node.n, 1542);
        assert_eq!(node.p_percent, Some(99.99));
        assert_eq!(node.q, Some(-0.02417));
        assert_eq!(node.u, None);
        assert_eq!(node.s, None);

        // Black-to-move POV: the bad g7g5 is negative for Black, i.e. good for White.
        let g7g5 = stats
            .iter()
            .find(|s| s.target == VerboseTarget::Move("g7g5".into()) && s.n == 1)
            .expect("visited g7g5 stats");
        assert_eq!(g7g5.wl, Some(-0.71551));
        let white = g7g5.eval().map(|e| e.to_white_pov(Color::Black));
        let e = white.and_then(|e| e.expected_score()).expect("E");
        assert!(e > 0.8, "expected White to be clearly better, got {e}");

        let mate = stats
            .iter()
            .find(|s| s.target == VerboseTarget::Move("d1d8".into()))
            .expect("d1d8 stats");
        assert_eq!(mate.bound, Some(VerboseBound::Terminal));
        assert_eq!(mate.q, Some(1.0));
        assert_eq!(mate.p_percent, Some(71.85));
        let last_node = stats
            .iter()
            .rev()
            .find(|s| s.target == VerboseTarget::Node)
            .expect("mate node");
        assert_eq!(last_node.p_percent, Some(100.0));
    }

    #[test]
    fn lc0_unvisited_moves_have_unknown_values() {
        let line = "info string g7g5  (378 ) N:       0 (+ 0) (P:  0.74%) (WL:  -.-----) \
                    (D: -.---) (M:  -.-) (Q: -0.28432) (U: 0.01284) (S: -0.27148) (V:  -.----) ";
        let EngineLine::VerboseMoveStats(stats) = parse_line(line) else {
            panic!("expected verbose stats");
        };
        assert_eq!(stats.n, 0);
        assert_eq!(stats.in_flight, Some(0));
        assert_eq!(stats.wl, None);
        assert_eq!(stats.d, None);
        assert_eq!(stats.m, None);
        assert_eq!(stats.v, None);
        assert_eq!(stats.q, Some(-0.28432));
        let eval = stats.eval().expect("Q-only eval");
        assert_eq!(eval.wdl, None);
        assert_eq!(eval.q, Some(-0.28432));
    }

    #[test]
    fn verbose_parser_is_lenient() {
        // Unknown keys, extra markers, and missing groups are tolerated.
        let stats = parse_verbose_move_stats(
            "e7e8q (12) N: 5 (P: 1.5%) (E: 0.3) (WL: 0.5) (D: 0.2) (W) (foo)",
        )
        .expect("verbose line");
        assert_eq!(stats.target, VerboseTarget::Move("e7e8q".into()));
        assert_eq!(stats.n, 5);
        assert_eq!(stats.in_flight, None);
        assert_eq!(stats.wl, Some(0.5));
        assert_eq!(stats.bound, Some(VerboseBound::AtLeastDraw));
        assert_eq!(
            stats.eval().and_then(|e| e.wdl),
            Some(Wdl {
                win: 650,
                draw: 200,
                loss: 150
            })
        );

        // Other `info string` lines are not verbose stats.
        for text in [
            "Using 1 thread",
            "node",
            "e2e4 is a move but has no visit count",
            "NNUE evaluation using nn.nnue N: 3",
        ] {
            assert_eq!(parse_verbose_move_stats(text), None, "{text}");
        }
    }

    #[test]
    fn wdl_from_wl_d_sums_to_1000() {
        for (wl, d) in [
            (0.0, 0.0),
            (1.0, 0.0),
            (-1.0, 0.0),
            (0.333, 0.333),
            (0.9, 0.5),
        ] {
            let wdl = wdl_from_wl_d(wl, d).expect("finite input");
            assert_eq!(
                u32::from(wdl.win) + u32::from(wdl.draw) + u32::from(wdl.loss),
                1000,
                "{wl} {d}"
            );
        }
        assert_eq!(wdl_from_wl_d(f64::NAN, 0.1), None);
    }

    #[test]
    fn info_parser_is_lenient() {
        let EngineLine::Info(info) = parse_line(
            "info depth x seldepth 3 score cp 12 upperbound wdl 1 2 nodes 9 refutation e2e4 \
             currmove e2e4 currmovenumber 1 string hello  world",
        ) else {
            panic!("expected info");
        };
        assert_eq!(info.depth, None);
        assert_eq!(info.seldepth, Some(3));
        assert_eq!(info.score, Some(UciScore::Cp(12)));
        assert_eq!(info.bound, ScoreBound::Upper);
        assert_eq!(info.wdl, None);
        assert_eq!(info.nodes, Some(9));
        assert_eq!(info.currmove.as_deref(), Some("e2e4"));
        assert_eq!(info.currmovenumber, Some(1));
        assert_eq!(info.string.as_deref(), Some("hello  world"));
        assert!(info.pv.is_empty());

        assert_eq!(
            parse_line("info nodes 5").as_info().and_then(Info::eval),
            None
        );
    }

    #[test]
    fn misc_lines() {
        assert_eq!(parse_line(""), EngineLine::Other(String::new()));
        assert_eq!(parse_line("  readyok  "), EngineLine::ReadyOk);
        assert_eq!(
            parse_line("bestmove 0000"),
            EngineLine::BestMove {
                best: None,
                ponder: None
            }
        );
        assert_eq!(
            parse_line("option name  type spin"),
            EngineLine::Other("option name  type spin".into())
        );
        assert_eq!(
            parse_line("option name Foo Bar type colour default red"),
            EngineLine::Option(UciOption {
                name: "Foo Bar".into(),
                kind: UciOptionKind::Unknown {
                    type_name: "colour".into()
                }
            })
        );
        assert_eq!(
            parse_line("option name Book type string default my book.bin"),
            EngineLine::Option(UciOption {
                name: "Book".into(),
                kind: UciOptionKind::String {
                    default: "my book.bin".into()
                }
            })
        );
        assert_eq!(parse_line("id"), EngineLine::Other("id".into()));
    }

    impl EngineLine {
        fn as_info(&self) -> Option<&Info> {
            match self {
                Self::Info(info) => Some(info),
                _ => None,
            }
        }
    }
}
