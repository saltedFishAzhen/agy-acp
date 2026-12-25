use crate::proxy::server::AppState;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

pub use crate::proxy::pipeline::terminal::FailureStatusTracker;

use crate::proxy::pipeline::errors::parse_raw_upstream_error;
use crate::proxy::pipeline::retry::{clamp_retry_after_for_claude, is_model_not_found_error};

/// 一次上游调用占用的并发名额；流式响应需要把它一直持有到流结束。
pub enum UpstreamPermit {
    Text(crate::proxy::text_scheduler::TextPermit),
    Image(tokio::sync::OwnedSemaphorePermit),
}

impl UpstreamPermit {
    /// 标记请求已发往上游：此后即使客户端断开，也计入每分钟请求数。
    pub fn mark_dispatched(&mut self) {
        if let Self::Text(permit) = self {
            permit.mark_dispatched();
        }
    }
}

/// 等待一个并发名额，最多等 `request_timeout`；超时返回建议客户端重试的秒数。
pub async fn acquire_upstream_permit(
    state: &AppState,
    request_type: &str,
    model: &str,
) -> Result<UpstreamPermit, u64> {
    let wait = std::time::Duration::from_secs(state.request_timeout);
    if request_type != "image_gen" {
        let permit = state.text_scheduler.acquire(model, wait).await?;
        return Ok(UpstreamPermit::Text(permit));
    }
    match tokio::time::timeout(wait, state.image_scheduler.clone().acquire_owned()).await {
        Ok(Ok(permit)) => Ok(UpstreamPermit::Image(permit)),
        _ => Err(IMAGE_RETRY_AFTER_SECS),
    }
}

/// 图片并发已满时建议的重试间隔，约为一张图的生成时间。
const IMAGE_RETRY_AFTER_SECS: u64 = 30;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforce_token_model_access_respects_allow_and_deny_rules() {
        use crate::models::model_access::{ModelAccessMode, ModelAccessRule};
        use crate::proxy::middleware::auth::UserTokenIdentity;

        let make_id = |mode: ModelAccessMode, patterns: Vec<&str>| UserTokenIdentity {
            token_id: "tok-1".into(),
            token: "sk-test".into(),
            username: "alice".into(),
            model_access: Some(ModelAccessRule {
                mode,
                patterns: patterns.into_iter().map(str::to_string).collect(),
            }),
        };

        // Master key (None) is unrestricted
        assert!(enforce_token_model_access(None, "claude-opus-4-6", None, "openai", None).is_ok());

        // Allowlist permits matching wildcard and rejects others with 403
        let allow_id = make_id(ModelAccessMode::Allow, vec!["gemini-*", "*sonnet*"]);
        assert!(enforce_token_model_access(
            Some(&allow_id),
            "gemini-2.5-flash",
            None,
            "openai",
            None
        )
        .is_ok());
        assert!(enforce_token_model_access(
            Some(&allow_id),
            "models/gemini-2.5-pro",
            None,
            "gemini",
            None
        )
        .is_ok());
        let err_resp = enforce_token_model_access(
            Some(&allow_id),
            "claude-opus-4-6",
            Some("claude-opus-4-6"),
            "claude",
            None,
        )
        .unwrap_err();
        assert_eq!(err_resp.status(), StatusCode::FORBIDDEN);

        // Blocklist permits unlisted models and rejects matching requested or resolved targets
        let deny_id = make_id(ModelAccessMode::Deny, vec!["*opus*", "gpt-4*"]);
        assert!(enforce_token_model_access(
            Some(&deny_id),
            "claude-3-7-sonnet",
            None,
            "claude",
            None
        )
        .is_ok());
        let deny_alias = enforce_token_model_access(
            Some(&deny_id),
            "my-alias",
            Some("claude-opus-4-6"),
            "openai",
            None,
        )
        .unwrap_err();
        assert_eq!(deny_alias.status(), StatusCode::FORBIDDEN);
    }
}

