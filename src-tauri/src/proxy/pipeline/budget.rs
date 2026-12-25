//! 请求级全局预算（协议无关的 Pipeline 横切能力）
//!
//! # 为什么放在 Pipeline 而不是各 handler
//!
//! 四大协议适配器（OpenAI Responses / OpenAI Chat Completions / Anthropic Claude /
//! Google Gemini）最终都汇聚到同一个厂商无关的上游客户端
//! `upstream::client::call`。把预算收敛在这里，
//! 可以保证四条链路**只有一份实现、一个上限**，不会随协议各自漂移。
//!
//! # 两件职责
//!
//! 1. **时间预算**：入口中间件创建截止时刻；上游客户端把每次调用夹到剩余值；
//!    耗尽即返回终态错误，各 handler 统一不再重试、直接 504。
//! 2. **规模提示**：handler 把真实估算 token 数写进来，供首字节预算按真实 prefill
//!    规模选取，而不是只靠 `body_len / 3.5` 猜（工具 schema 大或含 base64 图片时会低估）。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::task_local;

/// 默认全局预算（秒）
///
/// 取 270s：比 Claude Code 的 300s 首包看门狗留 30s 余量，仍能在客户端放弃前
/// 返回结构化 504；同时比原来的 240s 多 30s，给超大上下文 prefill 与大体积上传留空间。
pub const DEFAULT_GATEWAY_REQUEST_BUDGET_SECS: u64 = 270;

/// 显式放宽模式下允许的全局请求预算硬上限（秒）
pub const MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS: u64 = 3600;

/// 单个上游尝试允许的最小剩余预算（秒）：低于它就不再发起新尝试
pub const MIN_ATTEMPT_BUDGET_SECS: u64 = 5;

task_local! {
    /// 当前请求的上下文（仅由请求入口中间件注入）
    static REQUEST_CONTEXT: Arc<RequestContext>;
}

/// 一条客户端请求在网关内部的运行期上下文
pub struct RequestContext {
    deadline: std::time::Instant,
    estimated_tokens: AtomicU32,
    allow_local_files: AtomicBool,
    model_access:
        parking_lot::RwLock<Option<(crate::models::model_access::ModelAccessRule, String)>>,
}

impl RequestContext {
    pub fn new(deadline: std::time::Instant) -> Arc<Self> {
        Arc::new(Self {
            deadline,
            estimated_tokens: AtomicU32::new(0),
            allow_local_files: AtomicBool::new(false),
            model_access: parking_lot::RwLock::new(None),
        })
    }

    pub fn set_allow_local_files(&self, allow: bool) {
        self.allow_local_files.store(allow, Ordering::Relaxed);
    }

    /// Authentication installs the rule before dispatch. Adapters only supply the original alias.
    pub fn set_model_access(
        &self,
        rule: Option<crate::models::model_access::ModelAccessRule>,
        requested: &str,
    ) {
        *self.model_access.write() = rule.map(|rule| (rule, requested.to_owned()));
    }

