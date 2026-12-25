use crate::proxy::monitor::{ProxyMonitor, ProxyRequestLog, ProxyStats};
use crate::proxy::ProxyConfig;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::State;
use tokio::sync::RwLock;

/// 反代服务状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyStatus {
    pub running: bool,
    pub port: u16,
    pub base_url: String,
}

/// 反代服务全局状态
#[derive(Clone)]
pub struct ProxyServiceState {
    pub instance: Arc<RwLock<Option<ProxyServiceInstance>>>,
    pub monitor: Arc<RwLock<Option<Arc<ProxyMonitor>>>>,
    pub admin_server: Arc<RwLock<Option<AdminServerInstance>>>,
    pub starting: Arc<AtomicBool>,
}

pub struct AdminServerInstance {
    pub axum_server: crate::proxy::AxumServer,
    pub server_handle: tokio::task::JoinHandle<()>,
}

impl AdminServerInstance {
    async fn finish_stop(self) {
        let mut handle = self.server_handle;
        let _ = tokio::time::timeout(std::time::Duration::from_millis(1000), &mut handle).await;
        if !handle.is_finished() {
            handle.abort();
        }
    }

    /// 优雅停止管理服务器并等待监听任务退出释放端口
    pub async fn stop(self) {
        self.axum_server.stop();
        self.finish_stop().await;
    }

    /// 仅停止监听任务并等待端口释放
    pub async fn stop_listener_only(self) {
        self.axum_server.stop_listener_only();
        self.finish_stop().await;
    }
}

/// 反代服务实例
pub struct ProxyServiceInstance {
    pub config: ProxyConfig,
    pub axum_server: crate::proxy::AxumServer,
}

