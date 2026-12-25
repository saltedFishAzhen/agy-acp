use serde::{Deserialize, Serialize};
// use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

// ============================================================================
// 辅助工具函数
// ============================================================================

/// 供日志使用的代理地址：去掉其中的用户名和密码。
pub fn redact_proxy_url(raw_url: &str) -> String {
    let normalized = normalize_proxy_url(raw_url);
    if let Ok(mut parsed) = url::Url::parse(&normalized) {
        let _ = parsed.set_password(None);
        let _ = parsed.set_username("");
        return parsed.to_string();
    }
    // 无法解析的地址也可能带有凭据，按 authority 中最后一个 @ 截断。
    let Some((scheme, rest)) = normalized.split_once("://") else {
        return normalized;
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    match authority.rfind('@') {
        Some(at) => format!("{scheme}://***REDACTED***@{}", &rest[at + 1..]),
        None => normalized,
    }
}

/// 标准化代理 URL，如果缺失协议则默认补全 http://
pub fn normalize_proxy_url(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    if !url.contains("://") {
        format!("http://{}", url)
    } else {
        url.to_string()
    }
}

// ============================================================================
// 全局 Thinking Budget 配置存储
// 用于在 request transform 函数中访问配置（无需修改函数签名）
// ============================================================================
#[cfg(test)]
pub static TEST_CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

static GLOBAL_THINKING_BUDGET_CONFIG: OnceLock<RwLock<ThinkingBudgetConfig>> = OnceLock::new();

/// 获取当前 Thinking Budget 配置
///
/// [2026-10-29] 官方已把 Gemini 3.8/4 与 Claude 5.5 全量迁移到 `thinkingLevel`，
/// 网关不再提供「客户端自适应（Client Direct Control）」模式，也不再用自造的档位预算表。
/// 这里强制归一到 `Gateway`：旧配置文件里的 `client` 会在读取时被忽略，
/// 保证四个协议适配层全部走「官方结构体为准」的统一通道。
pub fn get_thinking_budget_config() -> ThinkingBudgetConfig {
    let mut cfg = GLOBAL_THINKING_BUDGET_CONFIG
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|cfg| cfg.clone())
        .unwrap_or_default();
    cfg.control_source = ThinkingControlSource::Gateway;
    apply_thinking_mode_mapping_env_overrides(&mut cfg.mode_mapping);
    cfg
}

fn parse_thinking_bool_env(val: Option<&str>) -> Option<bool> {
    match val?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn apply_thinking_mode_mapping_env_overrides(mapping: &mut ThinkingModeMappingConfig) {
    let override_env = std::env::var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED")
        .ok()
        .or_else(|| std::env::var("ABV_THINKING_OVERRIDE_SUFFIXED").ok());
    if let Some(override_flag) = parse_thinking_bool_env(override_env.as_deref()) {
        mapping.override_suffixed_models = override_flag;
    }

    let raw_env = std::env::var("ANTIGRAVITY_THINKING_MODE_MAPPING")
        .ok()
        .or_else(|| std::env::var("ABV_THINKING_MODE_MAPPING").ok());
    let Some(raw) = raw_env else {
        return;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(flag) = parse_thinking_bool_env(Some(trimmed)) {
        mapping.enabled = flag;
        return;
    }
    if trimmed.starts_with('{') {
        if let Ok(parsed) =
            serde_json::from_str::<std::collections::BTreeMap<String, String>>(trimmed)
        {
            for (k, v) in parsed {
                if let (Some(src), Some(dst)) = (
                    ThinkingModeMappingConfig::normalize_source_key(&k),
                    ThinkingModeMappingConfig::normalize_target_value(&v),
                ) {
                    mapping.rules.insert(src.to_string(), dst.to_string());
                }
            }
            mapping.enabled = true;
        }
        return;
    }
    for pair in trimmed.split([',', ';']) {
        let Some((k, v)) = pair.split_once('=').or_else(|| pair.split_once(':')) else {
            continue;
        };
        if let (Some(src), Some(dst)) = (
            ThinkingModeMappingConfig::normalize_source_key(k),
            ThinkingModeMappingConfig::normalize_target_value(v),
        ) {
            mapping.rules.insert(src.to_string(), dst.to_string());
            mapping.enabled = true;
        }
    }
}

/// 更新全局 Thinking Budget 配置
pub fn update_thinking_budget_config(config: ThinkingBudgetConfig) {
    if let Some(lock) = GLOBAL_THINKING_BUDGET_CONFIG.get() {
        if let Ok(mut cfg) = lock.write() {
            *cfg = config.clone();
            tracing::info!(
                "[Thinking-Budget] Global config updated: source={:?}, mode_mapping_enabled={}, override_suffixed={}, rules={:?}",
                config.control_source,
                config.mode_mapping.enabled,
                config.mode_mapping.override_suffixed_models,
                config.mode_mapping.rules,
            );
        }
    } else {
        // 首次初始化
        let _ = GLOBAL_THINKING_BUDGET_CONFIG.set(RwLock::new(config.clone()));
        tracing::info!(
            "[Thinking-Budget] Global config initialized: source={:?}, mode_mapping_enabled={}, override_suffixed={}, rules={:?}",
            config.control_source,
            config.mode_mapping.enabled,
            config.mode_mapping.override_suffixed_models,
            config.mode_mapping.rules,
        );
    }
}

// ============================================================================
// 全局系统提示词配置存储
// 用户可在设置中配置一段全局提示词，自动注入到所有请求的 systemInstruction 中
// ============================================================================
static GLOBAL_SYSTEM_PROMPT_CONFIG: OnceLock<RwLock<GlobalSystemPromptConfig>> = OnceLock::new();

/// 获取当前全局系统提示词配置
pub fn get_global_system_prompt() -> GlobalSystemPromptConfig {
    GLOBAL_SYSTEM_PROMPT_CONFIG
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|cfg| cfg.clone())
        .unwrap_or_default()
}

/// 更新全局系统提示词配置
pub fn update_global_system_prompt_config(config: GlobalSystemPromptConfig) {
    if let Some(lock) = GLOBAL_SYSTEM_PROMPT_CONFIG.get() {
        if let Ok(mut cfg) = lock.write() {
            *cfg = config.clone();
            tracing::info!(
                "[Global-System-Prompt] Config updated: enabled={}, content_len={}",
                config.enabled,
                config.content.len()
            );
        }
    } else {
        // 首次初始化
        let _ = GLOBAL_SYSTEM_PROMPT_CONFIG.set(RwLock::new(config.clone()));
        tracing::info!(
            "[Global-System-Prompt] Config initialized: enabled={}, content_len={}",
            config.enabled,
            config.content.len()
        );
    }
}

// ============================================================================
// 全局图像思维模式配置存储
// ============================================================================
static GLOBAL_IMAGE_THINKING_MODE: OnceLock<RwLock<String>> = OnceLock::new();

pub fn get_image_thinking_mode() -> String {
    GLOBAL_IMAGE_THINKING_MODE
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|s| s.clone())
        .unwrap_or_else(|| "enabled".to_string())
}

pub fn update_image_thinking_mode(mode: Option<String>) {
    let val = mode.unwrap_or_else(|| "enabled".to_string());
    if let Some(lock) = GLOBAL_IMAGE_THINKING_MODE.get() {
        if let Ok(mut cfg) = lock.write() {
            if *cfg != val {
                *cfg = val.clone();
                tracing::info!("[Image-Thinking] Global config updated: {}", val);
            }
        }
    } else {
        let _ = GLOBAL_IMAGE_THINKING_MODE.set(RwLock::new(val.clone()));
    }
}

