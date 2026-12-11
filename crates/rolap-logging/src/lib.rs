//! Centralized operational logging for every rolap binary.
//!
//! One `tracing` subscriber writes JSON lines to a daily-rotated file, so a
//! user-reported failure can always be read from a log instead of guessed at.
//! This is deliberately **separate from the audit chain** (`rolap-audit`):
//! operational verbosity must never change what the audit records.
//!
//! # Log location
//!
//! The directory is configurable, in this order:
//!
//! 1. an explicit path passed to [`init`] (the desktop resolves this from
//!    `logging.dir` in `OlapAssist.yaml` or the Settings page),
//! 2. the `ROLAP_LOG_DIR` environment variable,
//! 3. [`project_dir`] — `<project folder>\logs`, where the project folder is
//!    `project.root` from the config, or [`default_project_root`]
//!    (`~/OlapAssistant`) when that is unset,
//! 4. [`default_dir`] — `%TEMP%\olap-assist` on Windows (`%TMP%` if `%TEMP%`
//!    is unset), `$TMPDIR/olap-assist` on Unix, then `/tmp/olap-assist`.
//!
//! Steps 3 and 4 only differ when no home directory can be determined at all.
//! [`temp_dir_source`] reports which variable supplied the temp path.
//!
//! The resolved path is logged at startup, so the file is never empty and its
//! location is self-documenting.
//!
//! # Secrets
//!
//! Never log a password, token, or a connection string carrying credentials.
//! Use [`redact_secret`] and [`redact_connection_string`] on anything
//! user-supplied before it reaches a log line.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use tracing_appender::rolling;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

pub mod otel;

/// Default log directory name, created under the platform temp dir.
pub const DEFAULT_DIR_NAME: &str = "olap-assist";
/// Default retention for daily-rotated files.
pub const DEFAULT_RETENTION_DAYS: u32 = 30;
/// Alias used by callers that describe the policy rather than the default.
pub const RETENTION_SWEEP_DAYS: u32 = DEFAULT_RETENTION_DAYS;
/// Filename prefix; the rolling appender appends `.<YYYY-MM-DD>`.
pub const FILE_PREFIX: &str = "app.log";

/// The two rotation policies a log sink can implement.
///
/// `Daily` is `tracing_appender`'s appender: one file per calendar day, no size
/// limit. `Sized` adds a per-day byte cap so a single busy day cannot produce
/// an unbounded file.
enum Sink {
    Daily(rolling::RollingFileAppender),
    Sized(SizeRollingAppender),
}

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Sink::Daily(a) => a.write(buf),
            Sink::Sized(a) => a.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Sink::Daily(a) => a.flush(),
            Sink::Sized(a) => a.flush(),
        }
    }
}

/// Cloneable handle onto the shared log sink.
///
/// The `Mutex` lives *inside* the `Arc` so the open file handle is shared
/// across writers. (`std` has no `impl Write for &W`, so a bare `&Sink`
/// cannot be used as a writer.)
#[derive(Clone)]
struct SharedAppender(Arc<Mutex<Sink>>);

impl std::io::Write for SharedAppender {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.flush()
    }
}

/// One day's file, capped at `max_size` bytes, rolling to `{prefix}.{date}.{n}`.
///
/// Naming keeps the day in every filename (`…log.2026-11-10`, `.1`, `.2`) so a
/// plain directory listing sorts chronologically and [`sweep_old_logs`] can
/// age them out by date alone. A write that would cross the cap starts a new
/// index rather than splitting, so a file only exceeds the cap by a single
/// oversized write.
struct SizeRollingAppender {
    dir: PathBuf,
    prefix: String,
    max_size: u64,
    file: Option<std::fs::File>,
    date: chrono::NaiveDate,
    index: u32,
    size: u64,
}

impl SizeRollingAppender {
    fn new(dir: PathBuf, prefix: &str, max_size: u64) -> Self {
        Self {
            dir,
            prefix: prefix.to_string(),
            max_size,
            file: None,
            date: chrono::Utc::now().date_naive(),
            index: 0,
            size: 0,
        }
    }

