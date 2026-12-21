//! Runtime discovery of SVG piece sets and board themes.
//!
//! Assets come from two roots, scanned in order: the bundled `assets/` folder and the user's
//! config folder (the directory of `config.toml`). Each root may hold `pieces/<set>/` (the 12
//! SVGs `wK.svg` … `bP.svg`) and `boards/<theme>.toml`. A user set or theme with the same id
//! as a bundled one replaces it.
//!
//! Board theme file (`boards/<id>.toml`, schema version [`BOARD_THEME_SCHEMA_VERSION`]):
//!
//! ```toml
//! version = 1
//! name = "Wood 4"
//! light = "#be9b65"
//! dark = "#875b36"
//! texture = "textures/wood4.jpg" # optional, one image for the whole board
//! ```
//!
//! `light`/`dark` stay required with a texture: they colour the coordinates and are the
//! fallback when the texture cannot be loaded. The texture path is relative to the `.toml`.
//! Unknown keys are ignored so later versions can add fields.
//!
//! Nothing here touches Slint: the app turns [`PieceSet::dir`] and [`BoardTheme`] into images.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Optional environment variable pointing directly at the bundled `assets/` directory.
pub const ASSETS_DIR_ENV: &str = "LUFT_ASSETS_DIR";
/// Piece set used when the configured one is missing.
pub const DEFAULT_PIECE_SET: &str = "cburnett";
/// Board theme used when the configured one is missing.
pub const DEFAULT_BOARD_THEME: &str = "brown";
/// Current board theme file schema version.
pub const BOARD_THEME_SCHEMA_VERSION: u32 = 1;
/// Curated themes listed first in the theme picker, in this order.
pub const FEATURED_BOARD_THEMES: [&str; 5] = ["brown", "blue", "green", "wood4", "maple"];
/// Bundled board-vision CNN weights filename inside `assets/models/`.
pub const DEFAULT_VISION_MODEL_FILENAME: &str = "chess_piece_cnn_v1.lvis";
/// File stems of the 12 SVGs every piece set must contain.
pub const PIECE_CODES: [&str; 12] = [
    "wK", "wQ", "wR", "wB", "wN", "wP", "bK", "bQ", "bR", "bB", "bN", "bP",
];

/// Where a piece set or board theme was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetSource {
    Bundled,
    User,
}

/// The folders that are searched for `pieces/` and `boards/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetRoots {
    /// The bundled `assets/` folder, if found.
    pub bundled: Option<PathBuf>,
    /// The user's folder (next to `config.toml`); it need not exist.
    pub user: Option<PathBuf>,
}

impl AssetRoots {
    /// Bundled `assets/` (see [`locate_bundled_assets`]) plus the folder holding `config_path`.
    pub fn discover(config_path: &Path) -> Self {
        Self {
            bundled: locate_bundled_assets(),
            user: config_path
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map(Path::to_path_buf),
        }
    }

    /// Roots in scan order: bundled first, so user entries override them.
    fn in_scan_order(&self) -> impl Iterator<Item = (&Path, AssetSource)> {
        let bundled = self.bundled.as_deref().map(|p| (p, AssetSource::Bundled));
        let user = self.user.as_deref().map(|p| (p, AssetSource::User));
        bundled.into_iter().chain(user)
    }

    /// Resolve a vision model file under `models/<filename>`, preferring user overrides
    /// over bundled `assets/models/` without reading the file eagerly.
    pub fn vision_model_path(&self, filename: &str) -> Option<PathBuf> {
        let mut resolved = None;
        for (root, _source) in self.in_scan_order() {
            let candidate = root.join("models").join(filename);
            if candidate.is_file() {
                resolved = Some(candidate);
            }
        }
        resolved
    }

    /// Resolve the ECO opening dataset folder (`openings/`), preferring a user override folder
    /// next to `config.toml` over bundled `assets/openings/` without reading any TSV eagerly.
    pub fn openings_dir(&self) -> Option<PathBuf> {
        let mut resolved = None;
        for (root, _source) in self.in_scan_order() {
            let candidate = root.join("openings");
            if candidate.is_dir() {
                resolved = Some(candidate);
            }
        }
        resolved
    }
}