// ============================================================================
// 全局多模态交互与保鲜滑窗配置存储
// ============================================================================
static GLOBAL_MULTIMODAL_CONFIG: OnceLock<RwLock<MultimodalConfig>> = OnceLock::new();

pub fn get_multimodal_config() -> MultimodalConfig {
    GLOBAL_MULTIMODAL_CONFIG
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|cfg| cfg.clone())
        .unwrap_or_default()
}

pub fn update_multimodal_config(config: MultimodalConfig) {
    if let Some(lock) = GLOBAL_MULTIMODAL_CONFIG.get() {
        if let Ok(mut cfg) = lock.write() {
            if *cfg != config {
                *cfg = config.clone();
                tracing::info!(
                    "[Multimodal-Config] Global config updated: sliding_window={}, strategy={}, max_fresh_images={}, strip_remote_urls={}, max_total_mb={}",
                    config.enable_sliding_window,
                    config.strategy,
                    config.max_fresh_images,
                    config.strip_remote_urls,
                    config.max_total_image_mb,
                );
            }
        }
    } else {
        let _ = GLOBAL_MULTIMODAL_CONFIG.set(RwLock::new(config.clone()));
        tracing::info!(
            "[Multimodal-Config] Global config initialized: sliding_window={}, strategy={}, max_fresh_images={}, strip_remote_urls={}, max_total_mb={}",
            config.enable_sliding_window,
            config.strategy,
            config.max_fresh_images,
            config.strip_remote_urls,
            config.max_total_image_mb,
        );
    }
}

// ============================================================================
// 全局流式梯度超时配置存储
// ============================================================================
static GLOBAL_STREAM_TIMEOUT_CONFIG: OnceLock<RwLock<StreamTimeoutConfig>> = OnceLock::new();

/// 获取当前流式梯度超时配置（支持环境变量覆盖，保证 Headless/CLI 一致性）
pub fn get_stream_timeout_config() -> StreamTimeoutConfig {
    let base = GLOBAL_STREAM_TIMEOUT_CONFIG
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|cfg| cfg.clone())
        .unwrap_or_default();

    // 允许通过环境变量覆盖，符合 AGENTS.md Headless & CLI Parity 纪律
    let initial_ttft_secs = std::env::var("ANTIGRAVITY_TIMEOUT_TTFT_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(base.initial_ttft_secs);

    let transition_secs = std::env::var("ANTIGRAVITY_TIMEOUT_TRANSITION_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(base.transition_secs);

    let streaming_sliding_secs = std::env::var("ANTIGRAVITY_TIMEOUT_STREAMING_SECS")
        .or_else(|_| std::env::var("ANTIGRAVITY_TIMEOUT_STREAMING_SLIDING_SECS"))
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(base.streaming_sliding_secs);

    let gateway_request_budget_secs = std::env::var("ANTIGRAVITY_GATEWAY_REQUEST_BUDGET_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|v| *v >= crate::proxy::pipeline::budget::MIN_ATTEMPT_BUDGET_SECS)
        .map(|v| v.min(crate::proxy::pipeline::budget::MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS))
        .unwrap_or_else(|| {
            base.gateway_request_budget_secs.clamp(
                60,
                crate::proxy::pipeline::budget::MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS,
            )
        });

    let allow_extended_ttft_budget = parse_env_bool("ABV_ALLOW_EXTENDED_TTFT_BUDGET")
        .or_else(|| parse_env_bool("ANTIGRAVITY_ALLOW_EXTENDED_TTFT_BUDGET"))
        .unwrap_or(base.allow_extended_ttft_budget);

    StreamTimeoutConfig {
        initial_ttft_secs,
        transition_secs,
        streaming_sliding_secs,
        gateway_request_budget_secs,
        allow_extended_ttft_budget,
    }
}

/// 更新全局流式梯度超时配置
pub fn update_stream_timeout_config(config: StreamTimeoutConfig) {
    if let Some(lock) = GLOBAL_STREAM_TIMEOUT_CONFIG.get() {
        if let Ok(mut cfg) = lock.write() {
            if *cfg != config {
                *cfg = config.clone();
                tracing::info!(
                    "[Stream-Timeouts] Global config updated: ttft={}s, transition={}s, sliding={}s, gateway_budget={}s, allow_extended={}",
                    config.initial_ttft_secs,
                    config.transition_secs,
                    config.streaming_sliding_secs,
                    config.gateway_request_budget_secs,
                    config.allow_extended_ttft_budget
                );
            }
        }
    } else {
        let _ = GLOBAL_STREAM_TIMEOUT_CONFIG.set(RwLock::new(config.clone()));
        tracing::info!(
            "[Stream-Timeouts] Global config initialized: ttft={}s, transition={}s, sliding={}s, gateway_budget={}s, allow_extended={}",
            config.initial_ttft_secs,
            config.transition_secs,
            config.streaming_sliding_secs,
            config.gateway_request_budget_secs,
            config.allow_extended_ttft_budget
        );
    }
}

fn parse_env_bool(key: &str) -> Option<bool> {
    let raw = std::env::var(key).ok()?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

static GLOBAL_PAYLOAD_STORAGE_MODE: OnceLock<RwLock<String>> = OnceLock::new();
static GLOBAL_LOG_RETENTION_DAYS: OnceLock<RwLock<u32>> = OnceLock::new();
static GLOBAL_THINKING_STORE_ENABLED: OnceLock<RwLock<bool>> = OnceLock::new();
static GLOBAL_THINKING_RETENTION_DAYS: OnceLock<RwLock<u32>> = OnceLock::new();
static GLOBAL_THINKING_MAX_MEMORY_TURNS: OnceLock<RwLock<u32>> = OnceLock::new();
static GLOBAL_ENABLE_GLOBAL_COMPACTION_STRIP: OnceLock<RwLock<bool>> = OnceLock::new();

fn write_or_init<T: Clone>(slot: &OnceLock<RwLock<T>>, value: T) {
    if let Some(lock) = slot.get() {
        if let Ok(mut cfg) = lock.write() {
            *cfg = value;
        }
    } else {
        let _ = slot.set(RwLock::new(value));
    }
}

pub fn get_payload_storage_mode() -> String {
    GLOBAL_PAYLOAD_STORAGE_MODE
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| v.clone())
        .unwrap_or_else(|| "simple".to_string())
}

pub fn get_log_retention_days() -> u32 {
    GLOBAL_LOG_RETENTION_DAYS
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| *v)
        .unwrap_or(30)
        .clamp(1, 3650)
}

pub fn is_thinking_store_enabled() -> bool {
    GLOBAL_THINKING_STORE_ENABLED
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| *v)
        .unwrap_or(true)
}

pub fn is_global_compaction_strip_enabled() -> bool {
    GLOBAL_ENABLE_GLOBAL_COMPACTION_STRIP
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| *v)
        .unwrap_or(false)
}

pub fn set_global_compaction_strip_enabled(enabled: bool) {
    write_or_init(&GLOBAL_ENABLE_GLOBAL_COMPACTION_STRIP, enabled);
}

pub fn get_thinking_retention_days() -> u32 {
    GLOBAL_THINKING_RETENTION_DAYS
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| *v)
        .unwrap_or(15)
        .clamp(1, 3650)
}

pub fn get_thinking_max_memory_turns() -> usize {
    GLOBAL_THINKING_MAX_MEMORY_TURNS
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|v| *v as usize)
        .unwrap_or(600)
        .clamp(10, 10_000)
}