/// 入站模型闸门（协议无关）：应用自定义映射，返回真正要请求的模型。
///
/// 未携带模型或模型被禁用时直接返回 404，并把原因写入 `upstream_recorder`，
/// 使「转出报文」面板可展开查看。
pub async fn enforce_model_gate(
    state: &AppState,
    requested_model: Option<&str>,
    protocol: &str,
    upstream_recorder: Option<&crate::proxy::monitor::UpstreamRequestBodyHolder>,
) -> Result<String, Response> {
    use crate::proxy::common::model_gate;

    let decision = model_gate::gate_inbound_model(requested_model, &state.custom_mapping).await;
    let (status, reason) = match decision {
        model_gate::ModelGate::Allow(model) => return Ok(model),
        model_gate::ModelGate::NotFound => (StatusCode::NOT_FOUND, model_gate::MODEL_NOT_EXIST),
    };

    let requested = requested_model.unwrap_or("").trim().to_string();
    tracing::warn!(
        "[ModelGate] Blocked inbound model '{}' ({}): HTTP {} - {}",
        requested,
        protocol,
        status.as_u16(),
        reason
    );

    // 把英文详细原因写入「转出报文」面板（原本这里会是空的“无中转报文”）
    if let Some(holder) = upstream_recorder {
        let explanation = model_gate::blocked_explanation(&requested, protocol);
        holder
            .set(serde_json::to_string_pretty(&explanation).unwrap_or_else(|_| reason.to_string()));
    }

    let body = build_dual_track_error(protocol, status.as_u16(), &requested, reason);
    Err((
        status,
        [
            ("X-Mapped-Model", requested.as_str()),
            ("X-Gateway-Error", reason),
        ],
        Json(body),
    )
        .into_response())
}

/// Enforce per-UserToken model allowlist / blocklist after model gate normalization.
#[allow(clippy::result_large_err)]
pub fn enforce_token_model_access(
    identity: Option<&crate::proxy::middleware::auth::UserTokenIdentity>,
    requested_model: &str,
    resolved_model: Option<&str>,
    protocol: &str,
    upstream_recorder: Option<&crate::proxy::monitor::UpstreamRequestBodyHolder>,
) -> Result<(), Response> {
    let trimmed = requested_model.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let Some(id) = identity else {
        return Ok(());
    };
    if id.allows_model_request(trimmed, resolved_model) {
        return Ok(());
    }

    let reason = format!("Model '{}' is not permitted for this API token", trimmed);
    tracing::warn!(
        "[TokenModelAccess] Blocked '{}' for user '{}' (protocol={})",
        trimmed,
        id.username,
        protocol
    );
    if let Some(holder) = upstream_recorder {
        holder.set(
            serde_json::json!({
                "stage": "token_model_access",
                "protocol": protocol,
                "username": id.username,
                "requested_model": trimmed,
                "resolved_model": resolved_model,
                "reason": reason,
            })
            .to_string(),
        );
    }

    let body = build_dual_track_error(protocol, StatusCode::FORBIDDEN.as_u16(), trimmed, &reason);
    Err((
        StatusCode::FORBIDDEN,
        [
            ("X-Mapped-Model", trimmed),
            ("X-Gateway-Error", "token model restricted"),
        ],
        Json(body),
    )
        .into_response())
}

/// 模型列表投影的公共输入（协议无关）
#[derive(Debug, Clone)]
pub struct ModelListEntry {
    pub id: String,
    pub context_limit: i64,
    pub output_limit: i64,
    pub display_name: Option<String>,
    pub metadata: Option<crate::models::quota::ModelListingMeta>,
}

impl ModelListEntry {
    fn new(id: String, metadata: Option<crate::models::quota::ModelListingMeta>) -> Self {
        let (fallback_ctx, fallback_out) =
            crate::proxy::handlers::openai::resolve_model_token_limits(&id);
        let meta = metadata.as_ref();
        Self {
            context_limit: meta
                .and_then(|m| m.max_tokens)
                .map_or(fallback_ctx, i64::from),
            output_limit: meta
                .and_then(|m| m.max_output_tokens)
                .map_or(fallback_out, i64::from),
            display_name: meta.and_then(|m| m.display_name.clone()),
            id,
            metadata,
        }
    }
}

/// 官方目录里登记的模型能力。
fn listing_metadata(model: &str) -> Option<crate::models::quota::ModelListingMeta> {
    use crate::models::quota::ModelListingMeta;
    use crate::models::OfficialModelCatalog as Catalog;
    use crate::proxy::common::model_mapping::{clean_tier_from_display_name, strip_tier_suffix};

    if let Some(info) = Catalog::get(model) {
        return Some(ModelListingMeta::from(&info));
    }
    // agy 列出的是不带档位的系列名，官方目录按档位登记：取其中任一档位的能力数据
    let mut variants: Vec<String> = Catalog::all_model_ids()
        .into_iter()
        .filter(|id| strip_tier_suffix(id) == model)
        .collect();
    variants.sort();
    let info = variants.first().and_then(|id| Catalog::get(id))?;
    let mut meta = ModelListingMeta::from(&info);
    meta.display_name = meta
        .display_name
        .map(|name| clean_tier_from_display_name(&name));
    Some(meta)
}

