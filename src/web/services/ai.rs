//! Rin's persona and memories, for the web UI.

use actix_web::{HttpResponse, Responder, delete, get, post, put, web};
use serde::Deserialize;

use crate::ai::{memory, persona};

fn server_error(e: impl std::fmt::Display) -> HttpResponse {
    HttpResponse::InternalServerError().json(serde_json::json!({ "error": e.to_string() }))
}

fn bad_request(message: &str) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": message }))
}

fn persona_body() -> HttpResponse {
    match persona::stored() {
        Ok(stored) => HttpResponse::Ok().json(serde_json::json!({
            "persona": stored.as_ref().map_or_else(persona::config_default, |p| p.text.clone()),
            "custom": stored.is_some(),
            "updated_at": stored.map(|p| p.updated_at),
            "default": persona::config_default(),
            "max_chars": persona::MAX_PERSONA_CHARS,
        })),
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub struct PersonaRequest {
    pub persona: String,
}

#[get("/api/ai/persona")]
pub async fn get_persona() -> impl Responder {
    persona_body()
}

#[put("/api/ai/persona")]
pub async fn update_persona(body: web::Json<PersonaRequest>) -> impl Responder {
    let text = body.persona.trim();
    if text.is_empty() {
        return bad_request("The persona cannot be empty.");
    }
    if text.chars().count() > persona::MAX_PERSONA_CHARS {
        return bad_request("The persona is too long.");
    }
    if let Err(e) = persona::save(text) {
        return server_error(e);
    }
    log::info!(
        "Persona updated from the web UI ({} chars)",
        text.chars().count()
    );
    persona_body()
}

/// Goes back to the persona in config.toml.
#[delete("/api/ai/persona")]
pub async fn reset_persona() -> impl Responder {
    if let Err(e) = persona::reset() {
        return server_error(e);
    }
    log::info!("Persona reset to the config.toml default from the web UI");
    persona_body()
}

#[derive(Deserialize)]
pub struct MemoryRequest {
    pub title: String,
    pub content: String,
}

impl MemoryRequest {
    fn validate(&self) -> Result<(), &'static str> {
        let title = self.title.trim();
        let content = self.content.trim();
        if title.is_empty() || content.is_empty() {
            return Err("Both a title and content are required.");
        }
        if title.chars().count() > memory::MAX_TITLE_CHARS {
            return Err("The title is too long.");
        }
        if content.chars().count() > memory::MAX_CONTENT_CHARS {
            return Err("The content is too long.");
        }
        Ok(())
    }
}

#[get("/api/ai/memories")]
pub async fn get_memories() -> impl Responder {
    match memory::list() {
        Ok(memories) => HttpResponse::Ok().json(serde_json::json!({
            "count": memories.len(),
            "memories": memories,
        })),
        Err(e) => server_error(e),
    }
}

#[post("/api/ai/memories")]
pub async fn create_memory(body: web::Json<MemoryRequest>) -> impl Responder {
    if let Err(message) = body.validate() {
        return bad_request(message);
    }
    match memory::create(&body.title, &body.content, "web") {
        Ok(created) => HttpResponse::Ok().json(created),
        Err(e) => server_error(e),
    }
}

#[put("/api/ai/memories/{id}")]
pub async fn update_memory(
    id: web::Path<String>,
    body: web::Json<MemoryRequest>,
) -> impl Responder {
    if let Err(message) = body.validate() {
        return bad_request(message);
    }
    match memory::update(&id, &body.title, &body.content) {
        Ok(Some(updated)) => HttpResponse::Ok().json(updated),
        Ok(None) => {
            HttpResponse::NotFound().json(serde_json::json!({ "error": "Memory not found." }))
        }
        Err(e) => server_error(e),
    }
}

#[delete("/api/ai/memories/{id}")]
pub async fn delete_memory(id: web::Path<String>) -> impl Responder {
    match memory::delete(&id) {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({ "success": true })),
        Ok(false) => {
            HttpResponse::NotFound().json(serde_json::json!({ "error": "Memory not found." }))
        }
        Err(e) => server_error(e),
    }
}

#[cfg(test)]
mod tests {
    use actix_web::{App, http::StatusCode, test};
    use serde_json::{Value, json};

    #[actix_web::test]
    async fn persona_can_be_saved_and_reset() {
        crate::db::init_test_db();
        let app = test::init_service(
            App::new()
                .service(super::get_persona)
                .service(super::update_persona)
                .service(super::reset_persona),
        )
        .await;

        let initial: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::get().uri("/api/ai/persona").to_request(),
        )
        .await;
        assert_eq!(initial["custom"], false);
        assert_eq!(initial["persona"], initial["default"]);

        let saved: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::put()
                .uri("/api/ai/persona")
                .set_json(json!({ "persona": "  You are a butler.  " }))
                .to_request(),
        )
        .await;
        assert_eq!(saved["custom"], true);
        assert_eq!(saved["persona"], "You are a butler.");
        assert_eq!(crate::ai::persona::current(), "You are a butler.");

        let empty = test::call_service(
            &app,
            test::TestRequest::put()
                .uri("/api/ai/persona")
                .set_json(json!({ "persona": "   " }))
                .to_request(),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);

        let reset: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::delete()
                .uri("/api/ai/persona")
                .to_request(),
        )
        .await;
        assert_eq!(reset["custom"], false);
        assert_eq!(crate::ai::persona::current(), reset["default"]);
    }

    #[actix_web::test]
    async fn memories_support_create_update_and_delete() {
        crate::db::init_test_db();
        let app = test::init_service(
            App::new()
                .service(super::get_memories)
                .service(super::create_memory)
                .service(super::update_memory)
                .service(super::delete_memory),
        )
        .await;

        let created: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::post()
                .uri("/api/ai/memories")
                .set_json(json!({ "title": "web-test-note", "content": "Prefers Earl Grey" }))
                .to_request(),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["source"], "web");

        let updated: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::put()
                .uri(&format!("/api/ai/memories/{id}"))
                .set_json(json!({ "title": "web-test-note", "content": "Prefers Assam" }))
                .to_request(),
        )
        .await;
        assert_eq!(updated["content"], "Prefers Assam");

        let invalid = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/api/ai/memories")
                .set_json(json!({ "title": "", "content": "x" }))
                .to_request(),
        )
        .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

        let listed: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::get()
                .uri("/api/ai/memories")
                .to_request(),
        )
        .await;
        assert!(
            listed["memories"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == id.as_str())
        );

        let deleted = test::call_service(
            &app,
            test::TestRequest::delete()
                .uri(&format!("/api/ai/memories/{id}"))
                .to_request(),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::OK);
        let missing = test::call_service(
            &app,
            test::TestRequest::delete()
                .uri(&format!("/api/ai/memories/{id}"))
                .to_request(),
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
