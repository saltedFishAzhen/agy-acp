//! CLI Handler Module
//! Handles lightweight CLI subcommands (status, login, sync) for terminal workflows.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const KNOWN_SUBCOMMANDS: &[&str] = &["status", "login", "sync", "help"];

pub async fn try_handle_cli(args: &[String]) -> Result<bool, String> {
    if args.len() < 2 {
        return Ok(false);
    }

    let subcmd = args[1].as_str();

    if subcmd == "--help" {
        print_cli_help();
        return Ok(true);
    }

    // Preserve GUI / headless server launch flags, OS arguments, and deep links.
    // `-h` at top level stays Ok(false) so `agy-acp-server -h <host>` still works.
    if subcmd.starts_with('-')
        || subcmd.starts_with('/')
        || subcmd.contains("://")
        || Path::new(subcmd).is_absolute()
    {
        return Ok(false);
    }

    match subcmd {
        "status" => {
            handle_status_command().await?;
            Ok(true)
        }
        "login" => {
            handle_login_command().await?;
            Ok(true)
        }
        "sync" => {
            handle_sync_command(&args[2..]).await?;
            Ok(true)
        }
        "help" => {
            print_cli_help();
            Ok(true)
        }
        other => {
            if let Some(suggestion) = suggest_subcommand(other) {
                Err(format!(
                    "未知 CLI 子命令 / Unknown CLI subcommand: '{}'。你是不是想输入 / Did you mean: `{}`? 运行 `agy-acp help` 查看用法 / Run `agy-acp help` for usage.",
                    other, suggestion
                ))
            } else {
                Err(format!(
                    "未知 CLI 子命令 / Unknown CLI subcommand: '{}'。运行 `agy-acp help` 查看用法 / Run `agy-acp help` for usage.",
                    other
                ))
            }
        }
    }
}

fn print_cli_help() {
    println!(
        "Agy ACP CLI\n\n\
        Usage:\n  agy-acp <COMMAND>\n\n\
        Commands:\n  \
        status               Show ACP upstream process and login status\n  \
        login                Run the official `agy acp --login` flow in this terminal\n  \
        sync [target]        Sync agent client config to local gateway (dsh, claude, codex, gemini, opencode, jeikcode, grok, all)\n  \
        help                 Show this help message"
    );
}

async fn handle_status_command() -> Result<(), String> {
    let status = crate::proxy::acp::status().await;
    println!("ACP running: {}", status.running);
    println!("Logged in: {}", status.logged_in);
    if let Some(version) = status.agy_version.as_deref() {
        println!("agy version: {}", version);
    }
    if !status.models.is_empty() {
        println!("Models: {}", status.models.join(", "));
    }
    if let Some(cmd) = status.login_command.as_deref() {
        println!("Login command: {}", cmd);
    }
    if let Some(err) = status.error.as_deref() {
        println!("Error: {}", err);
    }
    Ok(())
}

fn build_login_bridge_config() -> Result<acp_bridge::BridgeConfig, String> {
    let mut proxy_config = crate::modules::config::load_app_config()
        .map(|c| c.proxy)
        .unwrap_or_default();

    if let Ok(v) = std::env::var("ABV_AGY_PATH") {
        if !v.trim().is_empty() {
            proxy_config.acp.agy_path = Some(v.trim().to_string());
        }
    }
    if let Ok(v) = std::env::var("ABV_ACP_GEMINI_DIR") {
        if !v.trim().is_empty() {
            proxy_config.acp.gemini_dir = Some(v.trim().to_string());
        }
    }

    let explicit = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let root = crate::modules::data_dir::get_data_dir()?.join("acp");
    Ok(acp_bridge::BridgeConfig {
        agy_path: explicit(&proxy_config.acp.agy_path).unwrap_or_else(|| PathBuf::from("agy")),
        gemini_dir: explicit(&proxy_config.acp.gemini_dir).unwrap_or_else(|| root.join("gemini")),
        work_dir: root.join("work"),
        proxy: crate::proxy::system_proxy::resolve_effective_upstream_proxy_url(Some(
            &proxy_config.upstream_proxy,
        )),
    })
}

