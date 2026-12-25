use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelListingMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_images: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_thinking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_mime_types: Option<std::collections::HashMap<String, bool>>,
}

impl ModelListingMeta {
    /// 逐字段合并：当前字段为 None 时，用 other 的对应字段填充；保持先见者优先的稳定性
    pub fn merge_from(&mut self, other: &Self) {
        if self.display_name.is_none() {
            self.display_name = other.display_name.clone();
        }
        if self.supports_images.is_none() {
            self.supports_images = other.supports_images;
        }
        if self.supports_thinking.is_none() {
            self.supports_thinking = other.supports_thinking;
        }
        if self.thinking_budget.is_none() {
            self.thinking_budget = other.thinking_budget;
        }
        if self.recommended.is_none() {
            self.recommended = other.recommended;
        }
        if self.max_tokens.is_none() {
            self.max_tokens = other.max_tokens;
        }
        if self.max_output_tokens.is_none() {
            self.max_output_tokens = other.max_output_tokens;
        }
        if self.supported_mime_types.is_none() {
            self.supported_mime_types = other.supported_mime_types.clone();
        }
    }
}

impl From<&crate::models::OfficialModelInfo> for ModelListingMeta {
    fn from(info: &crate::models::OfficialModelInfo) -> Self {
        Self {
            display_name: info.display_name.clone(),
            supports_images: info.supports_images,
            supports_thinking: info.supports_thinking,
            thinking_budget: info.thinking_budget.map(|b| b as i32),
            recommended: info.recommended,
            max_tokens: info.max_tokens.map(|t| t as i32),
            max_output_tokens: info.max_output_tokens.map(|t| t as i32),
            supported_mime_types: info.supported_mime_types.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_listing_meta_serialization_skips_none() {
        let meta = ModelListingMeta {
            display_name: Some("Gemini 3.7 Flash".to_string()),
            supports_images: Some(true),
            supports_thinking: Some(true),
            thinking_budget: Some(2048),
            ..Default::default()
        };
        let val = serde_json::to_value(&meta).unwrap();
        assert_eq!(val["display_name"], "Gemini 3.7 Flash");
        assert_eq!(val["supports_images"], true);
        assert_eq!(val["supports_thinking"], true);
        assert_eq!(val["thinking_budget"], 2048);
        assert!(val.get("max_tokens").is_none());
        assert!(val.get("max_output_tokens").is_none());
        assert!(val.get("recommended").is_none());
        assert!(val.get("supported_mime_types").is_none());
    }

    #[test]
    fn test_model_listing_meta_merge_from() {
        let mut meta_a = ModelListingMeta {
            display_name: Some("Model A".to_string()),
            supports_images: Some(true),
            ..Default::default()
        };
        let meta_b = ModelListingMeta {
            display_name: Some("Model B".to_string()),
            supports_images: Some(false),
            supports_thinking: Some(true),
            max_output_tokens: Some(8192),
            ..Default::default()
        };
        meta_a.merge_from(&meta_b);

        assert_eq!(meta_a.display_name.as_deref(), Some("Model A"));
        assert_eq!(meta_a.supports_images, Some(true));
        assert_eq!(meta_a.supports_thinking, Some(true));
        assert_eq!(meta_a.max_output_tokens, Some(8192));
    }
}