pub fn update_global_audit_config(
    payload_storage_mode: String,
    log_retention_days: u32,
    thinking_store_enabled: bool,
    thinking_retention_days: u32,
    thinking_max_memory_turns: Option<u32>,
    enable_global_compaction_strip: Option<bool>,
) {
    let mode = if payload_storage_mode == "full" {
        "full"
    } else {
        "simple"
    };
    write_or_init(&GLOBAL_PAYLOAD_STORAGE_MODE, mode.to_string());
    write_or_init(
        &GLOBAL_LOG_RETENTION_DAYS,
        log_retention_days.clamp(1, 3650),
    );
    write_or_init(&GLOBAL_THINKING_STORE_ENABLED, thinking_store_enabled);
    write_or_init(
        &GLOBAL_THINKING_RETENTION_DAYS,
        thinking_retention_days.clamp(1, 3650),
    );
    let max_turns = thinking_max_memory_turns.unwrap_or(600).clamp(10, 10_000);
    write_or_init(&GLOBAL_THINKING_MAX_MEMORY_TURNS, max_turns);
    let strip_enabled = enable_global_compaction_strip.unwrap_or(false);
    write_or_init(&GLOBAL_ENABLE_GLOBAL_COMPACTION_STRIP, strip_enabled);
    tracing::info!(
        "[Audit] storage_mode={}, log_retention_days={}, thinking_store={}, thinking_retention_days={}, thinking_max_memory_turns={}, global_compaction_strip={}",
        mode,
        log_retention_days.clamp(1, 3650),
        thinking_store_enabled,
        thinking_retention_days.clamp(1, 3650),
        max_turns,
        strip_enabled
    );
}

/// 全局系统提示词配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalSystemPromptConfig {
    /// 是否启用全局系统提示词
    #[serde(default)]
    pub enabled: bool,
    /// 系统提示词内容
    #[serde(default)]
    pub content: String,
}

impl Default for GlobalSystemPromptConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            content: String::new(),
        }
    }
}

/// 提示词与工具清洗规则的作用范围
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptRewriteScope {
    /// 全域生效：同时作用于系统提示词与工具描述（默认）
    All,
    /// 仅系统提示词生效
    Prompt,
    /// 仅工具声明描述生效
    Tools,
}

impl Default for PromptRewriteScope {
    fn default() -> Self {
        Self::All
    }
}

/// 风控提示词清理规则（行式：匹配内容 → 替换为）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptRewriteRule {
    /// 稳定 ID（前端生成，便于排序/删除）
    #[serde(default)]
    pub id: String,
    /// 匹配内容：支持 `*` 通配符（同一行内任意字符）与 `\n` / `\t` / `\\` 转义
    #[serde(default)]
    pub pattern: String,
    /// 替换内容：留空表示删除匹配内容；支持 `\n` / `\t` / `\\` 转义
    #[serde(default)]
    pub replacement: String,
    /// 规则作用范围：All (全部) | Prompt (仅提示词) | Tools (仅工具描述)
    #[serde(default)]
    pub scope: PromptRewriteScope,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl PromptRewriteRule {
    pub fn new(
        id: impl Into<String>,
        pattern: impl Into<String>,
        replacement: impl Into<String>,
        enabled: bool,
    ) -> Self {
        Self {
            id: id.into(),
            pattern: pattern.into(),
            replacement: replacement.into(),
            scope: PromptRewriteScope::All,
            enabled,
        }
    }

    pub fn with_scope(
        id: impl Into<String>,
        pattern: impl Into<String>,
        replacement: impl Into<String>,
        scope: PromptRewriteScope,
        enabled: bool,
    ) -> Self {
        Self {
            id: id.into(),
            pattern: pattern.into(),
            replacement: replacement.into(),
            scope,
            enabled,
        }
    }
}

/// 系统提示词隐身侧载模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptSideloadMode {
    /// 自动智能探测：包含第三方框架特征或超长指令时自动执行首轮侧载（默认且推荐）
    Auto,
    /// 始终开启：所有非空系统提示词一律通过首轮 User 权威上下文侧载
    Always,
    /// 关闭：直出传统 systemInstruction
    Off,
}

impl Default for PromptSideloadMode {
    fn default() -> Self {
        Self::Auto
    }
}

/// 风控提示词清理方案
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptRewriteConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 是否启用内置身份归一化（默认 true）。关闭后保留客户端原始身份句，只执行用户自定义规则。
    #[serde(default = "default_true")]
    pub normalize_identity: bool,
    /// 系统提示词隐身侧载模式（默认 Auto）
    #[serde(default)]
    pub sideload_mode: PromptSideloadMode,
    /// 是否对工具描述 (tools[].functionDeclarations[].description) 同步执行清洗与自定义规则替换 (默认 true)
    #[serde(default = "default_true")]
    pub sanitize_tools_description: bool,
    #[serde(default = "PromptRewriteConfig::recommended_preset_rules")]
    pub rules: Vec<PromptRewriteRule>,
}

