//! The bot's log files: one file per UTC day in `<CONFIG_DIR>/logs`.
//!
//! Today's entries go to `bot.log`. At the first entry after midnight UTC it is
//! renamed to `bot-YYYY-MM-DD.log` for the day it covers and a new `bot.log` is
//! started. Archived days are kept for `LOG_RETENTION_DAYS` days and up to
//! `LOG_RETENTION_MB` in total, oldest deleted first; 0 turns a limit off.
//!
//! The web log viewer reads these files a page at a time, so a long day never
//! has to be loaded whole.

use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::json_logger::JsonLogEntry;

const CURRENT_FILE: &str = "bot.log";
const ARCHIVE_PREFIX: &str = "bot-";
const ARCHIVE_SUFFIX: &str = ".log";
const DAY_FORMAT: &str = "%Y-%m-%d";

/// How the web viewer names today's file.
pub const CURRENT_ID: &str = "current";

/// Bytes read per step when paging backwards through a file.
const CHUNK: u64 = 64 * 1024;

/// Most bytes one request scans. A search that matches little stops here and
/// hands back where it got to, so the viewer can carry on from there.
const SCAN_BUDGET: u64 = 16 * 1024 * 1024;

fn current_path(dir: &Path) -> PathBuf {
    dir.join(CURRENT_FILE)
}

fn archive_path(dir: &Path, day: NaiveDate) -> PathBuf {
    dir.join(format!(
        "{ARCHIVE_PREFIX}{}{ARCHIVE_SUFFIX}",
        day.format(DAY_FORMAT)
    ))
}

fn archive_day(file_name: &str) -> Option<NaiveDate> {
    let day = file_name
        .strip_prefix(ARCHIVE_PREFIX)?
        .strip_suffix(ARCHIVE_SUFFIX)?;
    NaiveDate::parse_from_str(day, DAY_FORMAT).ok()
}

fn modified_day(path: &Path) -> Option<NaiveDate> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(modified).date_naive())
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// Moves `source` to `target`, or appends it there when `target` already has
/// entries or is on another filesystem. An empty `source` is just removed.
fn move_or_append(source: &Path, target: &Path) -> io::Result<()> {
    if fs::metadata(source)?.len() == 0 {
        return fs::remove_file(source);
    }
    if !target.exists() && fs::rename(source, target).is_ok() {
        return Ok(());
    }
    let mut from = File::open(source)?;
    let mut to = open_append(target)?;
    io::copy(&mut from, &mut to)?;
    fs::remove_file(source)
}

struct Archive {
    day: NaiveDate,
    path: PathBuf,
    size: u64,
}

fn archives(dir: &Path) -> io::Result<Vec<Archive>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(day) = entry.file_name().to_str().and_then(archive_day) else {
            continue;
        };
        let size = entry.metadata()?.len();
        found.push(Archive {
            day,
            path: entry.path(),
            size,
        });
    }
    found.sort_by_key(|archive| archive.day);
    Ok(found)
}

/// How long archived days are kept.
#[derive(Clone, Copy, Debug)]
pub struct Retention {
    /// Archived days older than this many days are deleted. 0: no age limit.
    pub days: u64,
    /// Archived days are deleted, oldest first, while they add up to more than
    /// this. 0: no size limit.
    pub max_bytes: u64,
}

impl Retention {
    pub fn from_env() -> Self {
        Self {
            days: *crate::env::LOG_RETENTION_DAYS,
            max_bytes: crate::env::LOG_RETENTION_MB.saturating_mul(1024 * 1024),
        }
    }

    /// Deletes the archived days past either limit. Today's file is never
    /// touched. Returns the days it deleted.
    fn apply(&self, dir: &Path, today: NaiveDate) -> Vec<NaiveDate> {
        let Ok(archives) = archives(dir) else {
            return Vec::new();
        };
        let oldest_kept = (self.days > 0)
            .then(|| today.checked_sub_days(Days::new(self.days)))
            .flatten();
        let mut total: u64 = archives.iter().map(|archive| archive.size).sum();
        let mut deleted = Vec::new();
        for archive in archives {
            let too_old = oldest_kept.is_some_and(|oldest| archive.day < oldest);
            let over_size = self.max_bytes > 0 && total > self.max_bytes;
            if !too_old && !over_size {
                break;
            }
            if fs::remove_file(&archive.path).is_ok() {
                total -= archive.size;
                deleted.push(archive.day);
            }
        }
        deleted
    }
}