/// Locate the default bundled board-vision model (`assets/models/chess_piece_cnn_v1.lvis`)
/// without loading it into memory.
pub fn locate_vision_model() -> Option<PathBuf> {
    let candidate = locate_bundled_assets()?
        .join("models")
        .join(DEFAULT_VISION_MODEL_FILENAME);
    candidate.is_file().then_some(candidate)
}

/// Locate the bundled offline ECO openings directory (`assets/openings/`) without reading it.
pub fn locate_openings_dir() -> Option<PathBuf> {
    let candidate = locate_bundled_assets()?.join("openings");
    candidate.is_dir().then_some(candidate)
}

/// Find the bundled `assets/` folder across portable, installed, macOS `.app`, and source
/// checkout layouts.
///
/// Search order:
/// 1. `LUFT_ASSETS_DIR` environment variable, when set.
/// 2. `./assets` in the current working directory.
/// 3. Relative to the executable (and its canonical target if symlinked):
///    - `<exe_dir>/assets` (portable `.tar.gz` / `.zip` archive)
///    - `<exe_dir>/../Resources/assets` (macOS `Luft.app` bundle)
///    - `<exe_dir>/../share/luft/assets` (Unix prefix install, e.g. `~/.local` or `/usr/local`)
/// 4. Platform data directories (`$XDG_DATA_HOME/luft/assets`, `$HOME/.local/share/luft/assets`,
///    and `$XDG_DATA_DIRS` entries + `/luft/assets` on Unix).
/// 5. Source checkout (`CARGO_MANIFEST_DIR/../../assets`, for `cargo run` and tests).
pub fn locate_bundled_assets() -> Option<PathBuf> {
    let env_override = std::env::var_os(ASSETS_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let cwd = std::env::current_dir().ok();
    let exe = std::env::current_exe().ok();
    let data_dirs = platform_asset_data_dirs();
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");

    locate_bundled_assets_from(
        env_override.as_deref(),
        cwd.as_deref(),
        exe.as_deref(),
        &data_dirs,
        Some(workspace.as_path()),
    )
}

fn is_valid_assets_dir(dir: &Path) -> bool {
    dir.join("pieces").is_dir()
}

fn locate_bundled_assets_from(
    env_override: Option<&Path>,
    cwd: Option<&Path>,
    exe: Option<&Path>,
    data_dirs: &[PathBuf],
    workspace_assets: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(dir) = env_override
        && is_valid_assets_dir(dir)
    {
        return Some(dir.to_path_buf());
    }

    if let Some(cwd) = cwd {
        let relative = cwd.join("assets");
        if is_valid_assets_dir(&relative) {
            return Some(relative);
        }
    }

    if let Some(exe) = exe {
        let mut exe_candidates = vec![exe.to_path_buf()];
        if let Ok(canonical) = fs::canonicalize(exe)
            && canonical != exe
        {
            exe_candidates.push(canonical);
        }
        for exe_path in exe_candidates {
            if let Some(exe_dir) = exe_path.parent() {
                for candidate in [
                    exe_dir.join("assets"),
                    exe_dir.join("../Resources/assets"),
                    exe_dir.join("../share/luft/assets"),
                ] {
                    if is_valid_assets_dir(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    for dir in data_dirs {
        if is_valid_assets_dir(dir) {
            return Some(dir.clone());
        }
    }

    workspace_assets
        .filter(|dir| is_valid_assets_dir(dir))
        .map(Path::to_path_buf)
}

#[cfg(unix)]
fn platform_asset_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(xdg_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(xdg_home).join("luft/assets"));
    } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/luft/assets"));
    }

    let xdg_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from("/usr/local/share:/usr/share"));
    for base in std::env::split_paths(&xdg_dirs) {
        if !base.as_os_str().is_empty() {
            dirs.push(base.join("luft/assets"));
        }
    }
    dirs
}

#[cfg(not(unix))]
fn platform_asset_data_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// A folder holding all 12 piece SVGs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceSet {
    pub id: String,
    pub dir: PathBuf,
    pub source: AssetSource,
}

/// All complete piece sets, sorted by id. Folders missing any of the 12 SVGs are skipped.
pub fn find_piece_sets(roots: &AssetRoots) -> Vec<PieceSet> {
    let mut sets = BTreeMap::new();
    for (root, source) in roots.in_scan_order() {
        let Ok(entries) = fs::read_dir(root.join("pieces")) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            let complete = PIECE_CODES
                .iter()
                .all(|code| dir.join(format!("{code}.svg")).is_file());
            if dir.is_dir() && complete {
                sets.insert(id.clone(), PieceSet { id, dir, source });
            }
        }
    }
    sets.into_values().collect()
}

