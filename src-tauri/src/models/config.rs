use crate::modules::cloudflared::CloudflaredConfig;
use crate::proxy::ProxyConfig;
use serde::{Deserialize, Serialize};

/// Application configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Compare-and-swap token for full snapshots. Read configuration before saving.
    #[serde(default)]
    pub config_revision: u64,
    pub language: String,
    pub theme: String,
    #[serde(default)]
    pub proxy: ProxyConfig,
    #[serde(default)]
    pub auto_launch: bool,
    /// 开机自启时留在托盘，缺省视为开启。
    #[serde(default = "default_quiet_autostart")]
    pub quiet_autostart: bool,
    #[serde(default)]
    pub hidden_menu_items: Vec<String>,
    #[serde(default)]
    pub cloudflared: CloudflaredConfig,
    #[serde(default)]
    pub lightweight_mode: bool,
    #[serde(default = "default_tray_click_action")]
    pub tray_click_action: String,
    #[serde(default)]
    pub suggestion_delete_thinking_store: Option<bool>,
    #[serde(default)]
    pub thinking_cleanup_dismissed: Option<bool>,
    #[serde(default)]
    pub dismissed_thinking_cleanup_version: Option<String>,
}

fn default_tray_click_action() -> String {
    "mini".to_string()
}

fn default_quiet_autostart() -> bool {
    true
}

impl AppConfig {
    pub fn new() -> Self {
        Self {
            config_revision: 0,
            language: crate::modules::i18n::default_language(),
            theme: "system".to_string(),
            proxy: ProxyConfig::default(),
            auto_launch: false,
            quiet_autostart: true,
            hidden_menu_items: Vec::new(),
            cloudflared: CloudflaredConfig::default(),
            lightweight_mode: false,
            tray_click_action: default_tray_click_action(),
            suggestion_delete_thinking_store: None,
            thinking_cleanup_dismissed: None,
            dismissed_thinking_cleanup_version: None,
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::AppConfig;

    #[test]
    fn saved_language_is_preserved_when_loading_config() {
        let mut config = AppConfig::new();
        for language in ["en", "zh", "zh-TW", "ru"] {
            config.language = language.to_string();
            let saved = serde_json::to_string(&config).unwrap();
            let restored: AppConfig = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored.language, language);
        }
    }

    #[test]
    fn quiet_autostart_defaults_to_true_when_missing() {
        let mut config = AppConfig::new();
        config.quiet_autostart = false;
        let mut value = serde_json::to_value(&config).unwrap();
        value.as_object_mut().unwrap().remove("quiet_autostart");
        let restored: AppConfig = serde_json::from_value(value).unwrap();
        assert!(restored.quiet_autostart);

        let saved = serde_json::to_string(&config).unwrap();
        let restored: AppConfig = serde_json::from_str(&saved).unwrap();
        assert!(!restored.quiet_autostart);
    }

    #[test]
    fn tray_click_action_defaults_to_mini_when_missing() {
        let mut config = AppConfig::new();
        config.tray_click_action = "main".to_string();
        let mut value = serde_json::to_value(&config).unwrap();
        value.as_object_mut().unwrap().remove("tray_click_action");
        let restored: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(restored.tray_click_action, "mini");

        let saved = serde_json::to_string(&config).unwrap();
        let restored: AppConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.tray_click_action, "main");
    }

    #[test]
    fn legacy_config_with_removed_account_fields_loads_and_preserves_kept_values() {
        let mut cloudflared_json =
            serde_json::to_value(crate::modules::cloudflared::CloudflaredConfig::default())
                .unwrap();
        cloudflared_json["enabled"] = serde_json::Value::Bool(false);
        let proxy_json = serde_json::from_str::<serde_json::Value>(
            r#"{
                "enabled": true,
                "auto_start": true,
                "port": 19191,
                "api_key": "legacy-kept-key",
                "model_bindings": [],
                "only_raw_quota_models": true,
                "hide_unlisted_official_models": true,
                "user_agent_override": "antigravity/1.0.0",
                "saved_user_agent": "antigravity/1.0.0",
                "hub_version": "1.0.0",
                "proxy_pool": {"enabled": true, "proxies": [], "account_bindings": {}},
                "scheduling": {"mode": "balance"},
                "preferred_account_id": "acc-1",
                "qos_auto_jail": true,
                "upload_timeouts": {"connect_secs": 9},
                "model_bindings_only": true
            }"#,
        )
        .unwrap();
        let mut legacy_json = serde_json::from_str::<serde_json::Value>(
            r#"{
                "config_revision": 42,
                "language": "zh-TW",
                "theme": "dark",
                "auto_refresh": true,
                "refresh_interval": 5,
                "idle_refresh_interval": 0,
                "startup_refresh": true,
                "refresh_concurrency": 8,
                "refresh_slide_delay_secs": 0.5,
                "auto_sync": true,
                "sync_interval": 9,
                "default_export_path": "/tmp/export.json",
                "antigravity_executable": "/opt/ag",
                "antigravity_ide_executable": "/opt/ide",
                "antigravity_cli_executable": "/usr/bin/agy",
                "antigravity_args": ["--foo"],
                "auto_launch": true,
                "quiet_autostart": false,
                "scheduled_warmup": {"enabled": true, "monitored_models": ["gemini"]},
                "quota_protection": {"enabled": true, "threshold_percentage": 20},
                "pinned_quota_models": {"models": ["gemini"]},
                "circuit_breaker": {"enabled": true, "backoff_steps": [30], "lock_on_zero_quota": true},
                "hidden_menu_items": ["/quota", "/accounts"],
                "lightweight_mode": true,
                "suggestion_delete_thinking_store": true,
                "thinking_cleanup_dismissed": true,
                "dismissed_thinking_cleanup_version": "4.8.2",
                "auto_switch_classic_depleted": true,
                "classic_auto_switch": {"enabled": true, "threshold_percentage": 10, "targets": ["ide"]},
                "tray_click_action": "main",
                "wsl_sync_enabled": true,
                "wsl_custom_home": "/home/test",
                "silent_mode": true
            }"#,
        )
        .unwrap();
        legacy_json["cloudflared"] = cloudflared_json;
        legacy_json["proxy"] = proxy_json;

        let (restored, _) = crate::modules::config::parse_and_migrate_config(
            &serde_json::to_string(&legacy_json).unwrap(),
        )
        .expect("legacy config must still load");

        assert_eq!(restored.config_revision, 42);
        assert_eq!(restored.language, "zh-TW");
        assert_eq!(restored.theme, "dark");
        assert!(restored.auto_launch);
        assert!(!restored.quiet_autostart);
        assert_eq!(restored.hidden_menu_items, vec!["/quota", "/accounts"]);
        assert!(restored.lightweight_mode);
        assert_eq!(restored.tray_click_action, "main");
        assert_eq!(restored.suggestion_delete_thinking_store, Some(true));
        assert_eq!(restored.thinking_cleanup_dismissed, Some(true));
        assert_eq!(
            restored.dismissed_thinking_cleanup_version.as_deref(),
            Some("4.8.2")
        );
        assert_eq!(restored.proxy.port, 19191);
        assert_eq!(restored.proxy.api_key, "legacy-kept-key");

        let serialized = serde_json::to_value(&restored).unwrap();
        assert!(serialized.get("silent_mode").is_none());
        assert!(serialized.get("circuit_breaker").is_none());
        assert!(serialized["proxy"].get("proxy_pool").is_none());
        assert!(serialized["proxy"].get("user_agent_override").is_none());
    }
}