    pub fn check_model_access(&self, body: &serde_json::Value) -> Result<(), String> {
        let policy = self.model_access.read();
        let Some((rule, requested)) = policy.as_ref() else {
            return Ok(());
        };
        let target = body
            .get("model")
            .or_else(|| body.pointer("/request/model"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if !target.is_empty() && rule.allows_request(requested, Some(target)) {
            return Ok(());
        }
        Err(format!(
            "{}Model '{}' is not permitted for this API token",
            super::terminal::MODEL_ACCESS_TERMINAL_MARKER,
            target
        ))
    }

    fn remaining_secs(&self) -> u64 {
        self.deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_secs()
    }

    /// 派生一个“共享截止时刻、但独立估算”的子上下文
    ///
    /// 用于同一请求内并行的子任务（例如一次生成 n 张图片）：它们共享同一个总预算，
    /// 但各自是不同的 body。
    pub fn fork(&self) -> Arc<Self> {
        Arc::new(Self {
            deadline: self.deadline,
            estimated_tokens: AtomicU32::new(self.estimated_tokens.load(Ordering::Relaxed)),
            allow_local_files: AtomicBool::new(self.allow_local_files.load(Ordering::Relaxed)),
            model_access: parking_lot::RwLock::new(self.model_access.read().clone()),
        })
    }
}

/// 读取环境变量 `ANTIGRAVITY_GATEWAY_REQUEST_BUDGET_SECS`（未设置或非法则返回 `None`）。
pub fn env_gateway_request_budget_secs() -> Option<u64> {
    std::env::var("ANTIGRAVITY_GATEWAY_REQUEST_BUDGET_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v >= MIN_ATTEMPT_BUDGET_SECS)
}

/// 纯函数：根据 `StreamTimeoutConfig` 与显式环境变量计算生效的全局请求预算（秒）。
pub fn effective_gateway_budget_secs_for(
    stream_cfg: &crate::proxy::config::StreamTimeoutConfig,
    env_override: Option<u64>,
) -> u64 {
    if let Some(env_secs) = env_override {
        return env_secs.min(MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS);
    }
    let configured = stream_cfg.gateway_request_budget_secs.clamp(
        MIN_ATTEMPT_BUDGET_SECS,
        MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS,
    );
    if stream_cfg.allow_extended_ttft_budget {
        configured
    } else {
        configured.min(DEFAULT_GATEWAY_REQUEST_BUDGET_SECS)
    }
}

/// 纯函数：返回当前生效的 `(text_base_cap, ceiling_cap)`（秒）。
///
/// 默认维持 `(180, 270)` 客户端安全上限；当开启 `allow_extended_ttft_budget`
/// 或显式通过环境变量将全局预算提升到 `> 270s` 时，按生效全局预算放宽。
pub fn effective_first_byte_caps_for(
    stream_cfg: &crate::proxy::config::StreamTimeoutConfig,
    env_override: Option<u64>,
) -> (u64, u64) {
    let extended = stream_cfg.allow_extended_ttft_budget
        || env_override.is_some_and(|s| s > DEFAULT_GATEWAY_REQUEST_BUDGET_SECS);
    let ceiling = effective_gateway_budget_secs_for(stream_cfg, env_override).max(15);
    if extended {
        (ceiling, ceiling)
    } else {
        (
            crate::proxy::upstream::client::MAX_FIRST_BYTE_BUDGET_SECS.min(ceiling),
            crate::proxy::upstream::client::MAX_FIRST_BYTE_CEILING_SECS.min(ceiling),
        )
    }
}

/// 读取生效的全局预算（优先级：环境变量 > 运行时热配置 > 默认 270s）
pub fn gateway_request_budget_secs() -> u64 {
    static WARNED_EXTENDED_BUDGET: AtomicBool = AtomicBool::new(false);
    let secs = effective_gateway_budget_secs_for(
        &crate::proxy::config::get_stream_timeout_config(),
        env_gateway_request_budget_secs(),
    );
    if secs > 300 && !WARNED_EXTENDED_BUDGET.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            budget_secs = secs,
            "全局请求预算 {}s 已超过常见客户端首包看门狗（jeikcode 180s / Claude Code 300s）：\
             超时场景会由客户端先断开，网关侧只能以 [Stage] outcome=canceled 留痕，无法返回结构化 504",
            secs
        );
    }
    secs
}

/// 新建一个“从现在开始”的截止时刻
pub fn deadline_now() -> std::time::Instant {
    std::time::Instant::now() + Duration::from_secs(gateway_request_budget_secs())
}

/// 在给定 future 上挂载请求上下文
pub async fn scope<F: std::future::Future>(ctx: Arc<RequestContext>, fut: F) -> F::Output {
    REQUEST_CONTEXT.scope(ctx, fut).await
}

/// 在「可选」上下文上挂载请求预算（`None` 时直接执行）
///
/// task_local 不会跨 `tokio::spawn` 传递：图片生成等 `JoinSet` 子任务必须在**spawn 前**
/// 捕获 `current()`，再在子任务内用本函数恢复，否则看不到截止时刻。
pub async fn scope_optional<F: std::future::Future>(
    ctx: Option<Arc<RequestContext>>,
    fut: F,
) -> F::Output {
    match ctx {
        Some(ctx) => scope(ctx, fut).await,
        None => fut.await,
    }
}

/// 读取当前请求上下文（后台任务为 None）
pub fn current() -> Option<Arc<RequestContext>> {
    REQUEST_CONTEXT.try_with(Arc::clone).ok()
}

/// 当前请求的截止时刻（无入口上下文时为 None）
pub fn current_deadline() -> Option<std::time::Instant> {
    current().map(|ctx| ctx.deadline)
}

/// 剩余预算（秒）；无入口上下文时返回 None（表示不受全局约束）
pub fn remaining_secs() -> Option<u64> {
    current().map(|ctx| ctx.remaining_secs())
}

/// 全局预算是否已不足以再发起一次上游尝试
pub fn exhausted() -> bool {
    remaining_secs()
        .map(|remaining| remaining < MIN_ATTEMPT_BUDGET_SECS)
        .unwrap_or(false)
}

/// 把单次上游调用的内部预算夹到“本请求剩余全局预算”
///
/// 没有入口上下文（后台任务）时原样返回，行为不变。
pub fn clamp_budget_secs(budget_secs: u64) -> u64 {
    match remaining_secs() {
        Some(remaining) => budget_secs.min(remaining.max(MIN_ATTEMPT_BUDGET_SECS)),
        None => budget_secs,
    }
}

/// 把「响应头之后仍要等上游」的某个阶段超时夹到本请求剩余预算内（预留 2s 收尾余量）
///
/// 用于 peek 首个 chunk 之类的二次等待：这些阶段如果不受全局预算约束，
/// 「270s 总预算」就只能约束单次调用，实际总时长可以叠加到 270s 之外。
pub fn clamp_secs(budget_secs: u64) -> u64 {
    match remaining_secs() {
        Some(remaining) => {
            budget_secs.min(remaining.saturating_sub(2).max(MIN_ATTEMPT_BUDGET_SECS))
        }
        None => budget_secs,
    }
}

/// handler 写入真实估算 token 数（供首字节预算按真实 prefill 规模取值）
///
/// 0 会被忽略：估算失败时保留已有值/回退到体积估算，避免把预算压到 1 token。
pub fn set_estimated_tokens(tokens: u32) {
    if tokens == 0 {
        return;
    }
    if let Some(ctx) = current() {
        ctx.estimated_tokens.store(tokens, Ordering::Relaxed);
    }
}

/// 读取 handler 写入的真实估算 token 数；未写入时返回 None
pub fn estimated_tokens() -> Option<u32> {
    current().and_then(|ctx| match ctx.estimated_tokens.load(Ordering::Relaxed) {
        0 => None,
        tokens => Some(tokens),
    })
}

/// 设置当前请求是否允许读取本地磁盘文件（仅限本机直连回环且非 UserToken 子令牌）
pub fn set_allow_local_files(allow: bool) {
    if let Some(ctx) = current() {
        ctx.set_allow_local_files(allow);
    }
}

/// 当前请求上下文是否允许读取本地多模态文件（默认严格关闭）
pub fn can_read_local_files() -> bool {
    current()
        .map(|ctx| ctx.allow_local_files.load(Ordering::Relaxed))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_budget_leaves_room_before_client_watchdog() {
        // 必须小于 Claude Code 的 300s 看门狗，才可能在客户端放弃前返回结构化 504
        assert!(DEFAULT_GATEWAY_REQUEST_BUDGET_SECS < 300);
        assert!(DEFAULT_GATEWAY_REQUEST_BUDGET_SECS > 240);
    }

    #[tokio::test]
    async fn scope_exposes_remaining_and_clamps_budget() {
        // 无上下文：不约束
        assert_eq!(remaining_secs(), None);
        assert!(!exhausted());
        assert_eq!(clamp_budget_secs(9_999), 9_999);

        let ctx = RequestContext::new(deadline_now());
        scope(ctx, async {
            let remaining = remaining_secs().expect("deadline must be visible");
            assert!(remaining >= DEFAULT_GATEWAY_REQUEST_BUDGET_SECS - 2);
            assert!(clamp_budget_secs(10_000) <= DEFAULT_GATEWAY_REQUEST_BUDGET_SECS);
        })
        .await;
    }

    #[tokio::test]
    async fn expired_deadline_is_reported_as_exhausted() {
        let expired = std::time::Instant::now() - Duration::from_secs(1);
        scope(RequestContext::new(expired), async {
            assert!(exhausted());
            assert_eq!(
                clamp_budget_secs(120),
                MIN_ATTEMPT_BUDGET_SECS,
                "exhausted budget must collapse to the minimal attempt window"
            );
        })
        .await;
    }

    #[tokio::test]
    async fn fork_shares_deadline_but_keeps_its_own_estimate() {
        let parent = RequestContext::new(deadline_now());
        let child = parent.fork();
        assert_eq!(child.deadline, parent.deadline);
        scope(child, async { set_estimated_tokens(42) }).await;
        scope(parent, async { assert_eq!(estimated_tokens(), None) }).await;
    }

    #[tokio::test]
    async fn estimated_tokens_roundtrip() {
        assert_eq!(estimated_tokens(), None);
        scope(RequestContext::new(deadline_now()), async {
            assert_eq!(estimated_tokens(), None);
            set_estimated_tokens(150_000);
            assert_eq!(estimated_tokens(), Some(150_000));
        })
        .await;
    }

    #[test]
    fn extended_budget_requires_opt_in_unless_env_overridden() {
        let mut cfg = crate::proxy::config::StreamTimeoutConfig {
            gateway_request_budget_secs: 900,
            allow_extended_ttft_budget: false,
            ..Default::default()
        };

        assert_eq!(
            effective_gateway_budget_secs_for(&cfg, None),
            DEFAULT_GATEWAY_REQUEST_BUDGET_SECS
        );
        assert_eq!(effective_first_byte_caps_for(&cfg, None), (180, 270));

        cfg.allow_extended_ttft_budget = true;
        assert_eq!(effective_gateway_budget_secs_for(&cfg, None), 900);
        assert_eq!(effective_first_byte_caps_for(&cfg, None), (900, 900));

        // Explicit env override lifts caps even if allow_extended_ttft_budget is false.
        cfg.allow_extended_ttft_budget = false;
        assert_eq!(effective_gateway_budget_secs_for(&cfg, Some(1200)), 1200);
        assert_eq!(
            effective_first_byte_caps_for(&cfg, Some(1200)),
            (1200, 1200)
        );
    }
}
