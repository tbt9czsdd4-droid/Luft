//! Luft desktop chess analysis GUI.

fn main() {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_links() {
        assert_eq!(luft_core::CRATE_NAME, luft_engine::core_crate_name());
    }
}
