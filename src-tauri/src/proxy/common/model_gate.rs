//! 入站模型闸门（协议无关）
//!
//! 在调用上游之前完成三件事：拒绝没有携带模型的请求、应用用户的自定义映射、拒绝被禁用的模型。
//! 模型是否真的存在由 agy 裁决，不存在时它会返回 404，这里不维护第二份名单。

use std::collections::HashMap;

use crate::proxy::common::model_mapping;

/// 网关自答文案：模型不存在（404）
pub const MODEL_NOT_EXIST: &str = "model not exist";

/// 闸门裁决结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelGate {
    /// 放行，并给出最终用于上游的模型 ID
    Allow(String),
    /// 请求缺失 model 字段，或模型已被禁用
    NotFound,
}

/// 仅应用用户自定义映射；没有命中时保留原名。
///
/// 联网修饰后缀 `-online` 不属于模型名，会先剥离再匹配。
pub fn resolve_requested_model(
    requested: &str,
    custom_mapping: &HashMap<String, String>,
) -> String {
    let resolve = |name: &str| model_mapping::resolve_custom_model_route(name, custom_mapping);
    resolve(requested).unwrap_or_else(|| match requested.strip_suffix("-online") {
        Some(base) => resolve(base).unwrap_or_else(|| base.to_string()),
        None => requested.to_string(),
    })
}

/// 把 `auto:` 规则换成 agy 当前可用模型中最合适的一个；没有合适的返回 `None`。
fn resolve_auto_target(
    target: &str,
    models: &[String],
    custom_mapping: &HashMap<String, String>,
) -> Option<String> {
    let newest = |version: &dyn Fn(&str) -> Option<(u32, u32)>| {
        models
            .iter()
            .filter_map(|id| Some((version(id)?, model_mapping::strip_tier_suffix(id))))
            .max()
            .map(|(_, id)| id)
    };
    match target {
        model_mapping::AUTO_BACKGROUND_TARGET | model_mapping::LEGACY_AUTO_BACKGROUND_TARGET => {
            let chosen = custom_mapping
                .get(model_mapping::INTERNAL_BACKGROUND_TASK)
                .map(|model| model.trim())
                .filter(|model| !model.is_empty() && !model.starts_with("auto:"));
            match chosen {
                Some(model) => Some(model.to_string()),
                None => newest(&gemini_flash_version).map(|id| format!("{id}-low")),
            }
        }
        _ if target.starts_with("auto:claude-opus") => newest(&|id| {
            id.contains("claude-opus")
                .then(|| crate::proxy::model_specs::parse_claude_version_tuple(id))
                .flatten()
        }),
        _ => target.strip_prefix("auto:").map(str::to_string),
    }
}

/// 解析 `gemini-<版本>-flash[-档位]` 的版本号（如 `gemini-3.8-flash-low` → (3, 8)）。
fn gemini_flash_version(model: &str) -> Option<(u32, u32)> {
    let base = model_mapping::strip_tier_suffix(&model.to_lowercase());
    let version = base.strip_prefix("gemini-")?.strip_suffix("-flash")?;
    if version.is_empty() || version.contains('-') {
        return None;
    }
    model_mapping::parse_version_tuple(version)
}

/// 入站模型闸门主入口。
pub async fn gate_inbound_model(
    requested_model: Option<&str>,
    custom_mapping: &tokio::sync::RwLock<HashMap<String, String>>,
) -> ModelGate {
    let requested = requested_model.map(str::trim).unwrap_or("");
    if requested.is_empty() {
        return ModelGate::NotFound;
    }
    let mut model = resolve_requested_model(requested, &*custom_mapping.read().await);
    if model.starts_with("auto:") {
        let models = crate::proxy::acp::status().await.models;
        model = resolve_auto_target(&model, &models, &*custom_mapping.read().await)
            .unwrap_or_else(|| requested.to_string());
    }

    let blocked = crate::modules::config::load_app_config()
        .map(|config| config.proxy.blocked_models)
        .unwrap_or_default();
    if [requested, model.as_str()]
        .iter()
        .any(|name| model_mapping::is_model_blocked(name, &blocked))
    {
        tracing::warn!("[ModelGate] Rejected blocked model: {}", model);
        return ModelGate::NotFound;
    }
    ModelGate::Allow(model)
}

/// 是否属于官方已下线的模型族，用于清理内置的官方模型目录。
///
/// - **Claude**：全部 3.x 及任何 < 4.6 的版本（含 4.5 / 4-5 系列）
/// - **Gemini**：全部 2.x 及更低大版本（2.5-pro / 2.5-flash / 2.0-flash …）
pub fn is_retired_model_id(model: &str) -> bool {
    let raw = model.trim().to_lowercase();
    let id = raw.strip_prefix("models/").unwrap_or(raw.as_str()).trim();

    // 生图模型族独立管理（配额桶、请求类型、尺寸后缀都与文本模型不同），
    // 不得因版本号被“已下线”规则误杀（如 gemini-3-pro-image / gemini-3.1-flash-image 及其 -2k/-4k 变体）。
    if id.contains("image") || id.starts_with("imagen") {
        return false;
    }

    if let Some(rest) = id.strip_prefix("gemini-") {
        // [Issue #4019 BUG-06] gemini-3.1-flash-lite 为已下线实验旧模型，硬门禁拦截返回 404
        if id == "gemini-3.1-flash-lite" {
            return true;
        }
        // 仅对带版本号的 Gemini ID 判定；gemini-pro / gemini-flash 这类别名交由基准线过滤器处理
        if let Some((major, _minor)) = model_mapping::parse_version_tuple(rest) {
            return major <= 2;
        }
        return false;
    }

    if id.contains("claude") {
        if id.contains("fable") || id.contains("mythos") {
            if let Some(version) = crate::proxy::model_specs::parse_claude_version_tuple(id) {
                return version < (5, 0);
            }
            return false;
        }
        if let Some(version) = crate::proxy::model_specs::parse_claude_version_tuple(id) {
            return version < (4, 6);
        }
        return id.contains("claude-3") || id.contains("claude-2");
    }

    false
}

