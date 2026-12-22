//! Search state machine: which search the engine runs, and which output belongs to it.
//!
//! Pure logic with no threads or I/O, modelled on Nibbler's `90_engine.js`. The owner feeds it
//! [`EngineEvent`]s and user intents ([`SearchMachine::set_desired`], [`SearchMachine::set_option`],
//! ...) and executes the returned [`SearchAction`]s (UCI commands to send, analysis to store).
//!
//! The engine runs at most one search (`running`); the GUI wants one search (`desired`). Changing
//! `desired` while a search runs sends `stop` once and waits for that search's `bestmove` before
//! the next `position` + `go`, so every `go` is matched by exactly one `bestmove` and info lines
//! can always be attributed to the search that produced them:
//!
//! - [`SearchState::Idle`]: nothing running; `setoption` / `ucinewgame` go out immediately.
//! - [`SearchState::Running`]: the running search is the desired one.
//! - [`SearchState::Changing`]: `stop` sent; the desired search starts after `bestmove`.
//! - [`SearchState::Ending`]: `stop` sent; nothing starts after `bestmove`.
//!
//! Desired searches are identified by a fresh [`SearchId`], not by their parameters: a search that
//! was stopped cannot be resumed, so re-requesting the same position after a stop starts anew.

use luft_core::{
    CastlingMode, Color, CoreError, EngineKind, Eval, GameTree, NodeId, PositionState, ScoreBound,
};

use crate::parse::{EngineLine, Info, UciOptionKind, VerboseMoveStats, VerboseTarget};
use crate::process::{EngineEvent, EngineIdentity, setoption_command};

/// GUI-managed UCI option toggled automatically to match the searched position's castling mode.
const UCI_CHESS960_OPTION: &str = "UCI_Chess960";
const MULTIPV_OPTION: &str = "MultiPV";

/// Lc0 analysis defaults (Nibbler `forced_lc0_options` + `standard_lc0_options`).
pub const LC0_ANALYSIS_DEFAULTS: [(&str, &str); 11] = [
    ("VerboseMoveStats", "true"),
    ("LogLiveStats", "true"),
    ("MultiPV", "500"),
    ("SmartPruningFactor", "0"),
    ("UCI_ShowWDL", "true"),
    ("ScoreType", "WDL_mu"),
    ("MoveOverheadMs", "0"),
    ("ContemptMode", "white_side_analysis"),
    ("Contempt", "0"),
    ("WDLCalibrationElo", "0"),
    ("WDLEvalObjectivity", "0"),
];

/// Alpha-beta analysis defaults: Nibbler `standard_ab_options` plus `MultiPV=3`
/// (user decision, M3.7), so the panel and arrows show three candidate lines.
pub const ALPHA_BETA_ANALYSIS_DEFAULTS: [(&str, &str); 4] = [
    ("UCI_ShowWDL", "true"),
    ("Contempt", "0"),
    ("Move Overhead", "0"),
    ("MultiPV", "3"),
];

/// Identifies one desired search; every call that changes the desired search mints a new id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SearchId(u64);

impl SearchId {
    /// Numeric value (for diagnostics and tests).
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// How long a search runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchLimit {
    /// `go infinite`: runs until stopped.
    Infinite,
    /// `go nodes <n>`.
    Nodes(u64),
    /// `go depth <n>` (meaningful for alpha-beta engines only).
    Depth(u32),
    /// `go movetime <ms>`.
    MoveTimeMs(u64),
}

impl SearchLimit {
    /// Node limit from a profile (`None` or `0` = unlimited).
    #[must_use]
    pub fn from_node_limit(nodes: Option<u64>) -> Self {
        match nodes {
            Some(n) if n > 0 => Self::Nodes(n),
            _ => Self::Infinite,
        }
    }

    /// The UCI `go` command for this limit.
    #[must_use]
    pub fn go_command(self) -> String {
        match self {
            Self::Infinite => "go infinite".to_owned(),
            Self::Nodes(n) => format!("go nodes {n}"),
            Self::Depth(n) => format!("go depth {n}"),
            Self::MoveTimeMs(ms) => format!("go movetime {ms}"),
        }
    }

    /// The UCI `go` command for this limit, optionally restricted to `searchmoves`.
    #[must_use]
    pub fn go_command_with_moves(self, searchmoves: &[String]) -> String {
        let base = self.go_command();
        let moves: Vec<&str> = searchmoves
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .collect();
        if moves.is_empty() {
            base
        } else {
            format!("{base} searchmoves {}", moves.join(" "))
        }
    }
}

/// Purpose of a [`SearchRequest`], used to isolate transient searches from normal per-node cache
/// entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SearchKind {
    /// Normal unrestricted analysis of the position at `node` (cacheable per-node).
    #[default]
    Normal,
    /// Candidate-move-restricted search (`go ... searchmoves ...`) for `node` (transient).
    Restricted,
    /// Null-move opponent-threat search for `node` with side-to-move flipped (transient).
    Threat,
}

/// A search the GUI wants: one game-tree node with its full move history (or a null-move threat
/// FEN) and optional `searchmoves` restriction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    /// Node being analysed (key for the caller's analysis cache).
    pub node: NodeId,
    /// Full `position startpos|fen <root> [moves ...]` command.
    pub position: String,
    /// Side to move in the searched position, used to convert scores to White's point of view.
    pub side_to_move: Color,
    /// Standard or Chess960 castling rules; drives automatic `UCI_Chess960` synchronization.
    pub castling_mode: CastlingMode,
    pub limit: SearchLimit,
    /// Optional restricted root-move list emitted as `go ... searchmoves <moves...>`.
    /// Empty means unrestricted (search all legal moves).
    pub searchmoves: Vec<String>,
    /// Purpose of this search (`Normal`, `Restricted`, or `Threat`).
    pub kind: SearchKind,
    /// Fewest lines (`MultiPV`) this search has to report. A lower engine setting is raised for
    /// this search only.
    pub min_multipv: Option<u32>,
}

impl SearchRequest {
    /// Builds the normal unrestricted request for `node`, or `Ok(None)` if the position is game
    /// over (checkmate, stalemate, insufficient material), which is never searched.
    pub fn for_node(
        tree: &GameTree,
        node: NodeId,
        limit: SearchLimit,
    ) -> Result<Option<Self>, CoreError> {
        let position = tree.uci_position_command(node)?;
        let Some(state) = tree.node(node).map(luft_core::GameNode::position) else {
            return Err(CoreError::InvalidNodeId(node));
        };
        if state.is_game_over() {
            return Ok(None);
        }
        Ok(Some(Self {
            node,
            position,
            side_to_move: state.turn(),
            castling_mode: tree.castling_mode(),
            limit,
            searchmoves: Vec::new(),
            kind: SearchKind::Normal,
            min_multipv: None,
        }))
    }

