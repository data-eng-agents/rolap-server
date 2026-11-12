//! The server's own application log: where it lives, which files it owns, and
//! how a line is parsed for the manager.
//!
//! This exists because the manager must show **the server's** log, not only its
//! own (`plans/REMOTE-SERVER-SPEC.md` §4). It reads over the authenticated
//! control plane; nothing here trusts a client-supplied path, and a name only
//! reaches the filesystem after [`parse_own_log_name`] has matched it against
//! the exact shape this binary writes.
//!
//! The directory and the file naming rules are shared with `rolap-logging`
//! (which writes `{prefix}.{date}` and rolls to `{prefix}.{date}.{n}` when a day
//! reaches its size cap), so a size-rotated day is fully readable.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Map, Value};

/// The prefix this binary logs under: `rolap-server.log.<date>[.<n>]`.
///
/// Distinct from the desktop's `app.log` on purpose — a server line must never
/// be mistakable for a UI line, and the two processes usually run as different
/// users on different machines.
pub const SERVER_LOG_PREFIX: &str = "rolap-server.log";

/// Per-file cap for a single day, matching what `main` passes to
/// `rolap_logging::init`. Kept here so the log view can explain the size.
pub const SERVER_LOG_MAX_BYTES: u64 = 100 * 1024 * 1024;

/// How much of one file a single request may read, from its newest end.
///
/// A day can reach the size cap, and building a page must not take a minute.
/// The tail is what a reader wants; when the file is larger than this the
/// response says `truncated: true` rather than pretending the scan saw the
/// whole file.
pub const SCAN_BUDGET_BYTES: u64 = 32 * 1024 * 1024;

/// Page size when the client does not ask. Larger than the query log's 50:
/// application lines are short and an operator scrolls them.
pub const APP_DEFAULT_PAGE_SIZE: usize = 200;
/// Ceiling for `?page_size=`; a log reader is not a bulk export.
pub const APP_MAX_PAGE_SIZE: usize = 500;
/// Offset ceiling, so `page * page_size` cannot overflow or walk forever.
pub const APP_MAX_PAGE: usize = 10_000;

/// Level spellings accepted by `?level=`, including the synthetic [`RAW_LEVEL`].
pub const LEVEL_NAMES: [&str; 6] = ["TRACE", "DEBUG", "INFO", "WARN", "ERROR", RAW_LEVEL];

/// Level reported for a line that is not valid JSON (a panic message, a partial
/// write at roll time). Such a line is shown, never dropped.
pub const RAW_LEVEL: &str = "RAW";

/// Where the server writes its log.
///
/// Deliberately *not* `%TEMP%`: a Windows service running as `LocalSystem` has
/// `%TEMP%` = `C:\Windows\Temp`, which an administrator never looks in and
/// cleanup may empty. A service writes beside its data instead. `ROLAP_LOG_DIR`
/// wins, then the platform data directory, and `%TEMP%` remains the last resort
/// so an unprivileged developer run still logs somewhere rather than nowhere.
pub fn server_log_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ROLAP_LOG_DIR") {
        let path = PathBuf::from(dir);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Some(program_data) = std::env::var_os("ProgramData") {
        candidates.push(PathBuf::from(program_data).join("rolap").join("logs"));
    }
    #[cfg(not(windows))]
    candidates.push(PathBuf::from("/var/log/rolap"));

    for candidate in candidates {
        // Unwritable for this account (a normal user on Windows, a non-root run
        // on Linux) - try the next, and never fail startup over logging.
        if std::fs::create_dir_all(&candidate).is_ok() {
            return candidate;
        }
    }
    std::env::temp_dir()
}

