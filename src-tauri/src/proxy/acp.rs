//! ACP 上游：启用后所有上游请求改由官方 `agy acp` 进程完成，单账号，不经过账号池。
//!
//! 接入点只有两个，四个协议适配器因此无需感知：
//! - `TokenManager` 选号时返回 [`credentials`] 的占位凭据；
//! - `UpstreamClient` 发请求前转入 [`call`]。
//!
//! 启用期间任何失败都原样返回给客户端，绝不回落到 OAuth 直连。

use crate::proxy::config::AcpConfig;
use crate::proxy::upstream::client::UpstreamCallResult;
use acp_bridge::{Bridge, BridgeConfig, BridgeError, BridgeStatus, ImageBackend};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;

/// 日志与响应头里代表 agy 当前登录账号的占位标识。
const ACCOUNT: &str = "agy-acp";

/// 图片接口的默认模型名。agy 用内置工具生图，目录里没有对应模型，需要单独列给客户端。
pub const IMAGE_MODEL: &str = "gemini-3.1-flash-image";

struct Upstream {
    config: BridgeConfig,
    /// 本地服务启动失败时保留错误，使后续请求得到明确原因而不是被当成未启用。
    bridge: Result<Arc<Bridge>, BridgeError>,
    images: Arc<ImageBackend>,
}

static ACTIVE: RwLock<Option<Arc<Upstream>>> = RwLock::new(None);

fn active() -> Option<Arc<Upstream>> {
    ACTIVE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

pub fn is_enabled() -> bool {
    active().is_some()
}

/// 按配置启用、停用或重建 ACP 上游；配置未变时不动正在运行的进程。
pub async fn configure(config: &AcpConfig) -> Result<(), String> {
    let wanted = if config.enabled {
        Some(bridge_config(config)?)
    } else {
        None
    };
    let current = active();
    let unchanged = match (&current, &wanted) {
        (Some(upstream), Some(wanted)) => upstream.config == *wanted && upstream.bridge.is_ok(),
        (None, None) => true,
        _ => false,
    };
    if unchanged {
        return Ok(());
    }

    let next = match wanted {
        Some(config) => {
            let bridge = Bridge::start(config.clone()).await;
            if let Err(e) = &bridge {
                tracing::error!("[ACP] Failed to start the local bridge: {}", e);
            }
            Some(Arc::new(Upstream {
                images: ImageBackend::new(config.clone()),
                config,
                bridge,
            }))
        }
        None => None,
    };
    *ACTIVE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = next.clone();

    if let Some(previous) = current {
        previous.images.shutdown().await;
        if let Ok(bridge) = &previous.bridge {
            bridge.shutdown().await;
        }
    }
    match next {
        // agy 冷启动要数秒，提前拉起，避免由第一个用户请求承担。
        Some(_) => {
            tracing::info!("[ACP] Upstream switched to agy; the account pool is bypassed");
            tokio::spawn(async {
                let status = status().await;
                match status.error {
                    Some(error) => tracing::warn!("[ACP] agy is not ready: {}", error),
                    None => tracing::info!(
                        "[ACP] agy {} is ready with {} models",
                        status.agy_version.unwrap_or_default(),
                        status.models.len()
                    ),
                }
            });
        }
        None => tracing::info!("[ACP] Upstream switched back to the account pool"),
    }
    Ok(())
}

fn bridge_config(config: &AcpConfig) -> Result<BridgeConfig, String> {
    let explicit = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let root = crate::modules::account::get_data_dir()?.join("acp");
    Ok(BridgeConfig {
        agy_path: explicit(&config.agy_path).unwrap_or_else(|| PathBuf::from("agy")),
        gemini_dir: explicit(&config.gemini_dir).unwrap_or_else(|| root.join("gemini")),
        work_dir: root.join("work"),
    })
}

/// 选号结果的占位凭据：`(access_token, project_id, email, account_id, wait_ms)`。
pub fn credentials() -> Option<(String, String, String, String, u64)> {
    is_enabled().then(|| {
        (
            String::new(),
            ACCOUNT.to_string(),
            ACCOUNT.to_string(),
            ACCOUNT.to_string(),
            0,
        )
    })
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AcpStatus {
    pub enabled: bool,
    pub running: bool,
    pub logged_in: bool,
    pub agy_version: Option<String>,
    pub models: Vec<String>,
    /// 未登录时给出可直接执行的登录命令
    pub login_command: Option<String>,
    pub error: Option<String>,
}

/// 查询状态；已启用但进程未运行时会顺带拉起。
pub async fn status() -> AcpStatus {
    let Some(upstream) = active() else {
        return AcpStatus::default();
    };
    let status = match &upstream.bridge {
        Ok(bridge) => bridge.status().await,
        Err(e) => BridgeStatus {
            error: Some(e.message.clone()),
            ..BridgeStatus::default()
        },
    };
    AcpStatus {
        enabled: true,
        running: status.running,
        logged_in: status.logged_in,
        agy_version: status.agy_version,
        models: status.models,
        login_command: (status.running && !status.logged_in)
            .then(|| upstream.config.login_command()),
        error: status.error,
    }
}

/// 音频接口的默认模型名在 agy 里不存在时，改用目录中第一个模型的低档位。
pub async fn transcription_model(resolved: String) -> String {
    let Some(Ok(bridge)) = active().map(|u| u.bridge.clone()) else {
        return resolved;
    };
    if bridge.resolve_model(&resolved).await.is_ok() {
        return resolved;
    }
    match bridge.status().await.models.first() {
        Some(first) => format!("{first}-low"),
        None => resolved,
    }
}

/// 把思考档位并入模型名：agy 只认“模型 + 档位”，名称后缀是两者之间最明确的表达。
pub fn route_model(model: &str, effort: Option<&str>) -> String {
    let has_level = model.rsplit_once('-').is_some_and(|(_, last)| {
        matches!(
            last,
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
        )
    });
    match effort.map(str::trim).filter(|e| !e.is_empty()) {
        Some(effort) if !has_level && effort != "default" => {
            format!("{model}-{}", effort.to_ascii_lowercase())
        }
        _ => model.to_string(),
    }
}

/// 代替 v1internal 调用。未启用时返回 `None`，由调用方继续走原有路径。
pub async fn call(method: &str, body: &Value) -> Option<Result<UpstreamCallResult, String>> {
    let upstream = active()?;
    let started = Instant::now();
    let response = match upstream.respond(method, body).await {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!("[ACP] {} failed with {}: {}", method, e.status, e.message);
            json_response(e.status, &e.to_google_error())
        }
    };
    Some(Ok(UpstreamCallResult {
        response: rquest::Response::from(response),
        fallback_attempts: Vec::new(),
        effective_attempt_start: started,
    }))
}

impl Upstream {
    async fn respond(
        &self,
        method: &str,
        body: &Value,
    ) -> Result<axum::http::Response<rquest::Body>, BridgeError> {
        let bridge = self.bridge.as_ref().map_err(Clone::clone)?;
        match method {
            "streamGenerateContent" if is_image_request(body) => {
                let image = self.images.generate(body).await?;
                Ok(sse_response(rquest::Body::from(format!(
                    "data: {image}\n\n"
                ))))
            }
            "generateContent" if is_image_request(body) => {
                Ok(json_response(200, &self.images.generate(body).await?))
            }
            "streamGenerateContent" => {
                let stream = bridge.generate(body).await?.into_sse();
                Ok(sse_response(rquest::Body::wrap_stream(stream)))
            }
            "generateContent" => Ok(json_response(200, &bridge.generate_once(body).await?)),
            other => Err(BridgeError::new(
                501,
                format!("{other} is not supported by the ACP upstream"),
            )),
        }
    }
}

fn is_image_request(body: &Value) -> bool {
    body.get("requestType").and_then(Value::as_str) == Some("image_gen")
}

fn json_response(status: u16, body: &Value) -> axum::http::Response<rquest::Body> {
    build_response(status, "application/json", body.to_string().into())
}

fn sse_response(body: rquest::Body) -> axum::http::Response<rquest::Body> {
    build_response(200, "text/event-stream", body)
}

fn build_response(
    status: u16,
    content_type: &'static str,
    body: rquest::Body,
) -> axum::http::Response<rquest::Body> {
    let mut response = axum::http::Response::new(body);
    *response.status_mut() =
        axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY);
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static(content_type),
    );
    response
}