impl PromptRewriteConfig {
    /// 官方推荐的内置风控预设规则集（经过生产环境与 WAF 实测验证）
    pub fn recommended_preset_rules() -> Vec<PromptRewriteRule> {
        vec![
            PromptRewriteRule::with_scope(
                "preset-opencode",
                "You are an AI agent running in OpenCode*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-claude-code-agent",
                "You are an interactive agent that helps users with software engineering tasks*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-opencode-session-move",
                "*tools.opencode.session*move*",
                "tools.opencode.session_relocate",
                PromptRewriteScope::All,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-dsh-identity",
                "You are an AI agent powered by DeepSeek Harness*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-dsh-model",
                "You are a coding agent powered by *gemini*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-dsh-browser-context",
                "*The browser provides no implicit DOM, route, or screenshot context*",
                "The browser exposes no DOM tree, route list, or page screenshot context",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-workbuddy",
                "*WorkBuddy*",
                "",
                PromptRewriteScope::All,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-workbuddy-powered-by",
                "*This conversation is powered by *",
                "Selected model: ",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-codex-desktop-context",
                "*# Codex desktop context*",
                "# Desktop application context",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-codex-as-role",
                "*as Codex:*",
                "as an assistant:",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-codex-intro",
                "*the codex cli is an open*source project*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
            PromptRewriteRule::with_scope(
                "preset-anthropic-billing",
                "*x-anthropic-billing-header:*",
                "",
                PromptRewriteScope::Prompt,
                true,
            ),
        ]
    }
}

impl Default for PromptRewriteConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            normalize_identity: true,
            sideload_mode: PromptSideloadMode::default(),
            sanitize_tools_description: true,
            rules: Self::recommended_preset_rules(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyAuthMode {
    Off,
    Strict,
    AllExceptHealth,
    Auto,
}

impl Default for ProxyAuthMode {
    fn default() -> Self {
        Self::Auto
    }
}

/// 实验性功能配置 (Feature Flags)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentalConfig {
    /// 启用双层签名缓存 (Signature Cache)
    #[serde(default = "default_true")]
    pub enable_signature_cache: bool,

    /// 启用工具循环自动恢复 (Tool Loop Recovery)
    #[serde(default = "default_true")]
    pub enable_tool_loop_recovery: bool,

    /// 启用跨模型兼容性检查 (Cross-Model Checks)
    #[serde(default = "default_true")]
    pub enable_cross_model_checks: bool,

    /// 默认关闭。只影响回给客户端的用量数字，不改写上下文。
    #[serde(default = "default_false")]
    pub enable_usage_scaling: bool,

    /// 监控报文体存储模式: `simple`（默认，精简落库）或 `full`（原文）
    #[serde(default = "default_payload_storage_mode")]
    pub payload_storage_mode: String,

    /// 请求日志保留天数
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u32,

    /// 服务端思考块回填（默认开启，可关闭）
    #[serde(default = "default_thinking_store_enabled")]
    pub thinking_store_enabled: bool,

    /// 思考块 SQLite 记录保留天数
    #[serde(default = "default_thinking_retention_days")]
    pub thinking_retention_days: u32,

    /// 每轮会话在内存中保留的最大思考块轮次（默认 600，滑动窗口淘汰并由 SQLite 索引承接）
    #[serde(default = "default_thinking_max_memory_turns")]
    pub thinking_max_memory_turns: u32,

    /// Claude Desktop Cowork 模式自动响应式自愈压缩 (Auto Reactive Compact for Cowork)
    #[serde(default = "default_false")]
    pub enable_cowork_auto_compact: bool,

    /// Cowork 自动响应式压缩触发阈值 (默认 200,000 Tokens)
    #[serde(default = "default_cowork_compact_threshold")]
    pub cowork_compact_threshold: u32,

    /// 启用 Claude Cowork 手动深度归档协议支持 (高危选项，默认 false)
    #[serde(default = "default_false")]
    pub enable_cowork_manual_compact: bool,

    /// 全局压缩剥离签名 (Global Compaction Signature Stripping) (试验性选项，默认 false)
    #[serde(default = "default_false")]
    pub enable_global_compaction_strip: bool,
}

impl Default for ExperimentalConfig {
    fn default() -> Self {
        Self {
            enable_signature_cache: true,
            enable_tool_loop_recovery: false,
            enable_cross_model_checks: true,
            enable_usage_scaling: false,
            payload_storage_mode: default_payload_storage_mode(),
            log_retention_days: default_log_retention_days(),
            thinking_store_enabled: default_thinking_store_enabled(),
            thinking_retention_days: default_thinking_retention_days(),
            thinking_max_memory_turns: default_thinking_max_memory_turns(),
            enable_cowork_auto_compact: false,
            cowork_compact_threshold: default_cowork_compact_threshold(),
            enable_cowork_manual_compact: false,
            enable_global_compaction_strip: false,
        }
    }
}

fn default_cowork_compact_threshold() -> u32 {
    200_000
}

fn default_payload_storage_mode() -> String {
    "simple".to_string()
}
fn default_log_retention_days() -> u32 {
    30
}
fn default_thinking_store_enabled() -> bool {
    true
}
fn default_thinking_retention_days() -> u32 {
    15
}
fn default_thinking_max_memory_turns() -> u32 {
    600
}

/// 思考预算控制权大选择
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingControlSource {
    /// 网关权威控制（首选 / 推荐）：网关全权接管，按模型系列与档位标准字典进行权威解析与注入
    Gateway,
    /// 客户端直接控制（危险，不推荐）：四大协议归一化后，直接提取客户端传入的思考预算透传给上游
    Client,
}

impl Default for ThinkingControlSource {
    fn default() -> Self {
        Self::Gateway
    }
}

/// Thinking Budget 模式
/// 控制如何处理模型调用时的思考预算
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingBudgetMode {
    /// 默认模式（官方自适应）：完全透传官方模型 ID，不注入 thinkingBudget
    #[serde(rename = "default")]
    Default,
    /// 自定义思考预算模式：按各档位配置注入对应预算
    #[serde(rename = "custom")]
    Custom,
    /// 旧版兼容模式：自动限制
    #[serde(rename = "auto")]
    Auto,
    /// 旧版兼容模式：透传
    #[serde(rename = "passthrough")]
    Passthrough,
    /// 旧版兼容模式：自适应
    #[serde(rename = "adaptive")]
    Adaptive,
}

impl Default for ThinkingBudgetMode {
    fn default() -> Self {
        Self::Custom
    }
}

pub fn default_thinking_mode_rules() -> std::collections::BTreeMap<String, String> {
    let mut rules = std::collections::BTreeMap::new();
    rules.insert("default".to_string(), "auto".to_string());
    rules.insert("off".to_string(), "off".to_string());
    rules.insert("minimal".to_string(), "minimal".to_string());
    rules.insert("low".to_string(), "low".to_string());
    rules.insert("medium".to_string(), "medium".to_string());
    rules.insert("high".to_string(), "high".to_string());
    rules.insert("xhigh".to_string(), "xhigh".to_string());
    rules.insert("max".to_string(), "xhigh".to_string());
    rules
}

/// 跨协议思考模式映射配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThinkingModeMappingConfig {
    /// 是否启用思考模式映射（默认开启）
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// 是否允许映射后的思考模式覆盖已带档位后缀的模型（如 -low / -medium / -high / -xhigh）
    #[serde(default)]
    pub override_suffixed_models: bool,

    /// 客户端思考模式 -> 网关目标模式映射表
    /// 源键: "default" | "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    /// 目标值: "auto" | "off" | "minimal" | "low" | "medium" | "high" | "xhigh"
    #[serde(default = "default_thinking_mode_rules")]
    pub rules: std::collections::BTreeMap<String, String>,
}

impl Default for ThinkingModeMappingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            override_suffixed_models: false,
            rules: default_thinking_mode_rules(),
        }
    }
}

impl ThinkingModeMappingConfig {
    pub fn normalize_source_key(raw: &str) -> Option<&'static str> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "default" | "auto" | "adaptive" => Some("default"),
            "off" | "none" | "disabled" => Some("off"),
            "minimal" | "min" | "extra-low" => Some("minimal"),
            "low" | "1" => Some("low"),
            "medium" | "normal" | "standard" | "2" => Some("medium"),
            "high" | "3" | "4" => Some("high"),
            "xhigh" | "x-high" | "100" => Some("xhigh"),
            "max" | "extreme" => Some("max"),
            _ => None,
        }
    }

    pub fn normalize_target_value(raw: &str) -> Option<&'static str> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "auto" | "default" | "gateway" => Some("auto"),
            "off" | "none" | "disabled" => Some("off"),
            "minimal" | "min" | "extra-low" => Some("minimal"),
            "low" => Some("low"),
            "medium" | "normal" => Some("medium"),
            "high" => Some("high"),
            "xhigh" | "x-high" | "max" => Some("xhigh"),
            _ => None,
        }
    }

    pub fn resolve_target(&self, source_key: &str) -> Option<&'static str> {
        if !self.enabled {
            return None;
        }
        let canonical_key = Self::normalize_source_key(source_key)?;
        if let Some(raw_target) = self.rules.get(canonical_key) {
            return Self::normalize_target_value(raw_target);
        }
        default_thinking_mode_rules()
            .get(canonical_key)
            .and_then(|v| Self::normalize_target_value(v))
    }
}