/// 统一收集 `/v1/models`、`/v1/models/claude`、`/v1beta/models` 的共同数据：
/// agy 当前账号可用的模型、生图模型与对外公开的自定义别名，去掉被禁用以及令牌无权使用的。
pub async fn collect_model_list_entries(
    state: &AppState,
    identity: Option<&crate::proxy::middleware::auth::UserTokenIdentity>,
) -> Vec<ModelListEntry> {
    let models = crate::proxy::acp::status().await.models;
    if models.is_empty() {
        return Vec::new();
    }
    let proxy_config = crate::modules::config::load_app_config()
        .map(|config| config.proxy)
        .unwrap_or_default();

    let mut targets: std::collections::BTreeMap<String, String> = models
        .into_iter()
        .chain([crate::proxy::acp::IMAGE_MODEL.to_string()])
        .map(|id| (id.clone(), id))
        .collect();
    for (alias, target) in state.custom_mapping.read().await.iter() {
        // 通配符与 auto: 规则不是具体模型，没有可列出的名字
        let listable = !alias.contains('*') && !target.starts_with("auto:");
        let exposed = proxy_config
            .custom_mapping_expose
            .get(alias)
            .copied()
            .unwrap_or(true);
        if listable && exposed {
            targets
                .entry(alias.clone())
                .or_insert_with(|| target.clone());
        }
    }

    targets
        .into_iter()
        .filter(|(id, _)| {
            !crate::proxy::common::model_mapping::is_model_blocked(id, &proxy_config.blocked_models)
                && identity.is_none_or(|identity| identity.allows_listed_model(id))
        })
        .map(|(id, target)| ModelListEntry::new(id, listing_metadata(&target)))
        .collect()
}

/// 查询单个模型；名称可带 `models/` 前缀或思考档位后缀。
pub async fn find_model_list_entry(state: &AppState, requested: &str) -> Option<ModelListEntry> {
    let name = requested
        .trim()
        .strip_prefix("models/")
        .unwrap_or(requested.trim());
    let family = crate::proxy::common::model_mapping::strip_tier_suffix(name);
    let entries = collect_model_list_entries(state, None).await;
    let entry = |wanted: &str| {
        entries
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(wanted))
            .cloned()
    };
    entry(name).or_else(|| {
        entry(&family).map(|entry| ModelListEntry {
            id: name.to_string(),
            ..entry
        })
    })
}

/// OpenAI / Anthropic 兼容的模型对象投影
pub fn openai_style_model_objects(entries: Vec<ModelListEntry>) -> Vec<serde_json::Value> {
    entries
        .into_iter()
        .map(|entry| {
            let mut obj = serde_json::json!({
                "id": entry.id,
                "object": "model",
                "created": 1706745600,
                "owned_by": "antigravity",
                "context_length": entry.context_limit,
                "max_context_length": entry.context_limit,
                "max_input_tokens": entry.context_limit,
                "max_model_len": entry.context_limit,
                "max_tokens": entry.context_limit,
                "input_token_limit": entry.context_limit,
                "max_completion_tokens": entry.output_limit,
                "max_output_tokens": entry.output_limit,
                "output_token_limit": entry.output_limit,
            });
            if let Some(meta) = entry.metadata {
                if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(meta) {
                    if let Some(target) = obj.as_object_mut() {
                        for (k, v) in map {
                            target.insert(k, v);
                        }
                    }
                }
            }
            obj
        })
        .collect()
}

/// Detects model capabilities and configuration
/// POST /v1/models/detect
pub async fn handle_detect_model(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let model_name = body.get("model").and_then(|v| v.as_str()).unwrap_or("");

    if model_name.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing 'model' field").into_response();
    }

    // 1. Resolve mapping
    let mapped_model = match enforce_model_gate(&state, Some(model_name), "openai", None).await {
        Ok(model) => model,
        Err(rejection) => return rejection,
    };

    // 2. Resolve capabilities
    let config = crate::proxy::mappers::common_utils::resolve_request_config(
        model_name,
        &mapped_model,
        &None, // We don't check tools for static capability detection
        None,  // size
        None,  // quality
        None,  // image_size
        None,  // body (not needed for static detection)
    );

    // 3. Construct response
    let mut response = json!({
        "model": model_name,
        "mapped_model": mapped_model,
        "type": config.request_type,
        "features": {
            "has_web_search": config.inject_google_search,
            "is_image_gen": config.request_type == "image_gen"
        }
    });

    if let Some(img_conf) = config.image_config {
        if let Some(obj) = response.as_object_mut() {
            obj.insert("config".to_string(), img_conf);
        }
    }

    Json(response).into_response()
}