/// Parse `{prefix}.{YYYY-MM-DD}` or `{prefix}.{YYYY-MM-DD}.{n}` **exactly**.
///
/// This is the whole path-safety story (`REMOTE-SERVER-SPEC` §4.3): a name that
/// does not match is never joined to a directory, so `../../etc/passwd`,
/// `C:\Windows\win.ini`, a URL-encoded separator or another binary's
/// `app.log.2026-11-10` cannot reach the filesystem at all — the caller answers
/// `400` before any I/O.
///
/// The date is fixed-width on purpose: `%Y-%m-%d` parsing alone would accept
/// `2026-1-1`, which this binary never writes, and accepting names we do not
/// produce widens the surface for no benefit.
pub fn parse_own_log_name(name: &str, prefix: &str) -> Option<(NaiveDate, u32)> {
    let rest = name.strip_prefix(prefix)?.strip_prefix('.')?;
    let (date_part, roll_part) = match rest.split_once('.') {
        Some((date, roll)) => (date, Some(roll)),
        None => (rest, None),
    };
    if date_part.len() != 10 {
        return None;
    }
    let date = NaiveDate::parse_from_str(date_part, "%Y-%m-%d").ok()?;

    let roll = match roll_part {
        None => 0,
        Some(raw) => {
            // Digits only, no leading zero: `{prefix}.{date}.01` is not a name
            // the size rotator produces.
            if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if raw.len() > 1 && raw.starts_with('0') {
                return None;
            }
            raw.parse::<u32>().ok()?
        }
    };
    Some((date, roll))
}

/// One log file this server owns, as listed by `GET /logs/app/files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnLogFile {
    pub name: String,
    pub date: NaiveDate,
    /// Size-rotation index within `date`; `0` is the base file, higher is newer.
    pub roll: u32,
    pub size: u64,
    pub modified: DateTime<Utc>,
}

/// Files in `dir` that this binary wrote, **newest first**.
///
/// Newest-first is by date and then by rotation index, because `.1` on a day is
/// written after the base file. Unreadable entries are skipped rather than
/// failing the whole listing: one racing rotation must not empty the page.
pub fn list_own_log_files(dir: &Path, prefix: &str) -> Vec<OwnLogFile> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        // No directory yet means no lines yet. That is an empty list, not an
        // error the manager has to special-case.
        return Vec::new();
    };
    let mut files: Vec<OwnLogFile> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let (date, roll) = parse_own_log_name(&name, prefix)?;
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0))
                .unwrap_or_else(Utc::now);
            Some(OwnLogFile {
                name,
                date,
                roll,
                size: meta.len(),
                modified,
            })
        })
        .collect();
    files.sort_by(|a, b| b.date.cmp(&a.date).then(b.roll.cmp(&a.roll)));
    files
}

/// One log line, in the shape the manager's table renders.
#[derive(Debug, Clone)]
pub struct LogLine {
    /// RFC 3339 timestamp from the JSON line; `None` for a [`RAW_LEVEL`] line.
    pub ts: Option<String>,
    pub level: String,
    pub target: Option<String>,
    pub message: String,
    /// The event's remaining structured fields (`fields` minus `message`).
    pub fields: Map<String, Value>,
    /// The original line, so the UI can show and copy exactly what was written.
    pub raw: String,
}

/// Parse one line of `tracing` JSON output.
///
/// A line that is not a JSON object — a panic hook's text, a partial write at
/// roll time, anything a future version appends — becomes a [`RAW_LEVEL`] line
/// with the text in `message`. Dropping it would hide the most interesting lines
/// in the file.
pub fn parse_line(raw: &str) -> LogLine {
    let fallback = |text: &str| LogLine {
        ts: None,
        level: RAW_LEVEL.to_string(),
        target: None,
        message: text.to_string(),
        fields: Map::new(),
        raw: text.to_string(),
    };

    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(raw) else {
        return fallback(raw);
    };

    let ts = obj
        .remove("timestamp")
        .and_then(|v| v.as_str().map(str::to_string));
    let level = obj
        .remove("level")
        .and_then(|v| v.as_str().map(str::to_uppercase))
        .unwrap_or_else(|| RAW_LEVEL.to_string());
    let target = obj
        .remove("target")
        .and_then(|v| v.as_str().map(str::to_string));
    let mut fields = match obj.remove("fields") {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let message = fields
        .remove("message")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();

    LogLine {
        ts,
        level,
        target,
        message,
        fields,
        raw: raw.to_string(),
    }
}

/// What the client asked to see in one file.
#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    /// Accepted levels, uppercase, each one of [`LEVEL_NAMES`]; `None` = any.
    ///
    /// A set rather than one value because the manager's default view is
    /// "errors and warnings" (`SPEC §5.4`: filtering happens server-side, and
    /// two round trips merged in the client would page wrongly).
    pub levels: Option<Vec<String>>,
    /// Case-insensitive substring of the raw line.
    pub search: Option<String>,
    /// Keep lines at or after this instant. Lines without a timestamp are kept:
    /// a raw line's age is unknown, and hiding it would be a guess.
    pub since: Option<DateTime<Utc>>,
}

