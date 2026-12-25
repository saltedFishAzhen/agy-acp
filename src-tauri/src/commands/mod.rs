use crate::models::AppConfig;
use crate::modules;
use std::path::{Path, PathBuf};
use tauri::{Emitter, Manager};

pub mod autostart;
pub mod cloudflared;
pub mod patch;
pub mod proxy;
pub mod security;
pub mod user_token;
pub use patch::*;

pub use crate::modules::token_stats::{TokenStatsAggregated, TokenStatsSummary};
pub use crate::modules::update_checker::UpdateInfo;

#[tauri::command]
pub async fn save_config(
    app: tauri::AppHandle,
    proxy_state: tauri::State<'_, crate::commands::proxy::ProxyServiceState>,
    config: AppConfig,
) -> Result<AppConfig, String> {
    let _publication = modules::config::lock_config_publication().await?;
    let config = modules::config::save_generic_app_config(config)?;

    crate::modules::logger::set_internal_error_log_budget_bytes(
        config.proxy.internal_error_log_retention.budget_bytes(),
    );
    if let Err(e) =
        tokio::task::spawn_blocking(crate::modules::logger::apply_internal_error_log_retention)
            .await
            .map_err(|e| e.to_string())?
    {
        tracing::warn!("Failed to apply internal error log retention: {}", e);
    }

    let _ = app.emit("config://updated", ());
    let _ = app.emit(
        "app://theme-changed",
        serde_json::json!({ "theme": config.theme.clone() }),
    );
    let _ = app.emit(
        "app://language-changed",
        serde_json::json!({ "language": config.language.clone() }),
    );

    crate::commands::proxy::apply_global_proxy_configs(&config.proxy);

    let monitor_lock = proxy_state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        monitor.set_enabled(config.proxy.enable_logging);
        monitor.set_capture_health_logs(config.proxy.capture_health_logs);
    }
    drop(monitor_lock);

    for server in proxy_state.active_axum_servers().await {
        server.update_mapping(&config.proxy).await;
        server.update_security(&config.proxy).await;
        server.update_experimental(&config.proxy).await;
        server.update_debug_logging(&config.proxy).await;
        server.update_text_scheduler(config.proxy.text_scheduler);
    }

    crate::utils::http::invalidate_shared_clients();
    crate::proxy::acp::configure(&config.proxy).await?;

    Ok(config)
}

#[tauri::command]
pub async fn load_config() -> Result<AppConfig, String> {
    modules::load_app_config()
}

#[tauri::command]
pub async fn get_config() -> Result<AppConfig, String> {
    load_config().await
}

fn resolve_existing_or_parent(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|e| format!("failed_to_resolve_path: {}", e));
    }

    let parent = path
        .parent()
        .ok_or_else(|| "invalid_path: missing parent directory".to_string())?;
    let canonical_parent = parent
        .canonicalize()
        .map_err(|e| format!("failed_to_resolve_parent: {}", e))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| "invalid_path: missing file name".to_string())?;
    Ok(canonical_parent.join(file_name))
}

fn is_sensitive_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let sensitive_prefixes = [
        "/etc/",
        "/var/spool/cron",
        "/root/",
        "/proc/",
        "/sys/",
        "/dev/",
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\users\\administrator",
        "c:\\pagefile.sys",
    ];

    sensitive_prefixes
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
}

fn validate_user_json_path(path: &str, must_exist: bool) -> Result<PathBuf, String> {
    let requested = PathBuf::from(path);
    if requested.as_os_str().is_empty() {
        return Err("invalid_path: empty path".to_string());
    }
    if !requested.is_absolute() {
        return Err("invalid_path: absolute path is required".to_string());
    }

    let resolved = resolve_existing_or_parent(&requested)?;
    if is_sensitive_path(&resolved) {
        return Err("security_denied: sensitive system path is not allowed".to_string());
    }

    let is_json = resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if !is_json {
        return Err("invalid_path: only .json files are allowed".to_string());
    }

    if must_exist {
        let metadata = std::fs::metadata(&resolved)
            .map_err(|e| format!("failed_to_read_file_metadata: {}", e))?;
        if !metadata.is_file() {
            return Err("invalid_path: expected a regular file".to_string());
        }
    }

    Ok(resolved)
}