    /// `{prefix}.{date}` for index 0, `{prefix}.{date}.{n}` beyond it.
    fn path_for(&self, date: chrono::NaiveDate, index: u32) -> PathBuf {
        let day = date.format("%Y-%m-%d");
        let name = if index == 0 {
            format!("{}.{day}", self.prefix)
        } else {
            format!("{}.{day}.{index}", self.prefix)
        };
        self.dir.join(name)
    }

    /// Open `date`/`index` for appending, adopting the size already on disk so
    /// a restarted process keeps counting against the same cap.
    fn open(&mut self, date: chrono::NaiveDate, index: u32) -> std::io::Result<()> {
        let path = self.path_for(date, index);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(file);
        self.date = date;
        self.index = index;
        Ok(())
    }
}

impl std::io::Write for SizeRollingAppender {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let today = chrono::Utc::now().date_naive();
        if self.file.is_none() || today != self.date {
            // A new day always starts at index 0, whatever the size state was.
            self.open(today, 0)?;
        } else if self.size > 0 && self.size + buf.len() as u64 > self.max_size {
            self.open(today, self.index + 1)?;
        }
        let file = self.file.as_mut().expect("opened above");
        let n = file.write(buf)?;
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// A `MakeWriter` that follows the log directory, so the Settings page can move
/// the log at runtime without rebuilding the subscriber.
///
/// This is deliberately simpler than a `tracing_subscriber::reload` layer: the
/// reload handle's type is an awkward generic, and swapping a path behind an
/// `RwLock` gets the same result with none of that surface.
type AppenderCache = Mutex<Option<(PathBuf, String, Arc<Mutex<Sink>>)>>;

struct DirWriter {
    dir: Arc<RwLock<PathBuf>>,
    prefix: String,
    max_size: Option<u64>,
    cache: AppenderCache,
}

impl DirWriter {
    fn new(dir: PathBuf, prefix: &str, max_size: Option<u64>) -> Self {
        Self {
            dir: Arc::new(RwLock::new(dir)),
            prefix: prefix.to_string(),
            max_size,
            cache: Mutex::new(None),
        }
    }

    fn shared(&self) -> Arc<RwLock<PathBuf>> {
        self.dir.clone()
    }

    fn sink(&self, dir: &Path) -> Sink {
        match self.max_size {
            None => Sink::Daily(rolling::daily(dir, &self.prefix)),
            Some(max) => Sink::Sized(SizeRollingAppender::new(
                dir.to_path_buf(),
                &self.prefix,
                max,
            )),
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DirWriter {
    type Writer = SharedAppender;

    fn make_writer(&'a self) -> Self::Writer {
        let dir = self
            .dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| default_dir());
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let reusable = cache
            .as_ref()
            .is_some_and(|(d, day, _)| *d == dir && *day == today);
        if !reusable {
            let _ = std::fs::create_dir_all(&dir);
            let appender = Arc::new(Mutex::new(self.sink(&dir)));
            *cache = Some((dir, today, appender));
        }
        match cache.as_ref() {
            Some((_, _, a)) => SharedAppender(a.clone()),
            None => SharedAppender(Arc::new(Mutex::new(self.sink(&default_dir())))),
        }
    }
}

/// Handle to the active log directory, for runtime changes.
static WRITER_DIR: Mutex<Option<Arc<RwLock<PathBuf>>>> = Mutex::new(None);

/// Which environment variable the temp directory came from.
///
/// Reported so the Settings page can show the user *why* the log landed where
/// it did, instead of a bare path they have to guess about.
pub fn temp_dir_source() -> &'static str {
    #[cfg(windows)]
    {
        // std::env::temp_dir() checks these in order.
        if std::env::var_os("TEMP").is_some_and(|v| !v.is_empty()) {
            return "%TEMP%";
        }
        if std::env::var_os("TMP").is_some_and(|v| !v.is_empty()) {
            return "%TMP%";
        }
        "%USERPROFILE%\\AppData\\Local\\Temp"
    }
    #[cfg(not(windows))]
    {
        if std::env::var_os("TMPDIR").is_some_and(|v| !v.is_empty()) {
            return "$TMPDIR";
        }
        "/tmp"
    }
}

/// Default log directory used when no project folder is configured.
///
/// Normally `%TEMP%\olap-assist` on Windows, or `$TMPDIR/olap-assist` on Unix.
pub fn default_dir() -> PathBuf {
    std::env::temp_dir().join(DEFAULT_DIR_NAME)
}

/// Directory name used for logs inside a project folder.
pub const PROJECT_LOG_DIR_NAME: &str = "logs";
/// Default project folder name, created under the user's home directory.
pub const DEFAULT_PROJECT_DIR_NAME: &str = "OlapAssistant";

/// The user's home directory.
///
/// Resolved from the environment rather than a crate dependency: `USERPROFILE`
/// on Windows, `HOME` on Unix. `None` when neither is set, which is unusual but
/// handled by falling back to the temp directory.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let vars = ["USERPROFILE"];
    #[cfg(not(windows))]
    let vars = ["HOME"];

