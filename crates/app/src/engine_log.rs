//! Bounded in-memory ring buffer and filter/export helpers for the Engine I/O debug log.
//!
//! Captures raw UCI traffic (`>>`, `<<`, `stderr`, lifecycle notes) only when the user enables
//! engine I/O logging, keeping a bounded [`MAX_ENGINE_LOG_ENTRIES`] window so sustained engine
//! output never grows memory unboundedly.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use luft_engine::{UciLogDirection, UciLogEntry};

/// Maximum number of raw UCI log lines retained in memory.
pub const MAX_ENGINE_LOG_ENTRIES: usize = 2_000;

/// Maximum number of filtered rows projected to the Slint log viewer at once.
pub const MAX_VISIBLE_LOG_ROWS: usize = 500;

/// Direction filter for the Engine I/O log viewer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EngineLogFilter {
    #[default]
    All,
    ToEngine,
    FromEngine,
    ErrorsAndSystem,
}

impl EngineLogFilter {
    /// Convert a UI tab/chip index (`0..=3`) into an [`EngineLogFilter`].
    #[must_use]
    pub const fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::All),
            1 => Some(Self::ToEngine),
            2 => Some(Self::FromEngine),
            3 => Some(Self::ErrorsAndSystem),
            _ => None,
        }
    }

    /// Stable UI tab/chip index (`0..=3`).
    #[must_use]
    pub const fn to_index(self) -> i32 {
        match self {
            Self::All => 0,
            Self::ToEngine => 1,
            Self::FromEngine => 2,
            Self::ErrorsAndSystem => 3,
        }
    }

    /// Whether an entry with `direction` matches this filter.
    #[must_use]
    pub const fn matches(self, direction: UciLogDirection) -> bool {
        match self {
            Self::All => true,
            Self::ToEngine => matches!(direction, UciLogDirection::ToEngine),
            Self::FromEngine => matches!(direction, UciLogDirection::FromEngine),
            Self::ErrorsAndSystem => {
                matches!(direction, UciLogDirection::Stderr | UciLogDirection::System)
            }
        }
    }
}

/// One stored engine I/O log line with monotonic sequence number and session-relative timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredLogEntry {
    pub seq: u64,
    pub elapsed: Duration,
    pub source: String,
    pub direction: UciLogDirection,
    pub line: String,
}

impl StoredLogEntry {
    /// Short directional badge (`>>`, `<<`, `ERR`, `SYS`).
    #[must_use]
    pub const fn direction_badge(&self) -> &'static str {
        match self.direction {
            UciLogDirection::ToEngine => ">>",
            UciLogDirection::FromEngine => "<<",
            UciLogDirection::Stderr => "ERR",
            UciLogDirection::System => "SYS",
        }
    }

    /// Numeric direction code for presentational styling in Slint:
    /// `0` = to engine, `1` = from engine, `2` = stderr, `3` = system.
    #[must_use]
    pub const fn direction_code(&self) -> i32 {
        match self.direction {
            UciLogDirection::ToEngine => 0,
            UciLogDirection::FromEngine => 1,
            UciLogDirection::Stderr => 2,
            UciLogDirection::System => 3,
        }
    }

    /// True if this line is a noisy periodic UCI `info` line (still shown when `hide_info` is off).
    #[must_use]
    pub fn is_info_line(&self) -> bool {
        if self.direction != UciLogDirection::FromEngine {
            return false;
        }
        let trimmed = self.line.trim_start();
        trimmed == "info" || trimmed.starts_with("info ")
    }

    /// Session-relative timestamp formatted as `MM:SS.mmm` (or `H:MM:SS.mmm` after one hour).
    #[must_use]
    pub fn formatted_timestamp(&self) -> String {
        format_elapsed(self.elapsed)
    }
}

/// Presentational row projected from [`EngineIoLog`] for Slint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineLogRowView {
    pub timestamp: String,
    pub source: String,
    pub badge: &'static str,
    pub direction_code: i32,
    pub text: String,
}

/// Bounded ring buffer holding captured UCI I/O traffic.
#[derive(Debug)]
pub struct EngineIoLog {
    origin: Instant,
    next_seq: u64,
    generation: u64,
    capacity: usize,
    entries: VecDeque<StoredLogEntry>,
    dropped_count: u64,
    pub filter: EngineLogFilter,
    pub hide_info: bool,
    pub auto_scroll: bool,
}

impl Default for EngineIoLog {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineIoLog {
    /// Creates an empty log buffer with [`MAX_ENGINE_LOG_ENTRIES`] capacity.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(MAX_ENGINE_LOG_ENTRIES)
    }