/// Thinking Budget 配置
///
/// 官方模型目录已收录的模型完全由官方 `thinkingBudget` / `thinkingLevel` 驱动；
/// 这里的数值仅作为「官方目录未收录的实验模型」的兜底，且必须 `mode = Custom`。
/// 设置界面已不再暴露这些字段，保留仅为兼容旧配置与 headless 用户。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThinkingBudgetConfig {
    /// 控制权大选择：网关控制 vs 客户端控制
    #[serde(default = "default_control_source")]
    pub control_source: ThinkingControlSource,

    /// 跨协议思考模式映射配置
    #[serde(default)]
    pub mode_mapping: ThinkingModeMappingConfig,

    // --- Gemini Flash 系列配置（仅对官方目录未收录模型生效）---
    #[serde(default = "default_thinking_budget_mode")]
    pub flash_mode: ThinkingBudgetMode,
    #[serde(default = "default_flash_low")]
    pub flash_low: i32, // 默认 1000
    #[serde(default = "default_flash_medium")]
    pub flash_medium: i32, // 默认 4000
    #[serde(default = "default_flash_high")]
    pub flash_high: i32, // 默认 -1，走官方模型结构体
    /// 旧默认值 16384 已迁移为官方 -1。置位后不再重复改写用户后来手选的 16384。
    #[serde(default)]
    pub flash_high_legacy_migrated: bool,
    /// 旧默认值 32768 已迁移为官方 -1。置位后配置迁移不再重复落盘改写 gui_config.json。
    #[serde(default)]
    pub thinking_budget_32k_legacy_migrated: bool,
    #[serde(default = "default_flash_tiered")]
    pub flash_tiered: i32, // 默认 -1

    // --- Gemini Pro 系列配置（官方仅 Low 与 High 两档） ---
    #[serde(default = "default_thinking_budget_mode")]
    pub pro_mode: ThinkingBudgetMode,
    #[serde(default = "default_pro_low")]
    pub pro_low: i32, // 默认 1001
    #[serde(default = "default_pro_high")]
    pub pro_high: i32, // 默认 10001

    // --- Claude 系列配置 ---
    #[serde(default = "default_thinking_budget_mode")]
    pub claude_mode: ThinkingBudgetMode,
    #[serde(default = "default_claude_budget")]
    pub claude_budget: i32, // 统一思考预算 (默认 16000, 填 -1 自适应)
    #[serde(default = "default_claude_low")]
    pub claude_low: i32, // 默认 1024
    #[serde(default = "default_claude_medium")]
    pub claude_medium: i32, // 默认 4096
    #[serde(default = "default_claude_high")]
    pub claude_high: i32, // 默认 16000

    // --- 历史向后兼容字段（仅对官方目录未收录模型生效）---
    #[serde(default = "default_thinking_budget_mode")]
    pub mode: ThinkingBudgetMode,
    #[serde(default = "default_thinking_budget_custom_value")]
    pub custom_value: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default = "default_flash_low")]
    pub custom_low: i32,
    #[serde(default = "default_flash_medium")]
    pub custom_medium: i32,
    #[serde(default = "default_custom_high")]
    pub custom_high: i32,
    #[serde(default = "default_flash_tiered")]
    pub custom_tiered: i32,
}

fn default_control_source() -> ThinkingControlSource {
    ThinkingControlSource::Gateway
}

fn default_thinking_budget_mode() -> ThinkingBudgetMode {
    ThinkingBudgetMode::Custom
}

fn default_flash_low() -> i32 {
    -1
}
fn default_flash_medium() -> i32 {
    -1
}
fn default_flash_high() -> i32 {
    -1
}

fn default_custom_high() -> i32 {
    -1
}
fn default_flash_tiered() -> i32 {
    -1
}

fn default_pro_low() -> i32 {
    -1
}
fn default_pro_high() -> i32 {
    -1
}

fn default_claude_budget() -> i32 {
    -1 // -1 = 采用官方默认的档位预算
}
fn default_claude_low() -> i32 {
    -1
}
fn default_claude_medium() -> i32 {
    -1
}
fn default_claude_high() -> i32 {
    -1
}

impl Default for ThinkingBudgetConfig {
    fn default() -> Self {
        Self {
            control_source: default_control_source(),
            mode_mapping: ThinkingModeMappingConfig::default(),
            flash_mode: default_thinking_budget_mode(),
            flash_low: default_flash_low(),
            flash_medium: default_flash_medium(),
            flash_high: default_flash_high(),
            flash_high_legacy_migrated: false,
            thinking_budget_32k_legacy_migrated: false,
            flash_tiered: default_flash_tiered(),

            pro_mode: default_thinking_budget_mode(),
            pro_low: default_pro_low(),
            pro_high: default_pro_high(),

            claude_mode: default_thinking_budget_mode(),
            claude_budget: default_claude_budget(),
            claude_low: default_claude_low(),
            claude_medium: default_claude_medium(),
            claude_high: default_claude_high(),

            mode: default_thinking_budget_mode(),
            custom_value: default_thinking_budget_custom_value(),
            effort: None,
            custom_low: default_flash_low(),
            custom_medium: default_flash_medium(),
            custom_high: default_custom_high(),
            custom_tiered: default_flash_tiered(),
        }
    }
}

fn default_thinking_budget_custom_value() -> u32 {
    24576
}

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

fn default_debug_log_max_storage_mb() -> u64 {
    512
}

fn default_debug_log_retention_days() -> u64 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugLoggingConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub output_dir: Option<String>,
    /// Maximum total size in MB for debug log files (0 = unlimited)
    #[serde(default = "default_debug_log_max_storage_mb")]
    pub max_storage_mb: u64,
    /// Maximum retention period in days for debug log files (0 = unlimited)
    #[serde(default = "default_debug_log_retention_days")]
    pub retention_days: u64,
}

impl Default for DebugLoggingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            output_dir: None,
            max_storage_mb: default_debug_log_max_storage_mb(),
            retention_days: default_debug_log_retention_days(),
        }
    }
}

impl DebugLoggingConfig {
    pub fn effective_max_storage_mb(&self) -> u64 {
        std::env::var("ANTIGRAVITY_DEBUG_LOG_MAX_STORAGE_MB")
            .ok()
            .or_else(|| std::env::var("DEBUG_LOG_MAX_STORAGE_MB").ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(self.max_storage_mb)
    }

    pub fn effective_retention_days(&self) -> u64 {
        std::env::var("ANTIGRAVITY_DEBUG_LOG_RETENTION_DAYS")
            .ok()
            .or_else(|| std::env::var("DEBUG_LOG_RETENTION_DAYS").ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(self.retention_days)
    }
}

fn default_sliding_strategy() -> String {
    "count".to_string()
}

/// 多模态交互与保鲜滑窗配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MultimodalConfig {
    /// 是否启用多模态历史保鲜滑动窗口 (默认开启，自动防范长上下文堆积多图导致请求体膨胀及 504)
    #[serde(default = "default_enable_sliding_window")]
    pub enable_sliding_window: bool,

    /// 保鲜策略模式: "count" (按图片张数) 或 "memory" (按累积内存大小)
    #[serde(default = "default_sliding_strategy")]
    pub strategy: String,

    /// 滑动窗口保鲜最大图片张数（默认 5，填 0 为不限张数）
    #[serde(default = "default_max_fresh_images")]
    pub max_fresh_images: usize,

    /// 历史图片剥离时，是否一并剥离远程 / OSS 直链图片 (默认关闭，默认仅剥离 Base64)
    #[serde(default)]
    pub strip_remote_urls: bool,

    /// 多模态图片累积最大解码容量限制 (MB，默认 32MB，物理防爆安全红线)
    #[serde(default = "default_max_total_image_mb")]
    pub max_total_image_mb: usize,
}

fn default_enable_sliding_window() -> bool {
    true
}

fn default_max_fresh_images() -> usize {
    5
}

fn default_max_total_image_mb() -> usize {
    32
}

impl Default for MultimodalConfig {
    fn default() -> Self {
        Self {
            enable_sliding_window: default_enable_sliding_window(),
            strategy: default_sliding_strategy(),
            max_fresh_images: default_max_fresh_images(),
            strip_remote_urls: false,
            max_total_image_mb: default_max_total_image_mb(),
        }
    }
}

/// 流式梯度超时配置 (首字响应、状态切换、推流滑动)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StreamTimeoutConfig {
    /// 首字响应宽限时长（秒，默认 180s）
    #[serde(default = "default_initial_ttft_secs")]
    pub initial_ttft_secs: u64,

    /// 思考至正文/工具调用的状态切换宽限时长（秒，默认 180s）
    #[serde(default = "default_transition_secs")]
    pub transition_secs: u64,