/// The log file the bot writes to, renamed for its day at midnight UTC.
pub struct RotatingLog {
    dir: PathBuf,
    file: File,
    day: NaiveDate,
    retention: Retention,
}

impl RotatingLog {
    /// Opens today's file in `dir`. A `bot.log` left from an earlier day is
    /// archived first. `legacy` is a log from before logs had their own folder;
    /// it is filed under the day it was last written.
    pub fn open(dir: PathBuf, retention: Retention, legacy: Option<&Path>) -> io::Result<Self> {
        Self::open_on(dir, retention, legacy, Utc::now().date_naive())
    }

    fn open_on(
        dir: PathBuf,
        retention: Retention,
        legacy: Option<&Path>,
        today: NaiveDate,
    ) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let current = current_path(&dir);
        if let Some(day) = modified_day(&current)
            && day < today
        {
            move_or_append(&current, &archive_path(&dir, day))?;
        }
        if let Some(legacy) = legacy
            && legacy.is_file()
        {
            let day = modified_day(legacy).unwrap_or(today);
            let target = if day < today {
                archive_path(&dir, day)
            } else {
                current.clone()
            };
            move_or_append(legacy, &target)?;
        }
        let file = open_append(&current)?;
        retention.apply(&dir, today);
        Ok(Self {
            dir,
            file,
            day: today,
            retention,
        })
    }

    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        self.write_line_on(line, Utc::now().date_naive())
    }

    fn write_line_on(&mut self, line: &str, today: NaiveDate) -> io::Result<()> {
        if today > self.day {
            let finished = self.day;
            // Moved on first, so a rotation that fails is not retried for
            // every line; the entries then stay in the old file.
            self.day = today;
            if let Err(error) = self.rotate(finished, today) {
                let _ = writeln!(io::stderr(), "Failed to rotate the log file: {error}");
            }
        }
        writeln!(self.file, "{line}")?;
        self.file.flush()
    }

    fn rotate(&mut self, finished: NaiveDate, today: NaiveDate) -> io::Result<()> {
        let current = current_path(&self.dir);
        move_or_append(&current, &archive_path(&self.dir, finished))?;
        self.file = open_append(&current)?;
        self.retention.apply(&self.dir, today);
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// One file in the log folder, as the web viewer lists it.
#[derive(Debug, Serialize)]
pub struct LogFileInfo {
    /// `current` for today's file, otherwise the day as YYYY-MM-DD.
    pub id: String,
    pub day: NaiveDate,
    pub size: u64,
    pub current: bool,
}

/// Today's file first, then archived days, newest first.
pub fn list(dir: &Path) -> io::Result<Vec<LogFileInfo>> {
    let mut files = Vec::new();
    let current = current_path(dir);
    if let Ok(metadata) = fs::metadata(&current) {
        files.push(LogFileInfo {
            id: CURRENT_ID.to_string(),
            day: modified_day(&current).unwrap_or_else(|| Utc::now().date_naive()),
            size: metadata.len(),
            current: true,
        });
    }
    let archived = match archives(dir) {
        Ok(archived) => archived,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    files.extend(archived.into_iter().rev().map(|archive| LogFileInfo {
        id: archive.day.format(DAY_FORMAT).to_string(),
        day: archive.day,
        size: archive.size,
        current: false,
    }));
    Ok(files)
}

/// The path for a file id from [`list`]. Ids are parsed, never joined as given,
/// so a request cannot reach outside the log folder.
pub fn resolve(dir: &Path, id: &str) -> Option<PathBuf> {
    if id == CURRENT_ID {
        return Some(current_path(dir));
    }
    let day = NaiveDate::parse_from_str(id, DAY_FORMAT).ok()?;
    Some(archive_path(dir, day))
}

fn level_rank(level: &str) -> u8 {
    match level.to_ascii_uppercase().as_str() {
        "TRACE" => 0,
        "DEBUG" => 1,
        "WARN" => 3,
        "ERROR" => 4,
        _ => 2,
    }
}

/// Which entries a page holds: text to look for and a lowest level.
#[derive(Debug, Default)]
pub struct LogQuery {
    text: Option<String>,
    lowest_level: Option<u8>,
}

impl LogQuery {
    pub fn new(text: Option<&str>, lowest_level: Option<&str>) -> Self {
        Self {
            text: text
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_lowercase),
            lowest_level: lowest_level
                .map(str::trim)
                .filter(|level| !level.is_empty())
                .map(level_rank),
        }
    }

    fn matches(&self, entry: &JsonLogEntry) -> bool {
        if self
            .lowest_level
            .is_some_and(|lowest| level_rank(&entry.level) < lowest)
        {
            return false;
        }
        let Some(text) = &self.text else {
            return true;
        };
        [
            Some(entry.timestamp.as_str()),
            Some(entry.level.as_str()),
            Some(entry.target.as_str()),
            entry.module_path.as_deref(),
            entry.file.as_deref(),
            Some(entry.message.as_str()),
        ]
        .into_iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(text.as_str()))
    }
}

