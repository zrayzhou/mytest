//! HTTP layer: token auth, health endpoint and task submission endpoint.

use std::sync::Arc;

use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{header::HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::ipc::Op;
use crate::WorkerPool;

/// Shared state injected into every handler and the auth middleware.
#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub pool: Arc<WorkerPool>,
}

#[derive(Debug, Deserialize)]
struct TaskBody {
    op: Op,
    payload: String,
}

#[derive(Debug, Serialize)]
struct HealthOut {
    status: &'static str,
    workers: usize,
}

#[derive(Debug, Serialize)]
struct TaskOut {
    task_id: String,
    worker_pid: u32,
    result: String,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorBody {
            error: message.into(),
        }),
    )
        .into_response()
}

/// Build the axum router with authentication applied to every route.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/tasks", post(tasks))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

/// Reject any request whose `X-Api-Token` does not match the configured token.
/// The token value is never logged.
async fn authenticate(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    let presented = headers
        .get("x-api-token")
        .and_then(|value| value.to_str().ok());
    match presented {
        Some(token) if token == state.config.test_user_token => next.run(request).await,
        _ => json_error(StatusCode::UNAUTHORIZED, "unauthorized"),
    }
}

/// Health check: reports how many workers are connected and ready.
async fn health(State(state): State<AppState>) -> Json<HealthOut> {
    Json(HealthOut {
        status: "ok",
        workers: state.pool.worker_count(),
    })
}

/// Submit a task. Malformed bodies (bad JSON, unknown op, missing fields)
/// yield a 400 with a JSON error body; an unavailable worker yields 503.
async fn tasks(State(state): State<AppState>, request: Request) -> Response {
    let body = match to_bytes(request.into_body(), 1024 * 1024).await {
        Ok(body) => body,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "invalid request body"),
    };

    let task: TaskBody = match serde_json::from_slice(&body) {
        Ok(task) => task,
        Err(err) => return json_error(StatusCode::BAD_REQUEST, format!("invalid request: {err}")),
    };

    match state.pool.dispatch(task.op, task.payload).await {
        Ok(response) if response.status == "ok" => (
            StatusCode::OK,
            Json(TaskOut {
                task_id: response.task_id,
                worker_pid: response.worker_pid,
                result: response.result,
            }),
        )
            .into_response(),
        Ok(response) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            response
                .error
                .unwrap_or_else(|| "worker returned an error".to_owned()),
        ),
        Err(err) => json_error(StatusCode::SERVICE_UNAVAILABLE, err.to_string()),
    }
}