    /// Builds a `searchmoves`-restricted request for `node`, validating each candidate move
    /// against the node's legal moves and canonicalizing into the tree's [`CastlingMode`].
    ///
    /// Returns `Ok(None)` if the position is game over or if none of `allowed_moves` are legal.
    pub fn for_node_with_searchmoves<I, S>(
        tree: &GameTree,
        node: NodeId,
        limit: SearchLimit,
        allowed_moves: I,
    ) -> Result<Option<Self>, CoreError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let Some(base) = Self::for_node(tree, node, limit)? else {
            return Ok(None);
        };
        let Some(state) = tree.node(node).map(luft_core::GameNode::position) else {
            return Err(CoreError::InvalidNodeId(node));
        };
        let mut legal_filtered = Vec::new();
        for raw in allowed_moves {
            if let Ok(mv) = state.parse_uci(raw.as_ref())
                && let Ok((_, rec)) = state.play(mv)
            {
                legal_filtered.push(rec.uci);
            }
        }
        legal_filtered.sort();
        legal_filtered.dedup();
        if legal_filtered.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            searchmoves: legal_filtered,
            kind: SearchKind::Restricted,
            ..base
        }))
    }

    /// Builds a transient null-move opponent-threat request for `node` from an already-constructed
    /// null-move [`PositionState`], or `None` if the opponent has no legal moves (game over).
    #[must_use]
    pub fn for_threat_position(
        node: NodeId,
        threat_pos: &PositionState,
        limit: SearchLimit,
    ) -> Option<Self> {
        if threat_pos.is_game_over() {
            return None;
        }
        Some(Self {
            node,
            position: format!("position fen {}", threat_pos.to_fen()),
            side_to_move: threat_pos.turn(),
            castling_mode: threat_pos.castling_mode(),
            limit,
            searchmoves: Vec::new(),
            kind: SearchKind::Threat,
            min_multipv: None,
        })
    }

    /// Builds a transient null-move opponent-threat request for `node`, or `Ok(None)` if the
    /// position cannot be threat-searched (game over, side to move in check, or opponent has no
    /// legal moves after passing the turn).
    pub fn for_threat(
        tree: &GameTree,
        node: NodeId,
        limit: SearchLimit,
    ) -> Result<Option<Self>, CoreError> {
        let Some(state) = tree.node(node).map(luft_core::GameNode::position) else {
            return Err(CoreError::InvalidNodeId(node));
        };
        let Ok(threat_pos) = state.null_move() else {
            return Ok(None);
        };
        Ok(Self::for_threat_position(node, &threat_pos, limit))
    }

    /// Returns a copy of this request with `searchmoves` trimmed, sorted, and deduplicated.
    ///
    /// Non-threat requests automatically update `kind` to [`SearchKind::Restricted`] when
    /// `searchmoves` is non-empty, or [`SearchKind::Normal`] when empty.
    #[must_use]
    pub fn with_searchmoves<I, S>(mut self, moves: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut normalized: Vec<String> = moves
            .into_iter()
            .map(Into::into)
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
            .collect();
        normalized.sort();
        normalized.dedup();
        self.searchmoves = normalized;
        if self.kind != SearchKind::Threat {
            self.kind = if self.searchmoves.is_empty() {
                SearchKind::Normal
            } else {
                SearchKind::Restricted
            };
        }
        self
    }

    /// Returns a copy of this request that reports at least `lines` lines.
    #[must_use]
    pub const fn with_min_multipv(mut self, lines: u32) -> Self {
        self.min_multipv = Some(lines);
        self
    }

    /// Effective [`SearchKind`]: any request with non-empty `searchmoves` is never
    /// [`SearchKind::Normal`], preventing restricted results from polluting per-node cache entries.
    #[must_use]
    pub fn effective_kind(&self) -> SearchKind {
        match self.kind {
            SearchKind::Threat => SearchKind::Threat,
            SearchKind::Restricted => SearchKind::Restricted,
            SearchKind::Normal if self.has_searchmoves() => SearchKind::Restricted,
            SearchKind::Normal => SearchKind::Normal,
        }
    }

    /// The UCI `go` command to send for this request (including `searchmoves` when set).
    #[must_use]
    pub fn go_command(&self) -> String {
        self.limit.go_command_with_moves(&self.searchmoves)
    }

    fn has_searchmoves(&self) -> bool {
        self.searchmoves.iter().any(|m| !m.trim().is_empty())
    }

    fn allows_move(&self, uci: &str) -> bool {
        !self.has_searchmoves()
            || self
                .searchmoves
                .iter()
                .any(|allowed| allowed.trim().eq_ignore_ascii_case(uci))
    }
}

/// Lifecycle state, derived from the running and desired searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchState {
    Idle,
    Running,
    Changing,
    Ending,
}

/// Why a search ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchEnd {
    /// The engine finished on its own (limit reached); carries its `bestmove`.
    Completed {
        best: Option<String>,
        ponder: Option<String>,
    },
    /// Stopped by Luft (halt, navigation, option change, new game).
    Stopped,
    /// The engine process crashed or exited during the search.
    Lost,
}

/// An `info` line accepted for a running search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchInfo {
    pub search: SearchId,
    pub node: NodeId,
    pub kind: SearchKind,
    /// Raw parsed line (scores in side-to-move point of view).
    pub info: Info,
    /// Score/WDL of the line converted to White's point of view, if present.
    pub eval: Option<Eval>,
}

/// An Lc0 `VerboseMoveStats` line accepted for a running search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchVerboseStats {
    pub search: SearchId,
    pub node: NodeId,
    pub kind: SearchKind,
    /// Raw parsed line (values in root side-to-move point of view).
    pub stats: VerboseMoveStats,
    /// WDL / Q of the line converted to White's point of view, if present.
    pub eval: Option<Eval>,
}

/// Something the owner of a [`SearchMachine`] must do or may record.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchAction {
    /// Write this UCI command to the engine.
    Send(String),
    /// A search was started (`position` + `go` were just sent).
    Started {
        search: SearchId,
        node: NodeId,
        kind: SearchKind,
    },
    /// Analysis for the running search.
    Info(SearchInfo),
    VerboseStats(SearchVerboseStats),
    /// A search ended; its analysis is final.
    Ended {
        search: SearchId,
        node: NodeId,
        kind: SearchKind,
        end: SearchEnd,
    },
    /// An engine `info string ERROR ...` message (text after `info string`).
    EngineError(String),
}

/// Tunables of a [`SearchMachine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchConfig {
    /// Send Nibbler's analysis defaults on every `Ready` (default `true`).
    pub analysis_defaults: bool,
    /// Options (name, value) set by the user's engine profile; analysis defaults never override
    /// them.
    pub profile_options: Vec<(String, String)>,
    /// Keep alpha-beta `lowerbound`/`upperbound` lines (dropped by default, like Nibbler).
    pub accept_bounds: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            analysis_defaults: true,
            profile_options: Vec::new(),
            accept_bounds: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveSearch {
    id: SearchId,
    request: SearchRequest,
}

/// A command that may only be sent while no search is running.
#[derive(Debug, Clone, PartialEq, Eq)]
enum IdleCommand {
    SetOption { name: String, value: String },
    NewGame,
}

/// The search state machine; see the module docs.
#[derive(Debug)]
pub struct SearchMachine {
    config: SearchConfig,
    /// `Some` between `Ready` and a crash/exit/error.
    identity: Option<EngineIdentity>,
    running: Option<ActiveSearch>,
    desired: Option<ActiveSearch>,
    /// Commands held until the engine is idle (and ready).
    held: Vec<IdleCommand>,
    /// Options set at runtime, re-sent after every (re)start of the engine.
    runtime_options: Vec<(String, String)>,
    /// Last `UCI_Chess960` mode synchronized to the current engine process.
    applied_chess960: Option<bool>,
    /// `MultiPV` raised for a search that needs more lines than the normal setting gives.
    raised_multipv: Option<i64>,
    next_id: u64,
}

impl SearchMachine {
    #[must_use]
    pub fn new(config: SearchConfig) -> Self {
        Self {
            config,
            identity: None,
            running: None,
            desired: None,
            held: Vec::new(),
            runtime_options: Vec::new(),
            applied_chess960: None,
            raised_multipv: None,
            next_id: 0,
        }
    }

    #[must_use]
    pub fn state(&self) -> SearchState {
        match (&self.running, &self.desired) {
            (None, _) => SearchState::Idle,
            (Some(running), Some(desired)) if running.id == desired.id => SearchState::Running,
            (Some(_), Some(_)) => SearchState::Changing,
            (Some(_), None) => SearchState::Ending,
        }
    }