impl ProxyServiceState {
    pub fn new() -> Self {
        Self {
            instance: Arc::new(RwLock::new(None)),
            monitor: Arc::new(RwLock::new(None)),
            admin_server: Arc::new(RwLock::new(None)),
            starting: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 获取当前所有活跃 AxumServer（按运行状态 Arc 指针去重）
    pub async fn active_axum_servers(&self) -> Vec<crate::proxy::AxumServer> {
        let mut servers: Vec<crate::proxy::AxumServer> = Vec::new();
        {
            let instance_lock = self.instance.read().await;
            if let Some(instance) = instance_lock.as_ref() {
                servers.push(instance.axum_server.clone());
            }
        }
        {
            let admin_lock = self.admin_server.read().await;
            if let Some(admin) = admin_lock.as_ref() {
                let seen = servers
                    .iter()
                    .any(|s| Arc::ptr_eq(&s.is_running, &admin.axum_server.is_running));
                if !seen {
                    servers.push(admin.axum_server.clone());
                }
            }
        }
        servers
    }

    /// 获取主用 AxumServer（优先 instance，其次 admin_server）
    pub async fn primary_axum_server(&self) -> Option<crate::proxy::AxumServer> {
        {
            let instance_lock = self.instance.read().await;
            if let Some(instance) = instance_lock.as_ref() {
                return Some(instance.axum_server.clone());
            }
        }
        {
            let admin_lock = self.admin_server.read().await;
            if let Some(admin) = admin_lock.as_ref() {
                return Some(admin.axum_server.clone());
            }
        }
        None
    }
}

/// 启动反代服务 (Tauri 命令)
#[tauri::command]
pub async fn start_proxy_service(
    config: ProxyConfig,
    state: State<'_, ProxyServiceState>,
    cf_state: State<'_, crate::commands::cloudflared::CloudflaredState>,
    app_handle: tauri::AppHandle,
) -> Result<ProxyStatus, String> {
    let result = internal_start_proxy_service(
        config,
        &state,
        Some(app_handle),
        Arc::new(cf_state.inner().clone()),
    )
    .await?;

    match crate::modules::config::update_app_config(|app_config| {
        app_config.proxy.auto_start = true;
    }) {
        Ok(_) => tracing::info!("[Desktop] Persisted auto_start=true to gui_config.json"),
        Err(e) => tracing::warn!("[Desktop] Failed to persist auto_start=true: {}", e),
    }

    Ok(result)
}

struct StartingGuard(Arc<AtomicBool>);
impl Drop for StartingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// 内部启动反代服务逻辑 (解耦版本)
pub async fn internal_start_proxy_service(
    config: ProxyConfig,
    state: &ProxyServiceState,
    app_handle: Option<tauri::AppHandle>,
    cloudflared_state: Arc<crate::commands::cloudflared::CloudflaredState>,
) -> Result<ProxyStatus, String> {
    {
        let instance_lock = state.instance.read().await;
        if instance_lock.is_some() {
            return Err("服务已在运行中".to_string());
        }
    }

    if state
        .starting
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("服务正在启动中，请稍候...".to_string());
    }
    let _starting_guard = StartingGuard(state.starting.clone());

    crate::proxy::acp::configure(&config).await?;

    let monitor = ensure_monitor(state, app_handle.clone(), &config).await;

    ensure_admin_server(config.clone(), state, app_handle, cloudflared_state).await?;

    let axum_server = {
        let admin_lock = state.admin_server.read().await;
        admin_lock
            .as_ref()
            .expect("admin server must exist after ensure_admin_server")
            .axum_server
            .clone()
    };

    axum_server.set_running(true).await;
    {
        let mut instance_lock = state.instance.write().await;
        *instance_lock = Some(ProxyServiceInstance {
            config: config.clone(),
            axum_server,
        });
    }

    let _ = monitor;
    Ok(ProxyStatus {
        running: true,
        port: config.port,
        base_url: format!("http://127.0.0.1:{}", config.port),
    })
}

async fn ensure_monitor(
    state: &ProxyServiceState,
    app_handle: Option<tauri::AppHandle>,
    config: &ProxyConfig,
) -> Arc<ProxyMonitor> {
    let mut monitor_lock = state.monitor.write().await;
    if monitor_lock.is_none() {
        let monitor = Arc::new(ProxyMonitor::new(1000, app_handle));
        crate::proxy::monitor::register_global_monitor(&monitor);
        *monitor_lock = Some(monitor);
    }
    let monitor = monitor_lock.as_ref().unwrap().clone();
    monitor.set_enabled(config.enable_logging);
    monitor.set_capture_health_logs(config.capture_health_logs);
    monitor
}

async fn start_admin_axum_server(
    host: String,
    port: u16,
    config: &ProxyConfig,
    monitor: Arc<ProxyMonitor>,
    cloudflared_state: Arc<crate::commands::cloudflared::CloudflaredState>,
) -> Result<(crate::proxy::AxumServer, tokio::task::JoinHandle<()>), String> {
    crate::proxy::AxumServer::start(
        host,
        port,
        config.custom_mapping.clone(),
        config.request_timeout,
        crate::proxy::ProxySecurityConfig::from_proxy_config(config),
        monitor,
        config.experimental.clone(),
        config.debug_logging.clone(),
        cloudflared_state,
        config.image_scheduler.clone(),
        config.text_scheduler,
    )
    .await
    .map_err(|e| format!("启动管理服务器失败: {}", e))
}

/// 确保管理服务器正在运行
pub async fn ensure_admin_server(
    config: ProxyConfig,
    state: &ProxyServiceState,
    app_handle: Option<tauri::AppHandle>,
    cloudflared_state: Arc<crate::commands::cloudflared::CloudflaredState>,
) -> Result<(), String> {
    let mut admin_lock = state.admin_server.write().await;
    let desired_host = config.get_bind_address().to_string();

    enum RebindMode {
        Fresh,
        DifferentPort,
        SamePortDifferentHost { old_host: String, old_port: u16 },
    }

    let rebind_mode = if let Some(existing) = admin_lock.as_ref() {
        if existing.axum_server.port == config.port && existing.axum_server.host == desired_host {
            return Ok(());
        }
        tracing::info!(
            "Admin server listener config changed ({}:{} -> {}:{}), rebinding...",
            existing.axum_server.host,
            existing.axum_server.port,
            desired_host,
            config.port
        );
        if existing.axum_server.port != config.port {
            RebindMode::DifferentPort
        } else {
            RebindMode::SamePortDifferentHost {
                old_host: existing.axum_server.host.clone(),
                old_port: existing.axum_server.port,
            }
        }
    } else {
        RebindMode::Fresh
    };

    let monitor = ensure_monitor(state, app_handle.clone(), &config).await;

    let (axum_server, server_handle) = match rebind_mode {
        RebindMode::Fresh => {
            start_admin_axum_server(
                desired_host,
                config.port,
                &config,
                monitor,
                cloudflared_state,
            )
            .await?
        }
        RebindMode::DifferentPort => {
            match start_admin_axum_server(
                desired_host,
                config.port,
                &config,
                monitor,
                cloudflared_state,
            )
            .await
            {
                Ok(started) => {
                    if let Some(old) = admin_lock.take() {
                        old.stop_listener_only().await;
                    }
                    started
                }
                Err(e) => return Err(e),
            }
        }
        RebindMode::SamePortDifferentHost { old_host, old_port } => {
            let old = admin_lock.take().expect("admin_lock checked Some");
            old.stop().await;

            match start_admin_axum_server(
                desired_host,
                config.port,
                &config,
                monitor.clone(),
                cloudflared_state.clone(),
            )
            .await
            {
                Ok(started) => started,
                Err(e) => {
                    if let Ok((rb_server, rb_handle)) = start_admin_axum_server(
                        old_host,
                        old_port,
                        &config,
                        monitor,
                        cloudflared_state,
                    )
                    .await
                    {
                        *admin_lock = Some(AdminServerInstance {
                            axum_server: rb_server,
                            server_handle: rb_handle,
                        });
                    }
                    return Err(e);
                }
            }
        }
    };

    *admin_lock = Some(AdminServerInstance {
        axum_server,
        server_handle,
    });

    apply_global_proxy_configs(&config);

    Ok(())
}

pub(crate) fn apply_global_proxy_configs(config: &ProxyConfig) {
    crate::proxy::config::update_global_audit_config(
        config.experimental.payload_storage_mode.clone(),
        config.experimental.log_retention_days,
        config.experimental.thinking_store_enabled,
        config.experimental.thinking_retention_days,
        Some(config.experimental.thinking_max_memory_turns),
        Some(config.experimental.enable_global_compaction_strip),
    );
    crate::proxy::update_thinking_budget_config(config.thinking_budget.clone());
    crate::proxy::update_global_system_prompt_config(config.global_system_prompt.clone());
    crate::proxy::mappers::prompt_sanitizer::PromptSanitizer::update_prompt_rewrite_config(
        &config.prompt_rewrite,
    );
    crate::proxy::update_image_thinking_mode(config.image_thinking_mode.clone());
    crate::proxy::update_multimodal_config(config.multimodal.clone());
    crate::proxy::update_stream_timeout_config(config.stream_timeouts.clone());
}

/// 停止反代服务
#[tauri::command]
pub async fn stop_proxy_service(state: State<'_, ProxyServiceState>) -> Result<(), String> {
    let mut instance_lock = state.instance.write().await;

    if let Some(instance) = instance_lock.take() {
        instance.axum_server.set_running(false).await;
    } else {
        let admin_lock = state.admin_server.read().await;
        let stopped_admin = if let Some(admin) = admin_lock.as_ref() {
            let running = *admin.axum_server.is_running.read().await;
            if running {
                admin.axum_server.set_running(false).await;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !stopped_admin {
            return Err("服务未运行".to_string());
        }
    }

    crate::proxy::acp::shutdown().await;

    match crate::modules::config::update_app_config(|app_config| {
        app_config.proxy.auto_start = false;
    }) {
        Ok(_) => tracing::info!("[Desktop] Persisted auto_start=false to gui_config.json"),
        Err(e) => tracing::warn!("[Desktop] Failed to persist auto_start=false: {}", e),
    }

    Ok(())
}

/// 优雅关闭无头模式下的反代与管理服务（用于 SIGINT/SIGTERM）。
/// 绝不修改 `gui_config.json`（保留 `auto_start` 等持久化配置），并释放监听端口与后台任务。
pub async fn shutdown_headless_service(state: &ProxyServiceState) {
    let instance_opt = {
        let mut instance_lock = state.instance.write().await;
        instance_lock.take()
    };
    if let Some(instance) = instance_opt {
        instance.axum_server.set_running(false).await;
    }

    let admin_opt = {
        let mut admin_lock = state.admin_server.write().await;
        admin_lock.take()
    };
    if let Some(admin) = admin_opt {
        admin.axum_server.set_running(false).await;
        admin.stop().await;
    }

    crate::proxy::acp::shutdown().await;
}

pub(crate) fn snapshot_proxy_status(state: &ProxyServiceState) -> ProxyStatus {
    if state.starting.load(Ordering::SeqCst) {
        return ProxyStatus {
            running: false,
            port: 0,
            base_url: "starting".to_string(),
        };
    }

    match state.instance.try_read() {
        Ok(instance_lock) => match instance_lock.as_ref() {
            Some(instance) => ProxyStatus {
                running: true,
                port: instance.config.port,
                base_url: format!("http://127.0.0.1:{}", instance.config.port),
            },
            None => {
                if let Ok(admin_lock) = state.admin_server.try_read() {
                    if let Some(admin) = admin_lock.as_ref() {
                        let running = admin
                            .axum_server
                            .is_running
                            .try_read()
                            .map(|g| *g)
                            .unwrap_or(false);
                        if running {
                            return ProxyStatus {
                                running: true,
                                port: admin.axum_server.port,
                                base_url: format!("http://127.0.0.1:{}", admin.axum_server.port),
                            };
                        }
                    }
                }
                ProxyStatus {
                    running: false,
                    port: 0,
                    base_url: String::new(),
                }
            }
        },
        Err(_) => ProxyStatus {
            running: false,
            port: 0,
            base_url: "busy".to_string(),
        },
    }
}

#[tauri::command]
pub async fn get_acp_status() -> Result<crate::proxy::acp::AcpStatus, String> {
    Ok(crate::proxy::acp::status().await)
}

#[tauri::command]
pub async fn get_proxy_status(state: State<'_, ProxyServiceState>) -> Result<ProxyStatus, String> {
    Ok(snapshot_proxy_status(&state))
}

#[tauri::command]
pub async fn get_proxy_stats(state: State<'_, ProxyServiceState>) -> Result<ProxyStats, String> {
    let monitor_lock = state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        Ok(monitor.get_stats().await)
    } else {
        Ok(ProxyStats::default())
    }
}

#[tauri::command]
pub async fn get_proxy_logs(
    state: State<'_, ProxyServiceState>,
    limit: Option<usize>,
) -> Result<Vec<ProxyRequestLog>, String> {
    let monitor_lock = state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        Ok(monitor.get_logs(limit.unwrap_or(100)).await)
    } else {
        Ok(Vec::new())
    }
}

#[tauri::command]
pub async fn set_proxy_monitor_enabled(
    state: State<'_, ProxyServiceState>,
    enabled: bool,
) -> Result<(), String> {
    let _publication = crate::modules::config::lock_config_publication().await?;
    crate::modules::config::update_app_config_if(|cfg| {
        if cfg.proxy.enable_logging != enabled {
            cfg.proxy.enable_logging = enabled;
            true
        } else {
            false
        }
    })?;
    let monitor_lock = state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        monitor.set_enabled(enabled);
    }
    Ok(())
}

