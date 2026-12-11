// Typed client for the releases.moe (SeaDex) public API. The service is backed by
// PocketBase; entries are keyed by AniList ID and expand into their candidate torrents.
//
// Rather than looking entries up one AniList ID at a time, `ensure_fresh` pulls the
// whole (complete-only) entry list, paginated at 1 request/second, and caches it
// in memory and on disk for a day before it's allowed to re-fetch.
use std::collections::HashMap;
use std::fs;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::{Error, HTTP_CLIENT};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TorrentFile {
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Torrent {
    pub id: String,
    pub release_group: Option<String>,
    pub tracker: String,
    pub url: String,
    pub is_best: bool,
    pub dual_audio: bool,
    #[serde(default)]
    files: Vec<TorrentFile>,
}

impl Torrent {
    /// Best-effort guess at the video source (BluRay/Web/DVD/TV) from this torrent's
    /// file names, since releases.moe doesn't expose a structured source field. Used
    /// to catch the case where the release group matches but the source doesn't (e.g.
    /// a Web release when the recommended release is a BluRay from the same group).
    pub fn guess_source(&self) -> Option<&'static str> {
        let joined: String = self
            .files
            .iter()
            .map(|f| f.name.to_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        if joined.is_empty() {
            return None;
        }

        let has_word = |word: &str| {
            joined
                .split(|c: char| !c.is_alphanumeric())
                .any(|token| token == word)
        };

        if joined.replace('-', "").contains("bluray") || has_word("bd") || has_word("bdrip") {
            Some("BluRay")
        } else if has_word("web") || has_word("webdl") || has_word("webrip") {
            Some("Web")
        } else if has_word("dvd") {
            Some("DVD")
        } else if has_word("tv") || joined.contains("hdtv") {
            Some("TV")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Expand {
    #[serde(default)]
    trs: Vec<Torrent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    #[serde(rename = "alID")]
    pub al_id: u32,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub comparison: String,
    #[serde(default)]
    expand: Expand,
}

impl Entry {
    pub fn best(&self) -> Vec<&Torrent> {
        self.expand.trs.iter().filter(|tr| tr.is_best).collect()
    }

    pub fn alt(&self) -> Vec<&Torrent> {
        self.expand.trs.iter().filter(|tr| !tr.is_best).collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntriesPage {
    total_pages: u32,
    items: Vec<Entry>,
}

/// The public releases.moe page for this AniList entry.
pub fn entry_url(al_id: u32) -> String {
    format!("https://releases.moe/{}", al_id)
}

const REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60 * 24);
const PAGE_SIZE: u32 = 500;
const REQUEST_SPACING: Duration = Duration::from_secs(1);

async fn fetch_all_entries() -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    let mut page = 1;

    loop {
        log::info!("Fetching releases.moe entries page {}", page);
        let resp = HTTP_CLIENT
            .get()
            .unwrap()
            .get(format!(
                "https://releases.moe/api/collections/entries/records?expand=trs&filter=incomplete=false&perPage={}&page={}",
                PAGE_SIZE, page
            ))
            .send()
            .await?;

        let text = resp.text().await?;
        let mut parsed: EntriesPage = serde_json::from_str(&text)?;
        entries.append(&mut parsed.items);

        if page >= parsed.total_pages {
            break;
        }
        page += 1;
        tokio::time::sleep(REQUEST_SPACING).await;
    }

    Ok(entries)
}

fn disk_cache_path() -> std::path::PathBuf {
    crate::paths::in_config_dir("seadex-entries.json")
}

fn is_disk_cache_fresh() -> bool {
    fs::metadata(disk_cache_path())
        .and_then(|meta| meta.modified())
        .map(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .unwrap_or(REFRESH_INTERVAL + Duration::from_secs(1))
                < REFRESH_INTERVAL
        })
        .unwrap_or(false)
}

fn load_from_disk() -> Option<Vec<Entry>> {
    let data = fs::read(disk_cache_path()).ok()?;
    serde_json::from_slice(&data).ok()
}

struct SeaDexCache {
    entries: HashMap<u32, Entry>,
    loaded_at: SystemTime,
}

static CACHE: OnceLock<std::sync::RwLock<Option<SeaDexCache>>> = OnceLock::new();
static REFRESHING: AtomicBool = AtomicBool::new(false);

fn cache_lock() -> &'static std::sync::RwLock<Option<SeaDexCache>> {
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

fn is_memory_cache_fresh() -> bool {
    cache_lock()
        .read()
        .unwrap()
        .as_ref()
        .map(|c| c.loaded_at.elapsed().unwrap_or(REFRESH_INTERVAL) < REFRESH_INTERVAL)
        .unwrap_or(false)
}

fn store(entries: Vec<Entry>) {
    let entries = entries.into_iter().map(|e| (e.al_id, e)).collect();
    *cache_lock().write().unwrap() = Some(SeaDexCache {
        entries,
        loaded_at: SystemTime::now(),
    });
}

/// Make sure the releases.moe entry cache is populated and no more than a day old.
/// Refetches the whole (paginated) entry list at most once a day, at 1 request/second.
pub async fn ensure_fresh() -> Result<(), Error> {
    if is_memory_cache_fresh() {
        return Ok(());
    }

    if REFRESHING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        // Another task is already refreshing; serve whatever is cached (possibly none yet).
        return Ok(());
    }

    let result = async {
        if is_disk_cache_fresh()
            && let Some(entries) = load_from_disk()
        {
            log::info!(
                "Loaded {} releases.moe entries from disk cache",
                entries.len()
            );
            store(entries);
            return Ok(());
        }

        let entries = fetch_all_entries().await?;
        log::info!("Fetched {} releases.moe entries", entries.len());
        if let Ok(bytes) = serde_json::to_vec(&entries) {
            let _ = fs::write(disk_cache_path(), bytes);
        }
        store(entries);
        Ok(())
    }
    .await;

    REFRESHING.store(false, Ordering::SeqCst);
    result
}

/// Look up the cached SeaDex entry for an AniList ID. Call `ensure_fresh` first;
/// returns `None` if there's no tracked (complete) entry for this anime.
pub fn lookup(al_id: u32) -> Option<Entry> {
    cache_lock()
        .read()
        .unwrap()
        .as_ref()
        .and_then(|c| c.entries.get(&al_id).cloned())
}