/// [Issue #3414 / #3634] 统一构造错误响应头：X-Mapped-Model，以及按协议处理过的 Retry-After。
pub fn build_error_headers(
    protocol: &str,
    mapped_model: Option<&str>,
    error_text: &str,
) -> axum::http::HeaderMap {
    use axum::http::header::{HeaderName, HeaderValue, RETRY_AFTER};
    let mut headers = axum::http::HeaderMap::new();
    if let Some(val) = mapped_model.and_then(|model| HeaderValue::from_str(model).ok()) {
        headers.insert(HeaderName::from_static("x-mapped-model"), val);
    }

    let upstream_delay = crate::proxy::upstream::retry::parse_retry_delay(error_text, None)
        .map(|ms| ms.div_ceil(1000));
    let delay = if protocol == "claude" {
        Some(clamp_retry_after_for_claude(upstream_delay))
    } else {
        upstream_delay
    };
    if let Some(secs) = delay {
        headers.insert(RETRY_AFTER, HeaderValue::from(secs));
    }
    headers
}

/// 本地并发或每分钟请求数已满：返回带 `Retry-After` 的 429 双轨制响应
pub fn build_scheduler_saturated_response(
    protocol: &str,
    mapped_model: &str,
    retry_after_secs: u64,
) -> Response {
    let status = StatusCode::TOO_MANY_REQUESTS;
    let retry_after = retry_after_secs.max(1);
    let error_text = format!(
        "The gateway reached its configured concurrency or request rate limit. Retry after {retry_after}s."
    );
    let mut headers = build_error_headers(protocol, Some(mapped_model), &error_text);
    headers.insert(axum::http::header::RETRY_AFTER, retry_after.into());
    let mut body = build_dual_track_error(protocol, status.as_u16(), mapped_model, &error_text);
    body["error"]["gateway_error"]["source"] = json!("gateway");
    (status, headers, Json(body)).into_response()
}

fn map_status_code_to_gemini_status(status_code: u16) -> &'static str {
    match status_code {
        400 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        429 => "RESOURCE_EXHAUSTED",
        499 => "CANCELLED",
        500 => "INTERNAL",
        501 => "NOT_IMPLEMENTED",
        503 => "UNAVAILABLE",
        504 => "DEADLINE_EXCEEDED",
        _ => "UPSTREAM_ERROR",
    }
}

static TOKEN_LIMIT_MAX_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)exceeds\s+the\s+maximum\s+number\s+of\s+tokens\s+allowed(?:\s+of)?\s*:?\s*\(?\s*(\d+)\s*\)?",
    )
    .expect("valid regex for token limit max")
});

static TOKEN_LIMIT_INPUT_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)input\s+token\s+count(?:\s+of)?[:\s]+\(?(\d+)\)?")
        .expect("valid regex for token limit input")
});

/// [Fixes #4024] 解析上游 1M 上下文硬超限报错：
/// - "The input token count exceeds the maximum number of tokens allowed (1048576); input token count: 1050377."
/// - "The input token count exceeds the maximum number of tokens allowed 1048576"
/// 若上游未返回具体 input token count，则使用 estimated_input 兜底并保证 > max，返回 (最大允许 token 数, 实际/估算输入 token 数)。
pub fn parse_token_limit_error_with_estimate(
    status_code: u16,
    error_text: &str,
    estimated_input: Option<u64>,
) -> Option<(u64, u64)> {
    if !crate::proxy::pipeline::UpstreamClassification::is_input_token_limit_exceeded(
        status_code,
        error_text,
    ) {
        return None;
    }
    let max_caps = TOKEN_LIMIT_MAX_RE.captures(error_text)?;
    let max = max_caps.get(1)?.as_str().parse::<u64>().ok()?;
    let input = TOKEN_LIMIT_INPUT_RE
        .captures(error_text)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
        .unwrap_or_else(|| estimated_input.unwrap_or(0).max(max.saturating_add(1)));
    Some((max, input))
}

