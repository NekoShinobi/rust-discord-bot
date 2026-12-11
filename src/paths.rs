//! Where the bot keeps the files it needs across restarts.
//!
//! `CONFIG_DIR` holds config.toml, storage.db, the logs folder and the
//! downloaded anime-list caches. It defaults to the working directory; the
//! justfile and compose files point it at a `config` folder, and the production
//! image sets it to /config, so one mount holds all of the bot's state and /app
//! keeps only the binary and the web UI. The clip scratch folder stays in the
//! working directory.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const CONFIG_FILE: &str = "config.toml";
pub const DATABASE_FILE: &str = "storage.db";

static CONFIG_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    std::env::var_os("CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
});

/// The path of `name` inside the config directory.
pub fn in_config_dir(name: &str) -> PathBuf {
    CONFIG_DIR.join(name)
}

/// The folder of daily log files.
pub fn log_dir() -> PathBuf {
    CONFIG_DIR.join("logs")
}

/// Refuses to start when config.toml or storage.db is in the working directory
/// but not in the config directory, as in a container that still mounts them
/// into /app. Starting anyway would create a new, empty database.
pub fn check_for_stranded_files() -> miette::Result<()> {
    let working_dir = std::env::current_dir()
        .map_err(|error| miette::miette!("Failed to read the working directory: {error}"))?;
    let stranded = stranded_files(&CONFIG_DIR, &working_dir);
    if stranded.is_empty() {
        return Ok(());
    }
    Err(miette::miette!(
        "Found {} in {} but not in {}, where the bot reads them now. Move them there. \
         In Docker, mount a folder at /config instead of mounting the files into /app.",
        stranded.join(" and "),
        working_dir.display(),
        CONFIG_DIR.display(),
    ))
}

fn stranded_files(config_dir: &Path, working_dir: &Path) -> Vec<&'static str> {
    [CONFIG_FILE, DATABASE_FILE]
        .into_iter()
        .filter(|name| !config_dir.join(name).exists() && working_dir.join(name).exists())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rust-discord-bot-paths-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_left_in_the_working_directory_are_reported() {
        let config_dir = scratch_dir("config");
        let working_dir = scratch_dir("work");
        std::fs::write(working_dir.join(DATABASE_FILE), b"").unwrap();
        std::fs::write(working_dir.join(CONFIG_FILE), b"").unwrap();

        assert_eq!(
            stranded_files(&config_dir, &working_dir),
            [CONFIG_FILE, DATABASE_FILE]
        );
    }

    #[test]
    fn files_already_in_the_config_directory_are_fine() {
        let config_dir = scratch_dir("config");
        let working_dir = scratch_dir("work");
        for name in [CONFIG_FILE, DATABASE_FILE] {
            std::fs::write(config_dir.join(name), b"").unwrap();
            std::fs::write(working_dir.join(name), b"").unwrap();
        }

        assert!(stranded_files(&config_dir, &working_dir).is_empty());
    }

    #[test]
    fn a_fresh_install_has_nothing_stranded() {
        let config_dir = scratch_dir("config");
        let working_dir = scratch_dir("work");

        assert!(stranded_files(&config_dir, &working_dir).is_empty());
    }
}
