//! Finding installed engines and suggesting settings for them.
//!
//! The search only looks at file names; it never launches anything. It runs on a worker thread
//! ([`EngineFinder`]) because folders on `PATH` may be slow or on a network drive.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::config::{EngineProfile, UciOptionValue};

/// Smallest and largest `Hash` size (MB) Luft suggests on its own.
const SUGGESTED_HASH_MB: std::ops::RangeInclusive<u64> = 16..=1024;

/// `Hash` size (MB) suggested when the amount of memory is unknown.
const FALLBACK_HASH_MB: i64 = 128;

/// Engine families Luft recognises by file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KnownEngine {
    Stockfish,
    Lc0,
}

impl KnownEngine {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stockfish => "Stockfish",
            Self::Lc0 => "Lc0",
        }
    }

    /// Recognises names such as `stockfish`, `stockfish-ubuntu-x86-64-avx2`, and `lc0`
    /// (on Windows with `.exe`).
    fn from_file_name(name: &OsStr) -> Option<Self> {
        let name = name.to_str()?.to_ascii_lowercase();
        let stem = if cfg!(windows) {
            name.strip_suffix(".exe")?
        } else {
            name.as_str()
        };
        if stem == "lc0" {
            return Some(Self::Lc0);
        }
        let rest = stem.strip_prefix("stockfish")?;
        (rest.is_empty() || rest.starts_with(['-', '_'])).then_some(Self::Stockfish)
    }
}

/// An engine executable that is installed but not necessarily configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundEngine {
    pub engine: KnownEngine,
    pub path: PathBuf,
}

impl FoundEngine {
    /// Profile to add for this engine. Its empty `id` is filled in when it is saved.
    /// Lc0 keeps its own defaults.
    #[must_use]
    pub fn profile(&self, suggested: SuggestedSettings) -> EngineProfile {
        EngineProfile {
            name: self.engine.name().to_owned(),
            path: self.path.clone(),
            uci_options: match self.engine {
                KnownEngine::Stockfish => suggested.uci_options(),
                KnownEngine::Lc0 => BTreeMap::new(),
            },
            ..EngineProfile::default()
        }
    }
}

/// `Threads` and `Hash` values that suit this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestedSettings {
    pub threads: i64,
    pub hash_mb: i64,
}

impl SuggestedSettings {
    /// Half of the logical CPUs, and 1/16 of the memory as a power of two within
    /// `SUGGESTED_HASH_MB`, so the desktop stays responsive during continuous analysis.
    #[must_use]
    pub fn for_machine(logical_cpus: usize, memory_bytes: Option<u64>) -> Self {
        let threads = i64::try_from(logical_cpus / 2).unwrap_or(1).max(1);
        let hash_mb = memory_bytes.map_or(FALLBACK_HASH_MB, |bytes| {
            let share = (bytes / (1024 * 1024) / 16)
                .clamp(*SUGGESTED_HASH_MB.start(), *SUGGESTED_HASH_MB.end());
            // `share` is at least 16, so it has a highest bit.
            i64::try_from(1_u64 << share.ilog2()).unwrap_or(FALLBACK_HASH_MB)
        });
        Self { threads, hash_mb }
    }

    fn detect() -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self::for_machine(cpus, total_memory_bytes())
    }

    #[must_use]
    pub fn uci_options(self) -> BTreeMap<String, UciOptionValue> {
        BTreeMap::from([
            ("Threads".to_owned(), UciOptionValue::Int(self.threads)),
            ("Hash".to_owned(), UciOptionValue::Int(self.hash_mb)),
        ])
    }

    /// For example `8 threads and 1024 MB hash`.
    #[must_use]
    pub fn describe(self) -> String {
        let unit = if self.threads == 1 {
            "thread"
        } else {
            "threads"
        };
        format!("{} {unit} and {} MB hash", self.threads, self.hash_mb)
    }
}

#[cfg(target_os = "linux")]
fn total_memory_bytes() -> Option<u64> {
    parse_meminfo_total(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(target_os = "macos")]
fn total_memory_bytes() -> Option<u64> {
    let output = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg(windows)]
fn total_memory_bytes() -> Option<u64> {
    /// `MEMORYSTATUSEX` from `sysinfoapi.h`.
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
    }

    let mut status = MemoryStatusEx {
        length: u32::try_from(size_of::<MemoryStatusEx>()).ok()?,
        ..MemoryStatusEx::default()
    };
    // SAFETY: `status` is a live, writable `MEMORYSTATUSEX` whose length field is set, as the
    // function requires; it writes only within that struct.
    let ok = unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0;
    ok.then_some(status.total_phys)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn total_memory_bytes() -> Option<u64> {
    None
}

/// Reads `MemTotal` from the contents of `/proc/meminfo`.
#[cfg(any(target_os = "linux", test))]
fn parse_meminfo_total(meminfo: &str) -> Option<u64> {
    let value = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = value.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// Folders to search: everything on `PATH`, then usual install folders, which a desktop session
/// may not have on its `PATH`.
fn search_dirs(path_var: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path_var
        .map(|paths| std::env::split_paths(paths).collect())
        .unwrap_or_default();
    // A relative entry depends on where Luft was started, so it is not a real install folder.
    dirs.retain(|dir| dir.is_absolute());
    dirs.extend(install_dirs(home));
    dirs
}

#[cfg(not(any(target_os = "macos", windows)))]
fn install_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        "/usr/local/bin",
        "/usr/bin",
        "/usr/local/games",
        "/usr/games",
        "/snap/bin",
        "/home/linuxbrew/.linuxbrew/bin",
        "/opt/stockfish",
        "/opt/lc0",
    ]
    .map(PathBuf::from)
    .to_vec();
    if let Some(home) = home {
        dirs.extend([".local/bin", "bin", "stockfish", "lc0"].map(|dir| home.join(dir)));
    }
    dirs
}