/// [Fixes #4024] 解析上游 1M 上下文硬超限报错：
/// "The input token count exceeds the maximum number of tokens allowed (1048576); input token count: 1050377."
/// 兼容无括号变体 (`allowed 1048576`) 以及省略 `input token count` 的情况（回退为 `max + 1`）。
/// 返回 (最大允许 token 数, 实际输入 token 数)。
pub fn parse_token_limit_error(status_code: u16, error_text: &str) -> Option<(u64, u64)> {
    parse_token_limit_error_with_estimate(status_code, error_text, None)
}

/// 格式化双轨制错误报文（四大标准协议原始字段散开 + 顶层/UI层不阉割双轨诊断）
pub fn build_dual_track_error(
    protocol: &str, // "claude", "openai", "responses", or "gemini"
    status_code: u16,
    model: &str,
    error_text: &str,
) -> serde_json::Value {
    build_dual_track_error_with_estimate(protocol, status_code, model, error_text, None)
}

/// [Fixes #4024] 格式化双轨制错误报文，允许传入网关本地估算输入 token（供上游省略 input token count 时兜底）
pub fn build_dual_track_error_with_estimate(
    protocol: &str, // "claude", "openai", "responses", or "gemini"
    status_code: u16,
    model: &str,
    error_text: &str,
    estimated_input: Option<u64>,
) -> serde_json::Value {
    let lang = crate::modules::config::load_app_config()
        .map(|config| config.language)
        .unwrap_or_else(|_| "zh".to_string());
    build_dual_track_error_in(
        &lang,
        protocol,
        status_code,
        model,
        error_text,
        estimated_input,
    )
}