    for key in vars {
        if let Some(v) = std::env::var_os(key) {
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    None
}

/// Default project folder: `~/OlapAssistant`.
///
/// Created on demand. Logs land in `<project>\logs`, so a fresh install has a
/// predictable, discoverable location instead of a temp path that gets wiped.
pub fn default_project_root() -> Option<PathBuf> {
    home_dir().map(|h| h.join(DEFAULT_PROJECT_DIR_NAME))
}

/// Log directory for a project: `<project root>/logs`.
///
/// With no root supplied, falls back to the default project folder
/// (`~/OlapAssistant`), then to [`default_dir`] when no home directory is
/// available at all.
pub fn project_dir(project_root: Option<&Path>) -> Option<PathBuf> {
    if let Some(root) = project_root.filter(|p| !p.as_os_str().is_empty()) {
        return Some(root.join(PROJECT_LOG_DIR_NAME));
    }
    default_project_root().map(|r| r.join(PROJECT_LOG_DIR_NAME))
}

/// Where logs go when nothing is configured: the project folder's `logs` if a
/// home directory exists, else the `%TEMP%`-based default.
pub fn default_log_dir() -> PathBuf {
    project_dir(None).unwrap_or_else(default_dir)
}

/// Resolve the log directory: explicit path, else `ROLAP_LOG_DIR`, else default.
pub fn resolve_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        if !p.as_os_str().is_empty() {
            return p.to_path_buf();
        }
    }
    if let Ok(v) = std::env::var("ROLAP_LOG_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    default_dir()
}

/// Install the global subscriber. Safe to call once per process.
///
/// `file_prefix` names the file family (`app.log` for the desktop,
/// `rolap-server.log` for the server). `max_size` is the opt-in per-day byte
/// cap: `None` keeps daily-only rotation, `Some(n)` rolls to
/// `{prefix}.{date}.1`, `.2`, … once a day's file would exceed `n`.
///
/// Returns the directory actually used, so callers can log or display it.
pub fn init(
    explicit_dir: Option<&Path>,
    file_prefix: &str,
    max_size: Option<u64>,
    retention_days: u32,
) -> PathBuf {
    let dir = resolve_dir(explicit_dir);
    if let Err(e) = init_inner(&dir, file_prefix, max_size, retention_days) {
        // Never take the process down over logging, but never be silent either.
        eprintln!(
            "rolap-logging: could not install subscriber in {}: {e}",
            dir.display()
        );
        return dir;
    }
    dir
}

fn init_inner(
    dir: &Path,
    file_prefix: &str,
    max_size: Option<u64>,
    retention_days: u32,
) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Err(format!("create_dir_all({}) failed: {e}", dir.display()));
    }
    sweep_old_logs(dir, file_prefix, retention_days);

    let writer = DirWriter::new(dir.to_path_buf(), file_prefix, max_size);
    let shared = writer.shared();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,rolap_server=debug,rolap_xmla=debug"));

    let file_layer = tracing_subscriber::fmt::layer()
        .json()
        .with_writer(writer)
        .with_ansi(false);
    let otel_cfg = otel::OtelConfig::from_env();
    let otel_endpoint_redacted = otel_cfg.as_ref().map(otel::OtelConfig::redacted_endpoint);
    let otel_layer = otel_cfg.map(otel::OtelLayer::spawn);

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(otel_layer)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .try_init()
        .map_err(|e| format!("try_init failed: {e}"))?;

    *WRITER_DIR
        .lock()
        .map_err(|_| "logging state poisoned".to_string())? = Some(shared);