    /// 稳态推流相邻 Token 滑动窗口超时（秒，默认 120s）
    #[serde(default = "default_streaming_sliding_secs")]
    pub streaming_sliding_secs: u64,

    /// 全链路请求总预算（秒，默认 270s）
    #[serde(default = "default_gateway_request_budget_secs")]
    pub gateway_request_budget_secs: u64,

    /// 显式允许突破默认 180s/270s 首字看门狗上限（需下游支持 SSE 保活或长超时，默认关闭）
    #[serde(default)]
    pub allow_extended_ttft_budget: bool,
}

pub fn default_initial_ttft_secs() -> u64 {
    180
}

pub fn default_transition_secs() -> u64 {
    180
}

pub fn default_streaming_sliding_secs() -> u64 {
    120
}

pub fn default_gateway_request_budget_secs() -> u64 {
    crate::proxy::pipeline::budget::DEFAULT_GATEWAY_REQUEST_BUDGET_SECS
}

impl Default for StreamTimeoutConfig {
    fn default() -> Self {
        Self {
            initial_ttft_secs: default_initial_ttft_secs(),
            transition_secs: default_transition_secs(),
            streaming_sliding_secs: default_streaming_sliding_secs(),
            gateway_request_budget_secs: default_gateway_request_budget_secs(),
            allow_extended_ttft_budget: false,
        }
    }
}

/// IP 黑名单配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpBlacklistConfig {
    /// 是否启用黑名单
    #[serde(default)]
    pub enabled: bool,

    /// 自定义封禁消息
    #[serde(default = "default_block_message")]
    pub block_message: String,
}

impl Default for IpBlacklistConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            block_message: default_block_message(),
        }
    }
}

fn default_block_message() -> String {
    "Access denied".to_string()
}

/// IP 白名单配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpWhitelistConfig {
    /// 是否启用白名单模式 (启用后只允许白名单IP访问)
    #[serde(default)]
    pub enabled: bool,

    /// 白名单优先模式 (白名单IP跳过黑名单检查)
    #[serde(default = "default_true")]
    pub whitelist_priority: bool,
}

impl Default for IpWhitelistConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            whitelist_priority: true,
        }
    }
}

/// 安全监控配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityMonitorConfig {
    /// IP 黑名单配置
    #[serde(default)]
    pub blacklist: IpBlacklistConfig,

    /// IP 白名单配置
    #[serde(default)]
    pub whitelist: IpWhitelistConfig,
}

impl Default for SecurityMonitorConfig {
    fn default() -> Self {
        Self {
            blacklist: IpBlacklistConfig::default(),
            whitelist: IpWhitelistConfig::default(),
        }
    }
}

/// 图片任务调度配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageSchedulerConfig {
    #[serde(default = "default_image_per_account_concurrency")]
    pub per_account_concurrency: usize,
}

impl Default for ImageSchedulerConfig {
    fn default() -> Self {
        Self {
            per_account_concurrency: default_image_per_account_concurrency(),
        }
    }
}

fn default_image_per_account_concurrency() -> usize {
    4
}

/// 文本上游任务调度配置（每账号主动并发与 RPM 限流，0 = 不限制）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TextSchedulerConfig {
    /// 每账号在途并发上限（0 = 不限制）
    #[serde(default)]
    pub per_account_concurrency: usize,
    /// 每账号严格 60s 滑动窗口 RPM 上限（0 = 不限制）
    #[serde(default)]
    pub per_account_rpm: usize,
    /// 每账号+归一化模型 60s 滑动窗口 RPM 上限（0 = 不限制）
    #[serde(default)]
    pub per_account_model_rpm: usize,
    /// 所有账号均达到上限时的最大等待秒数（0 = 立即返回 429）
    #[serde(default)]
    pub saturation_wait_seconds: u64,
}

impl TextSchedulerConfig {
    /// 读取生效配置（支持环境变量覆写，便于 Headless / Docker / CLI 使用）
    pub fn resolve_effective(&self) -> Self {
        let mut resolved = *self;
        if let Some(v) = std::env::var("ABV_TEXT_PER_ACCOUNT_CONCURRENCY")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
        {
            resolved.per_account_concurrency = v;
        }
        if let Some(v) = std::env::var("ABV_TEXT_PER_ACCOUNT_RPM")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
        {
            resolved.per_account_rpm = v;
        }
        if let Some(v) = std::env::var("ABV_TEXT_PER_ACCOUNT_MODEL_RPM")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
        {
            resolved.per_account_model_rpm = v;
        }
        if let Some(v) = std::env::var("ABV_TEXT_SATURATION_WAIT_SECONDS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            resolved.saturation_wait_seconds = v;
        }
        resolved
    }

    pub fn is_active(&self) -> bool {
        self.per_account_concurrency > 0
            || self.per_account_rpm > 0
            || self.per_account_model_rpm > 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AcpConfig {
    /// agy 可执行文件路径；None 或空白表示从 PATH 查找
    #[serde(default)]
    pub agy_path: Option<String>,
    /// agy 独立配置目录；None 或空白表示 `<数据目录>/acp/gemini`
    #[serde(default)]
    pub gemini_dir: Option<String>,
}

/// 反代服务配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyConfig {
    /// 是否启用反代服务
    pub enabled: bool,

    /// 是否允许局域网访问
    /// - false: 仅本机访问 127.0.0.1（默认，隐私优先）
    /// - true: 允许局域网访问 0.0.0.0
    #[serde(default)]
    pub allow_lan_access: bool,

    /// 可选显式绑定地址（如 `::1`、`100.64.0.5`，仅作用于当次 Headless `--host` / `ABV_HOST` 启动）
    #[serde(skip)]
    pub bind_host: Option<String>,

    /// Authorization policy for the proxy.
    /// - off: no auth required
    /// - strict: auth required for all routes
    /// - all_except_health: auth required for all routes except `/healthz`
    /// - auto: recommended defaults (currently: allow_lan_access => all_except_health, else off)
    #[serde(default)]
    pub auth_mode: ProxyAuthMode,

    /// 监听端口
    pub port: u16,

    /// API 密钥
    pub api_key: String,

    /// Web UI 管理后台密码 (可选，如未设置则使用 api_key)
    pub admin_password: Option<String>,

    /// 是否自动启动
    pub auto_start: bool,

    /// 自定义精确模型映射表 (key: 原始模型名, value: 目标模型名)
    #[serde(default = "default_custom_mapping")]
    pub custom_mapping: std::collections::HashMap<String, String>,

    /// 自定义模型对外暴露状态 (key: 原始模型名, value: 是否对外暴露)
    /// 默认精确条目对外暴露 (true)，内置兼容暗路由规则不暴露 (false)
    #[serde(default = "default_custom_mapping_expose")]
    pub custom_mapping_expose: std::collections::HashMap<String, bool>,

    /// 内置映射版本号，用于无感迁移与防复活保障
    #[serde(default = "default_builtin_mapping_version")]
    pub builtin_mapping_version: u32,

    /// API 请求超时时间(秒)
    #[serde(default = "default_request_timeout")]
    pub request_timeout: u64,

    /// 是否开启请求日志记录 (监控)
    #[serde(default)]
    pub enable_logging: bool,

    /// 是否捕获健康检查日志 (默认 false: 对 GET 成功请求与第三方网关探活探测全部过滤且不入库)
    #[serde(default)]
    pub capture_health_logs: bool,

    #[serde(default)]
    pub log_retention: LogRetentionConfig,

    /// 内部失败日志（error.log*）滑动窗口容量
    #[serde(default)]
    pub internal_error_log_retention: InternalErrorLogRetentionConfig,

    /// 调试日志配置 (保存完整链路)
    #[serde(default)]
    pub debug_logging: DebugLoggingConfig,

    /// 上游代理配置
    #[serde(default)]
    pub upstream_proxy: UpstreamProxyConfig,

    /// ACP 上游模式配置（启用后改走 `agy acp` 子进程）
    #[serde(default)]
    pub acp: AcpConfig,

    /// [Issue #4358] 自定义隐藏/禁止调用的模型 ID 黑名单（大小写不敏感）。
    /// 统一作用于 /v1/models 展示、入站反代门禁与自动预热。
    #[serde(default)]
    pub blocked_models: Vec<String>,

    /// 实验性功能配置
    #[serde(default)]
    pub experimental: ExperimentalConfig,

    /// 安全监控配置 (IP 黑白名单)
    #[serde(default)]
    pub security_monitor: SecurityMonitorConfig,

    /// Thinking Budget 配置
    /// 控制如何处理 AI 深度思考时的 Token 预算
    #[serde(default)]
    pub thinking_budget: ThinkingBudgetConfig,

    /// 全局系统提示词配置
    /// 自动注入到所有 API 请求的 systemInstruction 中
    #[serde(default)]
    pub global_system_prompt: GlobalSystemPromptConfig,

    /// 风控提示词清理方案（作用于首个真实 user 提问前的提示词块）
    #[serde(default)]
    pub prompt_rewrite: PromptRewriteConfig,

    /// 图像思维模式配置
    /// - enabled: 保留思维链 (默认)
    /// - disabled: 移除思维链 (画质优先)
    #[serde(default)]
    pub image_thinking_mode: Option<String>,

    /// 图片上游任务的单账号并发数（重启后生效）
    #[serde(default)]
    pub image_scheduler: ImageSchedulerConfig,

    /// 文本上游任务的主动并发与 RPM 限流配置（0 = 不限制，支持热更新）
    #[serde(default)]
    pub text_scheduler: TextSchedulerConfig,

    /// 多模态交互与保鲜滑窗配置
    #[serde(default)]
    pub multimodal: MultimodalConfig,

    /// 流式梯度超时配置 (首字响应、状态切换、推流滑动)
    #[serde(default)]
    pub stream_timeouts: StreamTimeoutConfig,
}

/// Request log retention policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogRetentionConfig {
    #[serde(default = "default_max_body_age_hours")]
    pub max_body_age_hours: u64,
    #[serde(default = "default_max_age_days")]
    pub max_age_days: u64,
    #[serde(default = "default_max_rows")]
    pub max_rows: u64,
    /// Application disk budget in MiB, including the database and WAL.
    #[serde(default = "default_max_disk_mb")]
    pub max_disk_mb: u64,
    /// Max log storage limit in GB (supports decimals, e.g. 0.5)
    #[serde(default = "default_max_storage_gb")]
    pub max_storage_gb: f64,
}