fn build_dual_track_error_in(
    lang: &str,
    protocol: &str,
    status_code: u16,
    model: &str,
    error_text: &str,
    estimated_input: Option<u64>,
) -> serde_json::Value {
    let i18n_err = crate::modules::i18n::get_gateway_error_strings(lang);

    // [Fixes #3763] 剔除内部链路控制标记，避免泄漏到客户端报文
    let sanitized_error_text = crate::proxy::upstream::client::strip_internal_markers(error_text);
    let error_text = sanitized_error_text.as_str();
    let lower = error_text.to_lowercase();
    let is_network_error = lower.contains("http request failed")
        || lower.contains("failed to connect")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("error trying to connect")
        || lower.contains("dns error")
        || lower.contains("all endpoints failed")
        // [Fixes #3763] 分阶段上传诊断归入网络类故障，保留真实阶段语义
        || lower.contains("upload stalled")
        || lower.contains("upload budget exhausted")
        || lower.contains("upstream send failed")
        || lower.contains("no response")
        || lower.contains("未收到请求回报");

    let is_not_found = is_model_not_found_error(status_code, error_text);

    // [Fixes #4024] 上游 1M 上下文硬超限（400 "input token count exceeds ..."）：
    // 归一化为 Anthropic 标准的 invalid_request_error + "prompt is too long"，
    // 让 Claude Code 客户端的 prompt_too_long 恢复机制（自动压缩/降配）可以识别。
    let token_limit =
        parse_token_limit_error_with_estimate(status_code, error_text, estimated_input);

    // 账号被上游封禁 / 权限拒绝：与「容量耗尽」「模型不存在」严格区分，
    // 避免 403 被 Claude 协议映射为 503 后与真实容量问题混淆。
    let is_account_forbidden = lower.contains("tos_violation")
        || lower.contains("violation of terms of service")
        || lower.contains("disabled in this account")
        || (status_code == 403 && lower.contains("permission_denied"));

    // 1. 深度解析并反转义上游错误
    let (raw_upstream_msg, parsed_upstream) = parse_raw_upstream_error(error_text);

    let (readable_prefix, diagnosis, suggestion, err_type, err_code) = if is_account_forbidden {
        (
            i18n_err.account_forbidden_title.replace("{model}", model),
            i18n_err
                .account_forbidden_diag
                .replace("{error}", &error_text.chars().take(400).collect::<String>()),
            i18n_err.account_forbidden_sug.to_string(),
            "permission_error",
            "account_forbidden",
        )
    } else if is_network_error {
        (
            i18n_err.upstream_network_error_title.to_string(),
            i18n_err
                .upstream_network_error_diag
                .replace("{error}", error_text),
            i18n_err.upstream_network_error_sug.to_string(),
            "network_error",
            "upstream_network_error",
        )
    } else if is_not_found {
        (
            i18n_err.model_not_found_title.replace("{model}", model),
            i18n_err.model_not_found_diag.replace("{model}", model),
            i18n_err.model_not_found_sug.to_string(),
            "invalid_request_error",
            "model_not_found",
        )
    } else if let Some((max_tokens, input_tokens)) = token_limit {
        (
            format!(
                "prompt is too long: {} tokens > {} maximum",
                input_tokens, max_tokens
            ),
            i18n_err
                .upstream_error_diag
                .replace("{model}", model)
                .replace("{status}", &status_code.to_string()),
            i18n_err.upstream_error_sug.to_string(),
            "invalid_request_error",
            "prompt_too_long",
        )
    } else if status_code == 429 || status_code == 529 {
        (
            i18n_err
                .rate_limit_title
                .replace("{status}", &status_code.to_string()),
            i18n_err.rate_limit_diag.replace("{model}", model),
            i18n_err.rate_limit_sug.to_string(),
            "rate_limit_error",
            "rate_limit_exceeded",
        )
    } else {
        (
            i18n_err
                .upstream_error_title
                .replace("{status}", &status_code.to_string()),
            i18n_err
                .upstream_error_diag
                .replace("{model}", model)
                .replace("{status}", &status_code.to_string()),
            i18n_err.upstream_error_sug.to_string(),
            "api_error",
            "upstream_error",
        )
    };

    let readable_message = format!(
        "{} {} {} {} {}",
        readable_prefix, i18n_err.label_diagnosis, diagnosis, i18n_err.label_suggestion, suggestion
    );

    // 2. 确定散开到各自协议标准 message 字段的内容：
    //    若是网络异常（无有效上游业务报文参与），则使用网关诊断文本；
    //    若是上游发生的真实报错，100% 保持上游原始报错（raw_upstream_msg），绝不被网关硬编码覆盖！
    let mut effective_message = if is_network_error || raw_upstream_msg.trim().is_empty() {
        readable_message.clone()
    } else {
        raw_upstream_msg
    };

    // [Fixes #4024] 对 Claude 协议，超限终态响应的 message 必须使用 Anthropic 标准格式，
    // 而不是保留 Gemini 原文，否则 Claude Code 客户端无法识别 prompt_too_long 触发自动压缩；
    // 其他原生协议（如 Gemini/OpenAI）保持上游原有格式，维护多协议保真度。
    if protocol == "claude" {
        if let Some((max_tokens, input_tokens)) = token_limit {
            effective_message = format!(
                "prompt is too long: {} tokens > {} maximum",
                input_tokens, max_tokens
            );
        }
    }

    let gateway_error_obj = serde_json::json!({
        "error_code": err_code,
        "source": "upstream",
        "model": model,
        "is_server_error": false,
        "diagnosis": diagnosis,
        "suggestion": suggestion,
        "readable_summary": readable_message
    });

    let upstream_error_obj = serde_json::json!({
        "status": status_code,
        "is_server_error": false,
        "response": parsed_upstream
    });

    match protocol {
        "claude" => serde_json::json!({
            "type": "error",
            "error": {
                "type": err_type,
                "code": err_code,
                "message": effective_message,
                "is_server_error": false,
                "gateway_error": gateway_error_obj,
                "upstream_error": upstream_error_obj
            }
        }),
        "openai" => serde_json::json!({
            "error": {
                "message": effective_message,
                "type": err_type,
                "param": serde_json::Value::Null,
                "code": err_code,
                "is_server_error": false,
                "gateway_error": gateway_error_obj,
                "upstream_error": upstream_error_obj
            }
        }),
        "responses" => serde_json::json!({
            "error": {
                "message": effective_message,
                "type": err_type,
                "code": err_code,
                "is_server_error": false,
                "gateway_error": gateway_error_obj,
                "upstream_error": upstream_error_obj
            }
        }),
        "gemini" => {
            let upstream_status = parsed_upstream
                .get("error")
                .and_then(|e| e.get("status"))
                .and_then(|s| s.as_str())
                .unwrap_or_else(|| map_status_code_to_gemini_status(status_code));

            serde_json::json!({
                "error": {
                    "code": status_code,
                    "message": effective_message,
                    "status": upstream_status,
                    "is_server_error": false,
                    "gateway_error": gateway_error_obj,
                    "upstream_error": upstream_error_obj
                }
            })
        }
        _ => serde_json::json!({
            "error": {
                "message": effective_message,
                "type": err_type,
                "code": err_code,
                "is_server_error": false,
                "gateway_error": gateway_error_obj,
                "upstream_error": upstream_error_obj
            }
        }),
    }
}

