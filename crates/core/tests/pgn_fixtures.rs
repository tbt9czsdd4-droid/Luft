use luft_core::{
    BoardDrawing, Color, CommentCommand, DrawingColor, GameTree, KnownOutcome, Nag, NodeId,
    Outcome, Square, parse_pgn, parse_pgn_games, serialize_pgn, serialize_pgn_games,
};

#[allow(clippy::expect_used)] // Clippy knows only `#[test]` functions as tests.
fn main_line_sans(tree: &GameTree) -> Vec<String> {
    tree.main_line()
        .into_iter()
        .skip(1)
        .map(|id| {
            tree.node(id)
                .expect("live node")
                .incoming()
                .expect("non-root move")
                .san
                .clone()
        })
        .collect()
}

#[allow(clippy::expect_used)]
fn find_child_by_san(tree: &GameTree, parent: NodeId, san: &str) -> NodeId {
    tree.node(parent)
        .expect("parent exists")
        .children()
        .iter()
        .copied()
        .find(|&child_id| {
            tree.node(child_id)
                .and_then(|n| n.incoming())
                .is_some_and(|rec| rec.san == san)
        })
        .unwrap_or_else(|| panic!("expected child `{san}` under {parent}"))
}

#[test]
fn parses_lichess_annotated_game_fixture() {
    let raw = include_str!("../../../tests/fixtures/lichess_game.pgn");
    let tree = parse_pgn(raw).expect("parse lichess_game.pgn");

    // Headers
    assert_eq!(tree.header("Event"), Some("Rated Blitz game"));
    assert_eq!(tree.header("Site"), Some("https://lichess.org/AbCdEf12"));
    assert_eq!(tree.header("White"), Some("alice_chess"));
    assert_eq!(tree.header("Black"), Some("bob_tactics"));
    assert_eq!(tree.header("WhiteElo"), Some("1920"));
    assert_eq!(tree.header("BlackElo"), Some("1895"));
    assert_eq!(tree.header("TimeControl"), Some("180+2"));
    assert_eq!(tree.header("ECO"), Some("C41"));
    assert_eq!(tree.header("Opening"), Some("Philidor Defense"));
    assert_eq!(tree.header("Annotator"), Some("lichess.org"));
    assert_eq!(
        tree.result(),
        Some(Outcome::Known(KnownOutcome::Decisive {
            winner: Color::White,
        }))
    );

    // Main line moves through checkmate
    let main = tree.main_line();
    assert_eq!(
        main_line_sans(&tree),
        vec![
            "e4", "e5", "Nf3", "d6", "Bc4", "Bg4", "Nc3", "g6", "Nxe5", "Bxd1", "Bxf7+", "Ke7",
            "Nd5#",
        ]
    );
    let final_node = tree.node(*main.last().expect("final node")).expect("node");
    assert!(final_node.position().is_checkmate());

    // Ply 1: 1. e4 has eval + clock and no prose
    let e4_ann = tree.annotations(main[1]).expect("e4 ann");
    assert_eq!(e4_ann.eval.as_deref(), Some("0.18"));
    assert_eq!(e4_ann.clock.as_deref(), Some("0:03:00"));
    assert!(e4_ann.comment.is_empty());

    // Ply 6: 3... Bg4?! has dual comments (tags + prose), NAG $6, and best-line variation (3... Be7 ...)
    let bg4 = main[6];
    let bg4_ann = tree.annotations(bg4).expect("Bg4 ann");
    assert_eq!(bg4_ann.nags, vec![Nag::DUBIOUS]);
    assert_eq!(bg4_ann.eval.as_deref(), Some("0.85"));
    assert_eq!(bg4_ann.clock.as_deref(), Some("0:02:56"));
    assert_eq!(bg4_ann.comment, "Inaccuracy. Be7 was best.");

    let bc4 = main[5];
    assert_eq!(tree.node(bc4).expect("Bc4").children().len(), 2);
    let be7_var = find_child_by_san(&tree, bc4, "Be7");
    let d4_var = find_child_by_san(&tree, be7_var, "d4");
    let exd4_var = find_child_by_san(&tree, d4_var, "exd4");
    let nxd4_var = find_child_by_san(&tree, exd4_var, "Nxd4");
    let _nf6_var = find_child_by_san(&tree, nxd4_var, "Nf6");

    // Ply 8: 4... g6? has Mistake NAG + variation (4... Nc6 5. h3 Bh5 6. d3)
    let g6_ann = tree.annotations(main[8]).expect("g6 ann");
    assert_eq!(g6_ann.nags, vec![Nag::MISTAKE]);
    assert_eq!(g6_ann.eval.as_deref(), Some("2.15"));
    assert_eq!(g6_ann.comment, "Mistake. Nc6 was best.");
    let nc6_var = find_child_by_san(&tree, main[7], "Nc6");
    let h3_var = find_child_by_san(&tree, nc6_var, "h3");
    let bh5_var = find_child_by_san(&tree, h3_var, "Bh5");
    let _d3_var = find_child_by_san(&tree, bh5_var, "d3");

    // Ply 9 & 10: 5. Nxe5! and 5... Bxd1?? with mate eval `#2` and blunder variation
    assert_eq!(
        tree.annotations(main[9]).expect("Nxe5 ann").nags,
        vec![Nag::GOOD]
    );
    let bxd1_ann = tree.annotations(main[10]).expect("Bxd1 ann");
    assert_eq!(bxd1_ann.nags, vec![Nag::BLUNDER]);
    assert_eq!(bxd1_ann.eval.as_deref(), Some("#2"));
    assert_eq!(bxd1_ann.clock.as_deref(), Some("0:02:45"));
    assert_eq!(bxd1_ann.comment, "Blunder. dxe5 was best.");
    let dxe5_var = find_child_by_san(&tree, main[9], "dxe5");
    let qxg4_var = find_child_by_san(&tree, dxe5_var, "Qxg4");
    let nf6_var = find_child_by_san(&tree, qxg4_var, "Nf6");
    let _qf3_var = find_child_by_san(&tree, nf6_var, "Qf3");

    // Ply 11 & 13: mate-in-1 eval and final clock
    assert_eq!(
        tree.annotations(main[11])
            .expect("Bxf7+ ann")
            .eval
            .as_deref(),
        Some("#1")
    );
    let nd5_ann = tree.annotations(main[13]).expect("Nd5# ann");
    assert_eq!(nd5_ann.clock.as_deref(), Some("0:02:46"));
    assert_eq!(nd5_ann.eval, None);
}

