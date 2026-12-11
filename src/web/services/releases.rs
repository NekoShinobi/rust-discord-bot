// Dashboard comparing the local Shoko library against releases.moe (SeaDex) so
// mismatches between what's on disk and the recommended releases are easy to spot.
use actix_web::{HttpResponse, Responder, get, post};
use serde::Serialize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::anime::{releases_moe, shoko};
use crate::env::SHOKO_SERVER_URL;

#[derive(Debug, Clone, Serialize)]
struct ReleaseOption {
    release_group: Option<String>,
    tracker: String,
    url: String,
    dual_audio: bool,
}

impl From<&releases_moe::Torrent> for ReleaseOption {
    fn from(tr: &releases_moe::Torrent) -> Self {
        ReleaseOption {
            release_group: tr.release_group.clone(),
            tracker: tr.tracker.clone(),
            url: tr.url.clone(),
            dual_audio: tr.dual_audio,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct CurrentGroup {
    name: String,
    sources: Vec<String>,
    /// True when this group name matches a recommended (Best or Alt) release on
    /// releases.moe, but none of the sources we have for it (e.g. `Web`) overlap with
    /// what that recommended release is guessed to be (e.g. `BluRay`) — the same group
    /// can legitimately release both, and only one of them is the one being recommended.
    source_mismatch: bool,
    /// True when this group's name doesn't match any recommended release, but one of
    /// our sources (BluRay/Web/etc) lines up with a recommended release's guessed
    /// source anyway. Some groups tag their releases under more than one name (e.g.
    /// `MTBB` vs `Motbob`, `smol` vs `smolkitten`), so a name mismatch alone doesn't
    /// rule out this being the same underlying release.
    likely_matched: bool,
}

#[derive(Debug, Clone, Serialize)]
struct SeriesRelease {
    shoko_series_id: u32,
    name: String,
    anidb_id: u32,
    anilist_id: Option<u32>,
    shoko_url: String,
    releases_moe_url: Option<String>,
    current_release_groups: Vec<CurrentGroup>,
    has_entry: bool,
    notes: String,
    best: Vec<ReleaseOption>,
    alt: Vec<ReleaseOption>,
}

fn build_current_group(
    current: shoko::CurrentRelease,
    entry: Option<&releases_moe::Entry>,
) -> CurrentGroup {
    let current_name = current.group.to_lowercase();

    let all_recommended: Vec<&releases_moe::Torrent> = entry
        .map(|e| e.best().into_iter().chain(e.alt()).collect())
        .unwrap_or_default();

    // Only worth checking source when the group name itself already matches a
    // recommended release on releases.moe — otherwise it's already a plain group
    // mismatch and the source doesn't change that.
    let matching_recommended: Vec<&&releases_moe::Torrent> = all_recommended
        .iter()
        .filter(|tr| {
            tr.release_group
                .as_deref()
                .map(|g| g.to_lowercase() == current_name)
                .unwrap_or(false)
        })
        .collect();

    let recommended_sources: Vec<&'static str> = matching_recommended
        .iter()
        .filter_map(|tr| tr.guess_source())
        .collect();

    // Only flag a mismatch when we could actually determine a recommended source to
    // compare against — otherwise we'd rather say nothing than guess wrong.
    let source_mismatch = !recommended_sources.is_empty()
        && !current
            .sources
            .iter()
            .any(|s| recommended_sources.contains(&s.as_str()));

    // The name doesn't match anything recommended, but keep comparing the actual
    // files: if our source overlaps with *any* recommended release's guessed source,
    // this is likely the same release under a different group tag rather than a
    // genuine mismatch.
    let likely_matched = matching_recommended.is_empty()
        && all_recommended
            .iter()
            .filter_map(|tr| tr.guess_source())
            .any(|src| current.sources.iter().any(|s| s.as_str() == src));

    CurrentGroup {
        name: current.group,
        sources: current.sources,
        source_mismatch,
        likely_matched,
    }
}

struct DashboardCache {
    computed_at: chrono::DateTime<chrono::Utc>,
    entries: Vec<SeriesRelease>,
}

static CACHE: OnceLock<std::sync::RwLock<Option<DashboardCache>>> = OnceLock::new();
static LAST_ERROR: OnceLock<std::sync::RwLock<Option<String>>> = OnceLock::new();
static COMPUTING: AtomicBool = AtomicBool::new(false);

fn cache_lock() -> &'static std::sync::RwLock<Option<DashboardCache>> {
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

fn error_lock() -> &'static std::sync::RwLock<Option<String>> {
    LAST_ERROR.get_or_init(|| std::sync::RwLock::new(None))
}

async fn compute_dashboard() -> Result<Vec<SeriesRelease>, crate::Error> {
    shoko::initialize_anime_map().await;
    releases_moe::ensure_fresh().await?;
    let series_list = shoko::list_all_series().await?;

    // Keep each series' releases.moe entry around alongside its (not yet fetched)
    // current release, so the source-mismatch check has both sides once the Shoko
    // lookup below comes back.
    let mut results: Vec<SeriesRelease> = Vec::with_capacity(series_list.len());
    let mut entries: Vec<Option<releases_moe::Entry>> = Vec::with_capacity(series_list.len());

    for series in series_list {
        let anidb_id = series.ids.anidb;
        let anilist_id = shoko::get_anime_ids(anidb_id).and_then(|ids| ids.anilist_id);
        let entry = anilist_id.and_then(releases_moe::lookup);

        results.push(SeriesRelease {
            shoko_series_id: series.ids.id,
            name: series.name,
            anidb_id,
            anilist_id,
            shoko_url: format!(
                "{}/webui/collection/series/{}/overview",
                &*SHOKO_SERVER_URL, series.ids.id
            ),
            releases_moe_url: anilist_id.map(releases_moe::entry_url),
            current_release_groups: Vec::new(),
            has_entry: entry.is_some(),
            notes: entry.as_ref().map(|e| e.notes.clone()).unwrap_or_default(),
            best: entry
                .as_ref()
                .map(|e| e.best().into_iter().map(ReleaseOption::from).collect())
                .unwrap_or_default(),
            alt: entry
                .as_ref()
                .map(|e| e.alt().into_iter().map(ReleaseOption::from).collect())
                .unwrap_or_default(),
        });
        entries.push(entry);
    }

    // Bound concurrent requests to the (usually local) Shoko server so a few-hundred
    // series library doesn't fire that many simultaneous requests at it.
    const CONCURRENCY: usize = 10;
    let series_ids: Vec<u32> = results.iter().map(|r| r.shoko_series_id).collect();
    for chunk in (0..results.len()).collect::<Vec<_>>().chunks(CONCURRENCY) {
        let mut set = tokio::task::JoinSet::new();
        for &idx in chunk {
            let series_id = series_ids[idx];
            set.spawn(async move { (idx, shoko::get_current_releases(series_id).await) });
        }

        while let Some(joined) = set.join_next().await {
            match joined {
                Ok((idx, Ok(current))) => {
                    let entry = entries[idx].as_ref();
                    results[idx].current_release_groups = current
                        .into_iter()
                        .map(|c| build_current_group(c, entry))
                        .collect();
                }
                Ok((idx, Err(e))) => {
                    log::warn!(
                        "Failed to get current release groups for series {}: {}",
                        series_ids[idx],
                        e
                    );
                }
                Err(e) => log::warn!("release group fetch task panicked: {}", e),
            }
        }
    }

    Ok(results)
}

fn spawn_refresh() -> bool {
    if COMPUTING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        tokio::spawn(async {
            match compute_dashboard().await {
                Ok(entries) => {
                    *cache_lock().write().unwrap() = Some(DashboardCache {
                        computed_at: chrono::Utc::now(),
                        entries,
                    });
                    *error_lock().write().unwrap() = None;
                }
                Err(e) => {
                    log::error!("Failed to compute Shoko/releases.moe dashboard: {}", e);
                    *error_lock().write().unwrap() = Some(e.to_string());
                }
            }
            COMPUTING.store(false, Ordering::SeqCst);
        });
        true
    } else {
        false
    }
}

#[get("/api/shoko-releases")]
pub async fn get_shoko_releases() -> impl Responder {
    let cache = cache_lock().read().unwrap();
    let error = error_lock().read().unwrap().clone();

    match &*cache {
        Some(c) => HttpResponse::Ok().json(serde_json::json!({
            "status": if COMPUTING.load(Ordering::SeqCst) { "refreshing" } else { "ready" },
            "computed_at": c.computed_at.to_rfc3339(),
            "series": c.entries,
            "count": c.entries.len(),
            "error": error,
        })),
        None => {
            drop(cache);
            spawn_refresh();
            HttpResponse::Ok().json(serde_json::json!({
                "status": "computing",
                "series": [],
                "count": 0,
                "error": error,
            }))
        }
    }
}

#[post("/api/shoko-releases/refresh")]
pub async fn refresh_shoko_releases() -> impl Responder {
    let started = spawn_refresh();
    HttpResponse::Ok().json(serde_json::json!({
        "status": if started { "started" } else { "already_running" }
    }))
}
