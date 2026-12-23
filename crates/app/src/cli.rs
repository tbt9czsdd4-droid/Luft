//! Command-line arguments: `luft [OPTIONS] [FILE.pgn]`.

use std::ffi::OsString;
use std::path::PathBuf;

const VERSION: &str = concat!("luft ", env!("CARGO_PKG_VERSION"));

const HELP: &str = concat!(
    "luft ",
    env!("CARGO_PKG_VERSION"),
    " - chess analysis with UCI engines

Usage: luft [OPTIONS] [FILE.pgn]

Options:
  -h, --help     Print this help and exit
  -V, --version  Print the version and exit

Environment:
  LUFT_CONFIG      Settings file to use instead of the default config.toml
  LUFT_ASSETS_DIR  Folder with the piece sets, board themes, and openings"
);

/// What the command line asks Luft to do at startup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupArgs {
    /// Text to print instead of opening the window (`--help`, `--version`).
    pub print: Option<&'static str>,
    /// PGN file to open, as an absolute path.
    pub pgn_path: Option<PathBuf>,
    /// Arguments that were ignored, described for the terminal.
    pub warnings: Vec<String>,
}

/// Interpret the arguments after the program name.
///
/// The first argument that is not an option is the file to open. Everything after `--` counts as
/// a file, even with a leading `-`. Paths need not be UTF-8.
pub fn parse_startup_args(args: impl IntoIterator<Item = OsString>) -> StartupArgs {
    let mut parsed = StartupArgs::default();
    let mut only_files = false;
    for arg in args {
        if arg.is_empty() {
            continue;
        }
        if !only_files && arg == "--" {
            only_files = true;
        } else if !only_files && (arg == "-h" || arg == "--help") {
            parsed.print.get_or_insert(HELP);
        } else if !only_files && (arg == "-V" || arg == "--version") {
            parsed.print.get_or_insert(VERSION);
        } else if !only_files && arg.as_encoded_bytes().starts_with(b"-") {
            parsed
                .warnings
                .push(format!("ignoring unknown option `{}`", arg.display()));
        } else if parsed.pgn_path.is_some() {
            parsed.warnings.push(format!(
                "only one file can be opened, ignoring `{}`",
                arg.display()
            ));
        } else {
            let path = PathBuf::from(arg);
            // Absolute, so that saving and the file dialogs do not depend on the working directory.
            parsed.pgn_path = Some(std::path::absolute(&path).unwrap_or(path));
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> StartupArgs {
        parse_startup_args(args.iter().map(OsString::from))
    }

    #[test]
    fn no_or_empty_arguments_open_nothing() {
        assert_eq!(parse(&[]), StartupArgs::default());
        assert_eq!(parse(&["", "--"]), StartupArgs::default());
    }

    #[test]
    fn first_file_is_opened_as_an_absolute_path() {
        let cwd = std::env::current_dir().expect("working directory");
        let args = parse(&["my games/a.pgn"]);
        assert_eq!(args.pgn_path, Some(cwd.join("my games/a.pgn")));
        assert!(args.warnings.is_empty());

        let absolute = cwd.join("b.pgn");
        let args = parse_startup_args([absolute.clone().into_os_string()]);
        assert_eq!(args.pgn_path, Some(absolute));
    }

    #[test]
    fn options_and_extra_files_are_ignored_with_a_warning() {
        let cwd = std::env::current_dir().expect("working directory");
        let args = parse(&["--fast", "a.pgn", "b.pgn"]);
        assert_eq!(args.pgn_path, Some(cwd.join("a.pgn")));
        assert_eq!(args.warnings.len(), 2);
        assert!(args.warnings[0].contains("--fast"));
        assert!(args.warnings[1].contains("b.pgn"));

        let args = parse(&["--", "-a.pgn"]);
        assert_eq!(args.pgn_path, Some(cwd.join("-a.pgn")));
        assert!(args.warnings.is_empty());
    }

    #[test]
    fn help_and_version_are_printed_instead_of_opening_a_window() {
        for (args, text) in [
            (&["--version"][..], VERSION),
            (&["-V", "--help"], VERSION),
            (&["a.pgn", "-h"], HELP),
            (&["--help"], HELP),
        ] {
            assert_eq!(parse(args).print, Some(text), "{args:?}");
        }
        assert_eq!(VERSION, format!("luft {}", env!("CARGO_PKG_VERSION")));
        assert!(HELP.starts_with(VERSION));

        // After `--`, it is a file name.
        let args = parse(&["--", "--help"]);
        assert_eq!(args.print, None);
        assert!(args.pgn_path.is_some_and(|path| path.ends_with("--help")));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_are_kept() {
        use std::os::unix::ffi::OsStringExt;

        let raw = OsString::from_vec(b"/tmp/K\xf6nig.pgn".to_vec());
        let args = parse_startup_args([raw.clone()]);
        assert_eq!(args.pgn_path, Some(PathBuf::from(raw)));
    }
}
