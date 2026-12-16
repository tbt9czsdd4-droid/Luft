//! UCI engine process management, Stockfish/Lc0 parsers, search state machine, and batch runner.
//!
//! This crate intentionally has no UI dependencies.

pub mod spike;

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