    // Self-documenting: the first line of every run says where the log lives,
    // so the file is never empty and the location is discoverable.
    tracing::info!(
        target: "logging",
        log_dir = %dir.display(),
        log_file_prefix = file_prefix,
        // 0 means "no size cap"; the value is the resolved policy either way.
        max_size_bytes = max_size.unwrap_or(0),
        retention_days,
        otel_endpoint = otel_endpoint_redacted.as_deref().unwrap_or("off"),
        "centralized logging initialised"
    );
    Ok(())
}

/// Move the log to a new directory at runtime (Settings page).
///
/// Returns the directory now in use. Warns rather than fails when logging was
/// never initialised.
pub fn set_dir(dir: &Path) -> PathBuf {
    if let Err(e) = std::fs::create_dir_all(dir) {
        tracing::error!(target: "logging", error = %e, dir = %dir.display(), "cannot create log dir");
        return dir.to_path_buf();
    }
    let updated = WRITER_DIR
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .map(|shared| {
            if let Ok(mut guard) = shared.write() {
                *guard = dir.to_path_buf();
                true
            } else {
                false
            }
        });
    match updated {
        Some(true) => {
            tracing::info!(target: "logging", log_dir = %dir.display(), "log directory changed");
        }
        _ => {
            tracing::warn!(
                target: "logging",
                "log directory change ignored: logging not initialised or state poisoned"
            );
        }
    }
    dir.to_path_buf()
}

/// The directory logs are currently being written to.
pub fn current_dir() -> PathBuf {
    WRITER_DIR
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .and_then(|shared| shared.read().ok().map(|g| g.clone()))
        .unwrap_or_else(default_dir)
}

/// Delete `{prefix}.<date>` and `{prefix}.<date>.<n>` files older than
/// `retention_days`.
///
/// Swept at startup. Unparseable names are left alone: deleting a file because
/// its name looked wrong would be worse than keeping it.
pub fn sweep_old_logs(dir: &Path, file_prefix: &str, retention_days: u32) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = chrono::Utc::now() - chrono::Duration::days(retention_days as i64);
    let prefix = format!("{file_prefix}.");
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `{date}` or `{date}.{n}` — the size-rotation index is not part of the
        // date, so take the first dot-separated segment after the prefix.
        let Some(date) = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split('.').next())
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        else {
            continue;
        };
        let stamp = date.and_hms_opt(0, 0, 0).map(|d| d.and_utc());
        let Some(stamp) = stamp else { continue };
        if stamp < cutoff {
            if let Err(e) = std::fs::remove_file(&path) {
                eprintln!(
                    "rolap-logging: could not remove old log {}: {e}",
                    path.display()
                );
            }
        }
    }
}

/// Replacement text written in place of a masked secret.
const MASK: &str = "***";

/// Keys whose value is a secret when they appear as `key=value` or `key: value`
/// in a line that is about to be logged.
const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_key",
    "secret_key",
    "authorization",
    "auth",
];

/// Mask secrets inside a free-text line, preserving everything else.
///
/// The failure mode this replaces was worse than leaking: the old version
/// returned a bare `"***"` for *any* input, so every frontend error was logged
/// as `"message":"***"` with no description at all - which defeats the whole
/// point of having a log to read. So mask in place instead:
///
/// ```text
/// "connect failed: password=hunter2 host=db" -> "connect failed: password=*** host=db"
/// ```
///
/// A value is masked when it is labelled by one of [`SECRET_KEYS`], either as
/// `key=value` or `key: value`, with optional surrounding quotes.
///
/// A bare, unlabelled secret cannot be recognised and is therefore *not*
/// masked. Do not rely on this for one: pass such values through
/// [`redact_connection_string`] for URLs, or log them in a dedicated
/// always-masked field instead of concatenating them into a message.
pub fn redact_secret(input: &str) -> String {
    if input.is_empty() {
        return MASK.to_string();
    }
    let mut out = input.to_string();
    for key in SECRET_KEYS {
        for sep in ['=', ':'] {
            // `key<sep>` then everything up to whitespace, minus trailing quotes.
            let needle = format!("{key}{sep}");
            let mut from = 0usize;
            while let Some(found) = out[from..].find(&needle) {
                let value_start = from + found + needle.len();
                // Require a boundary before the key so `mypassword=x` and
                // `notpassword=x` are left alone.
                let key_start = from + found;
                let boundary_ok = key_start == 0
                    || !out[..key_start]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if !boundary_ok {
                    from = value_start;
                    continue;
                }
                // `password: hunter2` has a gap after the separator. Skip it,
                // otherwise the space reads as an empty value and the real
                // value is left in the clear.
                let mut value_start = value_start;
                let gap: String = out[value_start..]
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .collect();
                value_start += gap.len();
                let rest = &out[value_start..];
                // A quoted value may contain spaces (passwords do), so take it
                // to the closing quote rather than the next whitespace.
                let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
                let (value_end, quoted) = match quote {
                    Some(q) => {
                        let body = &rest[q.len_utf8()..];
                        match body.find(q) {
                            Some(rel) => (q.len_utf8() + rel + q.len_utf8(), true),
                            None => (rest.len(), false),
                        }
                    }
                    None => (rest.find(char::is_whitespace).unwrap_or(rest.len()), false),
                };
                let value = &rest[..value_end];
                let replacement = if value.is_empty() {
                    String::new()
                } else if quoted {
                    format!(
                        "{}{MASK}{}",
                        value.chars().next().unwrap(),
                        value.chars().last().unwrap()
                    )
                } else {
                    MASK.to_string()
                };
                out = format!(
                    "{}{}{}",
                    &out[..value_start],
                    replacement,
                    &out[value_start + value_end..]
                );
                from = value_start + replacement.len();
            }
        }
    }
    out
}