/// 预热：确认进程、登录与模型可用。只有显式测活才真正生成一次，避免定时预热消耗额度。
pub async fn warm_up(model: &str, probe: bool) -> Option<Result<(), BridgeError>> {
    let upstream = active()?;
    let run = async {
        let bridge = upstream.bridge.as_ref().map_err(Clone::clone)?;
        bridge.resolve_model(model).await?;
        if probe {
            let body = json!({
                "model": route_model(model, Some("low")),
                "contents": [{"role": "user", "parts": [{"text": "Say hi"}]}],
            });
            bridge.generate_once(&body).await?;
        }
        Ok(())
    };
    Some(run.await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_becomes_a_model_suffix_unless_the_name_already_has_one() {
        assert_eq!(
            route_model("gemini-4-neon", Some("High")),
            "gemini-4-neon-high"
        );
        assert_eq!(
            route_model("gemini-4-neon-low", Some("high")),
            "gemini-4-neon-low"
        );
        assert_eq!(
            route_model("claude-opus-5-5", Some("default")),
            "claude-opus-5-5"
        );
        assert_eq!(route_model("claude-opus-5-5", None), "claude-opus-5-5");
    }

    #[tokio::test]
    async fn bridge_errors_become_upstream_http_errors() {
        let response = rquest::Response::from(json_response(
            429,
            &BridgeError::new(429, "quota exhausted").to_google_error(),
        ));
        assert_eq!(response.status().as_u16(), 429);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["status"], "RESOURCE_EXHAUSTED");
    }

    #[test]
    fn only_image_requests_go_to_the_image_backend() {
        assert!(is_image_request(&json!({"requestType": "image_gen"})));
        assert!(!is_image_request(&json!({"requestType": "agent"})));
    }
}