#[tauri::command]
pub async fn save_text_file(path: String, content: String) -> Result<(), String> {
    let path = validate_user_json_path(&path, false)?;
    std::fs::write(&path, content).map_err(|e| format!("写入文件失败: {}", e))
}

#[tauri::command]
pub async fn read_text_file(path: String) -> Result<String, String> {
    let path = validate_user_json_path(&path, true)?;
    std::fs::read_to_string(&path).map_err(|e| format!("读取文件失败: {}", e))
}

#[tauri::command]
pub async fn clear_log_cache() -> Result<(), String> {
    modules::logger::clear_logs()
}

#[tauri::command]
pub async fn open_data_folder() -> Result<(), String> {
    let path = modules::data_dir::get_data_dir()?;

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {}", e))?;
    }

    #[cfg(target_os = "windows")]
    {
        use crate::utils::command::CommandExtWrapper;
        std::process::Command::new("explorer")
            .creation_flags_windows()
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {}", e))?;
    }

    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {}", e))?;
    }

    Ok(())
}

#[tauri::command]
pub async fn get_data_dir_path() -> Result<String, String> {
    let path = modules::data_dir::get_data_dir()?;
    Ok(modules::data_dir::format_data_dir_path(&path))
}

#[tauri::command]
pub async fn get_internal_error_log_path() -> Result<String, String> {
    let path = modules::logger::internal_error_log_path()?;
    Ok(modules::data_dir::format_data_dir_path(&path))
}