#[test]
fn parses_lichess_multi_chapter_study_fixture() {
    let raw = include_str!("../../../tests/fixtures/lichess_study.pgn");
    let games = parse_pgn_games(raw).expect("parse lichess_study.pgn");
    assert_eq!(games.len(), 2);

    // Chapter 1: Sicilian Najdorf with root drawings, nested variations, pre-comments, NAGs
    let ch1 = &games[0];
    assert_eq!(ch1.header("ECO"), Some("B90"));
    assert_eq!(ch1.result(), Some(Outcome::Unknown));

    let ch1_root_ann = ch1.annotations(ch1.root()).expect("root ann");
    assert_eq!(
        ch1_root_ann.comment,
        "Core Sicilian structures with nested lines."
    );
    assert_eq!(
        ch1_root_ann.drawings,
        vec![
            BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            },
            BoardDrawing::Circle {
                color: DrawingColor::Yellow,
                square: Square::D5,
            },
            BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            },
            BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::C7,
                to: Square::C5,
            },
        ]
    );

    let main1 = ch1.main_line();
    assert_eq!(
        main_line_sans(ch1),
        vec![
            "e4", "c5", "Nf3", "d6", "d4", "cxd4", "Nxd4", "Nf6", "Nc3", "a6", "Be3", "e5", "Nb3",
            "Be6",
        ]
    );

    // Branch at 2. Nf3 (main1[3]) has 3 children: [2... d6, 2... Nc6, 2... e6]
    let nf3 = main1[3];
    assert_eq!(ch1.node(nf3).expect("Nf3").children().len(), 3);
    let nc6 = find_child_by_san(ch1, nf3, "Nc6");
    assert_eq!(
        ch1.annotations(nc6).expect("Nc6").pre_comment,
        "Classical move order"
    );

    // Nested variation inside 2... Nc6: 4... Nf6 vs (4... g6 { [%cal ...] })
    let nc6_d4 = find_child_by_san(ch1, nc6, "d4");
    let nc6_cxd4 = find_child_by_san(ch1, nc6_d4, "cxd4");
    let nc6_nxd4 = find_child_by_san(ch1, nc6_cxd4, "Nxd4");
    let nc6_nf6 = find_child_by_san(ch1, nc6_nxd4, "Nf6");
    let nc6_g6 = find_child_by_san(ch1, nc6_nxd4, "g6");
    let g6_ann = ch1.annotations(nc6_g6).expect("g6 ann");
    assert_eq!(g6_ann.comment, "Accelerated Dragon setup.");
    assert_eq!(
        g6_ann.drawings,
        vec![
            BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::G8,
                to: Square::F6,
            },
            BoardDrawing::Arrow {
                color: DrawingColor::Yellow,
                from: Square::F8,
                to: Square::G7,
            },
        ]
    );

    let svesh_nc3 = find_child_by_san(ch1, nc6_nf6, "Nc3");
    let svesh_e5 = find_child_by_san(ch1, svesh_nc3, "e5");
    assert_eq!(
        ch1.annotations(svesh_e5).expect("e5").nags,
        vec![Nag::INTERESTING]
    );
    assert_eq!(
        ch1.annotations(svesh_e5).expect("e5").comment,
        "Sveshnikov pushes immediately."
    );

    // Second sibling variation 2... e6 (Kan sideline)
    let e6 = find_child_by_san(ch1, nf3, "e6");
    assert_eq!(ch1.annotations(e6).expect("e6").pre_comment, "Kan sideline");
    let kan_d4 = find_child_by_san(ch1, e6, "d4");
    let kan_cxd4 = find_child_by_san(ch1, kan_d4, "cxd4");
    let kan_nxd4 = find_child_by_san(ch1, kan_cxd4, "Nxd4");
    let kan_a6 = find_child_by_san(ch1, kan_nxd4, "a6");
    assert_eq!(ch1.annotations(kan_a6).expect("a6").nags, vec![Nag(14)]);

    // Pre-comment after variations attaches to 3. d4 on main line
    assert_eq!(
        ch1.annotations(main1[5]).expect("3. d4").pre_comment,
        "Back to the Najdorf main line."
    );

    // 5... a6! drawings + NAG + prose
    let a6_ann = ch1.annotations(main1[10]).expect("a6 ann");
    assert_eq!(a6_ann.nags, vec![Nag::GOOD]);
    assert_eq!(a6_ann.comment, "Prevents Bb5+ and prepares ...e5 or ...b5.");
    assert_eq!(
        a6_ann.drawings,
        vec![
            BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::B5,
            },
            BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::A7,
                to: Square::A6,
            },
            BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::A6,
                to: Square::B5,
            },
        ]
    );

    // Chapter 2: Custom FEN starting with Black on move 40
    let ch2 = &games[1];
    assert_eq!(ch2.root_fen(), Some("8/8/4k3/8/4P3/4K3/8/8 b - - 0 40"));
    let ch2_root_pos = ch2.node(ch2.root()).expect("root").position();
    assert_eq!(ch2_root_pos.turn(), Color::Black);
    assert_eq!(ch2_root_pos.fullmoves(), 40);
    assert_eq!(
        ch2.annotations(ch2.root()).expect("ch2 root").comment,
        "Black tries to hold the opposition."
    );
    assert_eq!(main_line_sans(ch2), vec!["Ke5", "Kd3", "Kd6", "Kd4", "Ke6"]);

    let ch2_main = ch2.main_line();
    let ke5_ann = ch2.annotations(ch2_main[1]).expect("Ke5 ann");
    assert_eq!(ke5_ann.eval.as_deref(), Some("5.20"));
    assert_eq!(ke5_ann.drawings.len(), 2);

    // Sideline 41... Ke6
    let ke6_var = find_child_by_san(ch2, ch2_main[2], "Ke6");
    assert_eq!(
        ch2.annotations(ke6_var).expect("ke6 var").comment,
        "Gives up ground immediately."
    );
}