impl LogFilter {
    fn matches(&self, line: &LogLine) -> bool {
        if let Some(levels) = &self.levels {
            if !levels
                .iter()
                .any(|level| line.level.eq_ignore_ascii_case(level))
            {
                return false;
            }
        }
        if let Some(search) = &self.search {
            if !line.raw.to_lowercase().contains(&search.to_lowercase()) {
                return false;
            }
        }
        if let Some(since) = self.since {
            if !within_since(line, since) {
                return false;
            }
        }
        true
    }
}

/// Is `line` at or after `since`?
///
/// A line with no timestamp — a [`RAW_LEVEL`] line, or one whose stamp does not
/// parse — is kept: its age is unknown, and hiding the panic message because it
/// cannot be dated would hide exactly the line worth reading.
fn within_since(line: &LogLine, since: DateTime<Utc>) -> bool {
    match &line.ts {
        Some(ts) => match DateTime::parse_from_rfc3339(ts) {
            Ok(when) => when.with_timezone(&Utc) >= since,
            Err(_) => true,
        },
        None => true,
    }
}

/// One page of the newest lines that match, plus what the scan actually saw.
#[derive(Debug, Default)]
pub struct LogPage {
    pub items: Vec<LogLine>,
    /// Matching lines within the scanned window, before paging.
    pub total: usize,
    /// True when the window did not start at the beginning of the file.
    pub truncated: bool,
}

/// Read the tail of `file` at most `budget` bytes long.
///
/// Returns `(text, truncated)`. A window that starts mid-file drops its first,
/// partial line so a mangled JSON prefix never becomes a line.
fn read_tail(path: &Path, budget: u64) -> std::io::Result<(String, bool)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(budget);
    let truncated = start > 0;

    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    file.take(budget).read_to_end(&mut buf)?;

    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        // The first newline ends the line that began before our window.
        match text.find('\n') {
            Some(pos) => {
                text.drain(..=pos);
            }
            None => text.clear(),
        }
    }
    Ok((text, truncated))
}

/// Build one page of `path`'s log, newest first.
///
/// Ordering is the file's own order reversed: `tracing-appender` only appends,
/// so file position is write time, and a line's position is stable for a given
/// snapshot of the file. A file still being written shifts by the number of
/// lines appended in between — the honest alternative to re-sorting a growing
/// file differently on every page.
pub fn read_app_log(
    path: &Path,
    filter: &LogFilter,
    page: usize,
    page_size: usize,
    budget: u64,
) -> std::io::Result<LogPage> {
    let (text, truncated) = read_tail(path, budget)?;
    let mut items: Vec<LogLine> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(parse_line)
        .filter(|line| filter.matches(line))
        .collect();
    items.reverse();

    let total = items.len();
    let items = items
        .into_iter()
        .skip(page.saturating_mul(page_size))
        .take(page_size)
        .collect();
    Ok(LogPage {
        items,
        total,
        truncated,
    })
}

/// Why `?file=` could not be resolved, so the handler can pick the status code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// The name is not one of ours: `400`, and no filesystem access happened.
    InvalidName(String),
    /// No log files exist yet on this server: `404`.
    NoFiles(String),
}