    /// Whether the engine finished its handshake and has not crashed or exited since.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.identity.is_some()
    }

    /// Engine identity once ready (name, kind, advertised UCI options).
    #[must_use]
    pub fn identity(&self) -> Option<&EngineIdentity> {
        self.identity.as_ref()
    }

    /// Engine kind once ready (filters info differently for alpha-beta and MCTS).
    #[must_use]
    pub fn kind(&self) -> Option<EngineKind> {
        self.identity.as_ref().map(|identity| identity.kind)
    }

    /// The search the engine is currently running, if any.
    #[must_use]
    pub fn running(&self) -> Option<(SearchId, &SearchRequest)> {
        self.running.as_ref().map(|s| (s.id, &s.request))
    }

    /// The search Luft wants to run, if any.
    #[must_use]
    pub fn desired(&self) -> Option<(SearchId, &SearchRequest)> {
        self.desired.as_ref().map(|s| (s.id, &s.request))
    }

    /// Requests a search (`None` halts). A request equal to the current desired one is a no-op;
    /// anything else stops the running search (once) and starts the new one after `bestmove`.
    pub fn set_desired(&mut self, request: Option<SearchRequest>) -> Vec<SearchAction> {
        if self.desired.as_ref().map(|s| &s.request) == request.as_ref() {
            return Vec::new();
        }
        let next = request.map(|request| self.mint(request));
        self.replace_desired(next)
    }

    /// Stops the current search, if any (same as `set_desired(None)`).
    pub fn halt(&mut self) -> Vec<SearchAction> {
        self.set_desired(None)
    }

    /// Sets a UCI option (empty `value` presses a button). Sent at once when idle; otherwise held
    /// until `bestmove`, and a desired search restarts so the option takes effect. Options are
    /// re-sent after an engine restart; unadvertised options are skipped with a warning.
    pub fn set_option(&mut self, name: &str, value: &str) -> Vec<SearchAction> {
        self.held.retain(|cmd| {
            !matches!(cmd, IdleCommand::SetOption { name: held, .. } if held.eq_ignore_ascii_case(name))
        });
        self.held.push(IdleCommand::SetOption {
            name: name.to_owned(),
            value: value.to_owned(),
        });
        self.after_idle_command()
    }

    /// Sends `ucinewgame` (when idle), restarting a desired search afterwards.
    pub fn new_game(&mut self) -> Vec<SearchAction> {
        if !self.held.contains(&IdleCommand::NewGame) {
            self.held.push(IdleCommand::NewGame);
        }
        self.after_idle_command()
    }

    /// Feeds one engine event; returns what to send and what to record.
    pub fn handle_event(&mut self, event: &EngineEvent) -> Vec<SearchAction> {
        match event {
            EngineEvent::Ready { identity, .. } => self.on_ready(identity.clone()),
            EngineEvent::Line(line) => self.handle_line(line),
            EngineEvent::Stderr(_) | EngineEvent::IoLog(_) => Vec::new(),
            EngineEvent::Crashed { .. } | EngineEvent::Error(_) | EngineEvent::Exited(_) => {
                self.on_lost()
            }
        }
    }

    /// Feeds one parsed engine stdout line (part of [`Self::handle_event`]).
    pub fn handle_line(&mut self, line: &EngineLine) -> Vec<SearchAction> {
        match line {
            EngineLine::Info(info) => self.on_info(info).into_iter().collect(),
            EngineLine::VerboseMoveStats(stats) => self.on_verbose(stats).into_iter().collect(),
            EngineLine::InfoString(text) if text.starts_with("ERROR") => {
                vec![SearchAction::EngineError(text.clone())]
            }
            EngineLine::BestMove { best, ponder } => self.on_bestmove(best, ponder),
            _ => Vec::new(),
        }
    }

    fn mint(&mut self, request: SearchRequest) -> ActiveSearch {
        self.next_id += 1;
        ActiveSearch {
            id: SearchId(self.next_id),
            request,
        }
    }

    fn replace_desired(&mut self, next: Option<ActiveSearch>) -> Vec<SearchAction> {
        let was_running = self.state() == SearchState::Running;
        self.desired = next;
        if self.running.is_some() {
            if was_running && self.state() != SearchState::Running {
                return vec![SearchAction::Send("stop".to_owned())];
            }
            Vec::new()
        } else {
            self.flush_and_start()
        }
    }

    fn after_idle_command(&mut self) -> Vec<SearchAction> {
        match self.state() {
            SearchState::Idle => self.flush_and_start(),
            // Restart the desired search so the held command applies after `bestmove`.
            SearchState::Running => {
                let restarted = self.desired.clone().map(|s| self.mint(s.request));
                self.replace_desired(restarted)
            }
            SearchState::Changing | SearchState::Ending => Vec::new(),
        }
    }

    /// When idle and ready: sends held commands, then starts the desired search.
    fn flush_and_start(&mut self) -> Vec<SearchAction> {
        let Some(identity) = &self.identity else {
            return Vec::new();
        };
        debug_assert!(self.running.is_none());
        let mut actions = Vec::new();
        if let Some(search) = &self.desired {
            let want_960 = search.request.castling_mode == CastlingMode::Chess960;
            if let Some(cmd) = sync_chess960_command(
                identity,
                &self.config.profile_options,
                &self.runtime_options,
                &mut self.applied_chess960,
                want_960,
            ) {
                actions.push(SearchAction::Send(cmd));
            }
        }
        for cmd in std::mem::take(&mut self.held) {
            match cmd {
                IdleCommand::NewGame => actions.push(SearchAction::Send("ucinewgame".to_owned())),
                IdleCommand::SetOption { name, value } => {
                    if let Some((name, value, is_button)) =
                        resolve_option_with_kind(identity, &name, &value)
                    {
                        actions.push(SearchAction::Send(setoption_command(&name, &value)));
                        if name.eq_ignore_ascii_case(MULTIPV_OPTION) {
                            self.raised_multipv = None;
                        }
                        if !is_button {
                            self.runtime_options
                                .retain(|(held, _)| !held.eq_ignore_ascii_case(&name));
                            self.runtime_options.push((name, value));
                        }
                    } else {
                        log::warn!("engine does not advertise option {name:?}; not sent");
                    }
                }
            }
        }
        if let Some(search) = self.desired.clone() {
            if let Some(cmd) = sync_multipv_command(
                identity,
                &self.config,
                &self.runtime_options,
                &mut self.raised_multipv,
                search.request.min_multipv,
            ) {
                actions.push(SearchAction::Send(cmd));
            }
            actions.push(SearchAction::Send(search.request.position.clone()));
            actions.push(SearchAction::Send(search.request.go_command()));
            actions.push(SearchAction::Started {
                search: search.id,
                node: search.request.node,
                kind: search.request.effective_kind(),
            });
            self.running = Some(search);
        }
        actions
    }

    fn on_ready(&mut self, identity: EngineIdentity) -> Vec<SearchAction> {
        let mut actions = self.on_lost();
        let mut options = if self.config.analysis_defaults {
            analysis_default_options(&identity)
        } else {
            Vec::new()
        };
        // Profile and runtime options win over defaults of the same name.
        options.retain(|(name, _)| {
            let overridden = |other: &String| other.eq_ignore_ascii_case(name);
            !self.config.profile_options.iter().map(|(n, _)| n).any(overridden)
                && !self.runtime_options.iter().map(|(n, _)| n).any(overridden)
                && !self.held.iter().any(|cmd| {
                    matches!(cmd, IdleCommand::SetOption { name: held, .. } if overridden(held))
                })
        });
        options.extend(
            self.runtime_options
                .iter()
                .filter_map(|(name, value)| resolve_option(&identity, name, value)),
        );
        actions.extend(
            options
                .into_iter()
                .map(|(name, value)| SearchAction::Send(setoption_command(&name, &value))),
        );
        self.identity = Some(identity);
        // A fresh id after a (re)start keeps searches of different processes apart.
        let desired = self.desired.take().map(|s| self.mint(s.request));
        self.desired = desired;
        actions.extend(self.flush_and_start());
        actions
    }

    /// The engine is gone (crash, exit, error) or restarted: no search is running any more.
    fn on_lost(&mut self) -> Vec<SearchAction> {
        self.identity = None;
        self.applied_chess960 = None;
        self.raised_multipv = None;
        // `desired` is kept and re-issued (with a fresh id) on the next `Ready`.
        let Some(running) = self.running.take() else {
            return Vec::new();
        };
        vec![SearchAction::Ended {
            search: running.id,
            node: running.request.node,
            kind: running.request.effective_kind(),
            end: SearchEnd::Lost,
        }]
    }

    fn on_bestmove(&mut self, best: &Option<String>, ponder: &Option<String>) -> Vec<SearchAction> {
        let Some(completed) = self.running.take() else {
            log::debug!("ignoring bestmove with no running search");
            return Vec::new();
        };
        let finished_naturally = self.desired.as_ref().is_some_and(|d| d.id == completed.id);
        let end = if finished_naturally {
            // The engine reached its limit; nothing more to search until asked again.
            self.desired = None;
            SearchEnd::Completed {
                best: best.clone(),
                ponder: ponder.clone(),
            }
        } else {
            SearchEnd::Stopped
        };
        let mut actions = vec![SearchAction::Ended {
            search: completed.id,
            node: completed.request.node,
            kind: completed.request.effective_kind(),
            end,
        }];
        actions.extend(self.flush_and_start());
        actions
    }

    /// The running search a line may be attributed to, if the line is not stale.
    fn current_for_output(&self) -> Option<&ActiveSearch> {
        let running = self.running.as_ref()?;
        match self.kind()? {
            EngineKind::Mcts => Some(running),
            // Alpha-beta engines emit truncated PVs once stopped: keep only the desired search.
            EngineKind::AlphaBeta => (self.state() == SearchState::Running).then_some(running),
        }
    }

    fn on_info(&self, info: &Info) -> Option<SearchAction> {
        let search = self.current_for_output()?;
        if info.bound != ScoreBound::Exact
            && info.score.is_some()
            && self.kind() == Some(EngineKind::AlphaBeta)
            && !self.config.accept_bounds
        {
            return None;
        }
        if let Some(first_move) = info.pv.first()
            && !search.request.allows_move(first_move)
        {
            return None;
        }
        let side = search.request.side_to_move;
        Some(SearchAction::Info(SearchInfo {
            search: search.id,
            node: search.request.node,
            kind: search.request.effective_kind(),
            info: info.clone(),
            eval: info.eval().map(|eval| eval.to_white_pov(side)),
        }))
    }

    fn on_verbose(&self, stats: &VerboseMoveStats) -> Option<SearchAction> {
        let search = self.current_for_output()?;
        if let VerboseTarget::Move(uci) = &stats.target
            && !search.request.allows_move(uci)
        {
            return None;
        }
        let side = search.request.side_to_move;
        Some(SearchAction::VerboseStats(SearchVerboseStats {
            search: search.id,
            node: search.request.node,
            kind: search.request.effective_kind(),
            stats: stats.clone(),
            eval: stats.eval().map(|eval| eval.to_white_pov(side)),
        }))
    }
}