#[test]
fn parses_chesscom_multi_game_fixture_and_crlf_variants() {
    let raw = include_str!("../../../tests/fixtures/chesscom_game.pgn");
    let games = parse_pgn_games(raw).expect("parse chesscom_game.pgn");
    assert_eq!(games.len(), 2);

    // Game 1: Standard Chess.com Live Chess export with tenths-of-second clocks & CurrentPosition
    let g1 = &games[0];
    assert_eq!(g1.header("Site"), Some("Chess.com"));
    assert_eq!(g1.header("White"), Some("rapid_player1"));
    assert_eq!(g1.header("Black"), Some("elephant_trapper"));
    assert_eq!(
        g1.header("Link"),
        Some("https://www.chess.com/game/live/123456789012")
    );
    assert_eq!(
        g1.result(),
        Some(Outcome::Known(KnownOutcome::Decisive {
            winner: Color::Black,
        }))
    );

    let g1_main = g1.main_line();
    assert_eq!(
        main_line_sans(g1),
        vec![
            "d4", "d5", "c4", "e6", "Nc3", "Nf6", "Bg5", "Nbd7", "cxd5", "exd5", "Nxd5", "Nxd5",
            "Bxd8", "Bb4+", "Qd2", "Bxd2+", "Kxd2", "Kxd8",
        ]
    );
    assert_eq!(
        g1.annotations(g1_main[1]).expect("d4").clock.as_deref(),
        Some("0:09:59.9")
    );
    assert_eq!(
        g1.annotations(g1_main[2]).expect("d5").clock.as_deref(),
        Some("0:09:58.7")
    );
    assert_eq!(
        g1.annotations(g1_main[11]).expect("Nxd5?").nags,
        vec![Nag::MISTAKE]
    );
    assert_eq!(
        g1.annotations(g1_main[12]).expect("Nxd5!").nags,
        vec![Nag::GOOD]
    );
    // Final position matches Chess.com CurrentPosition header!
    let final_fen = g1
        .node(*g1_main.last().expect("final"))
        .expect("node")
        .position()
        .to_fen();
    assert_eq!(Some(final_fen.as_str()), g1.header("CurrentPosition"));

    // Game 2: Annotated Berlin endgame with [%emt], [%cal], [%csl], [%eval], variation, 1/2-1/2
    let g2 = &games[1];
    assert_eq!(g2.result(), Some(Outcome::Known(KnownOutcome::Draw)));
    let g2_main = g2.main_line();
    let oo_ann = g2.annotations(g2_main[7]).expect("4. O-O");
    assert_eq!(oo_ann.clock.as_deref(), Some("0:02:57.9"));
    assert_eq!(
        oo_ann.extra_commands,
        vec![CommentCommand::new("emt", "0:00:01.2")]
    );

    // Variation (4. d3 Bc5 5. c3 O-O)
    let d3_var = find_child_by_san(g2, g2_main[6], "d3");
    let bc5_var = find_child_by_san(g2, d3_var, "Bc5");
    let c3_var = find_child_by_san(g2, bc5_var, "c3");
    let oo_var = find_child_by_san(g2, c3_var, "O-O");
    assert_eq!(
        g2.annotations(oo_var).expect("oo var").comment,
        "Anti-Berlin solid setup"
    );

    // 4... Nxe4 drawings
    let nxe4_ann = g2.annotations(g2_main[8]).expect("Nxe4");
    assert_eq!(nxe4_ann.clock.as_deref(), Some("0:02:57.0"));
    assert_eq!(
        nxe4_ann.drawings,
        vec![
            BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E4,
                to: Square::D6,
            },
            BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            },
        ]
    );

    let kxd8_ann = g2
        .annotations(*g2_main.last().expect("Kxd8"))
        .expect("Kxd8 ann");
    assert_eq!(kxd8_ann.clock.as_deref(), Some("0:02:51.0"));
    assert_eq!(kxd8_ann.eval.as_deref(), Some("0.00"));
    assert_eq!(kxd8_ann.comment, "Classic Berlin endgame.");

    // CRLF + UTF-8 BOM + trailing blank lines produce identical parsed trees
    let crlf_with_bom = format!("\u{FEFF}{}\r\n\r\n", raw.replace('\n', "\r\n"));
    let crlf_games = parse_pgn_games(&crlf_with_bom).expect("parse CRLF + BOM");
    assert_eq!(crlf_games, games);
}