#[tauri::command]
pub async fn set_proxy_capture_health_logs(
    state: State<'_, ProxyServiceState>,
    enabled: bool,
) -> Result<(), String> {
    let _publication = crate::modules::config::lock_config_publication().await?;
    crate::modules::config::update_app_config_if(|cfg| {
        if cfg.proxy.capture_health_logs != enabled {
            cfg.proxy.capture_health_logs = enabled;
            true
        } else {
            false
        }
    })?;
    let monitor_lock = state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        monitor.set_capture_health_logs(enabled);
    }
    Ok(())
}

#[tauri::command]
pub async fn clear_proxy_logs(state: State<'_, ProxyServiceState>) -> Result<(), String> {
    let monitor_lock = state.monitor.read().await;
    if let Some(monitor) = monitor_lock.as_ref() {
        monitor.clear().await;
    } else {
        tokio::task::spawn_blocking(|| {
            if let Err(e) = crate::modules::proxy_db::clear_logs() {
                tracing::error!("Failed to clear logs in DB: {}", e);
            }
        })
        .await
        .map_err(|e| format!("Spawn blocking failed: {}", e))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn clear_thinking_store() -> Result<usize, String> {
    // 1. 清空内存中 ThinkingStore 实例与 SignatureCache
    crate::proxy::thinking_store::ThinkingStore::global().clear();
    crate::proxy::SignatureCache::global().clear();

    // 2. 清空 SQLite 数据库中所有的 thinking_records 与 thinking_sessions
    tokio::task::spawn_blocking(crate::modules::proxy_db::clear_all_thinking_data)
        .await
        .map_err(|e| format!("Spawn blocking failed: {}", e))?
}

#[tauri::command]
pub fn get_signature_cache_stats() -> serde_json::Value {
    serde_json::json!({
        "profile": crate::proxy::cache_profile(),
        "stats": crate::proxy::signature_cache::signature_cache_stats(),
        "thinking": crate::proxy::thinking_store::thinking_store_stats(),
    })
}

#[tauri::command]
pub async fn clear_signature_cache() -> Result<usize, String> {
    tokio::task::spawn_blocking(|| {
        let before = crate::proxy::signature_cache::signature_cache_stats().l1_entries;
        crate::proxy::SignatureCache::global().clear();
        before
    })
    .await
    .map_err(|e| format!("Spawn blocking failed: {}", e))
}

#[tauri::command]
pub async fn get_thinking_store_count() -> Result<usize, String> {
    tokio::task::spawn_blocking(crate::modules::proxy_db::get_thinking_records_count)
        .await
        .map_err(|e| format!("Spawn blocking failed: {}", e))?
}

#[tauri::command]
pub async fn get_proxy_logs_paginated(
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Vec<ProxyRequestLog>, String> {
    crate::modules::proxy_db::get_logs_summary(limit.unwrap_or(20), offset.unwrap_or(0))
}

#[tauri::command]
pub async fn get_proxy_log_detail(
    log_id: Option<String>,
    #[allow(non_snake_case)] logId: Option<String>,
) -> Result<ProxyRequestLog, String> {
    let id = log_id
        .or(logId)
        .ok_or_else(|| "Missing log_id parameter".to_string())?;
    crate::modules::proxy_db::get_log_detail(&id)
}

#[tauri::command]
pub async fn get_proxy_logs_count() -> Result<u64, String> {
    crate::modules::proxy_db::get_logs_count()
}

#[tauri::command]
pub async fn export_proxy_logs(file_path: String) -> Result<usize, String> {
    let logs = crate::modules::proxy_db::get_all_logs_for_export()?;
    let count = logs.len();

    let json = serde_json::to_string_pretty(&logs)
        .map_err(|e| format!("Failed to serialize logs: {}", e))?;

    std::fs::write(&file_path, json).map_err(|e| format!("Failed to write file: {}", e))?;

    Ok(count)
}

#[tauri::command]
pub async fn export_proxy_logs_json(file_path: String, json_data: String) -> Result<usize, String> {
    // Parse to count items
    let logs: Vec<serde_json::Value> =
        serde_json::from_str(&json_data).map_err(|e| format!("Failed to parse JSON: {}", e))?;
    let count = logs.len();

    // Pretty print
    let pretty_json =
        serde_json::to_string_pretty(&logs).map_err(|e| format!("Failed to serialize: {}", e))?;

    std::fs::write(&file_path, pretty_json).map_err(|e| format!("Failed to write file: {}", e))?;

    Ok(count)
}

#[tauri::command]
pub async fn get_proxy_logs_count_filtered(
    filter: String,
    errors_only: bool,
) -> Result<u64, String> {
    crate::modules::proxy_db::get_logs_count_filtered(&filter, errors_only)
}

#[tauri::command]
pub async fn get_proxy_logs_filtered(
    filter: String,
    errors_only: bool,
    limit: usize,
    offset: usize,
) -> Result<Vec<crate::proxy::monitor::ProxyRequestLog>, String> {
    crate::modules::proxy_db::get_logs_filtered(&filter, errors_only, limit, offset)
}

#[tauri::command]
pub fn generate_api_key() -> String {
    format!("sk-{}", uuid::Uuid::new_v4().simple())
}

#[tauri::command]
pub async fn update_model_mapping(
    config: ProxyConfig,
    state: State<'_, ProxyServiceState>,
) -> Result<(), String> {
    let _publication = crate::modules::config::lock_config_publication().await?;
    let saved = crate::modules::config::update_app_config(|app_config| {
        app_config.proxy.custom_mapping = config.custom_mapping;
        app_config.proxy.custom_mapping_expose = config.custom_mapping_expose;
    })?;
    for server in state.active_axum_servers().await {
        server.update_mapping(&saved.proxy).await;
        tracing::debug!("后端服务已接收全量模型映射配置");
    }

    Ok(())
}

#[tauri::command]
pub async fn get_proxy_db_disk_size() -> Result<u64, String> {
    crate::modules::proxy_db::get_proxy_db_disk_bytes()
}

#[tauri::command]
pub async fn test_model_connectivity(
    state: State<'_, ProxyServiceState>,
    model: String,
) -> Result<crate::proxy::handlers::warmup::WarmupResponse, String> {
    let port = if let Some(server) = state.primary_axum_server().await {
        if *server.is_running.read().await {
            server.port
        } else {
            return Err("反代服务未运行，请先在代理页面启动反代服务".to_string());
        }
    } else {
        return Err("反代服务未运行，请先在代理页面启动反代服务".to_string());
    };

    let warmup_url = format!("http://127.0.0.1:{}/internal/warmup", port);
    let body = serde_json::json!({
        "model": model,
        "probe_intent": true
    });

    let client = rquest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .no_proxy()
        .build()
        .map_err(|e| format!("创建客户端失败: {}", e))?;

    let resp = client
        .post(&warmup_url)
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("发送预热检测请求失败: {}", e))?;

    let result = resp
        .json::<crate::proxy::handlers::warmup::WarmupResponse>()
        .await
        .map_err(|e| format!("解析预热检测结果失败: {}", e))?;

    Ok(result)
}

#[derive(serde::Serialize)]
pub struct FirstByteTimeouts {
    /// 常规文本
    pub text: u64,
    /// 图片
    pub image: u64,
    /// 视频
    pub video: u64,
    /// 辅助接口（标题生成等）
    pub aux: u64,
    /// 基准硬上限
    pub cap: u64,
}

#[tauri::command]
pub fn get_effective_first_byte_timeouts() -> FirstByteTimeouts {
    let stream_cfg = crate::proxy::get_stream_timeout_config();
    let (cap, _) = crate::proxy::pipeline::budget::effective_first_byte_caps_for(
        &stream_cfg,
        crate::proxy::pipeline::budget::env_gateway_request_budget_secs(),
    );
    let cap = cap.max(15);
    let clamp = |v: u64| v.max(15).min(cap);
    let base = stream_cfg.initial_ttft_secs;

    FirstByteTimeouts {
        text: clamp(base),
        image: clamp(base.saturating_add(45)),
        video: clamp(base.saturating_add(60)),
        aux: clamp(base.saturating_sub(30)),
        cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_server_cfg(port: u16) -> ProxyConfig {
        let mut config = ProxyConfig::default();
        config.port = port;
        config.allow_lan_access = false;
        config
    }

    async fn start_test_axum(
        port: u16,
        config: &ProxyConfig,
    ) -> (crate::proxy::AxumServer, tokio::task::JoinHandle<()>) {
        crate::proxy::AxumServer::start(
            "127.0.0.1".to_string(),
            port,
            config.custom_mapping.clone(),
            config.request_timeout,
            crate::proxy::ProxySecurityConfig::from_proxy_config(config),
            Arc::new(ProxyMonitor::new_for_test(16)),
            config.experimental.clone(),
            config.debug_logging.clone(),
            Arc::new(crate::commands::cloudflared::CloudflaredState::new()),
            config.image_scheduler.clone(),
            config.text_scheduler,
        )
        .await
        .expect("AxumServer::start on ephemeral port")
    }

    #[tokio::test]
    async fn proxy_service_state_helpers_cover_admin_only_and_deduplicate() {
        let _guard = crate::modules::config::TestDataDirGuard::new("proxy_state_helpers");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let config = start_server_cfg(port);
        let (axum_server, server_handle) = start_test_axum(port, &config).await;

        let state = ProxyServiceState::new();
        {
            let mut admin_lock = state.admin_server.write().await;
            *admin_lock = Some(AdminServerInstance {
                axum_server: axum_server.clone(),
                server_handle,
            });
        }

        assert!(!snapshot_proxy_status(&state).running);
        assert_eq!(state.active_axum_servers().await.len(), 1);
        assert!(state.primary_axum_server().await.is_some());

        axum_server.set_running(true).await;
        let status = snapshot_proxy_status(&state);
        assert!(status.running);
        assert_eq!(status.port, port);

        {
            let mut inst_lock = state.instance.write().await;
            *inst_lock = Some(ProxyServiceInstance {
                config: config.clone(),
                axum_server: axum_server.clone(),
            });
        }
        assert_eq!(state.active_axum_servers().await.len(), 1);
        assert!(snapshot_proxy_status(&state).running);

        if let Some(admin) = state.admin_server.write().await.take() {
            admin.stop().await;
        };
    }

    #[tokio::test]
    async fn ensure_admin_server_rebinds_when_port_changes() {
        let _guard = crate::modules::config::TestDataDirGuard::new("admin_rebind");
        let l1 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port1 = l1.local_addr().unwrap().port();
        drop(l1);
        let l2 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = l2.local_addr().unwrap().port();
        drop(l2);
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();

        let state = ProxyServiceState::new();
        let cf_state = Arc::new(crate::commands::cloudflared::CloudflaredState::new());

        let mut cfg = start_server_cfg(port1);
        ensure_admin_server(cfg.clone(), &state, None, cf_state.clone())
            .await
            .expect("start admin server on port1");
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port1))
            .await
            .is_ok());

        cfg.port = occupied_port;
        let failed_rebind = ensure_admin_server(cfg.clone(), &state, None, cf_state.clone()).await;
        assert!(failed_rebind.is_err());
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port1))
            .await
            .is_ok());
        drop(occupied);

        cfg.port = port2;
        ensure_admin_server(cfg, &state, None, cf_state)
            .await
            .expect("rebind admin server to port2");

        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port2))
            .await
            .is_ok());
        assert!(std::net::TcpListener::bind(("127.0.0.1", port1)).is_ok());

        if let Some(admin) = state.admin_server.write().await.take() {
            admin.stop().await;
        };
    }

    #[tokio::test]
    async fn test_shutdown_headless_service_does_not_mutate_auto_start() {
        let guard = crate::modules::config::TestDataDirGuard::new("headless_shutdown");
        let mut app_cfg = crate::models::AppConfig::new();
        app_cfg.proxy.auto_start = true;
        std::fs::write(
            guard.dir.join("gui_config.json"),
            serde_json::to_string_pretty(&app_cfg).expect("serialize seeded config"),
        )
        .expect("write seeded config");

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let cfg = start_server_cfg(port);
        let state = ProxyServiceState::new();
        let cf_state = Arc::new(crate::commands::cloudflared::CloudflaredState::new());
        ensure_admin_server(cfg.clone(), &state, None, cf_state)
            .await
            .expect("start admin server");

        let axum_server = {
            let admin_lock = state.admin_server.read().await;
            admin_lock.as_ref().unwrap().axum_server.clone()
        };
        axum_server.set_running(true).await;
        {
            let mut instance_lock = state.instance.write().await;
            *instance_lock = Some(ProxyServiceInstance {
                config: cfg,
                axum_server: axum_server.clone(),
            });
        }
        assert!(state.instance.read().await.is_some());
        assert!(*axum_server.is_running.read().await);
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok());

        shutdown_headless_service(&state).await;

        assert!(state.admin_server.read().await.is_none());
        assert!(state.instance.read().await.is_none());
        assert!(!*axum_server.is_running.read().await);
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        let after_cfg = crate::modules::config::load_app_config().expect("reload config");
        assert!(after_cfg.proxy.auto_start);
    }
}
