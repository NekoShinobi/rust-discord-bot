//! The log viewer's API: the list of daily log files, and pages of entries
//! from one of them.

use actix_web::{HttpResponse, Responder, get, web};
use serde::Deserialize;
use std::io;
use std::path::PathBuf;

use crate::log_files::{self, LogQuery};

const DEFAULT_PAGE: usize = 500;
const LARGEST_PAGE: usize = 2000;

/// The folder the log endpoints read, given to the app as shared data.
#[derive(Clone, Debug)]
pub struct LogDir(pub PathBuf);

#[get("/api/logs/files")]
pub async fn get_log_files(dir: web::Data<LogDir>) -> impl Responder {
    let dir = dir.0.clone();
    let listed = web::block(move || log_files::list(&dir)).await;
    match listed {
        Ok(Ok(files)) => HttpResponse::Ok().json(serde_json::json!({
            "files": files,
            "retention_days": *crate::env::LOG_RETENTION_DAYS,
            "retention_mb": *crate::env::LOG_RETENTION_MB,
        })),
        Ok(Err(error)) => server_error(&error),
        Err(error) => HttpResponse::InternalServerError().json(serde_json::json!({
            "error": format!("Failed to list log files: {error}")
        })),
    }
}

#[derive(Debug, Deserialize)]
pub struct LogsParams {
    /// `current` (the default) or a day as YYYY-MM-DD.
    file: Option<String>,
    /// Page backwards from this byte offset; the end of the file if absent.
    before: Option<u64>,
    /// Return what was written after this byte offset instead, for a live view.
    after: Option<u64>,
    /// The file generation the `after` offset belongs to.
    generation: Option<u64>,
    limit: Option<usize>,
    /// Text to look for in any field.
    q: Option<String>,
    /// The lowest level to include: trace, debug, info, warn or error.
    level: Option<String>,
}

#[get("/api/logs")]
pub async fn get_logs(dir: web::Data<LogDir>, params: web::Query<LogsParams>) -> impl Responder {
    let params = params.into_inner();
    let id = params
        .file
        .clone()
        .unwrap_or_else(|| log_files::CURRENT_ID.to_string());
    let Some(path) = log_files::resolve(&dir.0, &id) else {
        return HttpResponse::BadRequest().json(serde_json::json!({
            "error": "file must be \"current\" or a day as YYYY-MM-DD"
        }));
    };
    let query = LogQuery::new(params.q.as_deref(), params.level.as_deref());
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, LARGEST_PAGE);

    let page = web::block(move || match params.after {
        Some(after) => log_files::read_after(&path, after, params.generation, &query),
        None => log_files::read_before(&path, params.before, limit, &query),
    })
    .await;

    match page {
        Ok(Ok(page)) => HttpResponse::Ok().json(page),
        Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => {
            HttpResponse::NotFound().json(serde_json::json!({
                "error": format!("No log file for {id}; it may have passed the retention limit.")
            }))
        }
        Ok(Err(error)) => server_error(&error),
        Err(error) => HttpResponse::InternalServerError().json(serde_json::json!({
            "error": format!("Failed to read the log file: {error}")
        })),
    }
}

fn server_error(error: &io::Error) -> HttpResponse {
    HttpResponse::InternalServerError().json(serde_json::json!({
        "error": format!("Failed to read the log folder: {error}")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{App, test};
    use serde_json::Value;
    use std::fs;
    use std::io::Write;
    use std::path::Path;

    fn log_line(message: &str) -> String {
        serde_json::json!({
            "schema_version": 1,
            "timestamp": "2026-12-11T00:00:00.000Z",
            "level": "INFO",
            "target": "test",
            "module_path": null,
            "file": null,
            "line": null,
            "message_type": "text",
            "message": message,
        })
        .to_string()
    }

    fn log_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rust-discord-bot-log-api-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("bot.log"), format!("{}\n", log_line("today"))).unwrap();
        let archived: Vec<String> = (0..5)
            .map(|index| log_line(&format!("old {index}")))
            .collect();
        fs::write(dir.join("bot-2026-12-10.log"), archived.join("\n") + "\n").unwrap();
        dir
    }

    async fn get_json(dir: &Path, uri: &str) -> (u16, Value) {
        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(LogDir(dir.to_path_buf())))
                .service(get_log_files)
                .service(get_logs),
        )
        .await;
        let response =
            test::call_service(&app, test::TestRequest::get().uri(uri).to_request()).await;
        let status = response.status().as_u16();
        (status, test::read_body_json(response).await)
    }

    fn messages(body: &Value) -> Vec<&str> {
        body["logs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["message"].as_str().unwrap())
            .collect()
    }

    #[actix_web::test]
    async fn lists_today_first_then_archived_days() {
        let dir = log_dir();
        let (status, body) = get_json(&dir, "/api/logs/files").await;
        assert_eq!(status, 200);
        let ids: Vec<&str> = body["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["current", "2026-12-10"]);
    }

    #[actix_web::test]
    async fn pages_through_an_archived_day() {
        let dir = log_dir();
        let (status, newest) = get_json(&dir, "/api/logs?file=2026-12-10&limit=2").await;
        assert_eq!(status, 200);
        assert_eq!(messages(&newest), ["old 3", "old 4"]);

        let before = newest["next_before"].as_u64().unwrap();
        let (_, older) = get_json(
            &dir,
            &format!("/api/logs?file=2026-12-10&limit=10&before={before}"),
        )
        .await;
        assert_eq!(messages(&older), ["old 0", "old 1", "old 2"]);
        assert!(older["next_before"].is_null());
    }

    #[actix_web::test]
    async fn follows_today_with_after() {
        let dir = log_dir();
        let (_, first) = get_json(&dir, "/api/logs").await;
        assert_eq!(messages(&first), ["today"]);

        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(dir.join("bot.log"))
            .unwrap();
        writeln!(file, "{}", log_line("later")).unwrap();
        let uri = format!(
            "/api/logs?after={}&generation={}",
            first["end"], first["generation"]
        );
        let (_, next) = get_json(&dir, &uri).await;
        assert_eq!(messages(&next), ["later"]);
        assert_eq!(next["reset"], false);
    }

    #[actix_web::test]
    async fn rejects_paths_and_reports_missing_days() {
        let dir = log_dir();
        let (status, _) = get_json(&dir, "/api/logs?file=..%2Fconfig.toml").await;
        assert_eq!(status, 400);
        let (status, _) = get_json(&dir, "/api/logs?file=2026-01-01").await;
        assert_eq!(status, 404);
    }
}