/// Nibbler's analysis defaults for the engine's kind, limited to options it advertises
/// (advertised spelling; combo values must be one of the advertised `var`s).
#[must_use]
pub fn analysis_default_options(identity: &EngineIdentity) -> Vec<(String, String)> {
    let defaults: &[(&str, &str)] = match identity.kind {
        EngineKind::Mcts => &LC0_ANALYSIS_DEFAULTS,
        EngineKind::AlphaBeta => &ALPHA_BETA_ANALYSIS_DEFAULTS,
    };
    defaults
        .iter()
        .filter_map(|&(name, value)| resolve_option(identity, name, value))
        .collect()
}

fn sync_chess960_command(
    identity: &EngineIdentity,
    profile_options: &[(String, String)],
    runtime_options: &[(String, String)],
    applied_chess960: &mut Option<bool>,
    want_960: bool,
) -> Option<String> {
    if *applied_chess960 == Some(want_960) {
        return None;
    }
    let Some(option) = identity.option(UCI_CHESS960_OPTION) else {
        if want_960 {
            log::warn!(
                "Chess960 position requested, but engine {:?} does not advertise {UCI_CHESS960_OPTION}",
                identity.name
            );
        }
        *applied_chess960 = Some(want_960);
        return None;
    };
    let already_at_default_standard = applied_chess960.is_none()
        && !want_960
        && matches!(
            option.kind,
            UciOptionKind::Check {
                default: None | Some(false)
            }
        )
        && !profile_options
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(UCI_CHESS960_OPTION))
        && !runtime_options
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(UCI_CHESS960_OPTION));
    *applied_chess960 = Some(want_960);
    if already_at_default_standard {
        return None;
    }
    let value = if want_960 { "true" } else { "false" };
    Some(setoption_command(&option.name, value))
}

/// Raises `MultiPV` for a search that needs `min_lines`, or sets it back to its normal value;
/// `None` if the engine already has the right value.
fn sync_multipv_command(
    identity: &EngineIdentity,
    config: &SearchConfig,
    runtime_options: &[(String, String)],
    raised: &mut Option<i64>,
    min_lines: Option<u32>,
) -> Option<String> {
    let option = identity.option(MULTIPV_OPTION)?;
    let UciOptionKind::Spin { default, max, .. } = &option.kind else {
        return None;
    };
    let is_multipv = |name: &str| name.eq_ignore_ascii_case(MULTIPV_OPTION);
    let normal = runtime_options
        .iter()
        .chain(&config.profile_options)
        .find(|(name, _)| is_multipv(name))
        .map(|(_, value)| value.clone())
        .or_else(|| {
            let defaults = config
                .analysis_defaults
                .then(|| analysis_default_options(identity))?;
            let (_, value) = defaults.into_iter().find(|(name, _)| is_multipv(name))?;
            Some(value)
        })
        .unwrap_or_else(|| default.unwrap_or(1).to_string());
    let normal_lines = normal.trim().parse::<i64>().unwrap_or(1);
    let wanted = min_lines
        .map(|lines| i64::from(lines).min(max.unwrap_or(i64::MAX)))
        .filter(|lines| *lines > normal_lines);
    if wanted == *raised {
        return None;
    }
    *raised = wanted;
    let value = wanted.map_or(normal, |lines| lines.to_string());
    Some(setoption_command(&option.name, &value))
}

/// Matches `name` against the advertised options: returns the advertised spelling and the value
/// to send (lower-case booleans for `check`), or `None` if not advertised or not a valid combo var.
fn resolve_option(identity: &EngineIdentity, name: &str, value: &str) -> Option<(String, String)> {
    resolve_option_with_kind(identity, name, value).map(|(n, v, _)| (n, v))
}

