use serde::{Deserialize, Serialize};

/// 用户令牌级模型访问策略模式
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ModelAccessMode {
    #[default]
    All,
    Allow,
    Deny,
}

/// 用户令牌级模型访问控制规则配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ModelAccessRule {
    #[serde(default)]
    pub mode: ModelAccessMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
}

impl ModelAccessRule {
    /// 别名可以命中允许规则，但拒绝规则必须同时检查解析后的真实模型，避免绕过黑名单。
    pub fn allows_request(&self, requested_model: &str, resolved_model: Option<&str>) -> bool {
        let req_clean = requested_model
            .trim()
            .strip_prefix("models/")
            .unwrap_or(requested_model.trim());
        let res_clean = resolved_model
            .map(|m| m.trim().strip_prefix("models/").unwrap_or(m.trim()))
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case(req_clean));

        match self.mode {
            ModelAccessMode::All => true,
            ModelAccessMode::Allow => {
                self.allows(req_clean) || res_clean.is_some_and(|r| self.allows(r))
            }
            ModelAccessMode::Deny => {
                self.allows(req_clean) && res_clean.is_none_or(|r| self.allows(r))
            }
        }
    }

    pub fn allows(&self, model: &str) -> bool {
        match self.mode {
            ModelAccessMode::All => true,
            ModelAccessMode::Allow => {
                !self.patterns.is_empty() && self.patterns.iter().any(|p| wildcard_match(p, model))
            }
            ModelAccessMode::Deny => {
                self.patterns.is_empty() || !self.patterns.iter().any(|p| wildcard_match(p, model))
            }
        }
    }
}

/// 通用通配符匹配（支持 `*` 和 `?`，大小写不敏感，零堆分配）
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p_bytes = pattern.trim().as_bytes();
    let t_bytes = text.trim().as_bytes();
    let mut p_idx = 0;
    let mut t_idx = 0;
    let mut star_idx = None;
    let mut match_idx = 0;

    while t_idx < t_bytes.len() {
        if p_idx < p_bytes.len()
            && (p_bytes[p_idx] == b'?'
                || p_bytes[p_idx].to_ascii_lowercase() == t_bytes[t_idx].to_ascii_lowercase())
        {
            p_idx += 1;
            t_idx += 1;
        } else if p_idx < p_bytes.len() && p_bytes[p_idx] == b'*' {
            star_idx = Some(p_idx);
            match_idx = t_idx;
            p_idx += 1;
        } else if let Some(star) = star_idx {
            p_idx = star + 1;
            match_idx += 1;
            t_idx = match_idx;
        } else {
            return false;
        }
    }

    while p_idx < p_bytes.len() && p_bytes[p_idx] == b'*' {
        p_idx += 1;
    }

    p_idx == p_bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matching_handles_prefix_suffix_and_question_marks() {
        assert!(wildcard_match("claude-3-7-sonnet", "claude-3-7-sonnet"));
        assert!(!wildcard_match("claude-3-7-sonnet", "claude-3-5-sonnet"));
        assert!(wildcard_match("Claude-*", "claude-3-7-sonnet"));
        assert!(wildcard_match("gemini-*", "GEMINI-2.5-PRO"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("*-flash", "gemini-2.5-flash"));
        assert!(wildcard_match("gemini-?.?-flash", "gemini-2.5-flash"));
        assert!(!wildcard_match("gemini-?.?-flash", "gemini-20.5-flash"));
    }

    #[test]
    fn access_rule_allow_and_deny_modes_behave_consistently() {
        let allow = ModelAccessRule {
            mode: ModelAccessMode::Allow,
            patterns: vec!["claude-*".to_string()],
        };
        assert!(allow.allows("claude-sonnet"));
        assert!(!allow.allows("gemini-pro"));

        let deny = ModelAccessRule {
            mode: ModelAccessMode::Deny,
            patterns: vec!["opus*".to_string()],
        };
        assert!(deny.allows("claude-sonnet"));
        assert!(!deny.allows_request("my-alias", Some("models/opus-4")));
    }
}
