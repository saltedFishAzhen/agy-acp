//! 全双工模型思考与响应统一流水线架构
//!
//! 1. 统一中间领域对象（Canonical IR）：谷歌 Gemini 标准报文 (`contents` + `generationConfig`)
//! 2. 协议进站策略适配器 (`InboundThinkingPipeline`, `UpstreamClassification`)
//! 3. 统一用量与缓存核心计算收拢与散开 (`CanonicalUsage`)
//!
//! 架构设计规范：出站发散由各协议 mapper 适配器独立实现（Gemini -> 各协议线缆格式）。
//! 出站不设统一流水线，保持协议发散的灵活性与流式稳定性。

pub mod auto_heal;
pub mod budget;
pub mod errors;
pub mod estimator;
pub mod image;
pub mod inbound;
#[cfg(test)]
mod official_alignment_tests;
pub mod policy;
#[cfg(test)]
mod prompt_rewrite_tests;
pub mod retry;
pub mod safety;
pub mod stream_lifecycle;
pub mod stream_peek;
pub mod terminal;
pub mod timing;
pub mod usage;

pub use auto_heal::{
    try_auto_heal, wrap_stream_with_empty_thinking_auto_heal, AutoHealFlags, AutoHealOutcome,
    ThinkingAutoHealContext,
};
pub use budget::{
    clamp_budget_secs, clamp_secs, current, current_deadline, deadline_now,
    effective_first_byte_caps_for, effective_gateway_budget_secs_for,
    env_gateway_request_budget_secs, estimated_tokens, exhausted, gateway_request_budget_secs,
    remaining_secs, scope_optional, set_estimated_tokens, RequestContext,
    DEFAULT_GATEWAY_REQUEST_BUDGET_SECS, MAX_EXTENDED_GATEWAY_REQUEST_BUDGET_SECS,
};
pub use estimator::{estimate_tokens, PipelineTokenEstimator};
pub use image::{
    extract_image_generation_diagnostic, response_has_inline_image_data,
    stream_chunk_has_image_data, text_has_nonempty_image_data_url,
    value_has_nonempty_image_data_url, ImageDiagnostic,
};
pub use inbound::{
    extract_client_thinking_switch, extract_gemini_thinking_fields, extract_gemini_thinking_intent,
    extract_thinking_level_str, normalize_gemini_snake_case_thinking_config,
    resolve_thinking_intent, resolve_thinking_intent_with_config, routing_effort,
    ClientThinkingSwitch, GeminiThinkingFields, InboundThinkingPipeline, ResolvedThinkingIntent,
};
pub use policy::UpstreamClassification;
pub use safety::{
    extract_prompt_block_reason, is_prompt_block_reason, is_safety_rejection_finish_reason,
    GeminiSafetyRejection, SafetyRejectionSource, SAFETY_REJECTION_FINISH_REASONS,
};
pub use stream_lifecycle::{run_stream_lifecycle, ProtocolStreamHandler, StreamLifecycleConfig};
pub use stream_peek::{
    has_anthropic_error_event, has_openai_error_event, payload_enables_thinking, peek_budget_secs,
    peek_first_data, wrap_stream_with_ttft_probe, PeekOutcome,
};
pub use usage::CanonicalUsage;