impl ResolveError {
    pub fn message(&self) -> &str {
        match self {
            ResolveError::InvalidName(m) | ResolveError::NoFiles(m) => m,
        }
    }
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// Resolve `?file=` to a path inside `dir`, or explain why not.
///
/// A missing/blank `file` means "the newest file this server owns", which is
/// what a curl user wants and what the manager shows before it has listed
/// anything.
pub fn resolve_log_file(
    dir: &Path,
    prefix: &str,
    requested: Option<&str>,
) -> Result<(PathBuf, String), ResolveError> {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        let newest = list_own_log_files(dir, prefix).into_iter().next();
        let Some(newest) = newest else {
            return Err(ResolveError::NoFiles(format!(
                "no log files yet: nothing matching {prefix}.{{YYYY-MM-DD}} in {}",
                dir.display()
            )));
        };
        let path = dir.join(&newest.name);
        return Ok((path, newest.name));
    };

    if parse_own_log_name(raw, prefix).is_none() {
        return Err(ResolveError::InvalidName(format!(
            "file must be a log file this server owns, named \
             {prefix}.{{YYYY-MM-DD}} or {prefix}.{{YYYY-MM-DD}}.{{n}} (got '{raw}')"
        )));
    }

    let path = dir.join(raw);
    // Defence in depth: the parse above cannot produce a separator or `..`, but
    // the join is also verified to stay inside `dir`.
    if path.parent() != Some(dir) {
        return Err(ResolveError::InvalidName(format!(
            "file must name a file directly inside {}",
            dir.display()
        )));
    }
    Ok((path, raw.to_string()))
}