fn parse_line(line: &[u8]) -> JsonLogEntry {
    let line = String::from_utf8_lossy(line);
    serde_json::from_str(&line)
        .unwrap_or_else(|_| JsonLogEntry::from_legacy_line(line.into_owned()))
}

/// One request's worth of entries.
#[derive(Debug, Serialize)]
pub struct LogPage {
    /// Oldest first.
    pub logs: Vec<JsonLogEntry>,
    pub count: usize,
    /// Pass as `before` for the next older page; none when the file's start
    /// has been reached.
    pub next_before: Option<u64>,
    /// Pass as `after` to get entries written since.
    pub end: u64,
    /// Changes when today's file is replaced at midnight.
    pub generation: u64,
    /// The file was replaced or grew too much since `after`: load it afresh.
    pub reset: bool,
}

#[cfg(unix)]
fn generation_of(metadata: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(metadata)
}

#[cfg(not(unix))]
fn generation_of(_metadata: &fs::Metadata) -> u64 {
    0
}

/// Collects the lines met while reading a file backwards.
struct BackwardPage<'a> {
    query: &'a LogQuery,
    limit: usize,
    /// Newest first.
    found: Vec<JsonLogEntry>,
    /// Where the oldest line read so far starts.
    oldest_start: u64,
    /// Where complete lines end. A last line still being written is left out.
    complete_end: u64,
    met_last_segment: bool,
}

impl BackwardPage<'_> {
    /// Takes the line that starts at byte `start`. True once the page is full.
    fn take(&mut self, line: &[u8], start: u64) -> bool {
        self.oldest_start = start;
        if !std::mem::replace(&mut self.met_last_segment, true) {
            // What follows the last newline is either nothing or a partial line.
            if !line.is_empty() {
                self.complete_end = start;
            }
            return false;
        }
        if !line.is_empty() {
            let entry = parse_line(line);
            if self.query.matches(&entry) {
                self.found.push(entry);
            }
        }
        self.found.len() >= self.limit
    }
}

/// Up to `limit` matching entries from the lines before byte `before` (or the
/// end of the file), reading backwards from there.
pub fn read_before(
    path: &Path,
    before: Option<u64>,
    limit: usize,
    query: &LogQuery,
) -> io::Result<LogPage> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    let len = metadata.len();
    let end = before.map_or(len, |before| before.min(len));

    let mut page = BackwardPage {
        query,
        limit,
        found: Vec::new(),
        oldest_start: end,
        complete_end: end,
        met_last_segment: false,
    };
    let mut cursor = end;
    let mut pending: Vec<u8> = Vec::new();
    let mut scanned = 0;
    let mut stopped = false;
    'scan: while cursor > 0 {
        let start = cursor.saturating_sub(CHUNK);
        let mut chunk = vec![0; (cursor - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        scanned += cursor - start;
        chunk.extend_from_slice(&pending);
        cursor = start;

        let mut segment_end = chunk.len();
        for index in (0..chunk.len()).rev() {
            if chunk[index] != b'\n' {
                continue;
            }
            if page.take(&chunk[index + 1..segment_end], start + index as u64 + 1) {
                stopped = true;
                break 'scan;
            }
            segment_end = index;
        }
        pending = chunk[..segment_end].to_vec();

        if scanned >= SCAN_BUDGET && cursor > 0 && page.oldest_start < end {
            stopped = true;
            break;
        }
    }
    if !stopped {
        page.take(&pending, 0);
    }

    let mut found = page.found;
    found.reverse();
    Ok(LogPage {
        count: found.len(),
        logs: found,
        next_before: (page.oldest_start > 0).then_some(page.oldest_start),
        end: page.complete_end,
        generation: generation_of(&metadata),
        reset: false,
    })
}

