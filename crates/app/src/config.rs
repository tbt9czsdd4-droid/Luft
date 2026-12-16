//! Minimal TOML configuration loader and saver for Luft.
//!
//! Stores Luft's settings in one versioned TOML file at the standard OS config
//! location (`directories::ProjectDirs`, e.g. `~/.config/luft/config.toml` on
//! Linux), with an optional `LUFT_CONFIG` environment variable override.
//!
//! Broken or unreadable config files never crash Luft: startup falls back to
//! safe defaults with a clear warning without modifying the user's file, and
//! any later save backs up the broken file to `config.toml.bak` first before
//! writing atomically via a sibling temporary file.
//!
//! Runtime changes (e.g. the Engine menu's profile switch) re-read the file and patch only
//! the changed key via `toml_edit` ([`patch_config_file`]), so comments and edits made while
//! Luft is running are never overwritten.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use luft_core::EngineKind;
use serde::{Deserialize, Serialize};

use crate::themes::{DEFAULT_BOARD_THEME, DEFAULT_PIECE_SET};

/// Current persisted TOML configuration schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;
/// Environment variable overriding the default OS config file path.
pub const CONFIG_PATH_ENV: &str = "LUFT_CONFIG";

static CONFIG_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Manual engine kind override stored in an [`EngineProfile`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKindOverride {
    /// Detect classical alpha-beta vs MCTS automatically from UCI `id name`.
    #[default]
    Auto,
    /// Force alpha-beta handling (Stockfish-style `multipv`).
    AlphaBeta,
    /// Force MCTS handling (Lc0/Leela/Ceres-style `VerboseMoveStats` / visit count `N`).
    Mcts,
}

impl EngineKindOverride {
    /// Forced engine kind for [`luft_core::detect_engine_kind`], or `None` to auto-detect.
    #[must_use]
    pub fn forced_kind(self) -> Option<EngineKind> {
        match self {
            Self::Auto => None,
            Self::AlphaBeta => Some(EngineKind::AlphaBeta),
            Self::Mcts => Some(EngineKind::Mcts),
        }
    }
}

/// Native TOML value for a UCI `setoption` entry (`bool`, `i64`, or `String`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UciOptionValue {
    Bool(bool),
    Int(i64),
    String(String),
}

impl UciOptionValue {
    /// Format this typed value as the literal string sent after `setoption name <k> value`.
    pub fn to_uci_value(&self) -> String {
        match self {
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Self::Int(n) => n.to_string(),
            Self::String(s) => s.clone(),
        }
    }
}

impl fmt::Display for UciOptionValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => f.write_str(if *b { "true" } else { "false" }),
            Self::Int(n) => write!(f, "{n}"),
            Self::String(s) => f.write_str(s),
        }
    }
}

impl From<bool> for UciOptionValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for UciOptionValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<String> for UciOptionValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for UciOptionValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

/// Persisted configuration for one UCI engine binary (Stockfish, Lc0, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineProfile {
    /// Stable profile identifier referenced by [`AppConfig::active_engine`].
    pub id: String,
    /// Human-readable display label shown in the engine switcher and Preferences.
    pub name: String,
    /// Path to the UCI engine executable.
    pub path: PathBuf,
    /// Extra command-line arguments passed when launching the engine binary.
    pub args: Vec<String>,
    /// Automatic or forced engine kind (`auto`, `alpha_beta`, `mcts`).
    pub kind: EngineKindOverride,
    /// Whether Luft applies Nibbler-style analysis UCI defaults (`UCI_ShowWDL`, `Contempt=0`, etc.).
    pub nibbler_defaults: bool,
    /// Optional per-position node limit (`None` or `Some(0)` means unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_limit: Option<u64>,
    /// User-configured UCI option overrides (`setoption name <key> value <val>`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uci_options: BTreeMap<String, UciOptionValue>,
}

impl Default for EngineProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            path: PathBuf::new(),
            args: Vec::new(),
            kind: EngineKindOverride::Auto,
            nibbler_defaults: true,
            node_limit: None,
            uci_options: BTreeMap::new(),
        }
    }
}

impl EngineProfile {
    /// Effective positive node limit, treating `Some(0)` as unlimited (`None`).
    pub fn effective_node_limit(&self) -> Option<u64> {
        self.node_limit.filter(|&nodes| nodes > 0)
    }

