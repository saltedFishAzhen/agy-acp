//! 由网关自己终止的请求：统一的分类、状态码与观测（协议无关）
//!
//! 与上游返回的 HTTP 错误不同，这类失败发生在网关内部（时间预算耗尽、模型无权限）。
//! `upstream::client::call` 沿用 `Result<_, String>`，把分类以标记前缀写进错误文本，
//! 穿过适配器后由本模块识别；写给客户端前必须经 [`strip_markers`] 剔除。

use axum::http::StatusCode;

/// 请求级全局预算耗尽（见 [`super::budget`]）
pub const GATEWAY_BUDGET_TERMINAL_MARKER: &str = "[upstream_gateway_budget_terminal]";

/// 最终模型不符合 API Token 的访问规则。
pub const MODEL_ACCESS_TERMINAL_MARKER: &str = "[gateway_model_access_denied]";

/// 网关主动终止请求的原因；都不值得重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamTerminal {
    ModelAccess,
    /// 首字节预算耗尽：上游排队或大上下文 prefill 慢
    FirstByte,
    /// 全局请求预算耗尽
    GlobalBudget,
}

impl UpstreamTerminal {
    /// 稳定标识（日志 / 阶段时间线用）
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ModelAccess => "model_access_denied",
            Self::FirstByte => "first_byte_timeout",
            Self::GlobalBudget => "gateway_budget_exhausted",
        }
    }

    /// 返回给客户端的 HTTP 状态码
    pub fn status(self) -> StatusCode {
        match self {
            Self::ModelAccess => StatusCode::FORBIDDEN,
            Self::FirstByte | Self::GlobalBudget => StatusCode::GATEWAY_TIMEOUT,
        }
    }
}

/// 从错误文本里识别终态分类；上游自身的错误返回 `None`
pub fn classify(error_text: &str) -> Option<UpstreamTerminal> {
    // 权限标记只认前缀：上游错误正文可能回显任意文本，不能让它伪造成本地拒绝。
    if error_text.starts_with(MODEL_ACCESS_TERMINAL_MARKER) {
        Some(UpstreamTerminal::ModelAccess)
    } else if error_text.contains(GATEWAY_BUDGET_TERMINAL_MARKER) {
        Some(UpstreamTerminal::GlobalBudget)
    } else {
        None
    }
}

/// 剔除仅用于内部链路控制的标记，避免泄漏到客户端错误报文
pub fn strip_markers(error_text: &str) -> String {
    [MODEL_ACCESS_TERMINAL_MARKER, GATEWAY_BUDGET_TERMINAL_MARKER]
        .iter()
        .fold(error_text.to_string(), |text, marker| {
            text.replace(marker, "")
        })
}

/// 一次客户端请求内最后一次失败的状态码
#[derive(Debug, Default)]
pub struct FailureStatusTracker(Option<StatusCode>);

impl FailureStatusTracker {
    pub fn record(&mut self, status: StatusCode) {
        self.0 = Some(status);
    }

    pub fn final_status(&self) -> StatusCode {
        self.0.unwrap_or(StatusCode::BAD_GATEWAY)
    }
}

/// `upstream::client::call` 返回 `Err` 时的统一处置：记录状态码并留下阶段时间线。
/// 这类失败不可重试，调用方随后应退出重试循环。
pub fn record_call_error(
    error_text: &str,
    tracker: &mut FailureStatusTracker,
    protocol: &str,
    elapsed_secs: f64,
) {
    let terminal = classify(error_text);
    let status = terminal.map_or(StatusCode::BAD_GATEWAY, UpstreamTerminal::status);
    tracker.record(status);
    crate::proxy::stage_trace::StageTrace::alert_current(
        "upstream_terminal",
        format!(
            "protocol={} kind={} status={} elapsed={:.1}s",
            protocol,
            terminal.map_or("call_failed", UpstreamTerminal::as_str),
            status.as_u16(),
            elapsed_secs
        ),
    );
}

/// 记录「已拿到响应头，但首个数据块迟迟不到」
pub fn record_first_byte_timeout(
    protocol: &str,
    budget_secs: u64,
    tracker: &mut FailureStatusTracker,
) {
    let terminal = UpstreamTerminal::FirstByte;
    tracker.record(terminal.status());
    crate::proxy::stage_trace::StageTrace::alert_current(
        "upstream_terminal",
        format!(
            "protocol={} kind={} status={} budget={}s",
            protocol,
            terminal.as_str(),
            terminal.status().as_u16(),
            budget_secs
        ),
    );
}

