//! Lightweight Streamable HTTP MCP server (`POST /mcp`).
//! Runs in the background alongside the native GPUI desktop window when enabled,
//! sharing live in-memory `SteamCateService` state with the GUI.

use crate::service::SteamCateService;
use anyhow::Result;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::Value;
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Clone)]
struct McpHttpState {
    service: Arc<SteamCateService>,
}

/// Build an Axum router serving the Streamable HTTP MCP endpoint at `POST /mcp`.
pub fn build_mcp_router(service: Arc<SteamCateService>) -> Router {
    Router::new()
        .route("/mcp", post(api_mcp_http))
        .with_state(McpHttpState { service })
}

async fn api_mcp_http(State(st): State<McpHttpState>, Json(body): Json<Value>) -> Response {
    if let Some(arr) = body.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            if let Some(resp) = crate::mcp::handle_mcp_jsonrpc(&st.service, item.clone()).await {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return (StatusCode::OK, Json(Value::Array(responses))).into_response();
    }
    match crate::mcp::handle_mcp_jsonrpc(&st.service, body).await {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Bind a dedicated fixed-port Streamable HTTP MCP endpoint (`http://127.0.0.1:{port}/mcp`)
/// sharing the live in-memory `SteamCateService` with the GPUI window.
pub async fn spawn_mcp_http_server(service: Arc<SteamCateService>, port: u16) -> Result<String> {
    let router = build_mcp_router(service);
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let url = format!("http://127.0.0.1:{}/mcp", port);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}