    /// Best non-empty display label for UI lists (`name` -> `id` -> executable filename -> `"Engine"`).
    pub fn display_name(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.id.trim().is_empty() {
            self.id.trim()
        } else {
            self.path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Engine")
        }
    }
}

/// `[board]` section: ids of the piece set (`pieces/<id>/`) and board theme
/// (`boards/<id>.toml`), see [`crate::themes`]. Unknown ids fall back at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardConfig {
    pub pieces: String,
    pub theme: String,
}

impl Default for BoardConfig {
    fn default() -> Self {
        Self {
            pieces: DEFAULT_PIECE_SET.to_owned(),
            theme: DEFAULT_BOARD_THEME.to_owned(),
        }
    }
}

/// Top-level persisted Luft configuration (`config.toml`).
///
/// Uses `#[serde(default)]` so partial hand-edited files load cleanly and future
/// sections (`[general]`, `[board]`, `[analysis]`, `[keymap]`) can be added
/// without breaking existing user configs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Config schema version (`CONFIG_SCHEMA_VERSION`).
    pub version: u32,
    /// Optional `id` of the currently selected [`EngineProfile`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_engine: Option<String>,
    /// Board look (`[board]`).
    pub board: BoardConfig,
    /// Configured UCI engine profiles.
    #[serde(default)]
    pub engines: Vec<EngineProfile>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_SCHEMA_VERSION,
            active_engine: None,
            board: BoardConfig::default(),
            engines: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Look up an engine profile by its stable `id`.
    pub fn engine_by_id(&self, id: &str) -> Option<&EngineProfile> {
        self.engines.iter().find(|engine| engine.id == id)
    }

    /// Return the active engine profile, falling back to the first profile if none is pinned.
    pub fn active_engine_profile(&self) -> Option<&EngineProfile> {
        if let Some(id) = self.active_engine.as_deref()
            && let Some(profile) = self.engine_by_id(id)
        {
            return Some(profile);
        }
        self.engines.first()
    }

    /// Repair minor metadata inconsistencies in-memory and return any non-fatal warnings.
    pub fn normalize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();

        if self.version == 0 {
            self.version = CONFIG_SCHEMA_VERSION;
        } else if self.version > CONFIG_SCHEMA_VERSION {
            warnings.push(format!(
                "config version {} is newer than supported version {}; loading best-effort",
                self.version, CONFIG_SCHEMA_VERSION
            ));
        }

        let defaults = BoardConfig::default();
        if self.board.pieces.trim().is_empty() {
            self.board.pieces = defaults.pieces;
        }
        if self.board.theme.trim().is_empty() {
            self.board.theme = defaults.theme;
        }

        let mut used_ids = HashSet::new();
        for (idx, engine) in self.engines.iter_mut().enumerate() {
            let trimmed_id = engine.id.trim().to_string();
            let base_id = if !trimmed_id.is_empty() {
                trimmed_id
            } else {
                let candidate = slugify_id(engine.display_name());
                let fallback = if candidate.is_empty() {
                    format!("engine-{}", idx + 1)
                } else {
                    candidate
                };
                warnings.push(format!(
                    "engine #{} was missing `id`; assigned `{fallback}`",
                    idx + 1
                ));
                fallback
            };

            let mut final_id = base_id.clone();
            let mut suffix = 2usize;
            while !used_ids.insert(final_id.clone()) {
                final_id = format!("{base_id}-{suffix}");
                suffix += 1;
            }
            if final_id != engine.id {
                if !engine.id.trim().is_empty() && final_id != base_id {
                    warnings.push(format!(
                        "duplicate engine id `{base_id}`; disambiguated to `{final_id}`"
                    ));
                }
                engine.id = final_id;
            }

            if engine.name.trim().is_empty() {
                engine.name = engine.display_name().to_string();
            }
        }

        if let Some(active) = self.active_engine.as_deref()
            && self.engine_by_id(active).is_none()
        {
            warnings.push(format!(
                "`active_engine = \"{active}\"` does not match any configured engine"
            ));
            self.active_engine = self.engines.first().map(|e| e.id.clone());
        }

        warnings
    }
}