#[cfg(target_os = "macos")]
fn install_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"]
        .map(PathBuf::from)
        .to_vec();
    if let Some(home) = home {
        dirs.extend([".local/bin", "bin", "stockfish", "lc0"].map(|dir| home.join(dir)));
    }
    dirs
}

#[cfg(windows)]
fn install_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let env_dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut dirs = Vec::new();
    let local_programs = env_dir("LOCALAPPDATA").map(|dir| dir.join("Programs"));
    // `C:` alone would mean the current folder on that drive.
    let system_root = std::env::var_os("SystemDrive").map(|mut drive| {
        drive.push("\\");
        PathBuf::from(drive)
    });
    let roots = [
        env_dir("ProgramFiles"),
        local_programs,
        system_root,
        home.map(Path::to_path_buf),
    ];
    for root in roots.into_iter().flatten() {
        // The official archive holds a `stockfish` folder, so it is often nested.
        dirs.extend(["stockfish", "stockfish\\stockfish", "lc0"].map(|dir| root.join(dir)));
    }
    if let Some(dir) = env_dir("LOCALAPPDATA") {
        dirs.push(dir.join("Microsoft\\WinGet\\Links"));
    }
    if let Some(dir) = env_dir("ProgramData") {
        dirs.push(dir.join("chocolatey\\bin"));
    }
    if let Some(home) = home {
        dirs.push(home.join("scoop\\shims"));
    }
    dirs
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Engines in `dirs`, Stockfish first, otherwise in folder order. An executable reachable under
/// several paths is listed once, under the first.
fn find_engines_in(dirs: &[PathBuf]) -> Vec<FoundEngine> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut in_dir: Vec<FoundEngine> = entries
            .flatten()
            .filter_map(|entry| {
                let engine = KnownEngine::from_file_name(&entry.file_name())?;
                let path = entry.path();
                is_executable_file(&path).then_some(FoundEngine { engine, path })
            })
            .collect();
        in_dir.sort_by(|a, b| a.path.cmp(&b.path));
        for item in in_dir {
            // Launchers such as Snap link every program to one binary, hence the engine in the key.
            let target = item.path.canonicalize().unwrap_or(item.path.clone());
            if seen.insert((item.engine, target)) {
                found.push(item);
            }
        }
    }
    found.sort_by_key(|item| item.engine);
    found
}

/// Result of one background search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSearchResult {
    pub suggested: SuggestedSettings,
    /// `None` if only the suggested settings were asked for.
    pub engines: Option<Vec<FoundEngine>>,
}

/// Looks for engines and machine resources on a short-lived background thread.
pub struct EngineFinder {
    tx: Sender<EngineSearchResult>,
    rx: Receiver<EngineSearchResult>,
}

impl Default for EngineFinder {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineFinder {
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }

    /// Starts a search. Without `find_engines`, only the suggested settings are worked out.
    /// Returns `false` if no thread could be started.
    pub fn start(&self, find_engines: bool) -> bool {
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("luft-engine-finder".into())
            .spawn(move || {
                let engines = find_engines.then(|| {
                    let home = directories::BaseDirs::new();
                    find_engines_in(&search_dirs(
                        std::env::var_os("PATH").as_deref(),
                        home.as_ref().map(directories::BaseDirs::home_dir),
                    ))
                });
                let _ = tx.send(EngineSearchResult {
                    suggested: SuggestedSettings::detect(),
                    engines,
                });
            })
            .inspect_err(|err| eprintln!("luft: failed to start the engine search: {err}"))
            .is_ok()
    }