fn resolve_option_with_kind(
    identity: &EngineIdentity,
    name: &str,
    value: &str,
) -> Option<(String, String, bool)> {
    let option = identity.option(name)?;
    let (value, is_button) = match &option.kind {
        UciOptionKind::Button => (String::new(), true),
        UciOptionKind::Check { .. } => (value.to_ascii_lowercase(), false),
        UciOptionKind::Combo { vars, .. } => {
            let var = vars.iter().find(|var| var.eq_ignore_ascii_case(value))?;
            (var.clone(), false)
        }
        _ => (value.to_owned(), false),
    };
    Some((option.name.clone(), value, is_button))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_line;
    use luft_core::{CastlingMode, Score, Wdl};

    const SF_MULTIPV: &str = include_str!("../../../tests/fixtures/uci/stockfish19_multipv.txt");
    const SF_BOUND: &str = include_str!("../../../tests/fixtures/uci/stockfish19_lowerbound.txt");
    const LC0: &str = include_str!("../../../tests/fixtures/uci/lc0_v033_verbose.txt");

    /// Identity built from the handshake part of a recorded transcript.
    fn identity(transcript: &str, kind: EngineKind) -> EngineIdentity {
        let mut identity = EngineIdentity {
            pid: 1,
            name: None,
            author: None,
            kind,
            options: Vec::new(),
            show_hidden: kind == EngineKind::Mcts,
            skipped_options: Vec::new(),
        };
        for line in transcript.lines() {
            match parse_line(line) {
                EngineLine::IdName(name) => identity.name = Some(name),
                EngineLine::Option(option) => identity.options.push(option),
                EngineLine::UciOk => break,
                _ => {}
            }
        }
        identity
    }

    fn stockfish() -> EngineIdentity {
        identity(SF_MULTIPV, EngineKind::AlphaBeta)
    }

    fn lc0() -> EngineIdentity {
        identity(LC0, EngineKind::Mcts)
    }

    fn ready(identity: EngineIdentity, restarts: u32) -> EngineEvent {
        EngineEvent::Ready { identity, restarts }
    }

    fn line(text: &str) -> EngineEvent {
        EngineEvent::Line(parse_line(text))
    }

    fn sends(actions: &[SearchAction]) -> Vec<&str> {
        actions
            .iter()
            .filter_map(|a| match a {
                SearchAction::Send(cmd) => Some(cmd.as_str()),
                _ => None,
            })
            .collect()
    }

    fn request(node: u32, moves: &str, side_to_move: Color) -> SearchRequest {
        let mut tree = GameTree::new();
        let mut id = tree.root();
        for mv in moves.split_whitespace() {
            id = tree.add_uci_move(id, mv).expect("legal test move");
        }
        let mut request = SearchRequest::for_node(&tree, id, SearchLimit::Infinite)
            .expect("valid node")
            .expect("not game over");
        assert_eq!(request.side_to_move, side_to_move);
        // Distinct fake node ids keep requests apart even for equal positions.
        request.node = tree_node(node);
        request
    }

    fn tree_node(n: u32) -> NodeId {
        let mut tree = GameTree::new();
        let mut id = tree.root();
        let moves = ["g1f3", "g8f6", "f3g1", "f6g8"];
        for i in 0..n {
            id = tree
                .add_uci_move(id, moves[i as usize % 4])
                .expect("legal shuffle");
        }
        id
    }

    fn started(actions: &[SearchAction]) -> SearchId {
        actions
            .iter()
            .find_map(|a| match a {
                SearchAction::Started { search, .. } => Some(*search),
                _ => None,
            })
            .expect("a search was started")
    }

    /// Ready Stockfish machine with no profile options, running `req`.
    fn running_sf(req: SearchRequest) -> (SearchMachine, SearchId) {
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.handle_event(&ready(stockfish(), 0));
        let actions = machine.set_desired(Some(req));
        (machine, started(&actions))
    }

    #[test]
    fn requests_carry_full_history_and_skip_game_over_positions() {
        let mut tree = GameTree::new();
        let e4 = tree.add_uci_move(tree.root(), "e2e4").expect("e4");
        let e5 = tree.add_uci_move(e4, "e7e5").expect("e5");
        let req = SearchRequest::for_node(&tree, e5, SearchLimit::Nodes(5))
            .expect("valid")
            .expect("searchable");
        assert_eq!(req.position, "position startpos moves e2e4 e7e5");
        assert_eq!(req.side_to_move, Color::White);
        assert_eq!(req.node, e5);

        let fen = "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1";
        let mut tree = GameTree::from_fen(fen, CastlingMode::Standard).expect("fen");
        let mate = tree.add_uci_move(tree.root(), "d1d8").expect("mate");
        let root = SearchRequest::for_node(&tree, tree.root(), SearchLimit::Infinite)
            .expect("valid")
            .expect("searchable");
        assert_eq!(root.position, format!("position fen {fen}"));
        assert_eq!(
            SearchRequest::for_node(&tree, mate, SearchLimit::Infinite).expect("valid"),
            None
        );
    }

    #[test]
    fn limits_map_to_go_commands() {
        assert_eq!(SearchLimit::Infinite.go_command(), "go infinite");
        assert_eq!(
            SearchLimit::Nodes(10_000_000).go_command(),
            "go nodes 10000000"
        );
        assert_eq!(SearchLimit::Depth(22).go_command(), "go depth 22");
        assert_eq!(
            SearchLimit::MoveTimeMs(5000).go_command(),
            "go movetime 5000"
        );
        assert_eq!(SearchLimit::from_node_limit(Some(0)), SearchLimit::Infinite);
        assert_eq!(SearchLimit::from_node_limit(None), SearchLimit::Infinite);
        assert_eq!(SearchLimit::from_node_limit(Some(7)), SearchLimit::Nodes(7));
    }

    #[test]
    fn analysis_defaults_follow_kind_and_advertised_options() {
        let sf: Vec<_> = analysis_default_options(&stockfish());
        // Stockfish 19 no longer has `Contempt`.
        assert_eq!(
            sf,
            [
                ("UCI_ShowWDL".to_owned(), "true".to_owned()),
                ("Move Overhead".to_owned(), "0".to_owned()),
                ("MultiPV".to_owned(), "3".to_owned()),
            ]
        );
        let mcts: Vec<_> = analysis_default_options(&lc0())
            .into_iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect();
        assert_eq!(
            mcts,
            [
                "VerboseMoveStats=true",
                "LogLiveStats=true",
                "MultiPV=500",
                "SmartPruningFactor=0",
                "UCI_ShowWDL=true",
                "ScoreType=WDL_mu",
                "MoveOverheadMs=0",
                "ContemptMode=white_side_analysis",
                "Contempt=0",
                "WDLCalibrationElo=0",
                "WDLEvalObjectivity=0",
            ]
        );
        // A combo value the engine does not offer is not sent.
        let mut old_lc0 = lc0();
        for option in &mut old_lc0.options {
            if let UciOptionKind::Combo { vars, .. } = &mut option.kind {
                vars.retain(|v| v != "WDL_mu");
            }
        }
        assert!(
            !analysis_default_options(&old_lc0)
                .iter()
                .any(|(n, _)| n == "ScoreType")
        );
    }

    #[test]
    fn nothing_is_sent_before_ready_then_defaults_precede_the_search() {
        let mut machine = SearchMachine::new(SearchConfig {
            profile_options: vec![("uci_showwdl".to_owned(), "false".to_owned())],
            ..SearchConfig::default()
        });
        assert!(
            machine
                .set_desired(Some(request(1, "e2e4", Color::Black)))
                .is_empty()
        );
        assert!(machine.set_option("MultiPV", "3").is_empty());
        assert_eq!(machine.state(), SearchState::Idle);
        assert!(!machine.is_ready());

        let actions = machine.handle_event(&ready(stockfish(), 0));
        assert_eq!(
            sends(&actions),
            [
                // The profile sets UCI_ShowWDL and the user MultiPV, so neither default is sent.
                "setoption name Move Overhead value 0",
                "setoption name MultiPV value 3",
                "position startpos moves e2e4",
                "go infinite",
            ]
        );
        assert_eq!(machine.state(), SearchState::Running);
        assert_eq!(machine.kind(), Some(EngineKind::AlphaBeta));
        assert!(matches!(actions.last(), Some(SearchAction::Started { .. })));
    }

    #[test]
    fn equal_request_is_a_noop_and_changes_coalesce_to_the_latest() {
        let (mut machine, first) = running_sf(request(1, "e2e4", Color::Black));
        assert!(
            machine
                .set_desired(Some(request(1, "e2e4", Color::Black)))
                .is_empty()
        );

        let actions = machine.set_desired(Some(request(2, "d2d4", Color::Black)));
        assert_eq!(sends(&actions), ["stop"]);
        assert_eq!(machine.state(), SearchState::Changing);
        // Further changes while waiting for bestmove send nothing.
        assert!(
            machine
                .set_desired(Some(request(3, "c2c4", Color::Black)))
                .is_empty()
        );
        assert!(machine.halt().is_empty());
        assert_eq!(machine.state(), SearchState::Ending);
        assert!(
            machine
                .set_desired(Some(request(4, "g1f3", Color::Black)))
                .is_empty()
        );

        let actions = machine.handle_event(&line("bestmove e7e5 ponder g1f3"));
        assert_eq!(
            actions[0],
            SearchAction::Ended {
                search: first,
                node: tree_node(1),
                kind: SearchKind::Normal,
                end: SearchEnd::Stopped
            }
        );
        assert_eq!(
            sends(&actions),
            ["position startpos moves g1f3", "go infinite"]
        );
        assert_eq!(machine.state(), SearchState::Running);
        assert_eq!(machine.running().map(|(_, r)| r.node), Some(tree_node(4)));
    }

    #[test]
    fn halt_ends_without_a_new_search() {
        let (mut machine, first) = running_sf(request(1, "e2e4", Color::Black));
        assert_eq!(sends(&machine.halt()), ["stop"]);
        assert_eq!(machine.state(), SearchState::Ending);
        assert!(machine.halt().is_empty());
        let actions = machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(
            actions,
            [SearchAction::Ended {
                search: first,
                node: tree_node(1),
                kind: SearchKind::Normal,
                end: SearchEnd::Stopped
            }]
        );
        assert_eq!(machine.state(), SearchState::Idle);
        // A stray bestmove while idle is ignored.
        assert!(machine.handle_event(&line("bestmove e7e5")).is_empty());
    }

    #[test]
    fn resuming_the_same_position_after_stop_starts_a_new_search() {
        let req = request(1, "e2e4", Color::Black);
        let (mut machine, first) = running_sf(req.clone());
        assert_eq!(sends(&machine.halt()), ["stop"]);
        assert!(machine.set_desired(Some(req)).is_empty());
        assert_eq!(machine.state(), SearchState::Changing);
        let actions = machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(
            sends(&actions),
            ["position startpos moves e2e4", "go infinite"]
        );
        assert_ne!(started(&actions), first);
    }

    #[test]
    fn limited_search_completes_and_reports_bestmove() {
        let mut req = request(1, "e2e4", Color::Black);
        req.limit = SearchLimit::Nodes(1500);
        let (mut machine, first) = running_sf(req.clone());
        let actions = machine.handle_event(&line("bestmove c7c5 ponder g1f3"));
        assert_eq!(
            actions,
            [SearchAction::Ended {
                search: first,
                node: tree_node(1),
                kind: SearchKind::Normal,
                end: SearchEnd::Completed {
                    best: Some("c7c5".to_owned()),
                    ponder: Some("g1f3".to_owned())
                }
            }]
        );
        assert_eq!(machine.state(), SearchState::Idle);
        assert!(machine.desired().is_none());
        // Asking again explicitly searches again.
        let actions = machine.set_desired(Some(req));
        assert_eq!(
            sends(&actions),
            ["position startpos moves e2e4", "go nodes 1500"]
        );
    }

    #[test]
    fn options_are_held_while_running_and_restart_the_search() {
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.handle_event(&ready(stockfish(), 0));
        // Idle: sent at once, advertised spelling, booleans lower-cased.
        assert_eq!(
            sends(&machine.set_option("uci_showwdl", "True")),
            ["setoption name UCI_ShowWDL value true"]
        );
        assert!(sends(&machine.set_option("NoSuchOption", "1")).is_empty());

        let first = started(&machine.set_desired(Some(request(1, "e2e4", Color::Black))));
        assert_eq!(sends(&machine.set_option("MultiPV", "2")), ["stop"]);
        assert!(machine.set_option("multipv", "3").is_empty());
        assert!(machine.set_option("Clear Hash", "").is_empty());
        let actions = machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(
            sends(&actions),
            [
                "setoption name MultiPV value 3",
                "setoption name Clear Hash",
                "position startpos moves e2e4",
                "go infinite",
            ]
        );
        assert_ne!(started(&actions), first);
    }

    #[test]
    fn new_game_sends_ucinewgame_when_idle() {
        let (mut machine, _) = running_sf(request(1, "e2e4", Color::Black));
        assert_eq!(sends(&machine.new_game()), ["stop"]);
        assert!(machine.new_game().is_empty());
        let actions = machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(
            sends(&actions),
            ["ucinewgame", "position startpos moves e2e4", "go infinite"]
        );
        machine.halt();
        machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(sends(&machine.new_game()), ["ucinewgame"]);
    }

    #[test]
    fn alpha_beta_info_is_dropped_when_stale_or_bounded() {
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.handle_event(&ready(stockfish(), 0));
        let info = "info depth 10 multipv 1 score cp 30 wdl 100 800 100 pv e7e5";
        assert!(machine.handle_event(&line(info)).is_empty(), "idle");

        let first = started(&machine.set_desired(Some(request(1, "e2e4", Color::Black))));
        let actions = machine.handle_event(&line(info));
        let [SearchAction::Info(accepted)] = actions.as_slice() else {
            panic!("expected one info, got {actions:?}");
        };
        assert_eq!(accepted.search, first);
        assert_eq!(accepted.node, tree_node(1));
        // Black to move: +30 for Black is -30 for White.
        let eval = accepted.eval.expect("eval");
        assert_eq!(eval.score, Some(Score::Cp(-30)));
        assert_eq!(
            eval.wdl,
            Some(Wdl {
                win: 100,
                draw: 800,
                loss: 100
            })
        );
        // Lines without a score (currmove updates) still pass.
        assert_eq!(
            machine
                .handle_event(&line("info depth 10 currmove e7e5 currmovenumber 1"))
                .len(),
            1
        );
        assert!(
            machine
                .handle_event(&line("info depth 11 score cp 50 lowerbound pv e7e5"))
                .is_empty()
        );
        assert_eq!(
            machine.handle_event(&line("info string ERROR: NNUE file not found")),
            [SearchAction::EngineError(
                "ERROR: NNUE file not found".to_owned()
            )]
        );

        machine.set_desired(Some(request(2, "d2d4", Color::Black)));
        assert!(machine.handle_event(&line(info)).is_empty(), "changing");
        machine.halt();
        assert!(machine.handle_event(&line(info)).is_empty(), "ending");
    }

    #[test]
    fn bounds_are_kept_when_configured() {
        let mut machine = SearchMachine::new(SearchConfig {
            accept_bounds: true,
            ..SearchConfig::default()
        });
        machine.handle_event(&ready(stockfish(), 0));
        machine.set_desired(Some(request(1, "e2e4", Color::Black)));
        let actions = machine.handle_event(&line("info depth 11 score cp 50 lowerbound pv e7e5"));
        let [SearchAction::Info(info)] = actions.as_slice() else {
            panic!("expected info, got {actions:?}");
        };
        // Black's lower bound is White's upper bound.
        assert_eq!(info.eval.map(|e| e.bound), Some(ScoreBound::Upper));
    }

    #[test]
    fn mcts_output_stays_attributed_to_the_running_search_while_changing() {
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.handle_event(&ready(lc0(), 0));
        let first = started(&machine.set_desired(Some(request(1, "e2e4", Color::Black))));
        machine.set_desired(Some(request(2, "d2d4", Color::Black)));
        assert_eq!(machine.state(), SearchState::Changing);

        let actions = machine.handle_event(&line(
            "info string g7g5  (378 ) N:       1 (+ 0) (P:  0.74%) (WL: -0.71551) (D: 0.203) \
             (M: 145.0) (Q: -0.71551) (U: 0.27271) (S: -0.44176) (V: -0.7145) ",
        ));
        let [SearchAction::VerboseStats(stats)] = actions.as_slice() else {
            panic!("expected verbose stats, got {actions:?}");
        };
        assert_eq!((stats.search, stats.node), (first, tree_node(1)));
        let q = stats.eval.and_then(|e| e.q).expect("q");
        assert!((q - 0.71551).abs() < 1e-9, "White POV q, got {q}");

        let actions = machine.handle_event(&line("info depth 5 nodes 99 score cp 10 pv e7e5"));
        assert!(matches!(actions.as_slice(), [SearchAction::Info(i)] if i.search == first));
    }

    #[test]
    fn crash_loses_the_search_and_ready_restores_options_and_search() {
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.handle_event(&ready(stockfish(), 0));
        machine.set_option("MultiPV", "4");
        let first = started(&machine.set_desired(Some(request(1, "e2e4", Color::Black))));

        let actions = machine.handle_event(&EngineEvent::Crashed {
            exit_code: Some(139),
            restarting: true,
        });
        assert_eq!(
            actions,
            [SearchAction::Ended {
                search: first,
                node: tree_node(1),
                kind: SearchKind::Normal,
                end: SearchEnd::Lost
            }]
        );
        assert!(!machine.is_ready());
        assert_eq!(machine.state(), SearchState::Idle);
        assert!(
            machine
                .handle_event(&line("info depth 3 score cp 1 pv e7e5"))
                .is_empty()
        );
        assert!(machine.handle_event(&line("bestmove e7e5")).is_empty());

        let actions = machine.handle_event(&ready(stockfish(), 1));
        assert_eq!(
            sends(&actions),
            [
                "setoption name UCI_ShowWDL value true",
                "setoption name Move Overhead value 0",
                "setoption name MultiPV value 4",
                "position startpos moves e2e4",
                "go infinite",
            ]
        );
        assert_ne!(started(&actions), first);
        assert_eq!(machine.state(), SearchState::Running);
    }

    #[test]
    fn analysis_defaults_can_be_disabled() {
        let mut machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        machine.set_desired(Some(request(1, "e2e4", Color::Black)));
        let actions = machine.handle_event(&ready(lc0(), 0));
        assert_eq!(
            sends(&actions),
            ["position startpos moves e2e4", "go infinite"]
        );
    }

    #[test]
    fn halted_search_is_not_resumed_after_a_crash() {
        let (mut machine, _) = running_sf(request(1, "e2e4", Color::Black));
        machine.halt();
        machine.handle_event(&EngineEvent::Crashed {
            exit_code: None,
            restarting: true,
        });
        let actions = machine.handle_event(&ready(stockfish(), 1));
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, SearchAction::Started { .. }))
        );
        assert_eq!(machine.state(), SearchState::Idle);
    }

    #[test]
    fn stockfish_transcript_drops_the_lowerbound_line() {
        let fen = "r1bq1rk1/pp2bppp/2n1pn2/3p4/2PP4/2N1PN2/PP1B1PPP/R2QKB1R w KQ - 0 8";
        let mut tree = GameTree::from_fen(fen, CastlingMode::Standard).expect("fen");
        let node = tree.add_uci_move(tree.root(), "c4d5").expect("c4d5");
        let mut req = SearchRequest::for_node(&tree, node, SearchLimit::MoveTimeMs(5000))
            .expect("valid")
            .expect("searchable");
        assert_eq!(req.position, format!("position fen {fen} moves c4d5"));
        req.limit = SearchLimit::MoveTimeMs(5000);
        let (mut machine, search) = running_sf(req);

        let mut infos = Vec::new();
        let mut ended = None;
        for text in SF_BOUND.lines() {
            for action in machine.handle_event(&line(text)) {
                match action {
                    SearchAction::Info(info) => infos.push(info),
                    SearchAction::Ended { end, .. } => ended = Some(end),
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert_eq!(infos.len(), 5);
        assert!(infos.iter().all(|i| i.search == search && i.node == node));
        let last = infos.last().and_then(|i| i.eval).expect("eval");
        assert_eq!(last.score, Some(Score::Cp(121)));
        assert_eq!(
            ended,
            Some(SearchEnd::Completed {
                best: Some("e6d5".to_owned()),
                ponder: Some("f1d3".to_owned())
            })
        );
    }

    #[test]
    fn lc0_transcript_replays_into_one_completed_search() {
        let mut machine = SearchMachine::new(SearchConfig::default());
        let mut req = request(1, "e2e4", Color::Black);
        req.limit = SearchLimit::Nodes(1500);
        machine.set_desired(Some(req));
        let actions = machine.handle_event(&ready(lc0(), 0));
        let search = started(&actions);
        assert_eq!(
            sends(&actions)[sends(&actions).len() - 2..],
            ["position startpos moves e2e4", "go nodes 1500"]
        );

        let (mut infos, mut verbose, mut ended) = (0, 0, Vec::new());
        let first_search = LC0
            .lines()
            .skip_while(|l| !l.starts_with("readyok"))
            .take_while(|l| !l.starts_with("bestmove"))
            .chain(["bestmove e7e5 ponder g1f3"]);
        for text in first_search {
            for action in machine.handle_event(&line(text)) {
                match action {
                    SearchAction::Info(i) => {
                        assert_eq!(i.search, search);
                        infos += 1;
                    }
                    SearchAction::VerboseStats(v) => {
                        assert_eq!(v.search, search);
                        verbose += 1;
                    }
                    SearchAction::Ended { end, .. } => ended.push(end),
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert_eq!(infos, 20);
        assert_eq!(verbose, 21, "20 moves plus the node line");
        assert_eq!(
            ended,
            [SearchEnd::Completed {
                best: Some("e7e5".to_owned()),
                ponder: Some("g1f3".to_owned())
            }]
        );
        assert_eq!(machine.state(), SearchState::Idle);
    }

    #[test]
    fn button_options_are_sent_without_value_and_not_replayed_on_restart() {
        let mut machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        machine.handle_event(&ready(stockfish(), 0));
        assert!(machine.identity().is_some());

        let actions = machine.set_option("clear hash", "ignored");
        assert_eq!(sends(&actions), ["setoption name Clear Hash"]);

        // Restarting the engine must not replay one-shot button presses.
        machine.handle_event(&EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: true,
        });
        let restart_actions = machine.handle_event(&ready(stockfish(), 1));
        assert!(
            sends(&restart_actions).is_empty(),
            "button should not replay: {:?}",
            sends(&restart_actions)
        );
    }

    #[test]
    fn uci_chess960_syncs_on_mode_changes_and_after_restart() {
        let mut machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        machine.handle_event(&ready(stockfish(), 0));

        // Starting with Standard does not emit a redundant UCI_Chess960=false when default is false.
        let std_req = request(1, "e2e4", Color::Black);
        let actions = machine.set_desired(Some(std_req.clone()));
        assert_eq!(
            sends(&actions),
            ["position startpos moves e2e4", "go infinite"]
        );

        // Switching to a Chess960 game sends UCI_Chess960=true before ucinewgame and position fen.
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let mut tree960 = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960 tree");
        let root960 = tree960.root();
        let req960_root = SearchRequest::for_node(&tree960, root960, SearchLimit::Infinite)
            .expect("valid")
            .expect("not terminal");
        let after_castle = tree960.add_uci_move(root960, "b1a1").expect("960 castle");
        let req960_after = SearchRequest::for_node(&tree960, after_castle, SearchLimit::Infinite)
            .expect("valid")
            .expect("not terminal");

        let stop = machine.new_game();
        assert_eq!(sends(&stop), ["stop"]);
        assert!(sends(&machine.set_desired(Some(req960_root.clone()))).is_empty());
        let start960 = machine.handle_event(&line("bestmove e7e5"));
        assert_eq!(
            sends(&start960),
            [
                "setoption name UCI_Chess960 value true",
                "ucinewgame",
                &req960_root.position,
                "go infinite",
            ]
        );

        // Next move in the same Chess960 game does not re-send UCI_Chess960=true.
        assert_eq!(
            sends(&machine.set_desired(Some(req960_after.clone()))),
            ["stop"]
        );
        let next960 = machine.handle_event(&line("bestmove b1a1"));
        assert_eq!(sends(&next960), [&req960_after.position, "go infinite"]);

        // Crash + restart in a Chess960 game re-sends UCI_Chess960=true before position.
        machine.handle_event(&EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: true,
        });
        let restarted = machine.handle_event(&ready(stockfish(), 1));
        assert_eq!(
            sends(&restarted),
            [
                "setoption name UCI_Chess960 value true",
                &req960_after.position,
                "go infinite",
            ]
        );

        // Switching back to Standard sends UCI_Chess960=false before ucinewgame and position.
        assert_eq!(sends(&machine.new_game()), ["stop"]);
        assert!(sends(&machine.set_desired(Some(std_req))).is_empty());
        let back_to_std = machine.handle_event(&line("bestmove b8a8"));
        assert_eq!(
            sends(&back_to_std),
            [
                "setoption name UCI_Chess960 value false",
                "ucinewgame",
                "position startpos moves e2e4",
                "go infinite",
            ]
        );
    }

    #[test]
    fn uci_chess960_resets_profile_override_on_standard_and_skips_if_unadvertised() {
        // If a hand-edited profile set UCI_Chess960, Standard actively resets it to false.
        let mut machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            profile_options: vec![("UCI_Chess960".to_owned(), "true".to_owned())],
            ..SearchConfig::default()
        });
        machine.handle_event(&ready(stockfish(), 0));
        let std_req = request(1, "", Color::White);
        let actions = machine.set_desired(Some(std_req));
        assert_eq!(
            sends(&actions),
            [
                "setoption name UCI_Chess960 value false",
                "position startpos",
                "go infinite",
            ]
        );

        // An engine that does not advertise UCI_Chess960 skips the option cleanly.
        let mut no_960_identity = stockfish();
        no_960_identity
            .options
            .retain(|opt| !opt.name.eq_ignore_ascii_case("UCI_Chess960"));
        let mut machine2 = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        machine2.handle_event(&ready(no_960_identity, 0));
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let tree960 = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960 tree");
        let req960 = SearchRequest::for_node(&tree960, tree960.root(), SearchLimit::Infinite)
            .expect("valid")
            .expect("not terminal");
        let actions2 = machine2.set_desired(Some(req960.clone()));
        assert_eq!(sends(&actions2), [&req960.position, "go infinite"]);
    }

    #[test]
    fn searchmoves_formats_go_commands_and_coalesces_equal_sets() {
        assert_eq!(
            SearchLimit::Infinite.go_command_with_moves(&[]),
            "go infinite"
        );
        assert_eq!(
            SearchLimit::Infinite.go_command_with_moves(&["e2e4".into(), "d2d4".into()]),
            "go infinite searchmoves e2e4 d2d4"
        );
        assert_eq!(
            SearchLimit::Nodes(50_000).go_command_with_moves(&["  g1f3 ".into(), String::new()]),
            "go nodes 50000 searchmoves g1f3"
        );
        assert_eq!(
            SearchLimit::Depth(18).go_command_with_moves(&["e2e4".into()]),
            "go depth 18 searchmoves e2e4"
        );
        assert_eq!(
            SearchLimit::MoveTimeMs(750).go_command_with_moves(&["c2c4".into(), "d2d4".into()]),
            "go movetime 750 searchmoves c2c4 d2d4"
        );

        let tree = GameTree::new();
        let req_a = SearchRequest::for_node_with_searchmoves(
            &tree,
            tree.root(),
            SearchLimit::Infinite,
            ["e2e4", "d2d4", "e2e4", "notamove", "e2e5"],
        )
        .expect("valid node")
        .expect("has legal moves");
        assert_eq!(req_a.searchmoves, ["d2d4", "e2e4"]);
        assert_eq!(req_a.kind, SearchKind::Restricted);
        assert_eq!(req_a.effective_kind(), SearchKind::Restricted);
        assert_eq!(req_a.go_command(), "go infinite searchmoves d2d4 e2e4");

        // Reordered duplicates normalize identically so set_desired is a no-op.
        let req_b = SearchRequest::for_node(&tree, tree.root(), SearchLimit::Infinite)
            .expect("valid")
            .expect("searchable")
            .with_searchmoves([" d2d4 ", "e2e4", "d2d4", ""]);
        assert_eq!(req_a, req_b);

        // Empty or all-illegal searchmoves yields None.
        assert_eq!(
            SearchRequest::for_node_with_searchmoves(
                &tree,
                tree.root(),
                SearchLimit::Infinite,
                ["e2e5", "a1a8"],
            )
            .expect("valid"),
            None
        );
        assert_eq!(
            SearchRequest::for_node_with_searchmoves(
                &tree,
                tree.root(),
                SearchLimit::Infinite,
                std::iter::empty::<&str>(),
            )
            .expect("valid"),
            None
        );

        // Manually setting searchmoves on a Normal request still yields Restricted effective_kind.
        let mut manual = SearchRequest::for_node(&tree, tree.root(), SearchLimit::Infinite)
            .expect("valid")
            .expect("searchable");
        manual.searchmoves = vec!["g1f3".to_owned()];
        assert_eq!(manual.effective_kind(), SearchKind::Restricted);
    }

    #[test]
    fn searchmoves_emits_go_clause_and_filters_output_for_alphabeta_and_mcts() {
        let tree = GameTree::new();
        let req = SearchRequest::for_node_with_searchmoves(
            &tree,
            tree.root(),
            SearchLimit::Infinite,
            ["e2e4", "d2d4"],
        )
        .expect("valid")
        .expect("searchable");

        // Alpha-beta (Stockfish)
        let mut sf = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        sf.handle_event(&ready(stockfish(), 0));
        let actions = sf.set_desired(Some(req.clone()));
        assert_eq!(
            sends(&actions),
            ["position startpos", "go infinite searchmoves d2d4 e2e4"]
        );
        assert!(matches!(
            actions.last(),
            Some(SearchAction::Started {
                kind: SearchKind::Restricted,
                ..
            })
        ));
        // Equal restricted request is a no-op.
        assert!(sf.set_desired(Some(req.clone())).is_empty());
        // Allowed PV passes with SearchKind::Restricted; unrequested PV is dropped; currmove passes.
        let accepted = sf.handle_event(&line("info depth 12 multipv 1 score cp 25 pv e2e4 e7e5"));
        assert!(matches!(
            accepted.as_slice(),
            [SearchAction::Info(i)] if i.kind == SearchKind::Restricted
        ));
        assert!(
            sf.handle_event(&line("info depth 12 multipv 2 score cp 10 pv c2c4 e7e5"))
                .is_empty()
        );
        assert_eq!(
            sf.handle_event(&line("info depth 12 currmove e2e4 currmovenumber 1"))
                .len(),
            1
        );

        // Changing searchmoves on the same node stops and restarts with the updated list.
        let req2 = req.clone().with_searchmoves(["g1f3"]);
        assert_eq!(sends(&sf.set_desired(Some(req2))), ["stop"]);
        let restarted = sf.handle_event(&line("bestmove e2e4"));
        assert!(matches!(
            &restarted[0],
            SearchAction::Ended {
                kind: SearchKind::Restricted,
                end: SearchEnd::Stopped,
                ..
            }
        ));
        assert_eq!(
            sends(&restarted),
            ["position startpos", "go infinite searchmoves g1f3"]
        );

        // Crash + restart preserves searchmoves and SearchKind::Restricted.
        sf.handle_event(&EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: true,
        });
        let after_crash = sf.handle_event(&ready(stockfish(), 1));
        assert_eq!(
            sends(&after_crash),
            ["position startpos", "go infinite searchmoves g1f3"]
        );
        assert!(matches!(
            after_crash.last(),
            Some(SearchAction::Started {
                kind: SearchKind::Restricted,
                ..
            })
        ));

        // MCTS (Lc0): emits `go nodes ... searchmoves ...`, keeps `node` line and allowed moves,
        // and drops unrequested `VerboseMoveStats` moves (e.g. 0-visit reused-tree children).
        let mut lc0_req = req;
        lc0_req.limit = SearchLimit::Nodes(5000);
        let mut lc0_machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        lc0_machine.handle_event(&ready(lc0(), 0));
        let lc0_start = lc0_machine.set_desired(Some(lc0_req));
        assert_eq!(
            sends(&lc0_start),
            ["position startpos", "go nodes 5000 searchmoves d2d4 e2e4"]
        );
        let kept_move = lc0_machine.handle_event(&line(
            "info string e2e4  (322 ) N:     600 (+ 1) (P: 40.0%) (WL: 0.06) (D: 0.552) (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        assert!(matches!(
            kept_move.as_slice(),
            [SearchAction::VerboseStats(v)] if v.kind == SearchKind::Restricted
        ));
        let dropped_move = lc0_machine.handle_event(&line(
            "info string c2c4  (200 ) N:       0 (+ 0) (P:  8.5%) (WL: 0.02) (D: 0.552) (M: 184.9) (Q: 0.02) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        assert!(dropped_move.is_empty());
        let kept_node = lc0_machine.handle_event(&line(
            "info string node  (  20) N:    1542 (+139) (P: 99.99%) (WL: 0.05) (D: 0.640) (M: 195.8) (Q: 0.05) (V: 0.04) ",
        ));
        assert!(matches!(
            kept_node.as_slice(),
            [SearchAction::VerboseStats(v)] if v.kind == SearchKind::Restricted
        ));
    }

    #[test]
    fn threat_request_flips_pov_syncs_chess960_and_skips_unsearchable_positions() {
        // White to move with en passant f6: threat request is Black to move with EP cleared.
        let ep_fen = "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3";
        let ep_tree = GameTree::from_fen(ep_fen, CastlingMode::Standard).expect("ep tree");
        let threat_req = SearchRequest::for_threat(&ep_tree, ep_tree.root(), SearchLimit::Infinite)
            .expect("valid node")
            .expect("threat searchable");
        assert_eq!(threat_req.kind, SearchKind::Threat);
        assert_eq!(threat_req.side_to_move, Color::Black);
        assert_eq!(
            threat_req.position,
            "position fen rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3"
        );

        // Alpha-beta score from Black's turn (+250 cp for Black) converts to -250 cp White POV.
        let mut sf = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        sf.handle_event(&ready(stockfish(), 0));
        let start = sf.set_desired(Some(threat_req));
        assert!(matches!(
            start.last(),
            Some(SearchAction::Started {
                kind: SearchKind::Threat,
                ..
            })
        ));
        let info_actions = sf.handle_event(&line("info depth 10 multipv 1 score cp 250 pv d8h4"));
        let [SearchAction::Info(info)] = info_actions.as_slice() else {
            panic!("expected threat info, got {info_actions:?}");
        };
        assert_eq!(info.kind, SearchKind::Threat);
        assert_eq!(info.eval.and_then(|e| e.score), Some(Score::Cp(-250)));

        // Chess960 threat request keeps CastlingMode::Chess960 and triggers UCI_Chess960=true.
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let tree960 = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960 tree");
        let threat960 =
            SearchRequest::for_threat(&tree960, tree960.root(), SearchLimit::Nodes(500))
                .expect("valid")
                .expect("960 threat searchable");
        assert_eq!(threat960.castling_mode, CastlingMode::Chess960);
        assert_eq!(threat960.side_to_move, Color::Black);
        assert_eq!(threat960.kind, SearchKind::Threat);
        let mut sf960 = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        sf960.handle_event(&ready(stockfish(), 0));
        let actions960 = sf960.set_desired(Some(threat960.clone()));
        assert_eq!(
            sends(&actions960),
            [
                "setoption name UCI_Chess960 value true",
                &threat960.position,
                "go nodes 500",
            ]
        );

        // In-check, game-over, and opponent-stalemated positions return Ok(None).
        let in_check =
            GameTree::from_fen("4k3/4Q3/8/8/8/8/8/4K3 b - - 0 1", CastlingMode::Standard)
                .expect("in check");
        assert_eq!(
            SearchRequest::for_threat(&in_check, in_check.root(), SearchLimit::Infinite)
                .expect("valid"),
            None
        );
        let stalemate =
            GameTree::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", CastlingMode::Standard)
                .expect("stalemate");
        assert_eq!(
            SearchRequest::for_threat(&stalemate, stalemate.root(), SearchLimit::Infinite)
                .expect("valid"),
            None
        );
        let opp_stalemated =
            GameTree::from_fen("7k/5Q2/6K1/8/8/8/8/8 w - - 0 1", CastlingMode::Standard)
                .expect("opp stalemated");
        assert_eq!(
            SearchRequest::for_threat(
                &opp_stalemated,
                opp_stalemated.root(),
                SearchLimit::Infinite
            )
            .expect("valid"),
            None
        );
    }

    #[test]
    fn a_search_that_needs_more_lines_raises_multipv_only_for_itself() {
        let start = |config: SearchConfig, identity: EngineIdentity| {
            let mut machine = SearchMachine::new(config);
            machine.handle_event(&ready(identity, 0));
            machine
        };
        let profile = |lines: &str| SearchConfig {
            profile_options: vec![("multipv".to_owned(), lines.to_owned())],
            ..SearchConfig::default()
        };
        let normal = request(1, "", Color::White);
        let pair = normal
            .clone()
            .with_searchmoves(["e2e4", "d2d4"])
            .with_min_multipv(2);

        for identity in [stockfish(), lc0()] {
            let mut machine = start(profile("1"), identity.clone());
            machine.set_desired(Some(normal.clone()));
            assert_eq!(sends(&machine.set_desired(Some(pair.clone()))), ["stop"]);
            assert_eq!(
                sends(&machine.handle_event(&line("bestmove e2e4"))),
                [
                    "setoption name MultiPV value 2",
                    "position startpos",
                    "go infinite searchmoves d2d4 e2e4",
                ]
            );

            // A restarted engine starts with the profile's value again.
            let actions = machine.handle_event(&ready(identity.clone(), 1));
            assert!(sends(&actions).contains(&"setoption name MultiPV value 2"));

            // Stopping needs no command by itself; the next normal search gets the old value.
            assert_eq!(sends(&machine.set_desired(None)), ["stop"]);
            assert!(sends(&machine.handle_event(&line("bestmove e2e4"))).is_empty());
            assert_eq!(
                sends(&machine.set_desired(Some(normal.clone()))),
                [
                    "setoption name MultiPV value 1",
                    "position startpos",
                    "go infinite",
                ]
            );

            // Enough lines already, from the profile or from the analysis defaults.
            for config in [profile("4"), SearchConfig::default()] {
                let mut machine = start(config, identity.clone());
                assert_eq!(
                    sends(&machine.set_desired(Some(pair.clone()))),
                    ["position startpos", "go infinite searchmoves d2d4 e2e4"]
                );
            }

            // Without either, the engine's own default counts.
            let bare = SearchConfig {
                analysis_defaults: false,
                ..SearchConfig::default()
            };
            let mut machine = start(bare, identity);
            let actions = machine.set_desired(Some(pair.clone()));
            assert_eq!(sends(&actions)[0], "setoption name MultiPV value 2");
        }

        // A value set while it is raised becomes the one to go back to.
        let mut machine = start(profile("1"), stockfish());
        machine.set_desired(Some(pair.clone()));
        machine.set_option("MultiPV", "1");
        assert_eq!(
            sends(&machine.handle_event(&line("bestmove e2e4")))[..2],
            [
                "setoption name MultiPV value 1",
                "setoption name MultiPV value 2"
            ]
        );
        machine.set_option("MultiPV", "5");
        assert_eq!(
            sends(&machine.handle_event(&line("bestmove e2e4")))[..2],
            ["setoption name MultiPV value 5", "position startpos"]
        );

        // An engine without the option is asked anyway.
        let mut plain = stockfish();
        plain.options.clear();
        let mut machine = start(SearchConfig::default(), plain);
        assert_eq!(
            sends(&machine.set_desired(Some(pair))),
            ["position startpos", "go infinite searchmoves d2d4 e2e4"]
        );
    }
}