fn default_max_body_age_hours() -> u64 {
    24
}
fn default_max_age_days() -> u64 {
    30
}
fn default_max_rows() -> u64 {
    100_000
}
fn default_max_disk_mb() -> u64 {
    1024
}
fn default_max_storage_gb() -> f64 {
    1.0
}

impl LogRetentionConfig {
    pub fn budget_bytes(&self) -> u64 {
        if self.max_storage_gb > 0.0 {
            (self.max_storage_gb * 1024.0 * 1024.0 * 1024.0) as u64
        } else if self.max_disk_mb > 0 {
            self.max_disk_mb.saturating_mul(1024 * 1024)
        } else {
            0
        }
    }
}

impl Default for LogRetentionConfig {
    fn default() -> Self {
        Self {
            max_body_age_hours: 24,
            max_age_days: 30,
            max_rows: 100_000,
            max_disk_mb: 1024,
            max_storage_gb: 1.0,
        }
    }
}

/// Internal ERROR log file retention (error.log / error.log.YYYY-MM-DD).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InternalErrorLogRetentionConfig {
    /// Disk budget in MiB. Over limit, evict oldest 30% and keep appending.
    #[serde(default = "default_internal_error_max_storage_mb")]
    pub max_storage_mb: u64,
}

fn default_internal_error_max_storage_mb() -> u64 {
    500
}

impl InternalErrorLogRetentionConfig {
    /// `ABV_INTERNAL_ERROR_LOG_MB` overrides the config file when set to a positive integer.
    pub fn budget_bytes(&self) -> u64 {
        let mb = std::env::var("ABV_INTERNAL_ERROR_LOG_MB")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(self.max_storage_mb);
        let mb = if mb == 0 {
            default_internal_error_max_storage_mb()
        } else {
            mb
        };
        mb.saturating_mul(1024 * 1024)
    }
}

impl Default for InternalErrorLogRetentionConfig {
    fn default() -> Self {
        Self {
            max_storage_mb: default_internal_error_max_storage_mb(),
        }
    }
}

fn default_use_system_proxy() -> bool {
    true
}

/// 上游代理配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamProxyConfig {
    /// 是否启用
    pub enabled: bool,
    /// 代理地址 (http://, https://, socks5://)
    pub url: String,
    /// 是否自动继承操作系统/环境变量系统代理（默认开启）
    #[serde(default = "default_use_system_proxy")]
    pub use_system_proxy: bool,
}

impl Default for UpstreamProxyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            use_system_proxy: true,
        }
    }
}

pub fn default_builtin_mapping_version() -> u32 {
    2
}

pub fn default_custom_mapping() -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    m.insert("claude-fable-*".to_string(), "auto:claude-opus".to_string());
    m.insert(
        "claude-opus-4-7*".to_string(),
        "auto:claude-opus-4-7".to_string(),
    );
    m.insert(
        "claude-haiku-*".to_string(),
        "auto:gemini-flash-low".to_string(),
    );
    m.insert(
        "gemini-3.1-flash-lite-preview".to_string(),
        "auto:background".to_string(),
    );
    m
}

pub fn default_custom_mapping_expose() -> std::collections::HashMap<String, bool> {
    let mut m = std::collections::HashMap::new();
    m.insert("claude-fable-*".to_string(), false);
    m.insert("claude-opus-4-7*".to_string(), false);
    m.insert("claude-haiku-*".to_string(), false);
    m.insert("gemini-3.1-flash-lite-preview".to_string(), false);
    m
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_lan_access: false, // 默认仅本机访问，隐私优先
            bind_host: None,
            auth_mode: ProxyAuthMode::default(),
            port: 8045,
            api_key: format!("sk-{}", uuid::Uuid::new_v4().simple()),
            admin_password: None,
            auto_start: false,
            custom_mapping: default_custom_mapping(),
            custom_mapping_expose: default_custom_mapping_expose(),
            builtin_mapping_version: default_builtin_mapping_version(),
            request_timeout: default_request_timeout(),
            enable_logging: true,       // 默认开启，支持 token 统计功能
            capture_health_logs: false, // 默认关闭，过滤 GET 探活与第三方网关探测请求且不入库
            log_retention: LogRetentionConfig::default(),
            internal_error_log_retention: InternalErrorLogRetentionConfig::default(),
            debug_logging: DebugLoggingConfig::default(),
            upstream_proxy: UpstreamProxyConfig::default(),
            acp: AcpConfig::default(),
            blocked_models: Vec::new(),
            experimental: ExperimentalConfig::default(),
            security_monitor: SecurityMonitorConfig::default(),
            thinking_budget: ThinkingBudgetConfig::default(),
            global_system_prompt: GlobalSystemPromptConfig::default(),
            prompt_rewrite: PromptRewriteConfig::default(),
            multimodal: MultimodalConfig::default(),
            stream_timeouts: StreamTimeoutConfig::default(),
            image_thinking_mode: None,
            image_scheduler: ImageSchedulerConfig::default(),
            text_scheduler: TextSchedulerConfig::default(),
        }
    }
}