/// Mask credentials inside a connection string or URL.
///
/// `clickhouse://user:pass@host:9000/db` becomes
/// `clickhouse://user:***@host:9000/db`. This is the last line of defence for
/// anything user-supplied that is about to be logged.
pub fn redact_connection_string(input: &str) -> String {
    let Some(scheme_end) = input.find("://") else {
        return input.to_string();
    };
    let after = scheme_end + 3;
    let rest = &input[after..];
    // Only touch the authority section, never a path or query string.
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let tail = &rest[auth_end..];

    let Some(at) = authority.rfind('@') else {
        return input.to_string();
    };
    let creds = &authority[..at];
    let host = &authority[at + 1..];
    // Only mask when there is a password to mask. Inventing `user:***` for a
    // URL that had no password would misreport the input.
    let Some((user, _pass)) = creds.split_once(':') else {
        return input.to_string();
    };
    format!("{}{user}:***@{host}{tail}", &input[..after])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let mut d = std::env::temp_dir();
        d.push(format!("rolap-logging-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn default_dir_is_under_temp() {
        let d = default_dir();
        assert!(d.ends_with(DEFAULT_DIR_NAME), "{}", d.display());
        assert!(d.starts_with(std::env::temp_dir()), "{}", d.display());
    }

    #[test]
    fn resolve_prefers_explicit_then_env_then_default() {
        let explicit = scratch("explicit");
        assert_eq!(resolve_dir(Some(&explicit)), explicit);

        // An empty explicit path must not win.
        assert_eq!(resolve_dir(Some(Path::new(""))), default_dir());
        let _ = std::fs::remove_dir_all(&explicit);
    }

    #[test]
    fn redact_secret_masks_labelled_values_in_place() {
        // The whole point: the failure description survives, the value does not.
        assert_eq!(
            redact_secret("connect failed: password=hunter2 host=db"),
            "connect failed: password=*** host=db"
        );
        assert_eq!(redact_secret("token=abc123"), "token=***");
        assert_eq!(redact_secret("api_key: xyz789"), "api_key: ***");
        // Quoted values keep their quotes.
        assert_eq!(redact_secret("pwd=\"s3 cr3t\""), "pwd=\"***\"");
        assert_eq!(redact_secret("secret='abc'"), "secret='***'");
        // Several in one line.
        assert_eq!(
            redact_secret("password=a token=b host=c"),
            "password=*** token=*** host=c"
        );
    }

    #[test]
    fn redact_secret_leaves_ordinary_text_intact() {
        // A description with no secret in it must come through verbatim. The
        // old blanket "***" hid exactly these, which is why frontend errors
        // were unreadable.
        assert_eq!(
            redact_secret("Cannot read properties of undefined (reading 'length')"),
            "Cannot read properties of undefined (reading 'length')"
        );
        assert_eq!(
            redact_secret("connection to 127.0.0.1:9000 refused"),
            "connection to 127.0.0.1:9000 refused"
        );
        // Similar-looking words must not trigger masking.
        assert_eq!(redact_secret("mypassword=x"), "mypassword=x");
        assert_eq!(redact_secret("author=alice"), "author=alice");
        assert_eq!(redact_secret("no secrets here"), "no secrets here");
        assert_eq!(redact_secret(""), "***");
    }

    #[test]
    fn redact_secret_covers_every_declared_key() {
        for key in SECRET_KEYS {
            let line = format!("{key}=value123");
            let masked = redact_secret(&line);
            assert!(!masked.contains("value123"), "{key} leaked: {masked}");
            assert!(masked.contains(MASK), "{key} was not masked: {masked}");
        }
    }

    #[test]
    fn redact_connection_string_masks_only_the_password() {
        assert_eq!(
            redact_connection_string("clickhouse://rolap:supersecret@127.0.0.1:9000/foodmart"),
            "clickhouse://rolap:***@127.0.0.1:9000/foodmart"
        );
        // No credentials: unchanged.
        assert_eq!(
            redact_connection_string("http://127.0.0.1:8081/xmla"),
            "http://127.0.0.1:8081/xmla"
        );
        // User but no password: still no colon to mask.
        assert_eq!(
            redact_connection_string("postgres://rolap@host:5432/db"),
            "postgres://rolap@host:5432/db"
        );
        // A path containing '@' must not confuse it.
        assert_eq!(
            redact_connection_string("http://u:p@h/x@y"),
            "http://u:***@h/x@y"
        );
        // Not a URL at all.
        assert_eq!(redact_connection_string("just a string"), "just a string");
    }

    #[test]
    fn redact_handles_passwords_containing_colons_and_at_signs() {
        assert_eq!(
            redact_connection_string("ch://user:p:a$s@host:9000/db"),
            "ch://user:***@host:9000/db"
        );
    }

    #[test]
    fn sweep_removes_old_files_and_keeps_recent_and_unparseable() {
        let dir = scratch("sweep");
        let old = dir.join(format!("{FILE_PREFIX}.2000-01-01"));
        let recent = dir.join(format!(
            "{FILE_PREFIX}.{}",
            chrono::Utc::now().format("%Y-%m-%d")
        ));
        let junk = dir.join("notes.txt");
        let malformed = dir.join(format!("{FILE_PREFIX}.not-a-date"));
        for f in [&old, &recent, &junk, &malformed] {
            std::fs::write(f, b"x").unwrap();
        }

        sweep_old_logs(&dir, FILE_PREFIX, DEFAULT_RETENTION_DAYS);

        assert!(!old.exists(), "old log should be swept");
        assert!(recent.exists(), "today's log must survive");
        assert!(junk.exists(), "unrelated file must not be touched");
        assert!(
            malformed.exists(),
            "an unparseable name must be left alone, not deleted"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The server must not write into the desktop's `app.log`.
    ///
    /// `init` installs a global subscriber and may only be called once per
    /// process (`init_writes_a_self_documenting_first_line` owns that slot), so
    /// the prefix contract is asserted through `DirWriter`, which is what
    /// `init` constructs.
    #[test]
    fn init_uses_custom_prefix() {
        use std::io::Write as _;
        use tracing_subscriber::fmt::MakeWriter as _;

        let dir = scratch("custom-prefix");
        let writer = DirWriter::new(dir.clone(), "rolap-server.log", None);
        let mut w = writer.make_writer();
        w.write_all(b"server line\n").unwrap();
        drop(w);

        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let server = dir.join(format!("rolap-server.log.{today}"));
        let desktop = dir.join(format!("{FILE_PREFIX}.{today}"));

        assert!(server.exists(), "expected {}", server.display());
        assert!(
            std::fs::read_to_string(&server)
                .unwrap()
                .contains("server line"),
            "the custom prefix must carry the written line"
        );
        assert!(
            !desktop.exists(),
            "a custom prefix must not create the desktop's {FILE_PREFIX}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_removes_old_files_with_custom_prefix() {
        let dir = scratch("sweep-custom");
        let prefix = "rolap-server.log";
        let old = dir.join(format!("{prefix}.2000-01-01"));
        let recent = dir.join(format!(
            "{prefix}.{}",
            chrono::Utc::now().format("%Y-%m-%d")
        ));
        // A desktop file of the same age must not be swept by a server sweep.
        let other_prefix = dir.join(format!("{FILE_PREFIX}.2000-01-01"));
        for f in [&old, &recent, &other_prefix] {
            std::fs::write(f, b"x").unwrap();
        }

        sweep_old_logs(&dir, prefix, DEFAULT_RETENTION_DAYS);

        assert!(!old.exists(), "old {prefix} file should be swept");
        assert!(recent.exists(), "today's {prefix} file must survive");
        assert!(
            other_prefix.exists(),
            "a sweep for {prefix} must not delete {FILE_PREFIX} files"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn size_rotation_rolls_when_limit_reached() {
        use std::io::Write as _;

        let dir = scratch("size-roll");
        let prefix = "rolap-server.log";
        let max = 64;
        let mut app = SizeRollingAppender::new(dir.clone(), prefix, max);

        // Ten 16-byte writes: the cap is crossed several times.
        for i in 0..10u8 {
            app.write_all(&[b'a' + i; 16]).unwrap();
        }
        app.flush().unwrap();
        // Close before measuring: the assertion is about what is on disk, not
        // about what an open handle believes.
        drop(app);

        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let first = dir.join(format!("{prefix}.{today}"));
        let second = dir.join(format!("{prefix}.{today}.1"));

        assert!(first.exists(), "day file missing: {}", first.display());
        assert!(
            second.exists(),
            "overflow must roll to {prefix}.{{date}}.1: {}",
            second.display()
        );
        let first_len = std::fs::metadata(&first).unwrap().len();
        assert!(
            first_len <= max,
            "the active day's first file must stay within the cap, got {first_len} > {max}"
        );
        // Nothing lost: every file of this prefix together holds every byte.
        let mut total = 0u64;
        let mut listing = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(&format!("{prefix}.")) {
                continue;
            }
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            total += len;
            listing.push(format!("{name}={len}"));
        }
        assert_eq!(
            total, 160,
            "every byte must land in some file; saw {listing:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A date change must start at index 0 even when the previous day had
    /// already rolled. The clock is simulated by opening a past day directly.
    #[test]
    fn size_rotation_respects_new_day() {
        use std::io::Write as _;

        let dir = scratch("size-new-day");
        let prefix = "app.log";
        let mut app = SizeRollingAppender::new(dir.clone(), prefix, 1024);
        let yesterday = chrono::Utc::now().date_naive() - chrono::Duration::days(1);
        app.open(yesterday, 3).unwrap();

        app.write_all(b"after midnight\n").unwrap();
        app.flush().unwrap();

        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let today_file = dir.join(format!("{prefix}.{today}"));
        let yesterday_rolled = dir.join(format!("{prefix}.{}.4", yesterday.format("%Y-%m-%d")));
        assert!(
            today_file.exists(),
            "a new day starts {prefix}.{{newdate}}: {}",
            today_file.display()
        );
        assert!(
            !yesterday_rolled.exists(),
            "the previous day's index must not be incremented"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_removes_size_rolled_files() {
        let dir = scratch("sweep-sized");
        let prefix = "rolap-server.log";
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let old_first = dir.join(format!("{prefix}.2000-01-01"));
        let old_rolled = dir.join(format!("{prefix}.2000-01-01.2"));
        let today_file = dir.join(format!("{prefix}.{today}"));
        let today_rolled = dir.join(format!("{prefix}.{today}.1"));
        for f in [&old_first, &old_rolled, &today_file, &today_rolled] {
            std::fs::write(f, b"x").unwrap();
        }

        sweep_old_logs(&dir, prefix, DEFAULT_RETENTION_DAYS);

        assert!(!old_first.exists(), "old day file should be swept");
        assert!(!old_rolled.exists(), "old rolled file should be swept");
        assert!(today_file.exists(), "today's file must survive");
        assert!(
            today_rolled.exists(),
            "today's rolled file must survive too"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_max_size_is_daily_only() {
        use std::io::Write as _;
        use tracing_subscriber::fmt::MakeWriter as _;

        let dir = scratch("no-size-cap");
        let writer = DirWriter::new(dir.clone(), FILE_PREFIX, None);
        for _ in 0..200 {
            let mut w = writer.make_writer();
            w.write_all(&[b'z'; 512]).unwrap();
        }

        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        assert!(
            dir.join(format!("{FILE_PREFIX}.{today}")).exists(),
            "the daily file must exist"
        );
        assert!(
            !dir.join(format!("{FILE_PREFIX}.{today}.1")).exists(),
            "with max_size = None there must never be a rolled file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_writes_a_self_documenting_first_line() {
        // A global subscriber can only be installed once per process, so this
        // is the single test that calls init(). `DirWriter` is exercised
        // directly below so the file-writing behaviour is still covered
        // without a second init.
        let dir = scratch("init");
        let used = init(Some(&dir), FILE_PREFIX, None, DEFAULT_RETENTION_DAYS);
        assert_eq!(used, dir);
        tracing::info!(target: "test", "hello from the test");
        let target = dir.join(format!(
            "{FILE_PREFIX}.{}",
            chrono::Utc::now().format("%Y-%m-%d")
        ));
        let mut saw_json = false;
        for _ in 0..50 {
            if let Ok(text) = std::fs::read_to_string(&target) {
                if text.contains("centralized logging initialised") {
                    saw_json = true;
                    // JSON lines, not human-formatted.
                    assert!(text.trim_start().starts_with('{'), "not JSON: {text}");
                    // The path must be in the log, not merely known to the
                    // code. Compare against the *JSON-escaped* form: a Windows
                    // path round-trips as `C:\\Users\\...` inside a JSON string.
                    let escaped =
                        serde_json::to_string(&dir.display().to_string()).unwrap_or_default();
                    assert!(
                        text.contains(&escaped),
                        "log should record the path {escaped}: {text}"
                    );
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(saw_json, "expected a JSON log line in {}", target.display());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_project_root_is_olap_assistant_under_home() {
        let Some(home) = home_dir() else {
            // No home directory in this environment; the temp fallback covers it.
            assert!(default_project_root().is_none());
            return;
        };
        let root = default_project_root().expect("project root");
        assert_eq!(root, home.join(DEFAULT_PROJECT_DIR_NAME));
        assert!(root.ends_with("OlapAssistant"), "{}", root.display());
    }

    #[test]
    fn project_dir_prefers_an_explicit_root() {
        let explicit = scratch("proj");
        assert_eq!(
            project_dir(Some(&explicit)).map(|p| p.display().to_string()),
            Some(explicit.join(PROJECT_LOG_DIR_NAME).display().to_string())
        );
        // Empty/None falls back to the default project folder, or None when
        // there is no home directory at all.
        assert_eq!(
            project_dir(None),
            default_project_root().map(|r| r.join(PROJECT_LOG_DIR_NAME))
        );
        let _ = std::fs::remove_dir_all(&explicit);
    }

    #[test]
    fn default_log_dir_ends_in_logs() {
        assert!(
            default_log_dir().ends_with(PROJECT_LOG_DIR_NAME)
                || default_log_dir().ends_with(DEFAULT_DIR_NAME),
            "{}",
            default_log_dir().display()
        );
    }

    #[test]
    fn dir_writer_follows_the_directory_at_runtime() {
        use std::io::Write as _;
        use tracing_subscriber::fmt::MakeWriter as _;
        let first = scratch("writer-a");
        let second = scratch("writer-b");
        let writer = DirWriter::new(first.clone(), FILE_PREFIX, None);
        let shared = writer.shared();

        let mut w = writer.make_writer();
        w.write_all(b"first\n").unwrap();
        drop(w);

        // Swap the directory the way the Settings page does.
        *shared.write().unwrap() = second.clone();
        let mut w = writer.make_writer();
        w.write_all(b"second\n").unwrap();
        drop(w);

        let name = format!("{FILE_PREFIX}.{}", chrono::Utc::now().format("%Y-%m-%d"));
        let a = std::fs::read_to_string(first.join(&name)).unwrap_or_default();
        let b = std::fs::read_to_string(second.join(&name)).unwrap_or_default();
        assert!(a.contains("first"), "first dir: {a}");
        assert!(
            !a.contains("second"),
            "first dir must not receive later writes: {a}"
        );
        assert!(b.contains("second"), "second dir: {b}");
        assert!(
            !b.contains("first"),
            "second dir must not receive earlier writes: {b}"
        );

        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }
}
