//! UCI engine process management, Stockfish/Lc0 parsers, search state machine, and batch runner.
//!
//! This crate intentionally has no UI dependencies.

pub mod batch;
pub mod parse;
pub mod process;
pub mod search;
pub mod wake;

pub use batch::{
    BatchCoordinator, BatchDirection, BatchError, BatchEvent, BatchLimit, BatchOptions,
    BatchOutcome, BatchPlan, BatchPositionResult, BatchProgress, BatchRunner, BatchSides,
    BatchState, BatchStep, BatchStepOutput, BatchTargetMove, MoveRange, ResolvedDirection,
};

pub use parse::{
    EngineLine, Info, UciOption, UciOptionKind, VerboseBound, VerboseMoveStats, VerboseTarget,
    parse_line, parse_verbose_move_stats,
};
pub use process::{
    EngineError, EngineEvent, EngineIdentity, EngineProcess, EngineSpec, ShutdownReport,
    UciLogDirection, UciLogEntry, probe_engine,
};
pub use search::{
    SearchAction, SearchConfig, SearchEnd, SearchId, SearchInfo, SearchKind, SearchLimit,
    SearchMachine, SearchRequest, SearchState, SearchVerboseStats, analysis_default_options,
};
pub use wake::{EngineWaker, WakePriority};

/// Placeholder verification that `luft-engine` links against `luft-core`.
pub fn core_crate_name() -> &'static str {
    luft_core::CRATE_NAME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(core_crate_name(), "luft-core");
    }
}