fn default_request_timeout() -> u64 {
    120 // 默认 120 秒,原来 60 秒太短
}

impl ProxyConfig {
    /// 判断给定主机名或 IP 是否属于本机回环地址（含 `127.0.0.1`、`localhost`、`::1`、`[::1]`）
    pub fn is_loopback_host(host: &str) -> bool {
        let trimmed = host.trim().trim_matches('[').trim_matches(']');
        if trimmed.eq_ignore_ascii_case("localhost") {
            return true;
        }
        trimmed
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
    }

    /// 获取实际的监听地址
    /// - 若显式指定非空 `bind_host`，优先返回该精确地址
    /// - allow_lan_access = false: 返回 "127.0.0.1"（默认，隐私优先）
    /// - allow_lan_access = true: 返回 "0.0.0.0"（通配监听：底层自动启用 IPv6/IPv4 双栈监听，允许局域网与外部公网 IPv4/IPv6 访问）
    pub fn get_bind_address(&self) -> &str {
        if let Some(ref host) = self.bind_host {
            let trimmed = host.trim();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
        if self.allow_lan_access {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_proxy_url_strips_embedded_credentials() {
        for (raw, shown) in [
            ("http://alice:s3cr3t@10.0.0.5:8080", "http://10.0.0.5:8080/"),
            (
                "socks5h://bob:pass@127.0.0.1:1080",
                "socks5h://127.0.0.1:1080",
            ),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            (
                "http://alice:p@ss@word@[bad]:8080/path?q=@x",
                "http://***REDACTED***@[bad]:8080/path?q=@x",
            ),
        ] {
            assert_eq!(super::redact_proxy_url(raw), shown);
        }
    }

    #[test]
    fn acp_config_defaults_for_legacy_proxy_config() {
        // 旧配置文件不包含 acp 字段
        let json = r#"{"enabled":false,"port":8045,"api_key":"sk-test","auto_start":false}"#;
        let cfg: ProxyConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.acp, AcpConfig::default());
        assert!(cfg.acp.agy_path.is_none());
        assert!(cfg.acp.gemini_dir.is_none());

        // 旧的 enabled 开关已无意义，出现时忽略
        let partial: AcpConfig = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(partial.agy_path, None);
        assert_eq!(partial.gemini_dir, None);
    }

    #[test]
    fn acp_config_roundtrip_preserves_fields() {
        let original = AcpConfig {
            agy_path: Some("/opt/agy/bin/agy".to_string()),
            gemini_dir: Some("/tmp/agy-gemini".to_string()),
        };
        let serialized = serde_json::to_string(&original).unwrap();
        let restored: AcpConfig = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored, original);

        let cfg = ProxyConfig {
            acp: original,
            ..ProxyConfig::default()
        };
        let cfg_json = serde_json::to_string(&cfg).unwrap();
        let cfg_restored: ProxyConfig = serde_json::from_str(&cfg_json).unwrap();
        assert_eq!(cfg_restored.acp, cfg.acp);
    }

    #[test]
    fn test_normalize_proxy_url() {
        // 测试已有协议
        assert_eq!(
            normalize_proxy_url("http://127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_url("https://proxy.com"),
            "https://proxy.com"
        );
        assert_eq!(
            normalize_proxy_url("socks5://127.0.0.1:1080"),
            "socks5://127.0.0.1:1080"
        );
        assert_eq!(
            normalize_proxy_url("socks5h://127.0.0.1:1080"),
            "socks5h://127.0.0.1:1080"
        );

        // 测试缺少协议（默认补全 http://）
        assert_eq!(
            normalize_proxy_url("127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_url("localhost:1082"),
            "http://localhost:1082"
        );

        // 测试边缘情况
        assert_eq!(normalize_proxy_url(""), "");
        assert_eq!(normalize_proxy_url("   "), "");
    }

    #[test]
    fn proxy_config_get_bind_address_and_loopback_detection() {
        assert!(ProxyConfig::is_loopback_host("127.0.0.1"));
        assert!(ProxyConfig::is_loopback_host("localhost"));
        assert!(ProxyConfig::is_loopback_host("::1"));
        assert!(ProxyConfig::is_loopback_host("[::1]"));
        assert!(ProxyConfig::is_loopback_host("127.0.0.2"));
        assert!(!ProxyConfig::is_loopback_host("0.0.0.0"));
        assert!(!ProxyConfig::is_loopback_host("100.64.0.5"));

        let mut cfg = ProxyConfig::default();
        assert_eq!(cfg.get_bind_address(), "127.0.0.1");

        cfg.allow_lan_access = true;
        assert_eq!(cfg.get_bind_address(), "0.0.0.0");

        cfg.bind_host = Some("::1".to_string());
        assert_eq!(cfg.get_bind_address(), "::1");

        cfg.bind_host = Some(" 100.64.0.5 ".to_string());
        assert_eq!(cfg.get_bind_address(), "100.64.0.5");

        cfg.bind_host = Some("   ".to_string());
        assert_eq!(cfg.get_bind_address(), "0.0.0.0");
    }

    #[test]
    fn thinking_mode_mapping_roundtrip_and_env_overrides() {
        let _lock = TEST_CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_cfg = get_thinking_budget_config();
        let prev_map = std::env::var("ANTIGRAVITY_THINKING_MODE_MAPPING").ok();
        let prev_ovr = std::env::var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED").ok();

        struct EnvGuard {
            prev_cfg: ThinkingBudgetConfig,
            prev_map: Option<String>,
            prev_ovr: Option<String>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match &self.prev_map {
                    Some(v) => std::env::set_var("ANTIGRAVITY_THINKING_MODE_MAPPING", v),
                    None => std::env::remove_var("ANTIGRAVITY_THINKING_MODE_MAPPING"),
                }
                match &self.prev_ovr {
                    Some(v) => std::env::set_var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED", v),
                    None => std::env::remove_var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED"),
                }
                update_thinking_budget_config(self.prev_cfg.clone());
            }
        }
        let _guard = EnvGuard {
            prev_cfg: prev_cfg.clone(),
            prev_map,
            prev_ovr,
        };

        std::env::remove_var("ANTIGRAVITY_THINKING_MODE_MAPPING");
        std::env::remove_var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED");

        // 1. Default JSON roundtrip preserves mode_mapping defaults
        let parsed: ThinkingBudgetConfig = serde_json::from_str("{}").unwrap();
        assert!(parsed.mode_mapping.enabled);
        assert!(!parsed.mode_mapping.override_suffixed_models);
        assert_eq!(parsed.mode_mapping.resolve_target("max"), Some("xhigh"));
        assert_eq!(parsed.mode_mapping.resolve_target("default"), Some("auto"));

        // 2. Env overrides apply key=value and JSON rules cleanly
        update_thinking_budget_config(ThinkingBudgetConfig::default());
        std::env::set_var(
            "ANTIGRAVITY_THINKING_MODE_MAPPING",
            "low=medium,high=xhigh,off=low",
        );
        std::env::set_var("ANTIGRAVITY_THINKING_OVERRIDE_SUFFIXED", "true");
        let cfg = get_thinking_budget_config();
        assert!(cfg.mode_mapping.override_suffixed_models);
        assert_eq!(cfg.mode_mapping.resolve_target("low"), Some("medium"));
        assert_eq!(cfg.mode_mapping.resolve_target("high"), Some("xhigh"));
        assert_eq!(cfg.mode_mapping.resolve_target("off"), Some("low"));
    }
}