    /// Creates an empty log buffer capped at `capacity` entries (at least 1).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            origin: Instant::now(),
            next_seq: 1,
            generation: 0,
            capacity,
            entries: VecDeque::with_capacity(capacity.min(256)),
            dropped_count: 0,
            filter: EngineLogFilter::All,
            hide_info: false,
            auto_scroll: true,
        }
    }

    /// Number of entries currently stored in the ring buffer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True if no log entries are currently stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Capacity of this ring buffer.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of oldest entries evicted since the last [`Self::clear`].
    #[must_use]
    pub const fn dropped_count(&self) -> u64 {
        self.dropped_count
    }

    /// Append one raw UCI log entry tagged with `source` (engine display name).
    pub fn push(&mut self, source: &str, entry: UciLogEntry) {
        self.push_at(source, entry, self.origin.elapsed());
    }

    /// Append one raw UCI log entry with an explicit elapsed timestamp (for deterministic tests).
    pub fn push_at(&mut self, source: &str, entry: UciLogEntry, elapsed: Duration) {
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
            self.dropped_count += 1;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push_back(StoredLogEntry {
            seq,
            elapsed,
            source: source.to_owned(),
            direction: entry.direction,
            line: entry.line,
        });
    }

    /// Append a batch of entries from `source`. Returns `true` if any entry was added.
    pub fn extend(&mut self, source: &str, entries: impl IntoIterator<Item = UciLogEntry>) -> bool {
        let mut added = false;
        for entry in entries {
            self.push(source, entry);
            added = true;
        }
        added
    }

    /// Monotonic sequence number of the newest entry pushed so far (`0` when never pushed).
    #[must_use]
    pub const fn latest_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    /// Monotonic counter incremented on [`Self::clear`] so views know when to rebuild from scratch.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Clear all stored entries and reset the eviction counter.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.dropped_count = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Whether `entry` passes the active [`Self::filter`] and [`Self::hide_info`] settings.
    #[must_use]
    pub fn matches_active_filter(&self, entry: &StoredLogEntry) -> bool {
        self.filter.matches(entry.direction) && !(self.hide_info && entry.is_info_line())
    }

    /// Iterate entries matching the active [`Self::filter`] and [`Self::hide_info`] settings.
    pub fn filtered_entries(&self) -> impl Iterator<Item = &StoredLogEntry> {
        self.entries
            .iter()
            .filter(|entry| self.matches_active_filter(entry))
    }

    /// Project the newest matching rows (capped at `max_rows`) for display in Slint.
    #[must_use]
    pub fn project_rows(&self, max_rows: usize) -> Vec<EngineLogRowView> {
        if max_rows == 0 {
            return Vec::new();
        }
        let mut rows: Vec<EngineLogRowView> = self
            .entries
            .iter()
            .rev()
            .filter(|entry| self.matches_active_filter(entry))
            .take(max_rows)
            .map(Self::row_view)
            .collect();
        rows.reverse();
        rows
    }

    /// Project only matching entries with `seq > after_seq` (capped at the newest `max_rows`).
    ///
    /// Returns an empty `Vec` when no matching entries arrived after `after_seq` (for example,
    /// when `hide_info` is active and only `info` lines were appended).
    #[must_use]
    pub fn project_rows_after(&self, after_seq: u64, max_rows: usize) -> Vec<EngineLogRowView> {
        if max_rows == 0 {
            return Vec::new();
        }
        let mut rows: Vec<EngineLogRowView> = self
            .entries
            .iter()
            .rev()
            .take_while(|entry| entry.seq > after_seq)
            .filter(|entry| self.matches_active_filter(entry))
            .take(max_rows)
            .map(Self::row_view)
            .collect();
        rows.reverse();
        rows
    }

    fn row_view(entry: &StoredLogEntry) -> EngineLogRowView {
        EngineLogRowView {
            timestamp: entry.formatted_timestamp(),
            source: entry.source.clone(),
            badge: entry.direction_badge(),
            direction_code: entry.direction_code(),
            text: entry.line.clone(),
        }
    }

    /// Concise summary line for the viewer header/footer.
    #[must_use]
    pub fn summary_text(&self, visible_count: usize) -> String {
        let total = self.entries.len();
        let matched = self.filtered_entries().count();
        let mut out = if matched == total {
            format!("{total} lines")
        } else {
            format!("{matched} of {total} lines")
        };
        if visible_count < matched {
            let _ = write!(out, " (showing latest {visible_count})");
        }
        if self.dropped_count > 0 {
            let _ = write!(out, " · {} older trimmed", self.dropped_count);
        }
        out
    }

    /// Export all currently filtered entries as plain text for copying to the clipboard.
    #[must_use]
    pub fn export_filtered_text(&self) -> String {
        let mut out = String::new();
        for entry in self.filtered_entries() {
            let ts = entry.formatted_timestamp();
            let badge = entry.direction_badge();
            if entry.source.is_empty() {
                let _ = writeln!(out, "[{ts}] {badge} {}", entry.line);
            } else {
                let _ = writeln!(out, "[{ts}] [{}] {badge} {}", entry.source, entry.line);
            }
        }
        out
    }
}