/// An sRGB colour written as `#rrggbb` in theme files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl FromStr for Rgb {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let hex = s
            .strip_prefix('#')
            .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(hex) = hex else {
            bail!("`{s}` is not a `#rrggbb` colour");
        };
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16);
        Ok(Self {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
        })
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// A parsed board theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardTheme {
    /// File stem of the `.toml`.
    pub id: String,
    /// Display name (`name`, or the id if absent).
    pub name: String,
    pub light: Rgb,
    pub dark: Rgb,
    /// Absolute or root-relative path of the whole-board texture, if any.
    pub texture: Option<PathBuf>,
    pub source: AssetSource,
}

impl BoardTheme {
    /// Built-in brown colours, used when no theme file can be loaded at all.
    pub fn builtin() -> Self {
        Self {
            id: DEFAULT_BOARD_THEME.to_owned(),
            name: "Brown".to_owned(),
            light: Rgb {
                r: 0xf0,
                g: 0xd9,
                b: 0xb5,
            },
            dark: Rgb {
                r: 0xb5,
                g: 0x88,
                b: 0x63,
            },
            texture: None,
            source: AssetSource::Bundled,
        }
    }

    /// Whether the theme is in [`FEATURED_BOARD_THEMES`].
    pub fn is_featured(&self) -> bool {
        FEATURED_BOARD_THEMES.contains(&self.id.as_str())
    }
}

#[derive(Deserialize)]
struct BoardThemeFile {
    version: Option<u32>,
    name: Option<String>,
    light: String,
    dark: String,
    texture: Option<String>,
}

/// Parse the text of `<base_dir>/<id>.toml`. Returns the theme and non-fatal warnings (newer
/// schema version, missing texture file: the theme then falls back to its colours).
pub fn parse_board_theme(
    id: &str,
    base_dir: &Path,
    text: &str,
    source: AssetSource,
) -> Result<(BoardTheme, Vec<String>)> {
    let file: BoardThemeFile = toml::from_str(text)?;
    let mut warnings = Vec::new();
    if let Some(version) = file.version
        && version > BOARD_THEME_SCHEMA_VERSION
    {
        warnings.push(format!(
            "board theme `{id}` has version {version}, newer than {BOARD_THEME_SCHEMA_VERSION}; loading best-effort"
        ));
    }
    let light = file.light.parse().context("`light`")?;
    let dark = file.dark.parse().context("`dark`")?;
    let texture = match file.texture.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(rel) => {
            let path = base_dir.join(rel);
            if path.is_file() {
                Some(path)
            } else {
                warnings.push(format!(
                    "board theme `{id}`: texture `{}` not found; using its colours",
                    path.display()
                ));
                None
            }
        }
    };
    let name = file
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_owned());
    let theme = BoardTheme {
        id: id.to_owned(),
        name,
        light,
        dark,
        texture,
        source,
    };
    Ok((theme, warnings))
}

/// Load one theme file; the id is its file stem.
pub fn load_board_theme_file(
    path: &Path,
    source: AssetSource,
) -> Result<(BoardTheme, Vec<String>)> {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .with_context(|| format!("bad board theme file name `{}`", path.display()))?;
    let text = fs::read_to_string(path)
        .with_context(|| format!("could not read board theme `{}`", path.display()))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    parse_board_theme(id, base_dir, &text, source)
        .with_context(|| format!("invalid board theme `{}`", path.display()))
}

