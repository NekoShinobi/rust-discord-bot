use chrono::{SecondsFormat, Utc};
use log::{LevelFilter, Log, Metadata, Record, SetLoggerError};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Write};
use std::sync::Mutex;

const SCHEMA_VERSION: u8 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogMessageType {
    Text,
    Json,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct JsonLogEntry {
    pub schema_version: u8,
    pub timestamp: String,
    pub level: String,
    pub target: String,
    pub module_path: Option<String>,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message_type: LogMessageType,
    pub message: String,
}

impl JsonLogEntry {
    fn from_record(record: &Record<'_>) -> Self {
        let raw_message = record.args().to_string();
        let (message_type, message) = normalize_message(raw_message);

        Self {
            schema_version: SCHEMA_VERSION,
            timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            level: record.level().to_string(),
            target: record.target().to_string(),
            module_path: record.module_path().map(str::to_owned),
            file: record.file().map(str::to_owned),
            line: record.line(),
            message_type,
            message,
        }
    }

    pub fn from_legacy_line(message: String) -> Self {
        let level = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"]
            .into_iter()
            .find(|level| message.contains(&format!("[{level}]")))
            .unwrap_or("INFO")
            .to_string();

        Self {
            schema_version: 0,
            timestamp: String::new(),
            level,
            target: "legacy".to_string(),
            module_path: None,
            file: None,
            line: None,
            message_type: LogMessageType::Text,
            message,
        }
    }
}

fn normalize_message(message: String) -> (LogMessageType, String) {
    match serde_json::from_str::<serde_json::Value>(&message) {
        Ok(value) => (
            LogMessageType::Json,
            serde_json::to_string(&value).unwrap_or(message),
        ),
        Err(_) => (LogMessageType::Text, message),
    }
}

struct JsonLogger {
    level: LevelFilter,
    file: Mutex<File>,
}

impl JsonLogger {
    fn should_ignore(metadata: &Metadata<'_>) -> bool {
        let target = metadata.target();
        target.contains("tracing") || target.contains("serenity")
    }
}

impl Log for JsonLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level && !Self::should_ignore(metadata)
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }

        let entry = JsonLogEntry::from_record(record);
        let line = serde_json::to_string(&entry).expect("serializing a log entry cannot fail");

        let Ok(mut file) = self.file.lock() else {
            return;
        };

        let _ = writeln!(io::stderr().lock(), "{line}");
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
    }
}

pub fn init(level: LevelFilter, file: File) -> Result<(), SetLoggerError> {
    log::set_max_level(level);
    log::set_boxed_logger(Box::new(JsonLogger {
        level,
        file: Mutex::new(file),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;

    #[test]
    fn json_messages_are_classified_and_collapsed() {
        let message = "{\n  \"user\": \"rin\",\n  \"roles\": [\"admin\", \"ops\"]\n}";
        let args = format_args!("{message}");
        let record = Record::builder()
            .args(args)
            .level(Level::Info)
            .target("test")
            .build();

        let entry = JsonLogEntry::from_record(&record);
        let line = serde_json::to_string(&entry).unwrap();

        assert_eq!(entry.message_type, LogMessageType::Json);
        assert_eq!(entry.message, r#"{"roles":["admin","ops"],"user":"rin"}"#);
        assert_eq!(line.lines().count(), 1);
    }

    #[test]
    fn multiline_text_still_occupies_one_physical_line() {
        let args = format_args!("first line\nsecond line");
        let record = Record::builder()
            .args(args)
            .level(Level::Warn)
            .target("test")
            .build();

        let entry = JsonLogEntry::from_record(&record);
        let line = serde_json::to_string(&entry).unwrap();

        assert_eq!(entry.message_type, LogMessageType::Text);
        assert_eq!(line.lines().count(), 1);
        assert!(line.contains(r#"first line\nsecond line"#));
    }
}