/// Format an elapsed duration as `MM:SS.mmm` (or `H:MM:SS.mmm` for >= 1 hour).
#[must_use]
pub fn format_elapsed(elapsed: Duration) -> String {
    let total_ms = elapsed.as_millis();
    let ms = total_ms % 1_000;
    let total_secs = total_ms / 1_000;
    let secs = total_secs % 60;
    let total_mins = total_secs / 60;
    let mins = total_mins % 60;
    let hours = total_mins / 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{ms:03}")
    } else {
        format!("{mins:02}:{secs:02}.{ms:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(direction: UciLogDirection, line: &str) -> UciLogEntry {
        UciLogEntry {
            direction,
            line: line.to_owned(),
        }
    }

    #[test]
    fn ring_buffer_evicts_oldest_entries_and_tracks_dropped_count() {
        let mut log = EngineIoLog::with_capacity(3);
        log.push_at(
            "Stockfish",
            entry(UciLogDirection::ToEngine, "uci"),
            Duration::from_millis(5),
        );
        log.push_at(
            "Stockfish",
            entry(UciLogDirection::FromEngine, "id name Stockfish"),
            Duration::from_millis(12),
        );
        log.push_at(
            "Stockfish",
            entry(UciLogDirection::FromEngine, "uciok"),
            Duration::from_millis(20),
        );
        log.push_at(
            "Stockfish",
            entry(UciLogDirection::ToEngine, "isready"),
            Duration::from_millis(25),
        );

        assert_eq!(log.len(), 3);
        assert_eq!(log.dropped_count(), 1);
        let rows = log.project_rows(10);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].text, "id name Stockfish");
        assert_eq!(rows[2].text, "isready");
        assert!(log.summary_text(rows.len()).contains("1 older trimmed"));

        log.clear();
        assert!(log.is_empty());
        assert_eq!(log.dropped_count(), 0);
    }

    #[test]
    fn filters_by_direction_and_hides_info_lines_without_losing_bestmove_or_stderr() {
        let mut log = EngineIoLog::new();
        log.push_at(
            "SF",
            entry(UciLogDirection::System, "spawning /usr/bin/stockfish"),
            Duration::from_millis(0),
        );
        log.push_at(
            "SF",
            entry(UciLogDirection::ToEngine, "go infinite"),
            Duration::from_millis(100),
        );
        log.push_at(
            "SF",
            entry(
                UciLogDirection::FromEngine,
                "info depth 10 score cp 24 pv e2e4",
            ),
            Duration::from_millis(250),
        );
        log.push_at(
            "SF",
            entry(UciLogDirection::FromEngine, "bestmove e2e4"),
            Duration::from_millis(300),
        );
        log.push_at(
            "SF",
            entry(UciLogDirection::Stderr, "warning: low memory"),
            Duration::from_millis(400),
        );

        assert_eq!(log.project_rows(50).len(), 5);

        log.hide_info = true;
        let texts: Vec<String> = log.project_rows(50).into_iter().map(|r| r.text).collect();
        assert_eq!(
            texts,
            [
                "spawning /usr/bin/stockfish",
                "go infinite",
                "bestmove e2e4",
                "warning: low memory"
            ]
        );

        log.filter = EngineLogFilter::ErrorsAndSystem;
        let errs: Vec<&str> = log.project_rows(50).into_iter().map(|r| r.badge).collect();
        assert_eq!(errs, ["SYS", "ERR"]);

        log.filter = EngineLogFilter::ToEngine;
        let exported = log.export_filtered_text();
        assert_eq!(exported, "[00:00.100] [SF] >> go infinite\n");
    }

    #[test]
    fn incremental_projection_filters_by_cursor_and_clear_bumps_generation() {
        let mut log = EngineIoLog::new();
        assert_eq!(log.latest_seq(), 0);
        let gen0 = log.generation();

        log.push_at(
            "SF",
            entry(UciLogDirection::ToEngine, "go infinite"),
            Duration::from_millis(10),
        );
        let seq1 = log.latest_seq();
        assert_eq!(seq1, 1);

        log.hide_info = true;
        log.push_at(
            "SF",
            entry(UciLogDirection::FromEngine, "info depth 1 score cp 10"),
            Duration::from_millis(20),
        );
        // Only a hidden info line arrived -> incremental delta is empty.
        assert!(log.project_rows_after(seq1, 100).is_empty());

        log.push_at(
            "SF",
            entry(UciLogDirection::FromEngine, "bestmove e2e4"),
            Duration::from_millis(30),
        );
        let delta = log.project_rows_after(seq1, 100);
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].text, "bestmove e2e4");

        log.clear();
        assert_ne!(log.generation(), gen0);
        assert!(log.project_rows_after(0, 100).is_empty());
    }

    #[test]
    fn formats_timestamps_below_and_above_one_hour() {
        assert_eq!(format_elapsed(Duration::from_millis(42)), "00:00.042");
        assert_eq!(format_elapsed(Duration::from_millis(65_321)), "01:05.321");
        assert_eq!(
            format_elapsed(Duration::from_millis(3_661_007)),
            "1:01:01.007"
        );
    }
}