/// 网关拒绝时写入「转出报文」面板的英文详细说明。
pub fn blocked_explanation(requested_model: &str, protocol: &str) -> serde_json::Value {
    serde_json::json!({
        "gateway_blocked": true,
        "gateway_error": "model_not_exist",
        "protocol": protocol,
        "requested_model": requested_model,
        "summary": MODEL_NOT_EXIST,
        "detail": "The request did not name a model, or the model is disabled in the gateway settings, so it was rejected without calling the upstream.",
        "hint": "Use a model ID returned by /v1/models, remove the model from the blocked list, or add a custom model mapping that points this ID to an available model."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(key, target)| (key.to_string(), target.to_string()))
            .collect()
    }

    #[test]
    fn custom_mapping_wins_and_unknown_names_pass_through() {
        let rules = mapping(&[("gpt-*", "gemini-4-neon"), ("fast", "gemini-3.8-flash-low")]);
        for (requested, expected) in [
            ("gpt-5", "gemini-4-neon"),
            ("fast", "gemini-3.8-flash-low"),
            ("fast-online", "gemini-3.8-flash-low"),
            ("gemini-9-future-online", "gemini-9-future"),
            ("no-such-model", "no-such-model"),
        ] {
            assert_eq!(resolve_requested_model(requested, &rules), expected);
        }
    }

    #[test]
    fn auto_targets_pick_the_newest_available_model() {
        let models: Vec<String> = [
            "gemini-3.7-flash",
            "gemini-3.10-flash",
            "gemini-3.10-flash-lite",
            "gemini-3.1-pro",
            "claude-opus-4-6",
            "claude-opus-5-5",
            "claude-sonnet-5-6",
        ]
        .map(String::from)
        .to_vec();
        let auto = |target: &str, rules: &[(&str, &str)]| {
            resolve_auto_target(target, &models, &mapping(rules))
        };
        for target in ["auto:background", "auto:gemini-flash-low"] {
            assert_eq!(auto(target, &[]).as_deref(), Some("gemini-3.10-flash-low"));
        }
        let manual = [("internal-background-task", "gemini-3.1-pro")];
        assert_eq!(
            auto("auto:background", &manual).as_deref(),
            Some("gemini-3.1-pro")
        );
        for target in ["auto:claude-opus", "auto:claude-opus-4-7"] {
            assert_eq!(auto(target, &[]).as_deref(), Some("claude-opus-5-5"));
        }
        assert_eq!(
            resolve_auto_target("auto:background", &[], &HashMap::new()),
            None
        );
    }

    #[tokio::test]
    async fn requests_without_a_model_are_rejected() {
        let rules = tokio::sync::RwLock::new(HashMap::new());
        for requested in [None, Some(""), Some("  ")] {
            assert_eq!(
                gate_inbound_model(requested, &rules).await,
                ModelGate::NotFound
            );
        }
    }

    #[test]
    fn retired_model_families_are_blocked() {
        for model in [
            "gemini-2.5-pro",
            "gemini-2.5-flash",
            "gemini-2.5-flash-lite",
            "gemini-2.5-flash-thinking",
            "gemini-2.0-flash",
            "models/gemini-2.5-pro",
            "gemini-3.1-flash-lite",
            "models/gemini-3.1-flash-lite",
        ] {
            assert!(
                is_retired_model_id(model),
                "{model} 应判定为已下线 Gemini 模型"
            );
        }

        for model in [
            "claude-3-5-sonnet-20241022",
            "claude-3-7-sonnet",
            "claude-3-opus",
            "claude-sonnet-4-5",
            "claude-opus-4-5-thinking",
            "claude-3-5-haiku-20241022",
            "claude-3-haiku",
            "claude-haiku-4-5",
            "claude-haiku-4-5-20251001",
            "claude-fable-4",
        ] {
            assert!(
                is_retired_model_id(model),
                "{model} 应判定为已下线 Claude 模型 (< 4.6)"
            );
        }

        for model in [
            "gemini-3.5-flash-lite",
            "gemini-3.8-flash-high",
            "gemini-4-argon",
            "claude-sonnet-4-6",
            "claude-opus-4-6-thinking",
            "claude-opus-5-5-high",
            "gpt-oss-120b-medium",
            "claude-fable-5",
            "claude-fable-5-1",
            "claude-haiku-5-5",
            "claude-opus-4-7",
        ] {
            assert!(!is_retired_model_id(model), "{model} 不应被误杀");
        }
    }

    #[test]
    fn image_model_families_are_never_retired() {
        for model in [
            "gemini-3-pro-image",
            "gemini-3-pro-image-preview",
            "gemini-3-pro-image-4k",
            "gemini-3.1-flash-image",
            "gemini-3.1-flash-image-4k-16x9",
            "imagen-3.0",
        ] {
            assert!(
                !is_retired_model_id(model),
                "{model} 属于生图模型族，不得下线"
            );
        }
    }
}