#[tauri::command]
pub async fn get_debug_file_usage() -> Result<crate::proxy::debug_logger::DebugFileUsage, String> {
    tokio::task::spawn_blocking(|| {
        let cfg = modules::load_app_config()?.proxy.debug_logging;
        crate::proxy::debug_logger::debug_file_usage(&cfg)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn clear_debug_files(
    expected_dir: String,
) -> Result<crate::proxy::debug_logger::DebugCleanupResult, String> {
    tokio::task::spawn_blocking(move || {
        let cfg = modules::load_app_config()?.proxy.debug_logging;
        crate::proxy::debug_logger::clear_debug_files(&cfg, &expected_dir)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_internal_error_log_disk_size() -> Result<u64, String> {
    tokio::task::spawn_blocking(modules::logger::internal_error_log_disk_size)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_data_dir(
    path: String,
    proxy_state: tauri::State<'_, crate::commands::proxy::ProxyServiceState>,
    cf_state: tauri::State<'_, crate::commands::cloudflared::CloudflaredState>,
) -> Result<String, String> {
    {
        let instance_running = proxy_state.instance.read().await.is_some();
        let mut any_server_running = instance_running;
        if !any_server_running {
            for server in proxy_state.active_axum_servers().await {
                if *server.is_running.read().await {
                    any_server_running = true;
                    break;
                }
            }
        }
        if any_server_running {
            return Err("请先停止 API 反代服务，再迁移数据目录".to_string());
        }
    }
    {
        let lock = cf_state.manager.read().await;
        if let Some(manager) = lock.as_ref() {
            let status = manager.get_status().await;
            if status.running {
                return Err("请先停止 Cloudflared 隧道，再迁移数据目录".to_string());
            }
        }
    }

    let new_path = tokio::task::spawn_blocking(move || {
        modules::data_dir::migrate_data_dir(PathBuf::from(path))
    })
    .await
    .map_err(|e| format!("迁移任务失败: {}", e))??;

    {
        let mut lock = cf_state.manager.write().await;
        *lock = None;
    }

    Ok(modules::data_dir::format_data_dir_path(&new_path))
}

#[tauri::command]
pub async fn show_main_window(app: tauri::AppHandle) -> Result<(), String> {
    if crate::modules::startup_quiet::take() {
        tracing::info!("Skipped the automatic first window show for a quiet login launch");
        return Ok(());
    }
    let app_handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = crate::modules::lightweight::exit_lightweight_mode(&app_handle);
        let _ = app_handle.emit("tray://show-window", ());
    });
    Ok(())
}

#[tauri::command]
pub async fn switch_to_main_window(app: tauri::AppHandle) -> Result<(), String> {
    // 统一调度到操作系统主线程执行窗口唤起与收起，消除跨线程 AppKit/Win32 冲突与 0-可见窗口悬空死锁 (Fixes #3744)
    let app_handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = crate::modules::lightweight::exit_lightweight_mode(&app_handle);
        let _ = app_handle.emit("tray://show-window", ());

        if !crate::modules::tray::is_mini_view_pinned() {
            crate::modules::tray::hide_mini_window(&app_handle);
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn show_mini_view(app: tauri::AppHandle) -> Result<(), String> {
    let app_handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        crate::modules::tray::handle_tray_click(&app_handle, None);
    });
    Ok(())
}

#[tauri::command]
pub async fn set_window_theme(window: tauri::Window, theme: String) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        use tauri::Theme;

        let tauri_theme = match theme.as_str() {
            "dark" => Some(Theme::Dark),
            "light" => Some(Theme::Light),
            _ => None, // system default
        };

        window.set_theme(tauri_theme).map_err(|e| e.to_string())
    }
    #[cfg(target_os = "android")]
    {
        let _ = (window, theme);
        Ok(())
    }
}

#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NativeUpdateMetadata {
    pub rid: tauri::ResourceId,
    pub current_version: String,
    pub version: String,
    pub date: Option<String>,
    pub body: Option<String>,
    pub raw_json: serde_json::Value,
}

#[tauri::command]
pub async fn check_for_updates(
    channel: Option<crate::modules::update_checker::UpdateChannel>,
) -> Result<UpdateInfo, String> {
    modules::logger::log_info(&format!(
        "收到前端触发的更新检查请求 (channel={:?})",
        channel
    ));
    if let Some(target_channel) = channel {
        crate::modules::update_checker::check_for_updates_with_channel(target_channel).await
    } else {
        crate::modules::update_checker::check_for_updates().await
    }
}

async fn run_native_updater_check<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    target_endpoint: &str,
    proxy_url: Option<&str>,
    channel: crate::modules::update_checker::UpdateChannel,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    use tauri_plugin_updater::UpdaterExt;
    use url::Url;

    crate::modules::logger::log_info(&format!(
        "原生更新器准备检查目标地址 ({:?} channel): {}",
        channel, target_endpoint
    ));

    let mut builder = webview.updater_builder();

    let url = Url::parse(target_endpoint)
        .map_err(|e| format!("无效的更新地址 '{}': {}", target_endpoint, e))?;
    builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;

    if let Some(proxy_str) = proxy_url {
        if let Ok(proxy_parsed) = Url::parse(proxy_str) {
            crate::modules::logger::log_info(&format!("原生更新器应用代理配置: {}", proxy_str));
            builder = builder.proxy(proxy_parsed);
        }
    }

    builder = builder.version_comparator(move |current, release| {
        crate::modules::update_checker::compare_versions_for_channel(
            &release.version.to_string(),
            &current.to_string(),
            channel,
        )
    });

    let updater = builder.build().map_err(|e| {
        let msg = format!("构建原生更新器失败: {}", e);
        crate::modules::logger::log_error(&msg);
        msg
    })?;

    updater.check().await.map_err(|e| {
        let msg = format!("原生更新器检查失败: {}", e);
        crate::modules::logger::log_error(&msg);
        msg
    })
}

#[tauri::command]
pub async fn check_native_update<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    endpoint: Option<String>,
    proxy: Option<String>,
    channel: Option<crate::modules::update_checker::UpdateChannel>,
) -> Result<Option<NativeUpdateMetadata>, String> {
    let settings = crate::modules::update_checker::load_update_settings().unwrap_or_default();
    let (effective_channel, target_endpoint) =
        crate::modules::update_checker::resolve_native_update_target(
            channel,
            endpoint.as_deref(),
            settings.update_channel,
        );

    let proxy_url = proxy
        .filter(|s| !s.trim().is_empty())
        .or_else(crate::modules::update_checker::get_upstream_proxy_url);

    let update = match run_native_updater_check(
        &webview,
        &target_endpoint,
        proxy_url.as_deref(),
        effective_channel,
    )
    .await
    {
        Ok(found) => found,
        Err(primary_err) => {
            if effective_channel == crate::modules::update_checker::UpdateChannel::Beta {
                if let Ok(fallback_endpoint) =
                    crate::modules::update_checker::resolve_fallback_prerelease_updater_json_url()
                        .await
                {
                    if fallback_endpoint != target_endpoint {
                        crate::modules::logger::log_warn(&format!(
                            "Beta 原生更新端点失败 ({})，尝试同通道版本化预发布端点: {}",
                            primary_err, fallback_endpoint
                        ));
                        run_native_updater_check(
                            &webview,
                            &fallback_endpoint,
                            proxy_url.as_deref(),
                            effective_channel,
                        )
                        .await?
                    } else {
                        return Err(primary_err);
                    }
                } else {
                    return Err(primary_err);
                }
            } else {
                return Err(primary_err);
            }
        }
    };

    if let Some(update) = update {
        crate::modules::logger::log_info(&format!(
            "原生更新器发现可用更新 ({:?} channel): {} (当前版本: {})",
            effective_channel, update.version, update.current_version
        ));
        let current_version = update.current_version.clone();
        let version = update.version.clone();
        let body = update.body.clone();
        let raw_json = update.raw_json.clone();
        let formatted_date = update.date.and_then(|date| {
            date.format(&time::format_description::well_known::Rfc3339)
                .ok()
        });
        let rid = webview.resources_table().add(update);
        let metadata = NativeUpdateMetadata {
            rid,
            current_version,
            version,
            date: formatted_date,
            body,
            raw_json,
        };
        Ok(Some(metadata))
    } else {
        crate::modules::logger::log_info(&format!(
            "原生更新器未检测到更新 ({:?} channel)",
            effective_channel
        ));
        Ok(None)
    }
}

