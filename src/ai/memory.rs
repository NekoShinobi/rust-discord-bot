//! Long-term notes Rin keeps about the server: who people are, running jokes,
//! decisions. Rin adds to them through the `memory` field of its replies, and
//! they can be read and edited in the web UI. Every reply sees all of them.

use redb::TableDefinition;
use serde::{Deserialize, Serialize};

use crate::db::{self, DbError};
use crate::utility::truncate_chars;

pub const MEMORIES: TableDefinition<&str, &str> = TableDefinition::new("memories");

pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_CONTENT_CHARS: usize = 4000;

/// Upper bound on the memory section of the prompt. Notes beyond it are left
/// out, least recently updated first.
const PROMPT_BUDGET_CHARS: usize = 6000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    pub id: String,
    pub title: String,
    pub content: String,
    /// `rin` when the bot saved it during a conversation, `web` when added in the UI.
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn save(memory: &Memory) -> Result<(), DbError> {
    let value = serde_json::to_string(memory).map_err(|e| DbError::Serialization(e.to_string()))?;
    db::write_entry(MEMORIES, &memory.id, &value)
}

/// Every memory, oldest first.
pub fn list() -> Result<Vec<Memory>, DbError> {
    let mut memories = db::read_table(MEMORIES, |_, value| serde_json::from_str(value).ok())?;
    memories.sort_by(|a: &Memory, b: &Memory| a.created_at.cmp(&b.created_at));
    Ok(memories)
}

pub fn get(id: &str) -> Result<Option<Memory>, DbError> {
    Ok(db::read_entry(MEMORIES, id)?.and_then(|value| serde_json::from_str(&value).ok()))
}

pub fn create(title: &str, content: &str, source: &str) -> Result<Memory, DbError> {
    let timestamp = now();
    let memory = Memory {
        id: uuid::Uuid::new_v4().to_string(),
        title: title.trim().to_string(),
        content: content.trim().to_string(),
        source: source.to_string(),
        created_at: timestamp.clone(),
        updated_at: timestamp,
    };
    save(&memory)?;
    Ok(memory)
}

pub fn update(id: &str, title: &str, content: &str) -> Result<Option<Memory>, DbError> {
    let Some(mut memory) = get(id)? else {
        return Ok(None);
    };
    memory.title = title.trim().to_string();
    memory.content = content.trim().to_string();
    memory.updated_at = now();
    save(&memory)?;
    Ok(Some(memory))
}

pub fn delete(id: &str) -> Result<bool, DbError> {
    if get(id)?.is_none() {
        return Ok(false);
    }
    db::delete_entry(MEMORIES, id)?;
    Ok(true)
}

/// Saves a note Rin asked to keep. A note whose title matches an existing one
/// (ignoring case) is appended to it instead of creating a duplicate.
pub fn remember(title: &str, content: &str) -> Result<(), DbError> {
    let title = truncate_chars(title.trim(), MAX_TITLE_CHARS);
    let content = content.trim();
    if title.is_empty() || content.is_empty() {
        return Ok(());
    }

    let existing = list()?
        .into_iter()
        .find(|m| m.title.eq_ignore_ascii_case(&title));
    match existing {
        Some(memory) if memory.content.contains(content) => Ok(()),
        Some(memory) => {
            let merged = truncate_chars(
                &format!("{}\n{}", memory.content, content),
                MAX_CONTENT_CHARS,
            );
            update(&memory.id, &memory.title, &merged).map(|_| ())
        }
        None => create(&title, &truncate_chars(content, MAX_CONTENT_CHARS), "rin").map(|_| ()),
    }
}

/// The memories as prompt lines, most recently updated first, within the budget.
pub fn prompt_lines() -> Result<String, DbError> {
    let mut memories = list()?;
    memories.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(format_lines(&memories, PROMPT_BUDGET_CHARS))
}

fn format_lines(memories: &[Memory], budget: usize) -> String {
    let mut out = String::new();
    for memory in memories {
        let line = format!(
            "- {}: {}\n",
            memory.title,
            memory
                .content
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        );
        if out.len() + line.len() > budget {
            log::warn!(
                "Memory prompt budget of {} chars reached; {} notes left out",
                budget,
                memories.len() - out.lines().count()
            );
            break;
        }
        out.push_str(&line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(title: &str, content: &str) -> Memory {
        Memory {
            id: title.to_string(),
            title: title.to_string(),
            content: content.to_string(),
            source: "web".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn format_lines_flattens_newlines() {
        let out = format_lines(&[memory("alice", "likes tea\nhates mornings")], 1000);
        assert_eq!(out, "- alice: likes tea hates mornings\n");
    }

    #[test]
    fn format_lines_stops_at_budget() {
        let memories = [memory("a", "first"), memory("b", "second")];
        let out = format_lines(&memories, 12);
        assert_eq!(out, "- a: first\n");
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn remember_merges_notes_with_the_same_title() {
        crate::db::init_test_db();
        remember("Remember-Test alice", "Drinks tea").unwrap();
        remember("remember-test ALICE", "Hates mornings").unwrap();
        remember("remember-test alice", "Drinks tea").unwrap();
        let matching: Vec<Memory> = list()
            .unwrap()
            .into_iter()
            .filter(|m| m.title.eq_ignore_ascii_case("remember-test alice"))
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].content, "Drinks tea\nHates mornings");
        assert_eq!(matching[0].source, "rin");
    }
}
