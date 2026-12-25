//! 上游失败后的重试裁决（协议无关）
//!
//! 一个实例只有一个账号，没有号可换：只有稍等片刻就可能恢复的服务端故障才值得重试。
//! 限流（429）、未登录、无权限和模型不存在都原样交给客户端。载荷本身有问题的情况由
//! [`super::try_auto_heal`] 修复后重发，不占用这里的次数。

use super::policy::UpstreamClassification;
use std::time::Duration;

/// 一次客户端请求最多发往上游的次数（含首次，不含自愈重发）
pub const MAX_ATTEMPTS: usize = 3;

/// 第 `attempt` 次（从 0 起）尝试失败后应等待多久再试；`None` 表示不再重试。
pub fn retry_delay(status: u16, error_text: &str, attempt: usize) -> Option<Duration> {
    if attempt + 1 >= MAX_ATTEMPTS
        || UpstreamClassification::classify(status, error_text, None)
            != UpstreamClassification::TransientServerError
    {
        return None;
    }
    let secs = match status {
        500 => attempt as u64 + 1,
        _ => 1 << attempt,
    };
    // 等待之后还要留出发起请求的时间，否则只是推迟报错。
    let affordable = super::budget::remaining_secs()
        .is_none_or(|remaining| remaining > secs + super::budget::MIN_ATTEMPT_BUDGET_SECS);
    affordable.then(|| Duration::from_secs(secs))
}

/// 按 [`retry_delay`] 等待；返回 `false` 表示应当结束重试。
pub async fn wait_before_retry(
    status: u16,
    error_text: &str,
    attempt: usize,
    trace_id: &str,
) -> bool {
    let Some(delay) = retry_delay(status, error_text, attempt) else {
        tracing::debug!("[{}] Not retrying after status {}", trace_id, status);
        return false;
    };
    tracing::info!(
        "[{}] Retrying after status {} in {}s (attempt {}/{})",
        trace_id,
        status,
        delay.as_secs(),
        attempt + 1,
        MAX_ATTEMPTS
    );
    tokio::time::sleep(delay).await;
    true
}

/// [Issue #3634] 为 Claude 协议收敛 Retry-After 秒数。
/// Claude Code 客户端对 Retry-After 设置了严格的 20,000ms (20s) 门禁：
/// 1. 若 Retry-After >= 20s 或缺失 (null)，立即触发 10~30 分钟的过载/限流冷冻与 fastMode 熔断；
/// 2. 若 Retry-After < 20s (且非 null)，客户端执行快速原位重试循环。
///
/// 因此网关为 Claude 协议返回的 Retry-After 必须稳定收敛至安全范围 (默认 12s，兜底 8s)。
pub fn clamp_retry_after_for_claude(sec: Option<u64>) -> u64 {
    match sec {
        Some(s) if s > 0 => s.clamp(1, 12),
        _ => 8,
    }
}

/// 判断是否为模型不存在/不支持的错误
pub fn is_model_not_found_error(status: u16, body: &str) -> bool {
    UpstreamClassification::classify(status, body, None).is_model_not_found()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_transient_server_errors_are_retried() {
        for status in [500, 503, 529] {
            assert!(retry_delay(status, "overloaded", 0).is_some(), "{status}");
        }
        for status in [400, 401, 403, 404, 429, 501, 502, 504] {
            assert_eq!(retry_delay(status, "failed", 0), None, "{status}");
        }
        assert_eq!(retry_delay(503, "model not found", 0), None);
    }

    #[test]
    fn retries_back_off_and_stop_at_the_attempt_limit() {
        let delays: Vec<_> = (0..MAX_ATTEMPTS)
            .map(|attempt| retry_delay(503, "unavailable", attempt).map(|d| d.as_secs()))
            .collect();
        assert_eq!(delays, [Some(1), Some(2), None]);
    }

    #[tokio::test]
    async fn no_retry_when_the_request_budget_cannot_cover_it() {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let ctx = crate::proxy::pipeline::RequestContext::new(deadline);
        let delay = crate::proxy::pipeline::budget::scope(ctx, async {
            retry_delay(503, "unavailable", 0)
        })
        .await;
        assert_eq!(delay, None);
    }

    #[test]
    fn claude_retry_after_stays_below_the_client_threshold() {
        assert_eq!(clamp_retry_after_for_claude(Some(1800)), 12);
        assert_eq!(clamp_retry_after_for_claude(Some(5)), 5);
        assert_eq!(clamp_retry_after_for_claude(None), 8);
    }
}
