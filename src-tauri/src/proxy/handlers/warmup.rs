//! 内部预热端点 `/internal/warmup`：确认 agy 进程、登录与模型可用，仅供本机调用。

use axum::{
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Deserialize)]
pub struct WarmupRequest {
    pub model: String,
    /// 为 true 时真正生成一次内容（会消耗额度）；默认只检查登录与模型是否可用
    #[serde(default)]
    pub probe_intent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmupResponse {
    pub success: bool,
    pub message: String,
    pub duration_ms: u64,
    pub status: u16,
}

pub async fn handle_warmup(Json(req): Json<WarmupRequest>) -> Response {
    let started = Instant::now();
    let (status, message) = match crate::proxy::acp::warm_up(&req.model, req.probe_intent).await {
        Ok(()) => (StatusCode::OK, format!("{} is ready", req.model)),
        Err(e) => (
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
            e.message,
        ),
    };
    let body = WarmupResponse {
        success: status.is_success(),
        message,
        duration_ms: started.elapsed().as_millis() as u64,
        status: status.as_u16(),
    };
    (status, Json(body)).into_response()
}