#[tauri::command]
pub async fn should_check_updates() -> Result<bool, String> {
    let settings = crate::modules::update_checker::load_update_settings()?;
    Ok(crate::modules::update_checker::should_check_for_updates(
        &settings,
    ))
}

#[tauri::command]
pub async fn update_last_check_time() -> Result<(), String> {
    crate::modules::update_checker::update_last_check_time()
}

#[tauri::command]
pub async fn check_homebrew_installation() -> Result<bool, String> {
    Ok(crate::modules::update_checker::is_homebrew_installed())
}

#[tauri::command]
pub async fn check_appimage_installation() -> Result<bool, String> {
    Ok(crate::modules::update_checker::is_appimage_running())
}

#[tauri::command]
pub async fn brew_upgrade_cask() -> Result<String, String> {
    modules::logger::log_info("收到前端触发的 Homebrew 升级请求");
    crate::modules::update_checker::brew_upgrade_cask().await
}

#[tauri::command]
pub async fn get_update_settings() -> Result<crate::modules::update_checker::UpdateSettings, String>
{
    crate::modules::update_checker::load_update_settings()
}

#[tauri::command]
pub async fn save_update_settings(
    settings: crate::modules::update_checker::UpdateSettingsPatch,
) -> Result<(), String> {
    crate::modules::update_checker::patch_update_settings(settings).map(|_| ())
}

