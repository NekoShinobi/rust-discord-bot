use std::sync::LazyLock;

pub static AUTHOR_ID: LazyLock<u64> =
    LazyLock::new(|| std::env::var("AUTHOR_ID").unwrap().parse::<u64>().unwrap());

pub static DISCORD_TOKEN: LazyLock<String> =
    LazyLock::new(|| std::env::var("DISCORD_TOKEN").unwrap());

pub static FOOTER_URL: LazyLock<String> = LazyLock::new(|| std::env::var("FOOTER_URL").unwrap());

pub static LOCALAI_URL: LazyLock<String> = LazyLock::new(|| std::env::var("LOCALAI_URL").unwrap());

pub static SERVE_STATIC_URL: LazyLock<String> =
    LazyLock::new(|| std::env::var("SERVE_STATIC_URL").unwrap());

pub static SHOKO_SERVER_URL: LazyLock<String> =
    LazyLock::new(|| std::env::var("SHOKO_SERVER_URL").unwrap());

pub static SHOKO_SERVER_API_KEY: LazyLock<String> =
    LazyLock::new(|| std::env::var("SHOKO_SERVER_API_KEY").unwrap());

pub static SONARR_URL: LazyLock<String> = LazyLock::new(|| std::env::var("SONARR_URL").unwrap());

pub static SONARR_API_KEY: LazyLock<String> =
    LazyLock::new(|| std::env::var("SONARR_API_KEY").unwrap());

pub static OPENWEATHERMAP_API_KEY: LazyLock<String> =
    LazyLock::new(|| std::env::var("OPENWEATHERMAP_API_KEY").unwrap());

pub static KICK_CLIENT_ID: LazyLock<String> =
    LazyLock::new(|| std::env::var("KICK_CLIENT_ID").unwrap());

pub static KICK_CLIENT_SECRET: LazyLock<String> =
    LazyLock::new(|| std::env::var("KICK_CLIENT_SECRET").unwrap());

pub static TMDB_API_KEY: LazyLock<String> =
    LazyLock::new(|| std::env::var("TMDB_API_KEY").unwrap());

fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Archived days of logs to keep. 0 keeps them however old they are.
pub static LOG_RETENTION_DAYS: LazyLock<u64> =
    LazyLock::new(|| env_parse("LOG_RETENTION_DAYS", 14));

/// Most space archived logs may take together, in MB. 0 means no limit.
pub static LOG_RETENTION_MB: LazyLock<u64> = LazyLock::new(|| env_parse("LOG_RETENTION_MB", 500));

/// How many of the channel's most recent messages go into the chat prompt.
pub static CHAT_CONTEXT_MESSAGES: LazyLock<usize> =
    LazyLock::new(|| env_parse("CHAT_CONTEXT_MESSAGES", 20));

/// Main chat model. Was hardcoded in localai.rs.
pub static CHAT_MODEL: LazyLock<String> =
    LazyLock::new(|| std::env::var("CHAT_MODEL").unwrap_or_else(|_| "gemma4:26b".to_string()));

pub static CHAT_NUM_CTX: LazyLock<u64> = LazyLock::new(|| env_parse("CHAT_NUM_CTX", 8192));

pub static OLLAMA_TIMEOUT_SECS: LazyLock<u64> =
    LazyLock::new(|| env_parse("OLLAMA_TIMEOUT_SECS", 180));

/// Loudness music playback is normalized to, in LUFS (EBU R128). -16 sits a
/// little under YouTube/Spotify's -14 so music doesn't drown out voices.
/// Clamped to -30..=-5 where it's used.
pub static MUSIC_TARGET_LUFS: LazyLock<f64> =
    LazyLock::new(|| env_parse("MUSIC_TARGET_LUFS", -16.0));
