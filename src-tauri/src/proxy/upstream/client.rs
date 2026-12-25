//! 上游调用的唯一出口：四个协议适配器与自愈重试都从 [`call`] 进入 [`crate::proxy::acp`]。
//!
//! 与协议、与 agy 都无关的请求级约束只在这里执行一次：模型权限、全局时间预算、监控快照。

use crate::proxy::pipeline::{budget, terminal};
use rquest::Response;
use serde_json::Value;
use std::time::{Duration, Instant};

/// 首字预算基准硬上限（秒），与前端超时设置的上限一致。
pub const MAX_FIRST_BYTE_BUDGET_SECS: u64 = 180;

/// 首字预算的最终上限（秒），等于默认的全局请求预算。
pub const MAX_FIRST_BYTE_CEILING_SECS: u64 = budget::DEFAULT_GATEWAY_REQUEST_BUDGET_SECS;

pub struct UpstreamCallResult {
    pub response: Response,
    /// 发起请求的时刻，用于计算首包耗时
    pub effective_attempt_start: Instant,
}

/// 完成一次上游调用。
///
/// 上游的失败体现在响应状态码里；`Err` 只表示网关自己中止了请求（模型无权限、预算耗尽），
/// 文本带有 [`terminal`] 可识别的标记。
pub async fn call(method: &str, body: &Value) -> Result<UpstreamCallResult, String> {
    // 档位与别名都已解析完毕，此处看到的才是真正会使用的模型。
    if let Some(ctx) = budget::current() {
        ctx.check_model_access(body)?;
    }
    let body = prepare_outbound_body(method, body);
    capture_request_snapshot(&body);
    let upstream = crate::proxy::acp::call(method, &body);
    // 后台任务没有请求上下文，不受全局预算约束。
    let Some(remaining) = budget::remaining_secs() else {
        return Ok(upstream.await);
    };
    let limit = Duration::from_secs(remaining.max(budget::MIN_ATTEMPT_BUDGET_SECS));
    tokio::time::timeout(limit, upstream).await.map_err(|_| {
        format!(
            "{}Gateway global request budget ({}s) exhausted while awaiting upstream (method={})",
            terminal::GATEWAY_BUDGET_TERMINAL_MARKER,
            budget::gateway_request_budget_secs(),
            method
        )
    })
}

/// 出站前的统一处理，每次发出请求前都必须执行一次：
/// 用户的提示词改写规则只在这里作用于系统提示词和对话内容，跳过它规则就不生效。
fn prepare_outbound_body(method: &str, body: &Value) -> Value {
    use crate::proxy::mappers::{common_utils, prompt_sanitizer::PromptSanitizer};
    let mut body = body.clone();
    PromptSanitizer::with_rewrite_snapshot(|| {
        let inner = if body.get("request").is_some() {
            &mut body["request"]
        } else {
            &mut body
        };
        common_utils::sanitize_gemini_payload_inline_data(inner);
        PromptSanitizer::sanitize_gemini_payload(inner);
        common_utils::ensure_gemini_payload_ends_with_user(inner);
        crate::proxy::pipeline::InboundThinkingPipeline::finalize_request_body(method, &mut body);
    });
    body
}

/// 把实际发往上游的请求交给监控日志。
pub(crate) fn capture_request_snapshot(body: &Value) {
    let _ = crate::proxy::monitor::CURRENT_UPSTREAM_CAPTURE.try_with(|holder| {
        holder.set_value(body);
        holder.set_account_id(crate::proxy::acp::ACCOUNT.to_string());
        holder.set_account_email(crate::proxy::acp::ACCOUNT.to_string());
    });
}

/// 剔除仅用于内部链路控制的标记，避免泄漏到客户端错误报文
pub fn strip_internal_markers(error_text: &str) -> String {
    terminal::strip_markers(error_text)
}

/// 错误日志脱敏：抹除报错信息中的 access_token、proxy_url 等敏感凭证
pub fn sanitize_error_for_log(error_text: &str) -> String {
    // 键名后允许带（转义过的）引号，兼容 JSON；值前允许带认证方案，否则 `Authorization: Bearer x` 只会抹掉 Bearer
    static SECRET: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r#"(?i)(access_token|refresh_token|id_token|authorization|api_key|secret|password|proxy_url|http_proxy|https_proxy)(\\?"?\s*[:=]\s*\\?"?)(?:(?:bearer|basic)\s+)?[^"'\\\s,}\]]+"#).unwrap()
    });
    static BEARER: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r#"(?i)(bearer\s+)[^"'\\\s,}\]]+"#).unwrap()
    });
    let redacted = SECRET.replace_all(error_text, "$1$2<redacted>");
    let redacted = BEARER.replace_all(&redacted, "$1<redacted>");

    // 限制长度防止日志炸弹 (UTF-8 字符边界安全保护)
    if redacted.len() > 1000 {
        format!(
            "{}... (truncated)",
            crate::proxy::mappers::common_utils::safe_truncate_str(&redacted, 1000)
        )
    } else {
        redacted.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::model_access::{ModelAccessMode, ModelAccessRule};
    use serde_json::json;

    #[tokio::test]
    async fn a_model_outside_the_token_rule_never_reaches_agy() {
        let ctx = budget::RequestContext::new(Instant::now() + Duration::from_secs(30));
        ctx.set_model_access(
            Some(ModelAccessRule {
                mode: ModelAccessMode::Allow,
                patterns: vec!["gemini-*".to_string()],
            }),
            "claude-opus-5-5",
        );
        let body = json!({"model": "claude-opus-5-5"});
        let error = budget::scope(ctx, call("generateContent", &body))
            .await
            .err()
            .expect("the call must be rejected by the gateway");
        assert_eq!(
            terminal::classify(&error),
            Some(terminal::UpstreamTerminal::ModelAccess)
        );
    }

    #[test]
    fn log_sanitizer_hides_credentials() {
        for text in [
            "access_token=s3cret",
            "Authorization: Bearer s3cret",
            "authorization: Basic s3cret, next",
            "sent Bearer s3cret upstream",
            r#"{"refresh_token": "s3cret", "error": "denied"}"#,
            r#"{\"api_key\":\"s3cret\"}"#,
        ] {
            let clean = sanitize_error_for_log(text);
            assert!(!clean.contains("s3cret"), "{clean}");
            assert!(clean.contains("<redacted>"), "{clean}");
        }
        let json = sanitize_error_for_log(r#"{"refresh_token": "s3cret", "error": "denied"}"#);
        assert_eq!(
            json,
            r#"{"refresh_token": "<redacted>", "error": "denied"}"#
        );
    }
}