#[tauri::command]
pub async fn get_local_recorded_usage(
    start_ts_ms: Option<i64>,
    end_ts_ms: Option<i64>,
) -> Result<am_local_usage::LocalUsageReport, String> {
    use crate::modules::local_usage::{get_report_async, LocalUsageAccess};
    get_report_async(
        LocalUsageAccess::Desktop,
        am_local_usage::UsageRange {
            start_ts_ms,
            end_ts_ms,
        },
    )
    .await
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn get_token_stats_minute(
    minutes: i64,
    step_minutes: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    crate::modules::token_stats::get_minute_stats(minutes, step_minutes, start_ts)
}

#[tauri::command]
pub async fn get_token_stats_hourly(
    hours: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    crate::modules::token_stats::get_hourly_stats(hours, start_ts)
}

#[tauri::command]
pub async fn get_token_stats_daily(
    days: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    crate::modules::token_stats::get_daily_stats(days, start_ts)
}

#[tauri::command]
pub async fn get_token_stats_weekly(
    weeks: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    crate::modules::token_stats::get_weekly_stats(weeks, start_ts)
}

#[tauri::command]
pub async fn get_token_stats_summary(
    hours: i64,
    start_ts: Option<i64>,
) -> Result<TokenStatsSummary, String> {
    crate::modules::token_stats::get_summary_stats(hours, start_ts)
}

#[tauri::command]
pub async fn get_token_stats_by_model(
    hours: i64,
    view_mode: Option<String>,
    start_ts: Option<i64>,
) -> Result<Vec<crate::modules::token_stats::ModelTokenStats>, String> {
    crate::modules::token_stats::get_model_stats(hours, view_mode.as_deref(), start_ts)
}

#[tauri::command]
pub async fn get_token_stats_model_trend_minute(
    minutes: i64,
    step_minutes: i64,
    view_mode: Option<String>,
    start_ts: Option<i64>,
) -> Result<Vec<crate::modules::token_stats::ModelTrendPoint>, String> {
    crate::modules::token_stats::get_model_trend_minute(
        minutes,
        step_minutes,
        view_mode.as_deref(),
        start_ts,
    )
}

#[tauri::command]
pub async fn get_token_stats_model_trend_hourly(
    hours: i64,
    view_mode: Option<String>,
    start_ts: Option<i64>,
) -> Result<Vec<crate::modules::token_stats::ModelTrendPoint>, String> {
    crate::modules::token_stats::get_model_trend_hourly(hours, view_mode.as_deref(), start_ts)
}

#[tauri::command]
pub async fn get_token_stats_model_trend_daily(
    days: i64,
    view_mode: Option<String>,
    start_ts: Option<i64>,
) -> Result<Vec<crate::modules::token_stats::ModelTrendPoint>, String> {
    crate::modules::token_stats::get_model_trend_daily(days, view_mode.as_deref(), start_ts)
}

#[tauri::command]
pub async fn query_transit_info(url: String, key: String) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let response = client
        .get(&url)
        .bearer_auth(key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;

    if status.is_success() {
        Ok(text)
    } else {
        Err(format!("HTTP {}: {}", status, text))
    }
}

#[tauri::command]
pub fn set_mini_view_pinned(pinned: bool) {
    crate::modules::tray::set_mini_view_pinned(pinned);
}

#[tauri::command]
pub fn is_mini_view_pinned() -> bool {
    crate::modules::tray::is_mini_view_pinned()
}

#[tauri::command]
pub fn set_mini_view_active(active: bool) {
    crate::modules::tray::set_mini_view_active(active);
}

#[tauri::command]
pub fn hide_mini_view(app: tauri::AppHandle) {
    crate::modules::tray::hide_mini_window(&app);
}

#[tauri::command]
pub async fn exit_app(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::linux_display_guard::mark_user_initiated_exit();

    use tauri::Manager;
    tauri::async_runtime::spawn(async move {
        tracing::info!("[Command] 退出应用触发，开始全面清理服务与端口...");

        let state = app.state::<crate::commands::proxy::ProxyServiceState>();
        let cf_state = app.state::<crate::commands::cloudflared::CloudflaredState>();

        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), cf_state.stop()).await;

        if let Ok(mut lock) = tokio::time::timeout(
            std::time::Duration::from_millis(1000),
            state.admin_server.write(),
        )
        .await
        {
            if let Some(admin) = lock.take() {
                admin.stop().await;
            }
        }

        if let Ok(mut lock) = tokio::time::timeout(
            std::time::Duration::from_millis(1000),
            state.instance.write(),
        )
        .await
        {
            if let Some(inst) = lock.take() {
                inst.axum_server.set_running(false).await;
                inst.axum_server.stop();
            }
        }

        crate::proxy::acp::shutdown().await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        crate::proxy::signature_cache::flush_on_exit();
        std::process::exit(0);
    });
    Ok(())
}
