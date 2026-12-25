use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::error::CoreError;
use crate::manager::AppState;

pub const DEFAULT_API_ADDR: &str = "127.0.0.1:5050";

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub q: Option<String>,
}

struct ApiError(CoreError);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            CoreError::NotFound(_) => StatusCode::NOT_FOUND,
            CoreError::AlreadyRunning(_) => StatusCode::CONFLICT,
            CoreError::BadRequest(_) | CoreError::InvalidProxy(_) | CoreError::Json(_) => {
                StatusCode::BAD_REQUEST
            }
            CoreError::ProxyCheck(_) | CoreError::ProxyForwarder(_) => StatusCode::BAD_GATEWAY,
            CoreError::BinaryNotFound(_) => StatusCode::PRECONDITION_FAILED,
            CoreError::Io(_) | CoreError::Database(_) | CoreError::JobObject(_) | CoreError::ProfileDir(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}

impl From<CoreError> for ApiError {
    fn from(value: CoreError) -> Self {
        Self(value)
    }
}

/// Builds the local loopback REST API router for QA automation.
pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/profiles", get(list_profiles))
        .route("/api/profiles/{id}/start", post(start_profile))
        .route("/api/profiles/{id}/stop", post(stop_profile))
        .route("/api/profiles/{id}/cookies/import", post(import_cookies))
        .route("/api/profiles/{id}/cookies/export", get(export_cookies))
        .with_state(state)
}

/// Starts the `axum` local HTTP server strictly on a loopback address (default `127.0.0.1:5050`).
pub async fn serve_local_api(state: AppState, bind_addr: &str) -> Result<(), std::io::Error> {
    let listener = TcpListener::bind(bind_addr).await?;
    let router = build_router(state);
    axum::serve(listener, router).await
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "bind": state.api_bind_addr,
    }))
}

async fn list_profiles(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let items = state.list_profiles_with_status(query.q.as_deref()).await?;
    Ok(Json(json!({ "profiles": items })))
}

async fn start_profile(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let res = state.start_profile(&id).await?;
    Ok(Json(serde_json::to_value(res).unwrap_or_else(|_| json!({ "status": "running" }))))
}

async fn stop_profile(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    state.stop_profile(&id).await?;
    Ok(Json(json!({ "id": id, "status": "stopped" })))
}

async fn import_cookies(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let count = state.import_cookies(&id, &payload)?;
    Ok(Json(json!({ "id": id, "imported": count })))
}

async fn export_cookies(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let data = state.export_cookies(&id)?;
    Ok(Json(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{CreateProfileInput, Database};
    use std::path::PathBuf;
    use std::sync::Arc;
    use uuid::Uuid;

    #[tokio::test]
    async fn api_serves_profiles_and_cookie_roundtrip() {
        let dir = std::env::temp_dir().join(format!("browser_core_api_{}", Uuid::new_v4()));
        let db = Arc::new(Database::open_in_memory().unwrap());
        let state = AppState::new(
            db,
            dir.clone(),
            PathBuf::from("nonexistent.exe"),
            "127.0.0.1:0".into(),
        )
        .unwrap();

        let created = state
            .create_profile(CreateProfileInput {
                name: "API Test".into(),
                proxy: None,
                tags: vec!["qa".into()],
                notes: "".into(),
                humanize: false,
                config: None,
                cookies: None,
            })
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_router(state);
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let list_resp: Value = client
            .get(format!("http://{addr}/api/profiles"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list_resp["profiles"][0]["id"], created.id);
        assert_eq!(list_resp["profiles"][0]["status"], "stopped");

        let cookies = json!([{ "name": "session", "value": "abc123", "domain": "example.com" }]);
        let imp_resp: Value = client
            .post(format!("http://{addr}/api/profiles/{}/cookies/import", created.id))
            .json(&cookies)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(imp_resp["imported"], 1);

        let exp_resp: Value = client
            .get(format!("http://{addr}/api/profiles/{}/cookies/export", created.id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(exp_resp[0]["name"], "session");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