/// Parse `?level=` against [`LEVEL_NAMES`].
///
/// One name or a comma-separated set (`level=ERROR,WARN`), uppercased and
/// deduplicated. The manager asks for "errors and warnings" as a single
/// request so paging and `total` describe one consistent filter; merging two
/// responses client-side would double-count and page wrongly.
pub fn levels_from(params: &HashMap<String, String>) -> Result<Option<Vec<String>>, String> {
    let Some(raw) = params
        .get("level")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };

    let mut levels: Vec<String> = Vec::new();
    for token in raw.split(',') {
        let token = token.trim();
        if token.is_empty() {
            return Err(format!(
                "empty level in '{raw}'; expected one of {} (comma-separated for several)",
                LEVEL_NAMES.join(", ")
            ));
        }
        let upper = token.to_uppercase();
        if !LEVEL_NAMES.contains(&upper.as_str()) {
            return Err(format!(
                "unknown level '{token}'; expected one of {} (comma-separated for several)",
                LEVEL_NAMES.join(", ")
            ));
        }
        if !levels.contains(&upper) {
            levels.push(upper);
        }
    }
    Ok(Some(levels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rolap-logs-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// A line shaped exactly like `tracing-subscriber`'s JSON output.
    fn json_line(level: &str, message: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-11-10T13:07:58.964Z","level":"{level}","fields":{{"message":"{message}","log_dir":"/var/log/rolap"}},"target":"rolap_logging"}}"#
        )
    }

    #[test]
    fn own_log_names_parse_and_nothing_else_does() {
        let p = SERVER_LOG_PREFIX;
        assert_eq!(
            parse_own_log_name("rolap-server.log.2026-11-10", p),
            Some((NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(), 0))
        );
        assert_eq!(
            parse_own_log_name("rolap-server.log.2026-11-10.3", p),
            Some((NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(), 3))
        );

        // Every shape REMOTE-SERVER-SPEC §4.3 names, plus the near misses that a
        // lenient parser would let through.
        for bad in [
            "../../etc/passwd",
            "..\\..\\windows\\win.ini",
            "C:\\Windows\\win.ini",
            "/etc/passwd",
            "app.log.2026-11-10",           // another binary's prefix
            "rolap-server.log",             // no date
            "rolap-server.log.",            // empty date
            "rolap-server.log.2026-11-10.", // empty roll
            "rolap-server.log.2026-11-10.01",
            "rolap-server.log.2026-11-10.1.2",
            "rolap-server.log.2026-11-10/../app.log.2026-11-10",
            "rolap-server.log.2026-1-1",   // not the width we write
            "rolap-server.log.2026-13-01", // impossible date
            "rolap-server.log.2026-11-10\n",
            "xrolap-server.log.2026-11-10",
        ] {
            assert_eq!(
                parse_own_log_name(bad, p),
                None,
                "{bad:?} must not parse as one of our log files"
            );
        }
    }

    #[test]
    fn url_encoded_separators_and_nul_are_rejected() {
        for bad in [
            "rolap-server.log.2026-11-10%00",
            "rolap-server.log.2026-11-10%2F..",
            "..%2Frolap-server.log.2026-11-10",
        ] {
            assert_eq!(parse_own_log_name(bad, SERVER_LOG_PREFIX), None, "{bad}");
        }
    }

    #[test]
    fn listing_is_newest_first_and_skips_foreign_files() {
        let dir = scratch("listing");
        for name in [
            "rolap-server.log.2026-11-09",
            "rolap-server.log.2026-11-09.1",
            "rolap-server.log.2026-11-10",
            "rolap-server.log.2026-11-10.2",
            "rolap-server.log.2026-11-10.1",
            "app.log.2026-11-10",
            "notes.txt",
        ] {
            std::fs::write(dir.join(name), b"{}\n").expect("write");
        }

        let names: Vec<String> = list_own_log_files(&dir, SERVER_LOG_PREFIX)
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "rolap-server.log.2026-11-10.2",
                "rolap-server.log.2026-11-10.1",
                "rolap-server.log.2026-11-10",
                "rolap-server.log.2026-11-09.1",
                "rolap-server.log.2026-11-09",
            ],
            "newest day first, highest rotation index first"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_directory_is_an_empty_list_not_an_error() {
        let dir = scratch("missing-dir").join("nope");
        assert!(list_own_log_files(&dir, SERVER_LOG_PREFIX).is_empty());
    }

    #[test]
    fn json_lines_expose_message_and_keep_the_rest_as_fields() {
        let line = parse_line(&json_line("INFO", "centralized logging initialised"));
        assert_eq!(line.level, "INFO");
        assert_eq!(line.message, "centralized logging initialised");
        assert_eq!(line.target.as_deref(), Some("rolap_logging"));
        assert_eq!(line.ts.as_deref(), Some("2026-11-10T13:07:58.964Z"));
        assert_eq!(
            line.fields.get("log_dir").and_then(|v| v.as_str()),
            Some("/var/log/rolap"),
            "message is lifted out of fields, everything else stays"
        );
        assert!(!line.fields.contains_key("message"));
        assert!(line.raw.contains("centralized logging initialised"));
    }

    /// A panic message or a partial write at roll time has no JSON at all.
    #[test]
    fn a_non_json_line_is_raw_and_is_never_dropped() {
        let line = parse_line("thread 'main' panicked at src/main.rs:42");
        assert_eq!(line.level, RAW_LEVEL);
        assert_eq!(line.message, "thread 'main' panicked at src/main.rs:42");
        assert_eq!(line.ts, None);
        assert!(line.fields.is_empty());

        // A JSON array or scalar is not an event either.
        assert_eq!(parse_line("[1,2,3]").level, RAW_LEVEL);
        assert_eq!(parse_line("\"just a string\"").level, RAW_LEVEL);
        assert_eq!(parse_line("").level, RAW_LEVEL);
    }

    #[test]
    fn an_event_without_a_message_still_parses() {
        let line = parse_line(
            r#"{"timestamp":"2026-11-10T00:00:00Z","level":"warn","fields":{"rows":7}}"#,
        );
        assert_eq!(
            line.level, "WARN",
            "level names are normalised for filtering"
        );
        assert_eq!(line.message, "");
        assert_eq!(line.fields.get("rows").and_then(|v| v.as_u64()), Some(7));
    }

    fn write_log(dir: &Path, name: &str, lines: &[String]) -> PathBuf {
        let path = dir.join(name);
        let mut text = lines.join("\n");
        text.push('\n');
        std::fs::write(&path, text).expect("write log");
        path
    }

    #[test]
    fn lines_come_back_newest_first_and_page_stably() {
        let dir = scratch("paging");
        let lines: Vec<String> = (0..5)
            .map(|i| json_line("INFO", &format!("line {i}")))
            .collect();
        let path = write_log(&dir, "rolap-server.log.2026-11-10", &lines);

        let filter = LogFilter::default();
        let first = read_app_log(&path, &filter, 0, 2, SCAN_BUDGET_BYTES).expect("page 0");
        assert_eq!(first.total, 5);
        assert!(!first.truncated);
        let messages: Vec<&str> = first.items.iter().map(|l| l.message.as_str()).collect();
        assert_eq!(messages, vec!["line 4", "line 3"]);

        let second = read_app_log(&path, &filter, 1, 2, SCAN_BUDGET_BYTES).expect("page 1");
        let messages: Vec<&str> = second.items.iter().map(|l| l.message.as_str()).collect();
        assert_eq!(messages, vec!["line 2", "line 1"], "no overlap, no gap");

        let beyond = read_app_log(&path, &filter, 9, 2, SCAN_BUDGET_BYTES).expect("past the end");
        assert!(beyond.items.is_empty());
        assert_eq!(beyond.total, 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn level_search_and_since_filter_the_page() {
        let dir = scratch("filters");
        let lines = vec![
            json_line("INFO", "starting up"),
            json_line("ERROR", "clickhouse refused"),
            json_line("WARN", "slow query"),
            json_line("INFO", "clickhouse retry ok"),
            "thread 'main' panicked at src/main.rs:42".to_string(),
        ];
        let path = write_log(&dir, "rolap-server.log.2026-11-10", &lines);

        let errors = read_app_log(
            &path,
            &LogFilter {
                levels: Some(vec!["ERROR".to_string()]),
                ..Default::default()
            },
            0,
            50,
            SCAN_BUDGET_BYTES,
        )
        .expect("level filter");
        assert_eq!(errors.total, 1);
        assert_eq!(errors.items[0].message, "clickhouse refused");

        // One request for the manager's default "errors + warnings" view.
        let problems = read_app_log(
            &path,
            &LogFilter {
                levels: Some(vec!["ERROR".to_string(), "WARN".to_string()]),
                ..Default::default()
            },
            0,
            50,
            SCAN_BUDGET_BYTES,
        )
        .expect("level set");
        assert_eq!(
            problems.total, 2,
            "the ERROR and the WARN match; INFO does not"
        );
        assert!(problems
            .items
            .iter()
            .all(|l| l.level == "ERROR" || l.level == "WARN"));

        let search = read_app_log(
            &path,
            &LogFilter {
                search: Some("CLICKHOUSE".to_string()),
                ..Default::default()
            },
            0,
            50,
            SCAN_BUDGET_BYTES,
        )
        .expect("search filter");
        assert_eq!(search.total, 2, "case-insensitive, matches the whole line");

        let raw_only = read_app_log(
            &path,
            &LogFilter {
                levels: Some(vec![RAW_LEVEL.to_string()]),
                ..Default::default()
            },
            0,
            50,
            SCAN_BUDGET_BYTES,
        )
        .expect("raw filter");
        assert_eq!(raw_only.total, 1, "the panic line is addressable by level");

        // `since` keeps newer lines and always keeps the timestamp-less raw one:
        // its age is unknown, so hiding it would be a guess.
        let since = read_app_log(
            &path,
            &LogFilter {
                since: Some(
                    DateTime::parse_from_rfc3339("2026-11-10T13:07:58Z")
                        .unwrap()
                        .with_timezone(&Utc),
                ),
                ..Default::default()
            },
            0,
            50,
            SCAN_BUDGET_BYTES,
        )
        .expect("since filter");
        assert!(since.total >= 1, "the raw line survives a since filter");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The scan budget is what stops a 100 MB day from becoming a timeout: only
    /// the newest window is read, the partial first line is dropped, and the
    /// response admits it with `truncated`.
    #[test]
    fn the_scan_budget_reads_the_tail_and_says_so() {
        let dir = scratch("budget");
        let mut lines: Vec<String> = (0..200)
            .map(|i| json_line("INFO", &format!("line {i:03}")))
            .collect();
        let path = write_log(&dir, "rolap-server.log.2026-11-10", &lines);

        // A budget that covers roughly the last few lines.
        let budget = 300u64;
        let page = read_app_log(&path, &LogFilter::default(), 0, 1000, budget).expect("tail");
        assert!(page.truncated, "the window did not start at the file start");
        assert!(!page.items.is_empty());
        assert!(
            page.items.iter().all(|l| l.level == "INFO"),
            "the partial first line was dropped, not parsed"
        );
        assert_eq!(page.items[0].message, "line 199", "newest line first");

        // Every line readable when the budget covers the file.
        lines.truncate(1);
        let small = write_log(&dir, "rolap-server.log.2026-11-11", &lines);
        let page = read_app_log(&small, &LogFilter::default(), 0, 10, SCAN_BUDGET_BYTES)
            .expect("whole file");
        assert!(!page.truncated);
        assert_eq!(page.total, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_defaults_to_the_newest_file() {
        let dir = scratch("resolve");
        write_log(
            &dir,
            "rolap-server.log.2026-11-09",
            &[json_line("INFO", "old")],
        );
        write_log(
            &dir,
            "rolap-server.log.2026-11-10",
            &[json_line("INFO", "new")],
        );

        let (path, name) =
            resolve_log_file(&dir, SERVER_LOG_PREFIX, None).expect("newest by default");
        assert_eq!(name, "rolap-server.log.2026-11-10");
        assert_eq!(path, dir.join(&name));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_rejects_foreign_names_and_explains_the_pattern() {
        let dir = scratch("resolve-bad");
        match resolve_log_file(&dir, SERVER_LOG_PREFIX, Some("../../etc/passwd")) {
            Err(ResolveError::InvalidName(message)) => {
                assert!(
                    message.contains("rolap-server.log.{YYYY-MM-DD}"),
                    "{message}"
                );
                assert!(
                    message.contains("../../etc/passwd"),
                    "names the input: {message}"
                );
            }
            other => panic!("traversal must be a 400-class error, got {other:?}"),
        }

        // Nothing on disk yet, and no name asked for: a 404-class error.
        match resolve_log_file(&dir, SERVER_LOG_PREFIX, None) {
            Err(ResolveError::NoFiles(message)) => {
                assert!(message.contains("no log files yet"), "{message}");
            }
            other => panic!("an empty directory is a 404-class error, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn level_parameter_is_validated_against_known_names() {
        let mut params = HashMap::new();
        assert_eq!(levels_from(&params).expect("absent"), None);

        params.insert("level".to_string(), " warn ".to_string());
        assert_eq!(
            levels_from(&params).expect("known"),
            Some(vec!["WARN".to_string()])
        );

        // The manager's default view: one request, one page, one `total`.
        params.insert("level".to_string(), "error, warn".to_string());
        assert_eq!(
            levels_from(&params).expect("set"),
            Some(vec!["ERROR".to_string(), "WARN".to_string()]),
            "comma-separated sets are accepted, trimmed and uppercased"
        );

        params.insert("level".to_string(), "WARN,WARN".to_string());
        assert_eq!(
            levels_from(&params).expect("duplicates"),
            Some(vec!["WARN".to_string()]),
            "repeats collapse so a filter cannot inflate"
        );

        params.insert("level".to_string(), "nope".to_string());
        let err = levels_from(&params).expect_err("unknown level");
        assert!(err.contains("unknown level 'nope'"), "{err}");
        assert!(err.contains("RAW"), "lists the accepted names: {err}");

        params.insert("level".to_string(), "ERROR,".to_string());
        let err = levels_from(&params).expect_err("trailing comma");
        assert!(err.contains("empty level"), "{err}");

        params.insert("level".to_string(), "ERROR,LOUD".to_string());
        let err = levels_from(&params).expect_err("one bad member");
        assert!(err.contains("'LOUD'"), "names the bad member: {err}");
    }
}