/// 重试循环的预算闸门：返回 `true` 表示剩余时间不足以再发起一次调用，应立即退出。
pub fn gate_exhausted(
    protocol: &str,
    attempt: usize,
    tracker: &mut FailureStatusTracker,
    last_error: &mut String,
) -> bool {
    if !super::budget::exhausted() {
        return false;
    }
    let budget_secs = super::budget::gateway_request_budget_secs();
    tracker.record(UpstreamTerminal::GlobalBudget.status());
    if last_error.is_empty() {
        *last_error = format!("Gateway global request budget exceeded ({}s)", budget_secs);
    }
    crate::proxy::stage_trace::StageTrace::alert_current(
        "gateway_budget",
        format!(
            "protocol={} attempt={} budget={}s",
            protocol, attempt, budget_secs
        ),
    );
    true
}

/// 各协议对外状态码方言（统一处置之后仍需保持的协议层差异）
///
/// 绝大多数状态码四协议一致；仅 Anthropic 客户端有自己的语义映射：
/// - `403 Forbidden` → `503`：告诉 Claude Code 这是上游权限/容量问题，
///   而不是请求本身被拒（避免其触发 `permission_error` 硬失败）；
/// - `529 Overloaded` → `429`：Anthropic 专属的过载语义在客户端等同限流。
///
/// 放在这里是为了让“状态码”只有一个决策入口；适配器不再各写一份 `match`。
pub fn protocol_status(protocol: &str, status: u16) -> StatusCode {
    match (protocol, status) {
        ("claude", 403) => StatusCode::SERVICE_UNAVAILABLE,
        ("claude", 529) => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Local authorization failures must retain 403 even for clients whose upstream
/// 403s are translated to temporary capacity errors.
pub fn protocol_error_status(protocol: &str, status: u16, error_text: &str) -> StatusCode {
    if classify(error_text) == Some(UpstreamTerminal::ModelAccess) {
        StatusCode::FORBIDDEN
    } else {
        protocol_status(protocol, status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_status_keeps_anthropic_dialect_only() {
        // Anthropic 方言：403 → 503、529 → 429
        assert_eq!(
            protocol_status("claude", 403),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            protocol_status("claude", 529),
            StatusCode::TOO_MANY_REQUESTS
        );
        // 其余协议与其余状态码保持原语义
        for protocol in ["openai", "responses", "gemini"] {
            assert_eq!(protocol_status(protocol, 403), StatusCode::FORBIDDEN);
            assert_eq!(
                protocol_status(protocol, 529),
                StatusCode::from_u16(529).unwrap()
            );
        }
        assert_eq!(
            protocol_status("claude", 500),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[test]
    fn terminal_markers_are_classified_and_stripped() {
        for (marker, terminal, status) in [
            (
                GATEWAY_BUDGET_TERMINAL_MARKER,
                UpstreamTerminal::GlobalBudget,
                StatusCode::GATEWAY_TIMEOUT,
            ),
            (
                MODEL_ACCESS_TERMINAL_MARKER,
                UpstreamTerminal::ModelAccess,
                StatusCode::FORBIDDEN,
            ),
        ] {
            let text = format!("{marker}boom");
            assert_eq!(classify(&text), Some(terminal));
            assert_eq!(terminal.status(), status);
            assert_eq!(strip_markers(&text), "boom");
        }
        assert_eq!(classify("ordinary network error"), None);
    }

    #[test]
    fn upstream_text_cannot_forge_a_local_authorization_failure() {
        let echoed = format!("HTTP 503: {MODEL_ACCESS_TERMINAL_MARKER}");
        assert_eq!(classify(&echoed), None);
        assert_eq!(
            protocol_error_status("claude", 403, &echoed),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            protocol_error_status("claude", 403, MODEL_ACCESS_TERMINAL_MARKER),
            StatusCode::FORBIDDEN
        );
    }

    #[test]
    fn the_last_failure_decides_the_final_status() {
        let mut tracker = FailureStatusTracker::default();
        assert_eq!(tracker.final_status(), StatusCode::BAD_GATEWAY);
        tracker.record(StatusCode::SERVICE_UNAVAILABLE);
        tracker.record(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(tracker.final_status(), StatusCode::TOO_MANY_REQUESTS);
    }
}