/// Outcome of loading Luft's TOML config from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoadResult {
    pub config: AppConfig,
    pub path: PathBuf,
    /// Non-fatal warning message to surface in the UI/logs if the file was broken or repaired.
    pub warning: Option<String>,
    /// True if the existing config file on disk failed to parse and must be backed up to
    /// `config.toml.bak` before any later save overwrites it.
    pub broken_file_on_disk: bool,
}

/// UI-thread handle holding the loaded [`AppConfig`], its resolved disk path, and backup state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigStore {
    config: AppConfig,
    path: PathBuf,
    broken_file_on_disk: bool,
    startup_warning: Option<String>,
}

impl ConfigStore {
    /// Load Luft's config from the resolved OS config path (or `LUFT_CONFIG` override),
    /// always succeeding by falling back to defaults with a warning on any error.
    pub fn load() -> Self {
        Self::from_load_result(load_config())
    }

    /// Load Luft's config from an explicit file `path`, falling back to defaults on any error.
    pub fn load_from_path(path: PathBuf) -> Self {
        Self::from_load_result(load_config_from_path(&path))
    }

    /// Create an in-memory default store targeting `path` without touching the filesystem.
    pub fn in_memory(path: PathBuf) -> Self {
        Self {
            config: AppConfig::default(),
            path,
            broken_file_on_disk: false,
            startup_warning: None,
        }
    }

    fn from_load_result(result: ConfigLoadResult) -> Self {
        Self {
            config: result.config,
            path: result.path,
            broken_file_on_disk: result.broken_file_on_disk,
            startup_warning: result.warning,
        }
    }

    pub const fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AppConfig {
        &mut self.config
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub const fn broken_file_on_disk(&self) -> bool {
        self.broken_file_on_disk
    }

    pub fn startup_warning(&self) -> Option<&str> {
        self.startup_warning.as_deref()
    }

    /// Persist `self.config` to `self.path`, backing up any previously unparseable file to `.bak` first.
    ///
    /// Returns `Ok(Some(backup_path))` when a broken file was backed up before saving.
    pub fn save(&mut self) -> Result<Option<PathBuf>> {
        let backup = save_config_to_path(&self.path, &self.config, self.broken_file_on_disk)?;
        self.broken_file_on_disk = false;
        Ok(backup)
    }

    /// Select `id` as the active engine in memory and persist only `active_engine` to disk.
    ///
    /// The file is re-read and patched in place, so comments, formatting, unknown keys, and
    /// edits made while Luft is running survive. See [`patch_config_file`] for edge cases.
    pub fn set_active_engine(&mut self, id: &str) -> Result<Option<PathBuf>> {
        self.config.active_engine = Some(id.to_owned());
        let (backup, still_broken) =
            patch_config_file(&self.path, &self.config, self.broken_file_on_disk, |doc| {
                set_value_keeping_decor(doc, "active_engine", id);
            })?;
        self.broken_file_on_disk = still_broken;
        Ok(backup)
    }
}

/// Resolve Luft's configuration file path (`LUFT_CONFIG` override or OS config dir `config.toml`).
pub fn resolve_config_path() -> Result<PathBuf> {
    let env_override = std::env::var_os(CONFIG_PATH_ENV);
    let project_config_dir =
        ProjectDirs::from("", "", "luft").map(|d| d.config_dir().to_path_buf());
    resolve_config_path_with(env_override, project_config_dir)
}

fn resolve_config_path_with(
    env_override: Option<OsString>,
    project_config_dir: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(raw) = env_override
        && !raw.is_empty()
    {
        return Ok(PathBuf::from(raw));
    }

    let dir =
        project_config_dir.context("could not determine OS configuration directory for Luft")?;
    Ok(dir.join("config.toml"))
}

/// Compute the backup path (`<file>.bak`, e.g. `config.toml.bak`) for a broken config file.
pub fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// Load Luft's config from the default resolved path without ever panicking or modifying disk.
pub fn load_config() -> ConfigLoadResult {
    match resolve_config_path() {
        Ok(path) => load_config_from_path(&path),
        Err(err) => ConfigLoadResult {
            config: AppConfig::default(),
            path: PathBuf::from("config.toml"),
            warning: Some(format!("Using default config ({err:#})")),
            broken_file_on_disk: false,
        },
    }
}

/// Load Luft's config from `path`, falling back to [`AppConfig::default`] with a warning if
/// the file cannot be read or parsed. Never writes to or deletes `path`.
pub fn load_config_from_path(path: &Path) -> ConfigLoadResult {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return ConfigLoadResult {
                config: AppConfig::default(),
                path: path.to_path_buf(),
                warning: None,
                broken_file_on_disk: false,
            };
        }
        Err(err) => {
            return ConfigLoadResult {
                config: AppConfig::default(),
                path: path.to_path_buf(),
                warning: Some(format!(
                    "Could not read config `{}` ({err}); using defaults.",
                    path.display()
                )),
                broken_file_on_disk: false,
            };
        }
    };

    match toml::from_str::<AppConfig>(&raw) {
        Ok(mut config) => {
            let warnings = config.normalize();
            let warning = if warnings.is_empty() {
                None
            } else {
                Some(format!(
                    "Config `{}` warning: {}",
                    path.display(),
                    warnings.join("; ")
                ))
            };
            ConfigLoadResult {
                config,
                path: path.to_path_buf(),
                warning,
                broken_file_on_disk: false,
            }
        }
        Err(err) => ConfigLoadResult {
            config: AppConfig::default(),
            path: path.to_path_buf(),
            warning: Some(format!(
                "Invalid config `{}` ({err}); using defaults (file left untouched).",
                path.display()
            )),
            broken_file_on_disk: true,
        },
    }
}