async fn handle_login_command() -> Result<(), String> {
    let cfg = build_login_bridge_config()?;
    println!("Executing login command:\n  {}", cfg.login_command());

    let mut cmd = Command::new(&cfg.agy_path);
    cmd.arg("acp")
        .arg("--login")
        .arg("--gemini-dir")
        .arg(&cfg.gemini_dir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    #[cfg(target_os = "linux")]
    crate::utils::command::clean_appimage_env(&mut cmd);

    if let Some(ref proxy) = cfg.proxy {
        if !proxy.trim().is_empty() {
            cmd.env("HTTPS_PROXY", proxy)
                .env("https_proxy", proxy)
                .env("HTTP_PROXY", proxy)
                .env("http_proxy", proxy);
        }
    }

    let agy_display = cfg.agy_path.display().to_string();
    let status = tokio::task::spawn_blocking(move || cmd.status())
        .await
        .map_err(|e| format!("登录任务失败: {}", e))?
        .map_err(|e| format!("启动登录进程失败 ({}): {}", agy_display, e))?;

    if status.success() {
        Ok(())
    } else {
        Err(format!("登录命令退出码非零: {:?}", status.code()))
    }
}

fn suggest_subcommand(input: &str) -> Option<&'static str> {
    let normalized = input.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }

    KNOWN_SUBCOMMANDS
        .iter()
        .filter_map(|&cmd| {
            let dist = levenshtein_distance(&normalized, cmd);
            (dist <= 2).then_some((dist, cmd))
        })
        .min_by_key(|(dist, _)| *dist)
        .map(|(_, cmd)| cmd)
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }

    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0usize; b_chars.len() + 1];

    for (i, ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[b_chars.len()]
}

fn read_proxy_port_and_raw_json() -> Option<(u16, serde_json::Value)> {
    let data_dir = crate::modules::data_dir::get_data_dir().ok()?;
    let cfg_path = data_dir.join("gui_config.json");
    let content = std::fs::read_to_string(cfg_path).ok()?;
    let val = serde_json::from_str::<serde_json::Value>(&content).ok()?;
    let port = val
        .get("proxy")
        .and_then(|p| p.get("port"))
        .and_then(|v| v.as_u64())
        .unwrap_or(8045) as u16;
    Some((port, val))
}