/// The matching entries written after byte `after`, for a live view. When the
/// file is not the one `generation` named, or too much was written since, the
/// page comes back empty with `reset` set.
pub fn read_after(
    path: &Path,
    after: u64,
    generation: Option<u64>,
    query: &LogQuery,
) -> io::Result<LogPage> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    let len = metadata.len();
    let current_generation = generation_of(&metadata);
    let replaced = generation.is_some_and(|generation| generation != current_generation);
    if replaced || len < after || len - after > SCAN_BUDGET {
        return Ok(LogPage {
            logs: Vec::new(),
            count: 0,
            next_before: None,
            end: len,
            generation: current_generation,
            reset: true,
        });
    }

    file.seek(SeekFrom::Start(after))?;
    let mut buffer = Vec::new();
    file.take(len - after).read_to_end(&mut buffer)?;
    let complete = buffer
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let logs: Vec<JsonLogEntry> = buffer[..complete]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(parse_line)
        .filter(|entry| query.matches(entry))
        .collect();

    Ok(LogPage {
        count: logs.len(),
        logs,
        next_before: None,
        end: after + complete as u64,
        generation: current_generation,
        reset: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_logger::LogMessageType;
    use std::time::{Duration, SystemTime};

    fn scratch_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rust-discord-bot-logs-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, DAY_FORMAT).unwrap()
    }

    fn no_limits() -> Retention {
        Retention {
            days: 0,
            max_bytes: 0,
        }
    }

    fn line(level: &str, message: &str) -> String {
        serde_json::to_string(&JsonLogEntry {
            schema_version: 1,
            timestamp: "2026-12-11T00:00:00.000Z".to_string(),
            level: level.to_string(),
            target: "test".to_string(),
            module_path: None,
            file: None,
            line: None,
            message_type: LogMessageType::Text,
            message: message.to_string(),
        })
        .unwrap()
    }

    fn write_lines(path: &Path, count: usize) {
        let mut file = File::create(path).unwrap();
        for index in 0..count {
            writeln!(
                file,
                "{}",
                line("INFO", &format!("entry {index:05} {}", "x".repeat(80)))
            )
            .unwrap();
        }
    }

    fn messages(page: &LogPage) -> Vec<String> {
        page.logs
            .iter()
            .map(|entry| entry.message[..11].to_string())
            .collect()
    }

    #[test]
    fn archive_names_round_trip() {
        let dir = Path::new("/logs");
        let path = archive_path(dir, day("2026-12-10"));
        assert_eq!(path, Path::new("/logs/bot-2026-12-10.log"));
        assert_eq!(archive_day("bot-2026-12-10.log"), Some(day("2026-12-10")));
        assert_eq!(archive_day("bot.log"), None);
        assert_eq!(archive_day("bot-yesterday.log"), None);
    }

    #[test]
    fn resolve_only_accepts_current_and_dates() {
        let dir = Path::new("/logs");
        assert_eq!(
            resolve(dir, "current"),
            Some(PathBuf::from("/logs/bot.log"))
        );
        assert_eq!(
            resolve(dir, "2026-12-10"),
            Some(PathBuf::from("/logs/bot-2026-12-10.log"))
        );
        assert_eq!(resolve(dir, "../config.toml"), None);
        assert_eq!(resolve(dir, "2026-12-10/../../x"), None);
    }

    #[test]
    fn the_first_line_after_midnight_archives_the_day() {
        let dir = scratch_dir();
        let mut log =
            RotatingLog::open_on(dir.clone(), no_limits(), None, day("2026-12-10")).unwrap();
        log.write_line_on("late", day("2026-12-10")).unwrap();
        log.write_line_on("early", day("2026-12-11")).unwrap();

        let archived = fs::read_to_string(archive_path(&dir, day("2026-12-10"))).unwrap();
        let current = fs::read_to_string(current_path(&dir)).unwrap();
        assert_eq!(archived, "late\n");
        assert_eq!(current, "early\n");
    }

    #[test]
    fn a_file_left_from_an_earlier_day_is_archived_on_start() {
        let dir = scratch_dir();
        fs::write(current_path(&dir), "old\n").unwrap();
        let two_days_ago = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
        File::options()
            .write(true)
            .open(current_path(&dir))
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
        let expected_day = DateTime::<Utc>::from(two_days_ago).date_naive();

        let mut log = RotatingLog::open(dir.clone(), no_limits(), None).unwrap();
        log.write_line("new").unwrap();

        assert_eq!(
            fs::read_to_string(archive_path(&dir, expected_day)).unwrap(),
            "old\n"
        );
        assert_eq!(fs::read_to_string(current_path(&dir)).unwrap(), "new\n");
    }

    #[test]
    fn a_legacy_log_from_today_joins_the_current_file() {
        let dir = scratch_dir();
        let legacy = scratch_dir().join("bot.log");
        fs::write(&legacy, "from before\n").unwrap();

        let mut log = RotatingLog::open(dir.clone(), no_limits(), Some(&legacy)).unwrap();
        log.write_line("after").unwrap();

        assert!(!legacy.exists());
        assert_eq!(
            fs::read_to_string(current_path(&dir)).unwrap(),
            "from before\nafter\n"
        );
    }

    #[test]
    fn retention_deletes_old_days_then_the_oldest_over_the_size_limit() {
        let dir = scratch_dir();
        for (name, size) in [
            ("2026-11-01", 10),
            ("2026-12-01", 10),
            ("2026-12-05", 10),
            ("2026-12-09", 10),
            ("2026-12-10", 10),
        ] {
            fs::write(archive_path(&dir, day(name)), vec![b'x'; size]).unwrap();
        }
        fs::write(current_path(&dir), vec![b'x'; 100]).unwrap();

        let by_age = Retention {
            days: 14,
            max_bytes: 0,
        };
        assert_eq!(by_age.apply(&dir, day("2026-12-11")), [day("2026-11-01")]);

        let by_size = Retention {
            days: 0,
            max_bytes: 25,
        };
        assert_eq!(
            by_size.apply(&dir, day("2026-12-11")),
            [day("2026-12-01"), day("2026-12-05")]
        );
        assert!(current_path(&dir).exists());
        assert_eq!(archives(&dir).unwrap().len(), 2);
    }

    #[test]
    fn pages_walk_back_through_the_whole_file_once() {
        let dir = scratch_dir();
        let path = dir.join("bot.log");
        // About 300 KB, so pages cross several read chunks.
        write_lines(&path, 2500);

        let query = LogQuery::default();
        let mut seen = Vec::new();
        let mut before = None;
        loop {
            let page = read_before(&path, before, 400, &query).unwrap();
            let mut batch = messages(&page);
            batch.extend(seen);
            seen = batch;
            match page.next_before {
                Some(next) => before = Some(next),
                None => break,
            }
        }
        let expected: Vec<String> = (0..2500).map(|index| format!("entry {index:05}")).collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn a_partly_written_last_line_is_left_for_later() {
        let dir = scratch_dir();
        let path = dir.join("bot.log");
        let complete = format!("{}\n", line("INFO", "done entry."));
        fs::write(&path, format!("{complete}{{\"schema_ver")).unwrap();

        let page = read_before(&path, None, 10, &LogQuery::default()).unwrap();
        assert_eq!(messages(&page), ["done entry."]);
        assert_eq!(page.end, complete.len() as u64);
    }

    #[test]
    fn the_query_filters_by_text_and_lowest_level() {
        let dir = scratch_dir();
        let path = dir.join("bot.log");
        let lines = [
            line("DEBUG", "cache warm."),
            line("WARN", "slow reply."),
            line("ERROR", "Reply lost."),
            line("INFO", "reply sent."),
        ];
        fs::write(&path, lines.join("\n") + "\n").unwrap();

        let warnings = read_before(&path, None, 10, &LogQuery::new(None, Some("warn"))).unwrap();
        assert_eq!(messages(&warnings), ["slow reply.", "Reply lost."]);

        let replies =
            read_before(&path, None, 10, &LogQuery::new(Some("REPLY"), Some("info"))).unwrap();
        assert_eq!(
            messages(&replies),
            ["slow reply.", "Reply lost.", "reply sent."]
        );
    }

    #[test]
    fn live_reads_return_new_lines_and_notice_a_new_file() {
        let dir = scratch_dir();
        let path = dir.join("bot.log");
        fs::write(&path, format!("{}\n", line("INFO", "first line."))).unwrap();
        let page = read_before(&path, None, 10, &LogQuery::default()).unwrap();

        let mut file = open_append(&path).unwrap();
        writeln!(file, "{}", line("INFO", "second one.")).unwrap();
        let next =
            read_after(&path, page.end, Some(page.generation), &LogQuery::default()).unwrap();
        assert!(!next.reset);
        assert_eq!(messages(&next), ["second one."]);

        fs::rename(&path, dir.join("bot-2026-12-10.log")).unwrap();
        fs::write(
            &path,
            format!("{}\n", line("INFO", "next day...")).repeat(5),
        )
        .unwrap();
        let after_midnight =
            read_after(&path, next.end, Some(next.generation), &LogQuery::default()).unwrap();
        assert!(after_midnight.reset);
    }
}
