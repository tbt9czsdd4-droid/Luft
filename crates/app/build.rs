fn main() -> Result<(), slint_build::CompileError> {
    #[cfg(feature = "dev-mcp")]
    {
        let config = slint_build::CompilerConfiguration::new().with_debug_info(true);
        slint_build::compile_with_config("ui/main.slint", config)
    }

    #[cfg(not(feature = "dev-mcp"))]
    {
        slint_build::compile("ui/main.slint")
    }
}