fn read_proxy_port_and_api_key() -> (u16, Option<String>) {
    if let Ok(cfg) = crate::modules::config::load_app_config() {
        let key = (!cfg.proxy.api_key.trim().is_empty()).then_some(cfg.proxy.api_key);
        return (cfg.proxy.port, key);
    }

    if let Some((port, val)) = read_proxy_port_and_raw_json() {
        let key = val
            .get("proxy")
            .and_then(|p| p.get("api_key"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        return (port, key);
    }

    (8045, None)
}

async fn handle_sync_command(args: &[String]) -> Result<(), String> {
    let mut target_app = "dsh".to_string();
    let mut model: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--model" || arg == "-m" {
            if i + 1 < args.len() {
                model = Some(args[i + 1].clone());
                i += 1;
            }
        } else if !arg.starts_with('-') {
            target_app = arg.to_lowercase();
        }
        i += 1;
    }

    let (port, api_key_opt) = read_proxy_port_and_api_key();
    let api_key = api_key_opt.unwrap_or_default();
    let proxy_url = format!("http://127.0.0.1:{}", port);

    println!(
        "\x1b[34m[Antigravity CLI]\x1b[0m 正在一键同步 Agent 工具配置 / Syncing Agent config (目标/Target: \x1b[1m{}\x1b[0m)...",
        target_app
    );

    use crate::proxy::cli_sync::{sync_config, CliApp};

    let target_model = model.unwrap_or_else(|| "gemini-3.8-flash-high".to_string());

    match target_app.as_str() {
        "dsh" | "deepseek" | "deepseek-harness" | "deepseek_harness" => {
            sync_config(
                &CliApp::DeepSeekHarness,
                &proxy_url,
                &api_key,
                Some(&target_model),
            )?;
            println!(
                "\x1b[32m✔ 成功同步配置到 DeepSeek Harness / Synced to DeepSeek Harness!\x1b[0m"
            );
            println!("  • 适配模式 / Mode: \x1b[36mWeb GUI (dsh web) & CLI (dsh)\x1b[0m");
            println!("  • 接口地址 / Base URL: \x1b[36m{}/v1\x1b[0m", proxy_url);
            println!(
                "  • 默认模型 / Default Model: \x1b[36m{}\x1b[0m",
                target_model
            );
            println!("  • 配置文件 / Config Files:");
            println!("    - ~/.dsh/profiles/desktop/cordis.patch.yml (CLI & Desktop)");
            println!("    - ~/.dsh/profiles/web/cordis.patch.yml (Web GUI)");
            println!("    - ~/.dsh/.credentials.yaml");
        }
        "claude" | "claude-code" | "claudecode" => {
            sync_config(&CliApp::Claude, &proxy_url, &api_key, Some(&target_model))?;
            println!(
                "\x1b[32m✔ 成功同步配置到 Claude Code / Synced to Claude Code!\x1b[0m (模型/Model: {})",
                target_model
            );
        }
        "codex" => {
            let codex_url = format!("{}/v1", proxy_url);
            sync_config(&CliApp::Codex, &codex_url, &api_key, Some(&target_model))?;
            println!(
                "\x1b[32m✔ 成功同步配置到 Codex AI / Synced to Codex AI!\x1b[0m (模型/Model: {})",
                target_model
            );
        }
        "gemini" | "agy" => {
            sync_config(&CliApp::Gemini, &proxy_url, &api_key, Some(&target_model))?;
            println!(
                "\x1b[32m✔ 成功同步配置到 Antigravity CLI (agy) / Synced to Antigravity CLI!\x1b[0m (模型/Model: {})",
                target_model
            );
        }
        "opencode" => {
            let opencode_url = format!("{}/v1", proxy_url);
            sync_config(
                &CliApp::OpenCode,
                &opencode_url,
                &api_key,
                Some(&target_model),
            )?;
            println!("\x1b[32m✔ 成功同步配置到 OpenCode / Synced to OpenCode!\x1b[0m");
        }
        "jeikcode" => {
            let jeik_url = format!("{}/v1", proxy_url);
            sync_config(&CliApp::JeikCode, &jeik_url, &api_key, Some(&target_model))?;
            println!(
                "\x1b[32m✔ 成功同步配置到 JeikCode / Synced to JeikCode!\x1b[0m (模型/Model: {})",
                target_model
            );
        }
        "grok" | "grokbuild" => {
            let grok_url = format!("{}/v1", proxy_url);
            sync_config(&CliApp::GrokBuild, &grok_url, &api_key, Some(&target_model))?;
            println!(
                "\x1b[32m✔ 成功同步配置到 Grok Build / Synced to Grok Build!\x1b[0m (模型/Model: {})",
                target_model
            );
        }
        "all" => {
            let apps = [
                (
                    CliApp::DeepSeekHarness,
                    "DeepSeek Harness (Web GUI & CLI)",
                    true,
                ),
                (CliApp::Claude, "Claude Code", false),
                (CliApp::Codex, "Codex AI", true),
                (CliApp::Gemini, "Antigravity CLI (agy)", false),
                (CliApp::OpenCode, "OpenCode", true),
                (CliApp::JeikCode, "JeikCode", true),
                (CliApp::GrokBuild, "Grok Build", true),
            ];
            for (app, name, needs_v1) in apps {
                let url = if needs_v1 {
                    format!("{}/v1", proxy_url)
                } else {
                    proxy_url.clone()
                };
                if let Err(e) = sync_config(&app, &url, &api_key, Some(&target_model)) {
                    eprintln!(
                        "  \x1b[31m✘\x1b[0m 同步 {} 失败 / Failed to sync {}: {}",
                        name, name, e
                    );
                } else {
                    println!("  \x1b[32m✔\x1b[0m 已同步 / Synced {}", name);
                }
            }
            println!("\x1b[32m🎉 全部 Agent 工具配置同步完成 / All Agent configs synced!\x1b[0m");
        }
        other => {
            return Err(format!(
                "未知的 Agent 工具 / Unknown Agent tool: '{}'。支持 / Supported: dsh, claude, codex, gemini, opencode, jeikcode, grok, all",
                other
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_subcommand_matches_close_typos_only() {
        assert_eq!(suggest_subcommand("stauts"), Some("status"));
        assert_eq!(suggest_subcommand("logni"), Some("login"));
        assert_eq!(suggest_subcommand("synch"), Some("sync"));
        assert_eq!(suggest_subcommand("unknown-subcommand-xyz"), None);
        assert_eq!(suggest_subcommand("   "), None);
    }

    #[test]
    fn known_subcommands_exclude_account_switching() {
        assert!(KNOWN_SUBCOMMANDS.contains(&"status"));
        assert!(KNOWN_SUBCOMMANDS.contains(&"login"));
        assert!(KNOWN_SUBCOMMANDS.contains(&"sync"));
        assert!(!KNOWN_SUBCOMMANDS.contains(&"switch"));
        assert!(!KNOWN_SUBCOMMANDS.contains(&"import"));
        assert!(!KNOWN_SUBCOMMANDS.contains(&"list"));
    }
}