    /// Results that have arrived, without blocking.
    pub fn drain(&self) -> Vec<EngineSearchResult> {
        self.rx.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn suggestion(cpus: usize, memory: Option<u64>) -> (i64, i64) {
        let s = SuggestedSettings::for_machine(cpus, memory);
        (s.threads, s.hash_mb)
    }

    #[test]
    fn suggested_settings_are_balanced_and_bounded() {
        assert_eq!(suggestion(16, Some(64 * GIB)), (8, 1024));
        // The kernel reports a little less than the installed memory.
        assert_eq!(suggestion(8, Some(16 * GIB - GIB / 3)), (4, 512));
        assert_eq!(suggestion(3, Some(4 * GIB)), (1, 256));
        assert_eq!(suggestion(1, Some(GIB / 8)), (1, 16));
        assert_eq!(suggestion(0, Some(0)), (1, 16));
        assert_eq!(suggestion(256, Some(u64::MAX)), (128, 1024));
        assert_eq!(suggestion(4, None), (2, 128));

        let one = SuggestedSettings::for_machine(2, None);
        assert_eq!(one.describe(), "1 thread and 128 MB hash");
        let many = SuggestedSettings::for_machine(16, Some(64 * GIB));
        assert_eq!(many.describe(), "8 threads and 1024 MB hash");
    }

    #[test]
    fn meminfo_total_is_parsed() {
        let text = "MemTotal:       65330200 kB\nMemFree:         4534000 kB\n";
        assert_eq!(parse_meminfo_total(text), Some(65_330_200 * 1024));
        assert_eq!(parse_meminfo_total("MemFree: 1 kB\n"), None);
        assert_eq!(parse_meminfo_total("MemTotal: lots\n"), None);
    }

    #[test]
    fn known_engines_are_recognised_by_file_name() {
        let exe = if cfg!(windows) { ".exe" } else { "" };
        let check = |name: &str| KnownEngine::from_file_name(OsStr::new(&format!("{name}{exe}")));
        assert_eq!(check("stockfish"), Some(KnownEngine::Stockfish));
        assert_eq!(check("Stockfish"), Some(KnownEngine::Stockfish));
        assert_eq!(check("stockfish_17"), Some(KnownEngine::Stockfish));
        assert_eq!(
            check("stockfish-ubuntu-x86-64-avx2"),
            Some(KnownEngine::Stockfish)
        );
        assert_eq!(check("lc0"), Some(KnownEngine::Lc0));
        assert_eq!(check("lc0-training-client"), None);
        assert_eq!(check("stockfishy"), None);
        assert_eq!(check("berserk"), None);
    }

    #[test]
    fn found_engine_profiles_set_options_only_for_stockfish() {
        let suggested = SuggestedSettings {
            threads: 8,
            hash_mb: 1024,
        };
        let profile = |engine| {
            FoundEngine {
                engine,
                path: "/opt/engine".into(),
            }
            .profile(suggested)
        };
        let stockfish = profile(KnownEngine::Stockfish);
        assert_eq!(stockfish.name, "Stockfish");
        assert_eq!(stockfish.path, Path::new("/opt/engine"));
        assert_eq!(stockfish.uci_options, suggested.uci_options());
        assert!(profile(KnownEngine::Lc0).uci_options.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn search_lists_each_executable_once_and_skips_everything_else() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = std::env::temp_dir().join(format!("luft_engine_setup_{}", std::process::id()));
        let (a, b, c) = (root.join("a"), root.join("b"), root.join("c"));
        for dir in [&a, &b, &c] {
            std::fs::create_dir_all(dir).expect("create dir");
        }
        let file = |path: &Path, mode: u32| {
            std::fs::write(path, "").expect("write");
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        };
        file(&a.join("lc0"), 0o755);
        file(&a.join("stockfish"), 0o644);
        file(&a.join("gnuchess"), 0o755);
        std::fs::create_dir(b.join("stockfish")).expect("create dir");
        file(&b.join("stockfish-17"), 0o755);
        symlink(b.join("stockfish-17"), c.join("stockfish")).expect("symlink");
        // One launcher behind two engine names stays two engines.
        symlink(a.join("lc0"), c.join("stockfish-snap")).expect("symlink");

        let dirs = [
            a.clone(),
            root.join("missing"),
            b.clone(),
            c.clone(),
            a.clone(),
        ];
        let found: Vec<(KnownEngine, PathBuf)> = find_engines_in(&dirs)
            .into_iter()
            .map(|item| (item.engine, item.path))
            .collect();
        assert_eq!(
            found,
            [
                (KnownEngine::Stockfish, b.join("stockfish-17")),
                (KnownEngine::Stockfish, c.join("stockfish-snap")),
                (KnownEngine::Lc0, a.join("lc0")),
            ]
        );
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[cfg(unix)]
    #[test]
    fn search_covers_path_before_install_folders_and_ignores_relative_entries() {
        let dirs = search_dirs(
            Some(OsStr::new("/custom/bin:.::tools:/other")),
            Some(Path::new("/home/me")),
        );
        assert_eq!(dirs[..2], [PathBuf::from("/custom/bin"), "/other".into()]);
        assert!(dirs.contains(&PathBuf::from("/home/me/.local/bin")));
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
        assert!(dirs.iter().all(|dir| dir.is_absolute()));
        assert!(!search_dirs(None, None).is_empty());
    }
}
