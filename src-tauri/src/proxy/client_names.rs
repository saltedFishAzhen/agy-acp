//! 写进第三方客户端配置里的名称。
//!
//! 旧名称是项目改名前写入用户配置的内容，只用于识别和接管，不再写出。

use std::path::{Path, PathBuf};

pub const PROVIDER_ID: &str = "agy-acp";
pub const DISPLAY_NAME: &str = "Agy ACP";
pub const LEGACY_PROVIDER_ID: &str = "antigravity-manager";

const BACKUP_SUFFIX: &str = ".agy-acp.bak";
const LEGACY_BACKUP_SUFFIXES: [&str; 2] = [".antigravity-manager.bak", ".antigravity.bak"];

/// `config` 的备份位置，`name` 是备份文件名的前半部分。
///
/// 备份保存的是网关首次改写之前的用户原始配置。改名前留下的备份必须继续使用：
/// 换成新文件名重新备份，得到的会是已经被改写过的配置，用户就再也恢复不了原样。
pub fn backup_path_named(config: &Path, name: &str) -> PathBuf {
    let with_suffix = |suffix: &str| config.with_file_name(format!("{name}{suffix}"));
    let current = with_suffix(BACKUP_SUFFIX);
    if current.exists() {
        return current;
    }
    LEGACY_BACKUP_SUFFIXES
        .into_iter()
        .map(with_suffix)
        .find(|path| path.exists())
        .unwrap_or(current)
}

pub fn backup_path(config: &Path) -> PathBuf {
    let name = config.file_name().unwrap_or_default().to_string_lossy();
    backup_path_named(config, &name)
}

/// 把 `旧 id` 或 `旧 id/模型` 换成当前名称；其它内容返回 `None`。
pub fn renamed_reference(reference: &str) -> Option<String> {
    let rest = reference.strip_prefix(LEGACY_PROVIDER_ID)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{PROVIDER_ID}{rest}"))
}

/// 把 JSON 对象里以旧名称为键的条目改到当前名称下；当前名称已存在时以它为准。
pub fn adopt_legacy_keys(map: &mut serde_json::Map<String, serde_json::Value>) {
    let renamed: Vec<(String, String)> = map
        .keys()
        .filter_map(|key| Some((key.clone(), renamed_reference(key)?)))
        .collect();
    for (old, new) in renamed {
        if let Some(value) = map.remove(&old) {
            map.entry(new).or_insert(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_backup_made_before_the_rename_stays_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        assert_eq!(
            backup_path(&config),
            dir.path().join("config.json.agy-acp.bak")
        );

        for suffix in LEGACY_BACKUP_SUFFIXES {
            let legacy = dir.path().join(format!("config.json{suffix}"));
            std::fs::write(&legacy, "original").unwrap();
            assert_eq!(backup_path(&config), legacy);
            std::fs::remove_file(legacy).unwrap();
        }
    }

    #[test]
    fn only_our_own_legacy_names_are_renamed() {
        let mut map = json!({
            "antigravity-manager": 1,
            "antigravity-manager/gemini": 2,
            "antigravity-manager-extra": 3,
            "openai": 4
        });
        adopt_legacy_keys(map.as_object_mut().unwrap());
        assert_eq!(
            map,
            json!({"agy-acp": 1, "agy-acp/gemini": 2, "antigravity-manager-extra": 3, "openai": 4})
        );

        let mut both = json!({"antigravity-manager": "old", "agy-acp": "new"});
        adopt_legacy_keys(both.as_object_mut().unwrap());
        assert_eq!(both, json!({"agy-acp": "new"}));
    }
}