#[test]
fn round_trips_single_and_multi_game_lichess_and_chesscom_fixtures_losslessly() {
    // 1. Single-game Lichess annotated export
    let lichess_raw = include_str!("../../../tests/fixtures/lichess_game.pgn");
    let lichess_tree = parse_pgn(lichess_raw).expect("parse lichess_game.pgn");
    let lichess_serialized = serialize_pgn(&lichess_tree);
    let lichess_reparsed = parse_pgn(&lichess_serialized).expect("reparse lichess_game.pgn");
    assert_eq!(
        lichess_reparsed, lichess_tree,
        "lichess_game.pgn must round-trip losslessly"
    );
    assert_eq!(
        serialize_pgn(&lichess_reparsed),
        lichess_serialized,
        "lichess_game.pgn serialization must be idempotent"
    );

    // 2. Multi-chapter Lichess study (nested variations, pre-comments, drawings, custom FEN)
    let study_raw = include_str!("../../../tests/fixtures/lichess_study.pgn");
    let study_games = parse_pgn_games(study_raw).expect("parse lichess_study.pgn");
    let study_serialized = serialize_pgn_games(&study_games);
    let study_reparsed = parse_pgn_games(&study_serialized).expect("reparse lichess_study.pgn");
    assert_eq!(
        study_reparsed, study_games,
        "lichess_study.pgn must round-trip losslessly across all chapters"
    );
    assert_eq!(
        serialize_pgn_games(&study_reparsed),
        study_serialized,
        "lichess_study.pgn serialization must be idempotent"
    );

    // 3. Multi-game Chess.com export (tenths-of-second clocks, [%emt], drawings, variations, 0-1 & 1/2-1/2)
    let chesscom_raw = include_str!("../../../tests/fixtures/chesscom_game.pgn");
    let chesscom_games = parse_pgn_games(chesscom_raw).expect("parse chesscom_game.pgn");
    let chesscom_serialized = serialize_pgn_games(&chesscom_games);
    let chesscom_reparsed =
        parse_pgn_games(&chesscom_serialized).expect("reparse chesscom_game.pgn");
    assert_eq!(
        chesscom_reparsed, chesscom_games,
        "chesscom_game.pgn must round-trip losslessly across all games"
    );
    assert_eq!(
        serialize_pgn_games(&chesscom_reparsed),
        chesscom_serialized,
        "chesscom_game.pgn serialization must be idempotent"
    );
}