/// Paths of every `boards/*.toml`, keyed by id; user files replace bundled ones.
fn board_theme_files(roots: &AssetRoots) -> BTreeMap<String, (PathBuf, AssetSource)> {
    let mut files = BTreeMap::new();
    for (root, source) in roots.in_scan_order() {
        let Ok(entries) = fs::read_dir(root.join("boards")) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml")
                && path.is_file()
                && let Some(id) = path.file_stem().and_then(|s| s.to_str())
            {
                files.insert(id.to_owned(), (path.clone(), source));
            }
        }
    }
    files
}

/// All loadable board themes, featured ones first (in [`FEATURED_BOARD_THEMES`] order), then
/// the rest by id; plus one warning per broken file.
pub fn find_board_themes(roots: &AssetRoots) -> (Vec<BoardTheme>, Vec<String>) {
    let mut themes = Vec::new();
    let mut warnings = Vec::new();
    for (path, source) in board_theme_files(roots).into_values() {
        match load_board_theme_file(&path, source) {
            Ok((theme, w)) => {
                themes.push(theme);
                warnings.extend(w);
            }
            Err(err) => warnings.push(format!("{err:#}")),
        }
    }
    let rank = |t: &BoardTheme| {
        FEATURED_BOARD_THEMES
            .iter()
            .position(|id| *id == t.id)
            .unwrap_or(FEATURED_BOARD_THEMES.len())
    };
    themes.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)));
    (themes, warnings)
}

fn is_valid_asset_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains('/') && !id.contains('\\')
}

/// Probe a single piece set by `id` (checking user root first so user sets override bundled ones)
/// without scanning every other piece set directory.
fn find_piece_set_by_id(roots: &AssetRoots, id: &str) -> Option<PieceSet> {
    if !is_valid_asset_id(id) {
        return None;
    }
    let user = roots.user.as_deref().map(|p| (p, AssetSource::User));
    let bundled = roots.bundled.as_deref().map(|p| (p, AssetSource::Bundled));
    for (root, source) in user.into_iter().chain(bundled) {
        let dir = root.join("pieces").join(id);
        if dir.is_dir()
            && PIECE_CODES
                .iter()
                .all(|code| dir.join(format!("{code}.svg")).is_file())
        {
            return Some(PieceSet {
                id: id.to_owned(),
                dir,
                source,
            });
        }
    }
    None
}

/// Probe a single board theme `.toml` by `id` (user root first) without scanning all board files.
fn find_board_theme_file(roots: &AssetRoots, id: &str) -> Option<(PathBuf, AssetSource)> {
    if !is_valid_asset_id(id) {
        return None;
    }
    let user = roots.user.as_deref().map(|p| (p, AssetSource::User));
    let bundled = roots.bundled.as_deref().map(|p| (p, AssetSource::Bundled));
    for (root, source) in user.into_iter().chain(bundled) {
        let path = root.join("boards").join(format!("{id}.toml"));
        if path.is_file() {
            return Some((path, source));
        }
    }
    None
}

/// The configured piece set, else [`DEFAULT_PIECE_SET`] with a warning; `None` if neither exists.
pub fn resolve_piece_set(roots: &AssetRoots, wanted: &str) -> (Option<PieceSet>, Vec<String>) {
    if let Some(set) = find_piece_set_by_id(roots, wanted) {
        return (Some(set), Vec::new());
    }
    let warning = format!("piece set `{wanted}` not found; using `{DEFAULT_PIECE_SET}`");
    let fallback = if wanted == DEFAULT_PIECE_SET {
        None
    } else {
        find_piece_set_by_id(roots, DEFAULT_PIECE_SET)
    };
    (fallback, vec![warning])
}

