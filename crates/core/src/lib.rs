//! Chess domain model, game tree, PGN/FEN, annotations, `Eval`, and move classification.
//!
//! This crate intentionally has no UI or threading dependencies.

/// Placeholder version identifier for workspace bootstrap verification.
pub const CRATE_NAME: &str = "luft-core";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(CRATE_NAME, "luft-core");
    }
}