/// Serialize `config` to pretty TOML and write it atomically to `path`.
///
/// When `backup_existing_broken` is `true` and `path` exists on disk, copies the broken file
/// to `<path>.bak` (e.g. `config.toml.bak`) before replacing `path`.
pub fn save_config_to_path(
    path: &Path,
    config: &AppConfig,
    backup_existing_broken: bool,
) -> Result<Option<PathBuf>> {
    let serialized =
        toml::to_string_pretty(config).context("failed to serialize Luft config to TOML")?;

    let backup_created = if backup_existing_broken && path.exists() {
        let backup_path = backup_path_for(path);
        fs::copy(path, &backup_path).with_context(|| {
            format!(
                "failed to back up broken config `{}` to `{}`",
                path.display(),
                backup_path.display()
            )
        })?;
        Some(backup_path)
    } else {
        None
    };

    write_atomically(path, &serialized)?;
    Ok(backup_created)
}

/// Apply `edit` to the config file at `path` in place, preserving everything it does not touch
/// (comments, formatting, key order, unknown keys, and edits made after Luft loaded it).
///
/// - Missing file: writes the full `config` (nothing on disk to preserve).
/// - File unparseable since startup (`broken_at_startup`): keeps the M3.1 rule and backs it up
///   to `<path>.bak` before writing the full `config`.
/// - File valid at startup but now not TOML (e.g. half-saved hand edit): returns an error and
///   leaves the file untouched.
///
/// Returns the backup path (if one was made) and whether the file on disk still fails to load
/// as an [`AppConfig`] after the write.
pub fn patch_config_file(
    path: &Path,
    config: &AppConfig,
    broken_at_startup: bool,
    edit: impl FnOnce(&mut toml_edit::DocumentMut),
) -> Result<(Option<PathBuf>, bool)> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            save_config_to_path(path, config, false)?;
            return Ok((None, false));
        }
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read config `{}`", path.display()));
        }
    };

    let mut doc = match raw.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => doc,
        Err(_) if broken_at_startup => {
            let backup = save_config_to_path(path, config, true)?;
            return Ok((backup, false));
        }
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "config `{}` is not valid TOML; left it untouched",
                    path.display()
                )
            });
        }
    };

    edit(&mut doc);
    let patched = doc.to_string();
    write_atomically(path, &patched)?;
    Ok((None, toml::from_str::<AppConfig>(&patched).is_err()))
}

/// Set top-level `key` to `value`, keeping an existing value's surrounding whitespace and
/// trailing comment; a missing key is inserted with default formatting.
fn set_value_keeping_decor(doc: &mut toml_edit::DocumentMut, key: &str, value: &str) {
    if let Some(existing) = doc.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        let decor = existing.decor().clone();
        *existing = toml_edit::Value::from(value);
        *existing.decor_mut() = decor;
    } else {
        doc[key] = toml_edit::value(value);
    }
}

