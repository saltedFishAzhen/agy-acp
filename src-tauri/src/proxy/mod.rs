// proxy 模块 - API 反代服务

// 现有模块 (保留)
pub mod config;
pub mod security;
pub mod server;

// 新架构模块
pub mod acp; // ACP 上游（官方 agy 进程）
pub mod audio; // 音频处理模块
pub mod cache_manager; // Context Cache 管理 (前缀哈希 → cache_id 映射)
pub mod cache_profile; // 签名缓存环境自适应预设
pub mod cli_sync; // CLI 配置同步 (v3.3.35)
pub mod client_names; // 写进第三方客户端配置里的名称
pub mod common; // 公共工具
pub mod debug_logger;
pub mod droid_sync; // Droid (Factory CLI) 配置同步
pub mod handlers; // API 端点处理器
pub mod hermes_sync; // Hermes Agent 配置同步
pub mod http_session_store; // HTTP多轮对话会话历史存储
pub mod mappers; // 协议转换器
pub mod middleware; // Axum 中间件
pub mod model_specs; // 模型规格管理 (v4.1.29)
pub mod monitor; // 监控
pub mod openclaw_sync; // OpenClaw 配置同步
pub mod opencode_sync; // OpenCode 配置同步
pub mod payload_audit; // 报文审计：头脱敏 / 简要存储
pub mod session_manager; // 会话指纹管理
pub mod signature_cache; // Signature Cache (v3.3.16)
pub mod stage_trace; // 请求阶段时间线（可观测性）
pub mod system_proxy; // 跨平台系统代理探测
pub mod text_scheduler; // 文本请求的并发与每分钟请求数限制
pub mod thinking_store; // 服务端完整思考块存储
pub mod upstream; // 上游客户端
pub mod video; // 视频处理模块

pub use cache_profile::{cache_profile, CacheProfile};
pub use config::get_stream_timeout_config;
pub use config::update_global_system_prompt_config;
pub use config::update_image_thinking_mode;
pub use config::update_multimodal_config;
pub use config::update_stream_timeout_config;
pub use config::update_thinking_budget_config;
pub use config::ProxyAuthMode;
pub use config::ProxyConfig;
pub use config::StreamTimeoutConfig;
pub use security::ProxySecurityConfig;
pub use server::AxumServer;
pub use signature_cache::SignatureCache;

#[cfg(test)]
pub mod tests;

pub mod adapters;
pub mod pipeline;
