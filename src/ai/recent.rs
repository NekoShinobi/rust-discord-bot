//! The last few messages of every channel the bot can see, kept locally so a
//! reply can read the conversation it was mentioned in.
//!
//! Keyed by `(channel_id, message_id)`. Discord message ids grow with time, so
//! key order is chronological and "the latest N" is a reverse range scan.

use poise::serenity_prelude as serenity;
use redb::{ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::{Error, KV_DATABASE};

pub const RECENT_MESSAGES: TableDefinition<(u64, u64), &str> =
    TableDefinition::new("recent_messages");

/// Per-channel message id at which the conversation was last wiped. The window
/// only includes messages after it.
pub const CONTEXT_RESETS: TableDefinition<u64, u64> = TableDefinition::new("context_resets");

/// Messages kept per channel. Comfortably above what a prompt uses, so edits
/// and deletions of slightly older messages still land.
const KEEP_PER_CHANNEL: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentMessage {
    pub author: String,
    pub content: String,
    /// Unix seconds.
    pub timestamp: i64,
    #[serde(default)]
    pub is_bot: bool,
}

impl RecentMessage {
    /// The stored form of a Discord message: mentions resolved to names and a
    /// note per attachment. `None` for messages with nothing to show, such as
    /// embed-only posts.
    pub fn from_discord(
        message: &serenity::Message,
        cache: &std::sync::Arc<serenity::Cache>,
    ) -> Option<Self> {
        let mut content = message.content_safe(cache);
        for attachment in &message.attachments {
            if !content.is_empty() {
                content.push(' ');
            }
            content.push_str(&format!("[attachment: {}]", attachment.filename));
        }
        if content.trim().is_empty() {
            return None;
        }
        Some(Self {
            author: message.author.name.clone(),
            content,
            timestamp: message.timestamp.unix_timestamp(),
            is_bot: message.author.bot,
        })
    }
}

fn db() -> Result<&'static redb::Database, Error> {
    KV_DATABASE
        .get()
        .ok_or_else(|| "Database not initialized".into())
}

/// Stores a message and trims the channel back to `KEEP_PER_CHANNEL`.
pub fn record(channel_id: u64, message_id: u64, message: &RecentMessage) -> Result<(), Error> {
    let value = serde_json::to_string(message)?;
    let tx = db()?.begin_write()?;
    {
        let mut table = tx.open_table(RECENT_MESSAGES)?;
        table.insert((channel_id, message_id), value.as_str())?;

        let keys: Vec<u64> = table
            .range((channel_id, 0)..=(channel_id, u64::MAX))?
            .map(|item| item.map(|(key, _)| key.value().1))
            .collect::<Result<_, _>>()?;
        if keys.len() > KEEP_PER_CHANNEL {
            for id in &keys[..keys.len() - KEEP_PER_CHANNEL] {
                table.remove((channel_id, *id))?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Replaces the text of a stored message after an edit. Messages that were
/// never stored, or have aged out, are left alone.
pub fn update_content(channel_id: u64, message_id: u64, content: &str) -> Result<(), Error> {
    let tx = db()?.begin_write()?;
    {
        let mut table = tx.open_table(RECENT_MESSAGES)?;
        let existing = table
            .get((channel_id, message_id))?
            .map(|value| value.value().to_string());
        if let Some(existing) = existing {
            let mut message: RecentMessage = serde_json::from_str(&existing)?;
            message.content = content.to_string();
            let value = serde_json::to_string(&message)?;
            table.insert((channel_id, message_id), value.as_str())?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Forgets deleted messages so they are never shown to the model again.
pub fn remove(channel_id: u64, message_ids: &[u64]) -> Result<(), Error> {
    let tx = db()?.begin_write()?;
    {
        let mut table = tx.open_table(RECENT_MESSAGES)?;
        for id in message_ids {
            table.remove((channel_id, *id))?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Makes the conversation start fresh after `message_id`.
pub fn reset(channel_id: u64, message_id: u64) -> Result<(), Error> {
    let tx = db()?.begin_write()?;
    {
        let mut table = tx.open_table(CONTEXT_RESETS)?;
        table.insert(channel_id, message_id)?;
    }
    tx.commit()?;
    Ok(())
}

/// Up to `limit` messages sent before `before_id`, oldest first, ignoring
/// anything at or before the channel's last reset.
pub fn window(channel_id: u64, before_id: u64, limit: usize) -> Result<Vec<RecentMessage>, Error> {
    let tx = db()?.begin_read()?;
    let after_id = tx
        .open_table(CONTEXT_RESETS)?
        .get(channel_id)?
        .map(|value| value.value())
        .unwrap_or(0);
    if before_id <= after_id.saturating_add(1) {
        return Ok(Vec::new());
    }

    let table = tx.open_table(RECENT_MESSAGES)?;
    let mut messages = table
        .range((channel_id, after_id + 1)..(channel_id, before_id))?
        .rev()
        .take(limit)
        .map(|item| {
            let (_, value) = item?;
            Ok(serde_json::from_str::<RecentMessage>(value.value())?)
        })
        .collect::<Result<Vec<_>, Error>>()?;
    messages.reverse();
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(n: u64) -> RecentMessage {
        RecentMessage {
            author: format!("user{n}"),
            content: format!("message {n}"),
            timestamp: n as i64,
            is_bot: false,
        }
    }

    fn contents(messages: &[RecentMessage]) -> Vec<String> {
        messages.iter().map(|m| m.content.clone()).collect()
    }

    #[test]
    fn keeps_only_the_latest_messages_per_channel() {
        crate::db::init_test_db();
        let channel = 9_001;
        for id in 1..=105 {
            record(channel, id, &message(id)).unwrap();
        }
        let all = window(channel, u64::MAX, 1000).unwrap();
        assert_eq!(all.len(), KEEP_PER_CHANNEL);
        assert_eq!(all.first().unwrap().content, "message 6");
        assert_eq!(all.last().unwrap().content, "message 105");
    }

    #[test]
    fn window_is_oldest_first_and_stops_before_the_given_message() {
        crate::db::init_test_db();
        let channel = 9_002;
        for id in 1..=10 {
            record(channel, id, &message(id)).unwrap();
        }
        let got = window(channel, 8, 3).unwrap();
        assert_eq!(contents(&got), ["message 5", "message 6", "message 7"]);
    }

    #[test]
    fn channels_do_not_mix() {
        crate::db::init_test_db();
        record(9_003, 1, &message(1)).unwrap();
        record(9_004, 2, &message(2)).unwrap();
        assert_eq!(
            contents(&window(9_003, u64::MAX, 10).unwrap()),
            ["message 1"]
        );
    }

    #[test]
    fn reset_hides_everything_up_to_the_marker() {
        crate::db::init_test_db();
        let channel = 9_005;
        for id in 1..=5 {
            record(channel, id, &message(id)).unwrap();
        }
        reset(channel, 3).unwrap();
        assert_eq!(
            contents(&window(channel, u64::MAX, 10).unwrap()),
            ["message 4", "message 5"]
        );
        assert!(window(channel, 4, 10).unwrap().is_empty());
    }

    #[test]
    fn edits_and_deletes_are_applied() {
        crate::db::init_test_db();
        let channel = 9_006;
        for id in 1..=3 {
            record(channel, id, &message(id)).unwrap();
        }
        update_content(channel, 2, "edited").unwrap();
        update_content(channel, 99, "never stored").unwrap();
        remove(channel, &[1]).unwrap();
        assert_eq!(
            contents(&window(channel, u64::MAX, 10).unwrap()),
            ["edited", "message 3"]
        );
    }
}