/// Write `contents` to a sibling temporary file and rename it over `path`.
fn write_atomically(path: &Path, contents: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create config directory `{}`", parent.display()))?;

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config.toml");
    let seq = CONFIG_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.luft-tmp-{}-{seq}",
        std::process::id()
    ));

    let write_result = (|| -> Result<()> {
        let mut file = File::create(&tmp_path).with_context(|| {
            format!(
                "failed to create temporary config file `{}`",
                tmp_path.display()
            )
        })?;
        file.write_all(contents.as_bytes())
            .with_context(|| format!("failed to write config `{}`", path.display()))?;
        file.flush()
            .with_context(|| format!("failed to flush config `{}`", path.display()))?;
        drop(file);

        fs::rename(&tmp_path, path)
            .with_context(|| format!("failed to replace config `{}`", path.display()))?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_result
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let seq = CONFIG_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "luft_m31_test_{}_{seq}_{label}",
            std::process::id()
        ))
    }

    #[test]
    fn kind_override_maps_to_forced_engine_kind() {
        assert_eq!(EngineKindOverride::Auto.forced_kind(), None);
        assert_eq!(
            EngineKindOverride::AlphaBeta.forced_kind(),
            Some(EngineKind::AlphaBeta)
        );
        assert_eq!(
            EngineKindOverride::Mcts.forced_kind(),
            Some(EngineKind::Mcts)
        );
        assert_eq!(
            luft_core::detect_engine_kind("Stockfish 19", EngineKindOverride::Mcts.forced_kind()),
            EngineKind::Mcts
        );
    }

    #[test]
    fn resolves_env_override_and_default_project_dir() {
        let overridden = resolve_config_path_with(
            Some(OsString::from("/custom/path/my-luft.toml")),
            Some(PathBuf::from("/home/user/.config/luft")),
        )
        .expect("env override must resolve");
        assert_eq!(overridden, PathBuf::from("/custom/path/my-luft.toml"));

        let empty_env_falls_back = resolve_config_path_with(
            Some(OsString::new()),
            Some(PathBuf::from("/home/user/.config/luft")),
        )
        .expect("empty env must fall back to project dir");
        assert_eq!(
            empty_env_falls_back,
            PathBuf::from("/home/user/.config/luft/config.toml")
        );

        assert!(resolve_config_path_with(None, None).is_err());
    }

    #[test]
    fn missing_config_returns_clean_defaults_without_creating_file() {
        let dir = unique_temp_dir("missing");
        let path = dir.join("config.toml");

        let loaded = load_config_from_path(&path);
        assert_eq!(loaded.config, AppConfig::default());
        assert_eq!(loaded.warning, None);
        assert!(!loaded.broken_file_on_disk);
        assert!(!path.exists());
    }

    #[test]
    fn full_config_with_stockfish_and_lc0_profiles_round_trips_losslessly() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("nested").join("config.toml");

        let mut sf_opts = BTreeMap::new();
        sf_opts.insert("Threads".to_string(), UciOptionValue::Int(8));
        sf_opts.insert("Hash".to_string(), UciOptionValue::Int(512));
        sf_opts.insert("UCI_ShowWDL".to_string(), UciOptionValue::Bool(true));

        let mut lc0_opts = BTreeMap::new();
        lc0_opts.insert(
            "WeightsFile".to_string(),
            UciOptionValue::String("/opt/lc0/BT4-1024x15x32h.pb.gz".to_string()),
        );
        lc0_opts.insert(
            "Backend".to_string(),
            UciOptionValue::String("cuda-auto".to_string()),
        );
        lc0_opts.insert("MinibatchSize".to_string(), UciOptionValue::Int(256));

        let config = AppConfig {
            version: CONFIG_SCHEMA_VERSION,
            active_engine: Some("lc0-bt4".to_string()),
            board: BoardConfig {
                pieces: "merida".to_string(),
                theme: "wood4".to_string(),
            },
            engines: vec![
                EngineProfile {
                    id: "stockfish".to_string(),
                    name: "Stockfish 19".to_string(),
                    path: PathBuf::from("/usr/bin/stockfish"),
                    args: vec![],
                    kind: EngineKindOverride::AlphaBeta,
                    nibbler_defaults: true,
                    node_limit: None,
                    uci_options: sf_opts,
                },
                EngineProfile {
                    id: "lc0-bt4".to_string(),
                    name: "Lc0 BT4".to_string(),
                    path: PathBuf::from("/usr/bin/lc0"),
                    args: vec!["--show-hidden".to_string()],
                    kind: EngineKindOverride::Mcts,
                    nibbler_defaults: true,
                    node_limit: Some(10_000_000),
                    uci_options: lc0_opts,
                },
            ],
        };

        let backup = save_config_to_path(&path, &config, false).expect("save must succeed");
        assert_eq!(backup, None);

        let raw = fs::read_to_string(&path).expect("saved file must be readable");
        assert!(raw.contains("Threads = 8"));
        assert!(raw.contains("UCI_ShowWDL = true"));
        assert!(raw.contains("WeightsFile = \"/opt/lc0/BT4-1024x15x32h.pb.gz\""));
        assert!(raw.contains("node_limit = 10000000"));
        assert!(raw.contains("[board]\npieces = \"merida\"\ntheme = \"wood4\""));

        let loaded = load_config_from_path(&path);
        assert_eq!(loaded.warning, None);
        assert!(!loaded.broken_file_on_disk);
        assert_eq!(loaded.config, config);

        let active = loaded
            .config
            .active_engine_profile()
            .expect("active engine must exist");
        assert_eq!(active.id, "lc0-bt4");
        assert_eq!(active.effective_node_limit(), Some(10_000_000));
        assert_eq!(active.uci_options["MinibatchSize"].to_uci_value(), "256");
        assert_eq!(
            loaded.config.engines[0].uci_options["UCI_ShowWDL"].to_uci_value(),
            "true"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_hand_edited_config_uses_safe_defaults_and_normalizes_ids() {
        let dir = unique_temp_dir("partial");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");

        let partial_toml = r#"
active_engine = "missing-id"

[[engines]]
name = "Stockfish Dev"
path = "/usr/local/bin/stockfish"
node_limit = 0

[[engines]]
id = "stockfish-dev"
path = "/usr/bin/stockfish"

[future_section]
some_setting = true
"#;
        fs::write(&path, partial_toml).expect("write partial config");

        let loaded = load_config_from_path(&path);
        assert!(!loaded.broken_file_on_disk);
        let warning = loaded
            .warning
            .as_deref()
            .expect("missing id / duplicate / bad active_engine should warn");
        assert!(warning.contains("missing `id`"), "warning: {warning}");
        assert!(
            warning.contains("duplicate engine id"),
            "warning: {warning}"
        );
        assert!(warning.contains("missing-id"), "warning: {warning}");

        assert_eq!(loaded.config.version, CONFIG_SCHEMA_VERSION);
        assert_eq!(loaded.config.board, BoardConfig::default());
        assert_eq!(loaded.config.engines.len(), 2);
        assert_eq!(loaded.config.engines[0].id, "stockfish-dev");
        assert_eq!(loaded.config.engines[1].id, "stockfish-dev-2");
        assert_eq!(loaded.config.engines[0].kind, EngineKindOverride::Auto);
        assert!(loaded.config.engines[0].nibbler_defaults);
        assert_eq!(loaded.config.engines[0].effective_node_limit(), None);
        assert_eq!(
            loaded.config.active_engine.as_deref(),
            Some("stockfish-dev")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_config_falls_back_without_modifying_file_and_backs_up_on_later_save() {
        let dir = unique_temp_dir("broken");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let broken_contents = "version = 1\n[[engines]\npath = \"/usr/bin/stockfish\"\n";
        fs::write(&path, broken_contents).expect("write broken config");

        let mut store = ConfigStore::load_from_path(path.clone());
        assert_eq!(store.config(), &AppConfig::default());
        assert!(store.broken_file_on_disk());
        let warning = store
            .startup_warning()
            .expect("broken config must emit startup warning");
        assert!(warning.contains("Invalid config"), "warning: {warning}");
        assert!(warning.contains("using defaults"), "warning: {warning}");

        // Startup must NEVER overwrite or delete the broken config file.
        assert_eq!(
            fs::read_to_string(&path).expect("broken file still exists"),
            broken_contents
        );
        assert!(!backup_path_for(&path).exists());

        // Later explicit save moves/copies broken file to `config.toml.bak` first, then writes valid TOML.
        store.config_mut().engines.push(EngineProfile {
            id: "stockfish".to_string(),
            name: "Stockfish".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        let backup = store.save().expect("save must succeed");
        let expected_bak = backup_path_for(&path);
        assert_eq!(backup, Some(expected_bak.clone()));
        assert!(!store.broken_file_on_disk());
        assert_eq!(
            fs::read_to_string(&expected_bak).expect("backup must contain broken original"),
            broken_contents
        );

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert!(!reloaded.broken_file_on_disk);
        assert_eq!(reloaded.config.engines.len(), 1);
        assert_eq!(reloaded.config.engines[0].id, "stockfish");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_patches_only_active_engine_and_keeps_external_edits_and_comments() {
        let dir = unique_temp_dir("patch");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# my Luft config\nversion = 1\nactive_engine = \"sf\" # pinned\n\n[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n\n[engines.uci_options]\nThreads = 4\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        assert_eq!(store.config().engines.len(), 1);

        // The user adds a profile (with a comment) while Luft is running.
        let added = "\n# GPU net\n[[engines]]\nid = \"lc0\"\npath = \"/opt/lc0\"\nargs = [\"--weights=/nets/bt4.pb.gz\"]\n";
        let mut edited = original.to_owned();
        edited.push_str(added);
        fs::write(&path, &edited).expect("external edit");

        let backup = store.set_active_engine("sf").expect("patch must succeed");
        assert_eq!(backup, None);
        assert_eq!(store.config().active_engine.as_deref(), Some("sf"));
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        assert_eq!(
            on_disk, edited,
            "re-selecting the same engine must be byte-identical"
        );

        store.set_active_engine("lc0").expect("patch must succeed");
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        assert_eq!(
            on_disk,
            edited.replace("active_engine = \"sf\"", "active_engine = \"lc0\""),
            "only the active_engine value may change"
        );
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.engines.len(), 2);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("lc0"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_inserts_missing_key_and_writes_full_config_when_file_is_missing() {
        let dir = unique_temp_dir("patch_insert");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# comment\n[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        store.set_active_engine("sf").expect("patch must succeed");
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        // The comment is the `[[engines]]` header's prefix, so it stays attached to it.
        assert_eq!(
            on_disk,
            format!("active_engine = \"sf\"\n{original}"),
            "on disk: {on_disk}"
        );
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("sf"));
        assert_eq!(reloaded.config.engines.len(), 1);

        let missing = dir.join("new").join("config.toml");
        let mut store = ConfigStore::load_from_path(missing.clone());
        store.config_mut().engines.push(EngineProfile {
            id: "sf".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        store
            .set_active_engine("sf")
            .expect("full write must succeed");
        let reloaded = load_config_from_path(&missing);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("sf"));
        assert_eq!(reloaded.config.engines.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_leaves_file_broken_after_startup_untouched_but_backs_up_startup_broken_file() {
        let dir = unique_temp_dir("patch_broken");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n",
        )
        .expect("write config");

        // Valid at startup, half-edited (not TOML) now: refuse and keep the user's text.
        let mut store = ConfigStore::load_from_path(path.clone());
        let half_edited = "[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stock\n";
        fs::write(&path, half_edited).expect("half edit");
        let err = store
            .set_active_engine("sf")
            .expect_err("unparseable file must not be overwritten");
        assert!(format!("{err:#}").contains("left it untouched"), "{err:#}");
        assert_eq!(fs::read_to_string(&path).expect("read"), half_edited);
        assert!(!backup_path_for(&path).exists());

        // Broken since startup: the M3.1 rule (back up to `.bak`, then write) still applies.
        let mut store = ConfigStore::load_from_path(path.clone());
        assert!(store.broken_file_on_disk());
        store.config_mut().engines.push(EngineProfile {
            id: "sf".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        let backup = store.set_active_engine("sf").expect("save must succeed");
        assert_eq!(backup, Some(backup_path_for(&path)));
        assert!(!store.broken_file_on_disk());
        assert_eq!(
            fs::read_to_string(backup_path_for(&path)).expect("read backup"),
            half_edited
        );
        assert_eq!(load_config_from_path(&path).warning, None);

        let _ = fs::remove_dir_all(&dir);
    }
}