#[cfg(test)]
mod error_response_tests {
    use super::*;

    #[test]
    fn retry_after_follows_the_protocol() {
        let limited = r#"{"error":{"details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"45s"}]}}"#;
        let retry_after = |protocol: &str, error: &str| {
            build_error_headers(protocol, Some("m"), error)
                .get("retry-after")
                .map(|value| value.to_str().unwrap().to_string())
        };
        // Claude 协议绝对不能缺少 retry-after，且必须低于客户端的 20 秒门槛
        assert_eq!(retry_after("claude", limited).as_deref(), Some("12"));
        assert_eq!(retry_after("claude", "failed").as_deref(), Some("8"));
        assert_eq!(retry_after("gemini", limited).as_deref(), Some("45"));
        assert_eq!(retry_after("openai", "failed"), None);
    }

    #[tokio::test]
    async fn a_saturated_scheduler_answers_429_as_the_gateway() {
        for protocol in ["claude", "openai", "responses", "gemini"] {
            let response = build_scheduler_saturated_response(protocol, "gemini-4-neon", 0);
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(response.headers()["retry-after"], "1");
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"]["gateway_error"]["source"], "gateway");
            assert_eq!(
                body["error"]["gateway_error"]["error_code"],
                "rate_limit_exceeded"
            );
        }
    }

    #[test]
    fn test_parse_raw_upstream_error_with_http_prefix_and_escapes() {
        let raw = r#"HTTP 400: {"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#;
        let (msg, parsed) = parse_raw_upstream_error(raw);
        assert_eq!(msg, "API key not valid. Please pass a valid API key.");
        assert_eq!(parsed["error"]["code"], 400);
        assert_eq!(parsed["error"]["status"], "INVALID_ARGUMENT");
    }

    #[test]
    fn test_parse_raw_upstream_error_double_escaped() {
        let raw = r#""{\"error\":{\"code\":403,\"message\":\"User location not supported.\"}}""#;
        let (msg, parsed) = parse_raw_upstream_error(raw);
        assert_eq!(msg, "User location not supported.");
        assert_eq!(parsed["error"]["code"], 403);
    }

    #[test]
    fn test_build_dual_track_error_four_protocols() {
        let raw_err = r#"HTTP 404: {"error":{"code":404,"message":"models/gemini-not-exist is not found","status":"NOT_FOUND"}}"#;

        // 1. Claude
        let claude_res = build_dual_track_error("claude", 404, "gemini-not-exist", raw_err);
        assert_eq!(claude_res["type"], "error");
        // 标准协议底层字段散开为上游原始 message
        assert_eq!(
            claude_res["error"]["message"],
            "models/gemini-not-exist is not found"
        );
        assert_eq!(claude_res["error"]["code"], "model_not_found");
        // UI层双轨制诊断不阉割
        assert!(claude_res["error"]["gateway_error"]["diagnosis"].is_string());
        assert_eq!(claude_res["error"]["upstream_error"]["status"], 404);
        assert_eq!(
            claude_res["error"]["upstream_error"]["response"]["error"]["status"],
            "NOT_FOUND"
        );

        // 2. OpenAI
        let openai_res = build_dual_track_error("openai", 404, "gemini-not-exist", raw_err);
        assert_eq!(
            openai_res["error"]["message"],
            "models/gemini-not-exist is not found"
        );
        assert_eq!(openai_res["error"]["code"], "model_not_found");
        assert!(openai_res["error"]["gateway_error"].is_object());
        assert!(openai_res["error"]["upstream_error"].is_object());

        // 3. Responses
        let resp_res = build_dual_track_error("responses", 404, "gemini-not-exist", raw_err);
        assert_eq!(
            resp_res["error"]["message"],
            "models/gemini-not-exist is not found"
        );
        assert_eq!(resp_res["error"]["code"], "model_not_found");
        assert!(resp_res["error"]["gateway_error"].is_object());

        // 4. Gemini
        let gemini_res = build_dual_track_error("gemini", 404, "gemini-not-exist", raw_err);
        assert_eq!(gemini_res["error"]["code"], 404);
        assert_eq!(
            gemini_res["error"]["message"],
            "models/gemini-not-exist is not found"
        );
        assert_eq!(gemini_res["error"]["status"], "NOT_FOUND");
        assert!(gemini_res["error"]["gateway_error"].is_object());
        assert!(gemini_res["error"]["upstream_error"].is_object());
    }

