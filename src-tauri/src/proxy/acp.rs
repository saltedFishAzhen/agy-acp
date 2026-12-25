//! ACP 上游：所有上游请求都由官方 `agy acp` 进程完成，一个实例只对应 agy 登录的那一个账号。
//!
//! 四个协议适配器只通过 `upstream::client` 间接用到 [`call`]，无需感知 agy 的存在。
//! 任何失败都以 HTTP 状态码原样返回给客户端。

use crate::proxy::config::ProxyConfig;
use crate::proxy::upstream::client::UpstreamCallResult;
use acp_bridge::{Bridge, BridgeConfig, BridgeError, BridgeStatus, ImageBackend};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;

/// 日志、统计与限流键里代表 agy 当前登录账号的标识。
pub const ACCOUNT: &str = "agy-acp";

/// 图片接口的默认模型名。agy 用内置工具生图，目录里没有对应模型，需要单独列给客户端。
pub const IMAGE_MODEL: &str = "gemini-3.1-flash-image";

struct Upstream {
    config: BridgeConfig,
    /// 本地服务启动失败时保留错误，使后续请求得到明确原因而不是被当成未启用。
    bridge: Result<Arc<Bridge>, BridgeError>,
    images: Arc<ImageBackend>,
}

static ACTIVE: RwLock<Option<Arc<Upstream>>> = RwLock::new(None);

/// 启停要等待进程收尾，期间不能让另一次配置变更插入，否则会留下无人管理的 agy 进程。
static LIFECYCLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn active() -> Option<Arc<Upstream>> {
    ACTIVE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn not_running() -> BridgeError {
    BridgeError::unavailable("the proxy service is not running")
}

/// 按配置启动或重建 ACP 上游；配置未变时不动正在运行的进程。
pub async fn configure(config: &ProxyConfig) -> Result<(), String> {
    let wanted = bridge_config(config)?;
    let _lifecycle = LIFECYCLE.lock().await;
    if active().is_some_and(|current| current.config == wanted && current.bridge.is_ok()) {
        return Ok(());
    }

    let bridge = Bridge::start(wanted.clone()).await;
    if let Err(e) = &bridge {
        tracing::error!("[ACP] Failed to start the local bridge: {}", e);
    }
    replace_active(Some(Arc::new(Upstream {
        images: ImageBackend::new(wanted.clone()),
        config: wanted,
        bridge,
    })))
    .await;

    // agy 冷启动要数秒，提前拉起，避免由第一个用户请求承担。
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
    Ok(())
}

/// 停止 agy 进程；之后的请求得到 503，直到再次 [`configure`]。
pub async fn shutdown() {
    let _lifecycle = LIFECYCLE.lock().await;
    replace_active(None).await;
}

async fn replace_active(next: Option<Arc<Upstream>>) {
    let previous = std::mem::replace(
        &mut *ACTIVE
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        next,
    );
    if let Some(previous) = previous {
        previous.images.shutdown().await;
        if let Ok(bridge) = &previous.bridge {
            bridge.shutdown().await;
        }
    }
}

fn bridge_config(config: &ProxyConfig) -> Result<BridgeConfig, String> {
    let explicit = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let root = crate::modules::data_dir::get_data_dir()?.join("acp");
    let agy = explicit(&config.acp.agy_path).unwrap_or_else(|| PathBuf::from("agy"));
    Ok(BridgeConfig {
        agy_path: crate::proxy::cli_sync::unwrapped_agy_binary(&agy).unwrap_or(agy),
        gemini_dir: explicit(&config.acp.gemini_dir).unwrap_or_else(|| root.join("gemini")),
        work_dir: root.join("work"),
        proxy: crate::proxy::system_proxy::resolve_effective_upstream_proxy_url(Some(
            &config.upstream_proxy,
        )),
    })
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AcpStatus {
    pub running: bool,
    pub logged_in: bool,
    pub agy_version: Option<String>,
    pub models: Vec<String>,
    /// 未登录时给出可直接执行的登录命令
    pub login_command: Option<String>,
    pub error: Option<String>,
}

/// 查询状态；服务已启动但进程未运行时会顺带拉起。
pub async fn status() -> AcpStatus {
    let Some(upstream) = active() else {
        return AcpStatus {
            error: Some(not_running().message),
            ..AcpStatus::default()
        };
    };
    let status = match &upstream.bridge {
        Ok(bridge) => bridge.status().await,
        Err(e) => BridgeStatus {
            error: Some(e.message.clone()),
            ..BridgeStatus::default()
        },
    };
    if !status.models.is_empty() {
        let models = status.models.iter().map(String::as_str);
        crate::proxy::cli_sync::update_available_model_ids(
            models.chain([IMAGE_MODEL]).map(str::to_string),
        );
    }
    AcpStatus {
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

/// 完成一次上游调用。失败也以带状态码的响应返回，便于沿用统一的错误处理。
pub async fn call(method: &str, body: &Value) -> UpstreamCallResult {
    let started = Instant::now();
    let result = match active() {
        Some(upstream) => upstream.respond(method, body).await,
        None => Err(not_running()),
    };
    let response = result.unwrap_or_else(|e| {
        tracing::warn!("[ACP] {} failed with {}: {}", method, e.status, e.message);
        json_response(e.status, &e.to_google_error())
    });
    UpstreamCallResult {
        response: rquest::Response::from(response),
        effective_attempt_start: started,
    }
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
pub async fn warm_up(model: &str, probe: bool) -> Result<(), BridgeError> {
    let upstream = active().ok_or_else(not_running)?;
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
