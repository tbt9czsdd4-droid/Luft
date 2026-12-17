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

/// Piece set used when the configured one is missing.
pub const DEFAULT_PIECE_SET: &str = "cburnett";
/// Board theme used when the configured one is missing.
pub const DEFAULT_BOARD_THEME: &str = "brown";
/// Current board theme file schema version.
pub const BOARD_THEME_SCHEMA_VERSION: u32 = 1;
/// Curated themes listed first in the theme picker, in this order.
pub const FEATURED_BOARD_THEMES: [&str; 5] = ["brown", "blue", "green", "wood4", "maple"];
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
}

/// Find the bundled `assets/` folder: in the working directory, next to the executable, or in
/// the source checkout (for `cargo run` and tests).
pub fn locate_bundled_assets() -> Option<PathBuf> {
    let is_assets = |dir: &Path| dir.join("pieces").is_dir();
    let relative = PathBuf::from("assets");
    if is_assets(&relative) {
        return Some(relative);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let beside_exe = exe_dir.join("assets");
        if is_assets(&beside_exe) {
            return Some(beside_exe);
        }
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    is_assets(&workspace).then_some(workspace)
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
    }
}