    #[test]
    fn test_build_dual_track_error_upstream_source() {
        let raw_err = r#"{"error":{"code":429,"message":"Resource has been exhausted (e.g. check quota).","status":"RESOURCE_EXHAUSTED"}}"#;
        let res = build_dual_track_error("claude", 429, "gemini-2.5-flash", raw_err);
        assert_eq!(res["error"]["gateway_error"]["source"], "upstream");
    }

    #[test]
    fn test_build_dual_track_error_network_error() {
        let raw_err =
            "HTTP request failed at https://alkalicognition.googleapis.com: failed to connect";
        let res =
            build_dual_track_error_in("zh", "claude", 502, "claude-sonnet-4-6", raw_err, None);
        assert_eq!(res["error"]["code"], "upstream_network_error");
        assert_eq!(res["error"]["gateway_error"]["is_server_error"], false);
        assert_eq!(res["error"]["is_server_error"], false);
        assert!(res["error"]["message"]
            .as_str()
            .unwrap()
            .contains("非服务端故障"));

        let en_res =
            build_dual_track_error_in("en", "claude", 502, "claude-sonnet-4-6", raw_err, None);
        assert_eq!(en_res["error"]["code"], "upstream_network_error");
        assert_eq!(en_res["error"]["gateway_error"]["is_server_error"], false);
        assert_eq!(en_res["error"]["is_server_error"], false);
        assert!(en_res["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Non-Server Fault"));

        let default_res = build_dual_track_error("claude", 502, "claude-sonnet-4-6", raw_err);
        assert_eq!(default_res["error"]["code"], "upstream_network_error");
        assert!(default_res["error"]["message"].is_string());
    }

    #[test]
    fn test_parse_token_limit_error_and_claude_normalization() {
        let raw = "HTTP 400: {\"error\":{\"code\":400,\"message\":\"The input token count exceeds the maximum number of tokens allowed (1048576); input token count: 1050377.\",\"status\":\"INVALID_ARGUMENT\"}}";

        assert_eq!(parse_token_limit_error(400, raw), Some((1048576, 1050377)));
        assert_eq!(
            parse_token_limit_error(
                400,
                "The input token count exceeds the maximum number of tokens allowed 1048576"
            ),
            Some((1048576, 1048577))
        );
        assert_eq!(parse_token_limit_error(500, raw), None);
        assert_eq!(parse_token_limit_error(400, "some other 400 error"), None);

        // Claude 协议终态报文必须归一化为 Anthropic 标准 prompt is too long，
        // 使 Claude Code 的 prompt_too_long 恢复机制（自动压缩）能够识别
        let res = build_dual_track_error_in("zh", "claude", 400, "gemini-4-hydrogen", raw, None);
        assert_eq!(res["error"]["type"], "invalid_request_error");
        assert_eq!(res["error"]["code"], "prompt_too_long");
        let msg = res["error"]["message"].as_str().unwrap();
        assert_eq!(msg, "prompt is too long: 1050377 tokens > 1048576 maximum");

        // Gemini 协议保持原生上游错误报文，不被 Anthropic 格式覆盖
        let gemini_res =
            build_dual_track_error_in("zh", "gemini", 400, "gemini-4-hydrogen", raw, None);
        assert!(gemini_res["error"]["message"]
            .as_str()
            .unwrap()
            .contains("The input token count exceeds the maximum number of tokens allowed"));

        // 兼容无括号形式以及未携带具体 input token count 的变体
        let raw_no_parens =
            "The input token count exceeds the maximum number of tokens allowed 1048576";
        assert_eq!(
            parse_token_limit_error(400, raw_no_parens),
            Some((1048576, 1048577))
        );
        let fallback_res = build_dual_track_error_in(
            "en",
            "claude",
            400,
            "gemini-4-hydrogen",
            raw_no_parens,
            None,
        );
        assert_eq!(
            fallback_res["error"]["message"],
            "prompt is too long: 1048577 tokens > 1048576 maximum"
        );

        assert_eq!(
            parse_token_limit_error_with_estimate(400, raw_no_parens, Some(1_060_200)),
            Some((1048576, 1060200))
        );
        let est_res = build_dual_track_error_with_estimate(
            "claude",
            400,
            "gemini-4-hydrogen",
            raw_no_parens,
            Some(1_060_200),
        );
        assert_eq!(
            est_res["error"]["message"],
            "prompt is too long: 1060200 tokens > 1048576 maximum"
        );
    }
}