/// The configured board theme, else [`DEFAULT_BOARD_THEME`], else [`BoardTheme::builtin`];
/// with warnings for every fallback and for problems in the chosen file.
pub fn resolve_board_theme(roots: &AssetRoots, wanted: &str) -> (BoardTheme, Vec<String>) {
    let mut warnings = Vec::new();
    let candidates = if wanted == DEFAULT_BOARD_THEME {
        vec![wanted]
    } else {
        vec![wanted, DEFAULT_BOARD_THEME]
    };
    for id in candidates {
        let Some((path, source)) = find_board_theme_file(roots, id) else {
            warnings.push(format!("board theme `{id}` not found"));
            continue;
        };
        match load_board_theme_file(&path, source) {
            Ok((theme, w)) => {
                warnings.extend(w);
                if theme.id != wanted {
                    warnings.push(format!("using board theme `{}`", theme.id));
                }
                return (theme, warnings);
            }
            Err(err) => warnings.push(format!("{err:#}")),
        }
    }
    warnings.push("using built-in board colours".to_owned());
    (BoardTheme::builtin(), warnings)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("luft-themes-{label}-{}-{n}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_piece_set(root: &Path, id: &str, codes: &[&str]) {
        let dir = root.join("pieces").join(id);
        fs::create_dir_all(&dir).unwrap();
        for code in codes {
            fs::write(dir.join(format!("{code}.svg")), "<svg/>").unwrap();
        }
    }

    fn write_theme(root: &Path, id: &str, text: &str) {
        let dir = root.join("boards");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{id}.toml")), text).unwrap();
    }

    const BROWN: &str = "light = \"#f0d9b5\"\ndark = \"#b58863\"\n";

    #[test]
    fn parses_hex_colours_and_rejects_bad_ones() {
        let c: Rgb = "#Be9b65".parse().unwrap();
        assert_eq!(
            c,
            Rgb {
                r: 0xbe,
                g: 0x9b,
                b: 0x65
            }
        );
        assert_eq!(c.to_string(), "#be9b65");
        for bad in ["be9b65", "#be9b6", "#be9b65ff", "#gg0000", ""] {
            assert!(bad.parse::<Rgb>().is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn parses_minimal_and_textured_themes() {
        let root = temp_root("parse");
        let (theme, warnings) =
            parse_board_theme("plain", &root, BROWN, AssetSource::Bundled).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(theme.name, "plain");
        assert_eq!(theme.texture, None);
        assert_eq!(theme.light.to_string(), "#f0d9b5");

        fs::create_dir_all(root.join("textures")).unwrap();
        fs::write(root.join("textures/wood.jpg"), b"jpg").unwrap();
        let text = format!(
            "version = 1\nname = \"Wood\"\n{BROWN}texture = \"textures/wood.jpg\"\nfuture = 3\n"
        );
        let (theme, warnings) = parse_board_theme("wood", &root, &text, AssetSource::User).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(theme.name, "Wood");
        assert_eq!(theme.texture, Some(root.join("textures/wood.jpg")));
        assert_eq!(theme.source, AssetSource::User);
    }

    #[test]
    fn theme_problems_are_errors_or_warnings() {
        let root = temp_root("problems");
        assert!(parse_board_theme("x", &root, "light = \"#ffffff\"", AssetSource::User).is_err());
        assert!(
            parse_board_theme(
                "x",
                &root,
                "light = \"white\"\ndark = \"#000000\"",
                AssetSource::User
            )
            .is_err()
        );
        let text = format!("version = 2\n{BROWN}texture = \"missing.png\"\n");
        let (theme, warnings) = parse_board_theme("x", &root, &text, AssetSource::User).unwrap();
        assert_eq!(theme.texture, None);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }

    #[test]
    fn user_assets_override_bundled_and_incomplete_sets_are_skipped() {
        let bundled = temp_root("bundled");
        let user = temp_root("user");
        write_piece_set(&bundled, "alpha", &PIECE_CODES);
        write_piece_set(&bundled, "beta", &PIECE_CODES);
        write_piece_set(&user, "beta", &PIECE_CODES);
        write_piece_set(&user, "broken", &PIECE_CODES[..11]);
        write_theme(&bundled, "brown", BROWN);
        write_theme(&bundled, "zebra", BROWN);
        write_theme(
            &user,
            "brown",
            "name = \"Mine\"\nlight = \"#ffffff\"\ndark = \"#000000\"",
        );
        write_theme(&user, "bad", "light = 3");
        let roots = AssetRoots {
            bundled: Some(bundled),
            user: Some(user),
        };

        let sets = find_piece_sets(&roots);
        let ids: Vec<_> = sets.iter().map(|s| (s.id.as_str(), s.source)).collect();
        assert_eq!(
            ids,
            [("alpha", AssetSource::Bundled), ("beta", AssetSource::User)]
        );

        let (themes, warnings) = find_board_themes(&roots);
        let ids: Vec<_> = themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["brown", "zebra"], "featured first");
        assert_eq!(themes[0].name, "Mine");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn unknown_ids_fall_back_with_warnings() {
        let root = temp_root("fallback");
        write_piece_set(&root, DEFAULT_PIECE_SET, &PIECE_CODES);
        write_theme(&root, DEFAULT_BOARD_THEME, BROWN);
        let roots = AssetRoots {
            bundled: Some(root),
            user: None,
        };

        let (set, warnings) = resolve_piece_set(&roots, DEFAULT_PIECE_SET);
        assert_eq!(set.unwrap().id, DEFAULT_PIECE_SET);
        assert!(warnings.is_empty());
        let (set, warnings) = resolve_piece_set(&roots, "nope");
        assert_eq!(set.unwrap().id, DEFAULT_PIECE_SET);
        assert_eq!(warnings.len(), 1);

        let (theme, warnings) = resolve_board_theme(&roots, "nope");
        assert_eq!(theme.id, DEFAULT_BOARD_THEME);
        assert_eq!(warnings.len(), 2, "{warnings:?}");

        let empty = AssetRoots::default();
        assert_eq!(resolve_piece_set(&empty, "x").0, None);
        let (theme, warnings) = resolve_board_theme(&empty, "x");
        assert_eq!(theme, BoardTheme::builtin());
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn bundled_assets_are_complete_and_licensed() {
        let roots = AssetRoots {
            bundled: locate_bundled_assets(),
            user: None,
        };
        let bundled = roots.bundled.clone().expect("bundled assets must be found");

        let sets = find_piece_sets(&roots);
        let piece_dirs = fs::read_dir(bundled.join("pieces")).unwrap().count();
        assert_eq!(
            sets.len(),
            piece_dirs,
            "every bundled piece set is complete"
        );
        assert!(sets.len() >= 3);
        for set in &sets {
            assert!(
                set.dir.join("LICENSE").is_file(),
                "{} lacks LICENSE",
                set.id
            );
        }

        let (themes, warnings) = find_board_themes(&roots);
        assert!(warnings.is_empty(), "{warnings:?}");
        let ids: Vec<_> = themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(&ids[..FEATURED_BOARD_THEMES.len()], FEATURED_BOARD_THEMES);
        assert!(themes.iter().any(|t| t.texture.is_some()));
        assert!(bundled.join("boards/textures/LICENSE").is_file());

        // Bundled board-vision weights and licence file must both be present and non-empty.
        let model_path = roots
            .vision_model_path(DEFAULT_VISION_MODEL_FILENAME)
            .expect("bundled vision model must be discoverable via AssetRoots");
        assert!(
            model_path.is_file() && fs::metadata(&model_path).unwrap().len() > 0,
            "bundled vision model must be non-empty"
        );
        let model_license = bundled.join("models/LICENSE");
        assert!(
            model_license.is_file() && fs::metadata(&model_license).unwrap().len() > 0,
            "assets/models/LICENSE must be bundled alongside model weights"
        );
    }

    #[test]
    fn locate_bundled_assets_supports_portable_macos_unix_xdg_and_env_layouts() {
        let root = temp_root("locate-layouts");

        // 1. Portable layout: <dir>/luft + <dir>/assets/pieces
        let portable = root.join("portable");
        let portable_assets = portable.join("assets");
        fs::create_dir_all(portable_assets.join("pieces")).unwrap();
        let portable_exe = portable.join("luft");
        assert_eq!(
            locate_bundled_assets_from(None, None, Some(&portable_exe), &[], None),
            Some(portable_assets.clone())
        );

        // 2. macOS .app layout: Luft.app/Contents/MacOS/luft -> ../Resources/assets
        let app_macos = root.join("Luft.app/Contents/MacOS");
        let app_assets = root.join("Luft.app/Contents/Resources/assets");
        fs::create_dir_all(&app_macos).unwrap();
        fs::create_dir_all(app_assets.join("pieces")).unwrap();
        let app_exe = app_macos.join("luft");
        let found_app = locate_bundled_assets_from(None, None, Some(&app_exe), &[], None).unwrap();
        assert_eq!(
            fs::canonicalize(found_app).unwrap(),
            fs::canonicalize(&app_assets).unwrap()
        );

        // 3. Unix prefix install: <prefix>/bin/luft -> ../share/luft/assets
        let prefix_bin = root.join("prefix/bin");
        let prefix_assets = root.join("prefix/share/luft/assets");
        fs::create_dir_all(&prefix_bin).unwrap();
        fs::create_dir_all(prefix_assets.join("pieces")).unwrap();
        let prefix_exe = prefix_bin.join("luft");
        let found_prefix =
            locate_bundled_assets_from(None, None, Some(&prefix_exe), &[], None).unwrap();
        assert_eq!(
            fs::canonicalize(found_prefix).unwrap(),
            fs::canonicalize(&prefix_assets).unwrap()
        );

        // 4. XDG data dir fallback when exe dir has no adjacent assets
        let lonely_exe = root.join("elsewhere/bin/luft");
        let xdg_assets = root.join("xdg/luft/assets");
        fs::create_dir_all(xdg_assets.join("pieces")).unwrap();
        assert_eq!(
            locate_bundled_assets_from(
                None,
                None,
                Some(&lonely_exe),
                std::slice::from_ref(&xdg_assets),
                None
            ),
            Some(xdg_assets.clone())
        );

        // 5. LUFT_ASSETS_DIR override takes precedence over cwd and exe dir
        let override_assets = root.join("override-assets");
        fs::create_dir_all(override_assets.join("pieces")).unwrap();
        assert_eq!(
            locate_bundled_assets_from(
                Some(&override_assets),
                Some(&portable),
                Some(&portable_exe),
                std::slice::from_ref(&xdg_assets),
                None
            ),
            Some(override_assets)
        );
    }

    #[test]
    fn vision_model_path_locates_bundled_weights_and_supports_user_override() {
        let bundled = locate_vision_model().expect("bundled vision model should exist");
        assert!(bundled.ends_with(Path::new("models").join(DEFAULT_VISION_MODEL_FILENAME)));

        let dir = temp_root("vision-model-override");
        let user_models = dir.join("models");
        fs::create_dir_all(&user_models).unwrap();
        let override_path = user_models.join(DEFAULT_VISION_MODEL_FILENAME);
        fs::write(&override_path, b"override").unwrap();

        let roots = AssetRoots {
            bundled: locate_bundled_assets(),
            user: Some(dir),
        };
        assert_eq!(
            roots.vision_model_path(DEFAULT_VISION_MODEL_FILENAME),
            Some(override_path)
        );
    }

    #[test]
    fn vision_model_and_license_resolve_across_linux_macos_and_windows_package_layouts() {
        let root = temp_root("vision-package-layouts");
        let layouts = [
            // Linux / Windows portable archive: <pkg>/luft(.exe) + <pkg>/assets/models/...
            (
                root.join("portable/luft"),
                root.join("portable/assets"),
                Vec::new(),
                None,
            ),
            // macOS bundle: Luft.app/Contents/MacOS/luft -> ../Resources/assets/models/...
            (
                root.join("Luft.app/Contents/MacOS/luft"),
                root.join("Luft.app/Contents/Resources/assets"),
                Vec::new(),
                None,
            ),
            // Linux prefix install: <prefix>/bin/luft -> ../share/luft/assets/models/...
            (
                root.join("prefix/bin/luft"),
                root.join("prefix/share/luft/assets"),
                Vec::new(),
                None,
            ),
            // XDG data directory fallback
            (
                root.join("elsewhere/bin/luft"),
                root.join("xdg/luft/assets"),
                vec![root.join("xdg/luft/assets")],
                None,
            ),
            // Explicit LUFT_ASSETS_DIR override
            (
                root.join("custom/bin/luft"),
                root.join("custom-assets"),
                Vec::new(),
                Some(root.join("custom-assets")),
            ),
        ];

        for (exe_path, assets_dir, data_dirs, env_override) in layouts {
            if let Some(parent) = exe_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::create_dir_all(assets_dir.join("pieces")).unwrap();
            fs::create_dir_all(assets_dir.join("models")).unwrap();
            fs::write(
                assets_dir
                    .join("models")
                    .join(DEFAULT_VISION_MODEL_FILENAME),
                b"LVIS",
            )
            .unwrap();
            fs::write(assets_dir.join("models/LICENSE"), b"GPL-3.0-or-later").unwrap();

            let found = locate_bundled_assets_from(
                env_override.as_deref(),
                None,
                Some(&exe_path),
                &data_dirs,
                None,
            )
            .expect("assets dir should resolve for layout");

            let roots = AssetRoots {
                bundled: Some(found.clone()),
                user: None,
            };
            let resolved_model = roots
                .vision_model_path(DEFAULT_VISION_MODEL_FILENAME)
                .expect("vision model should resolve for layout");
            assert_eq!(
                fs::canonicalize(&resolved_model).unwrap(),
                fs::canonicalize(
                    assets_dir
                        .join("models")
                        .join(DEFAULT_VISION_MODEL_FILENAME)
                )
                .unwrap()
            );
            assert!(found.join("models/LICENSE").is_file());
        }
    }

    #[test]
    fn openings_dir_locates_bundled_dataset_supports_override_and_package_layouts() {
        let bundled_dir = locate_openings_dir().expect("bundled assets/openings should exist");
        for vol in ["a.tsv", "b.tsv", "c.tsv", "d.tsv", "e.tsv", "LICENSE"] {
            assert!(
                bundled_dir.join(vol).is_file(),
                "bundled assets/openings/{vol} must exist"
            );
        }
        let bundled_root = locate_bundled_assets().expect("bundled assets");
        assert!(
            bundled_root.join("licenses/CC0-1.0.txt").is_file(),
            "assets/licenses/CC0-1.0.txt must exist"
        );

        let dir = temp_root("openings-override");
        let user_openings = dir.join("openings");
        fs::create_dir_all(&user_openings).unwrap();
        let roots = AssetRoots {
            bundled: Some(bundled_root),
            user: Some(dir),
        };
        assert_eq!(roots.openings_dir(), Some(user_openings));

        // Portable, macOS .app, and Unix-prefix release layouts resolve `assets/openings/`.
        let pkg_root = temp_root("openings-package-layouts");
        let layouts = [
            (
                pkg_root.join("portable/luft"),
                pkg_root.join("portable/assets"),
            ),
            (
                pkg_root.join("Luft.app/Contents/MacOS/luft"),
                pkg_root.join("Luft.app/Contents/Resources/assets"),
            ),
            (
                pkg_root.join("prefix/bin/luft"),
                pkg_root.join("prefix/share/luft/assets"),
            ),
        ];
        for (exe_path, assets_dir) in layouts {
            if let Some(parent) = exe_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::create_dir_all(assets_dir.join("pieces")).unwrap();
            fs::create_dir_all(assets_dir.join("openings")).unwrap();
            fs::create_dir_all(assets_dir.join("licenses")).unwrap();
            fs::write(assets_dir.join("openings/a.tsv"), b"eco\tname\tpgn\n").unwrap();
            fs::write(assets_dir.join("openings/LICENSE"), b"CC0-1.0").unwrap();
            fs::write(assets_dir.join("licenses/CC0-1.0.txt"), b"CC0 1.0").unwrap();

            let found = locate_bundled_assets_from(None, None, Some(&exe_path), &[], None)
                .expect("assets dir should resolve");
            let pkg_roots = AssetRoots {
                bundled: Some(found.clone()),
                user: None,
            };
            assert_eq!(
                fs::canonicalize(pkg_roots.openings_dir().expect("openings dir")).unwrap(),
                fs::canonicalize(assets_dir.join("openings")).unwrap()
            );
            assert!(found.join("openings/LICENSE").is_file());
            assert!(found.join("licenses/CC0-1.0.txt").is_file());
        }
    }
}
