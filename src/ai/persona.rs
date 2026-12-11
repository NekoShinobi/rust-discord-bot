//! Rin's persona: the system prompt that sets its voice. It is edited live from
//! the web UI and read on every reply, so changes apply without a restart.
//! Until one is saved, `[ai].system_prompt` from config.toml is used.

use redb::TableDefinition;
use serde::{Deserialize, Serialize};

use crate::db::{self, DbError};

pub const AI_SETTINGS: TableDefinition<&str, &str> = TableDefinition::new("ai_settings");

const PERSONA_KEY: &str = "persona";

pub const MAX_PERSONA_CHARS: usize = 8000;

const FALLBACK_PERSONA: &str = "You are Rin, a helpful assistant in a Discord server.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredPersona {
    pub text: String,
    pub updated_at: String,
}

/// The persona from config.toml, used until one is saved.
pub fn config_default() -> String {
    crate::REACTION_CONFIG
        .get()
        .and_then(|config| config.ai.as_ref())
        .map(|ai| ai.system_prompt.trim().to_string())
        .filter(|prompt| !prompt.is_empty())
        .unwrap_or_else(|| FALLBACK_PERSONA.to_string())
}

pub fn stored() -> Result<Option<StoredPersona>, DbError> {
    Ok(db::read_entry(AI_SETTINGS, PERSONA_KEY)?
        .and_then(|value| serde_json::from_str(&value).ok()))
}

/// The persona replies should use right now.
pub fn current() -> String {
    match stored() {
        Ok(Some(persona)) => persona.text,
        Ok(None) => config_default(),
        Err(e) => {
            log::warn!("Failed to read saved persona, using config default: {}", e);
            config_default()
        }
    }
}

pub fn save(text: &str) -> Result<StoredPersona, DbError> {
    let persona = StoredPersona {
        text: text.trim().to_string(),
        updated_at: chrono::Utc::now().to_rfc3339(),
    };
    let value =
        serde_json::to_string(&persona).map_err(|e| DbError::Serialization(e.to_string()))?;
    db::write_entry(AI_SETTINGS, PERSONA_KEY, &value)?;
    Ok(persona)
}

/// Drops the saved persona so the config.toml default applies again.
pub fn reset() -> Result<(), DbError> {
    db::delete_entry(AI_SETTINGS, PERSONA_KEY)
}
