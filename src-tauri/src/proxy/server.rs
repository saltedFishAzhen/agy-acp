use crate::models::AppConfig;
use crate::modules::{config, logger, proxy_db, security_db, token_stats};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Json, Response},
    routing::{delete, get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{debug, error};

#[derive(Clone)]
pub struct AppState {
    pub custom_mapping: Arc<tokio::sync::RwLock<std::collections::HashMap<String, String>>>,
    pub request_timeout: u64,
    pub monitor: Arc<crate::proxy::monitor::ProxyMonitor>,
    pub experimental: Arc<RwLock<crate::proxy::config::ExperimentalConfig>>,
    pub debug_logging: Arc<RwLock<crate::proxy::config::DebugLoggingConfig>>,
    pub security: Arc<RwLock<crate::proxy::ProxySecurityConfig>>,
    pub cloudflared_state: Arc<crate::commands::cloudflared::CloudflaredState>,
    pub is_running: Arc<RwLock<bool>>,
    pub port: u16,
    pub image_scheduler: Arc<tokio::sync::Semaphore>,
    pub text_scheduler: Arc<crate::proxy::text_scheduler::TextScheduler>,
}

impl axum::extract::FromRef<AppState> for Arc<RwLock<crate::proxy::ProxySecurityConfig>> {
    fn from_ref(state: &AppState) -> Self {
        state.security.clone()
    }
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: String,
}

pub const DEFAULT_MAX_BODY_SIZE: usize = 256 * 1024 * 1024;

pub fn resolve_max_body_size() -> usize {
    std::env::var("ABV_MAX_BODY_SIZE")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|v| *v >= 1024 * 1024)
        .unwrap_or(DEFAULT_MAX_BODY_SIZE)
}

fn bind_single_socket(
    socket_addr: std::net::SocketAddr,
) -> Result<tokio::net::TcpListener, String> {
    let domain = if socket_addr.is_ipv6() {
        socket2::Domain::IPV6
    } else {
        socket2::Domain::IPV4
    };

    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))
        .map_err(|e| format!("创建套接字失败 ({}): {}", socket_addr, e))?;

    // 在 Windows 和 Unix 上开启地址复用，避免在服务重启或连接处于 TIME_WAIT 状态时报 10048 端口占用
    let _ = socket.set_reuse_address(true);

    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);

    socket
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞模式失败 ({}): {}", socket_addr, e))?;

    socket
        .bind(&socket_addr.into())
        .map_err(|e| format!("地址 {} 绑定失败: {}", socket_addr, e))?;

    socket
        .listen(1024)
        .map_err(|e| format!("监听地址 {} 失败: {}", socket_addr, e))?;

    let std_listener: std::net::TcpListener = socket.into();
    tokio::net::TcpListener::from_std(std_listener)
        .map_err(|e| format!("转换为 Tokio TcpListener 失败 ({}): {}", socket_addr, e))
}

fn bind_dual_stack_socket(port: u16) -> Result<tokio::net::TcpListener, String> {
    use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

    let socket = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .map_err(|e| format!("创建 IPv6 双栈套接字失败: {}", e))?;

    // 关键：Windows 默认 only_v6 为 true，必须显式设为 false 才能同时监听 IPv4
    if let Err(e) = socket.set_only_v6(false) {
        return Err(format!("开启双栈支持失败 (set_only_v6(false)): {}", e));
    }

    let _ = socket.set_reuse_address(true);

    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);

    socket
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞模式失败: {}", e))?;

    let addr = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, port, 0, 0));
    socket
        .bind(&addr.into())
        .map_err(|e| format!("双栈地址 [::]:{} 绑定失败: {}", port, e))?;

    socket
        .listen(1024)
        .map_err(|e| format!("双栈监听 [::]:{} 失败: {}", port, e))?;

    let std_listener: std::net::TcpListener = socket.into();
    tokio::net::TcpListener::from_std(std_listener)
        .map_err(|e| format!("转换为 Tokio TcpListener 失败 ([::]:{}): {}", port, e))
}

fn resolve_static_dist_path() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("ABV_DIST_PATH") {
        if !p.trim().is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    candidates.push(PathBuf::from("dist"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("dist"));
            candidates.push(dir.join("../share/agy-acp/dist"));
        }
    }

    candidates
        .into_iter()
        .find(|p| p.join("index.html").is_file())
}

fn bind_tcp_listener(host: &str, port: u16) -> Result<tokio::net::TcpListener, String> {
    let clean_host = host.trim_matches('[').trim_matches(']');
    let is_wildcard = clean_host == "0.0.0.0" || clean_host == "::";

    if is_wildcard {
        // 优先尝试以 IPv6 / IPv4 双栈模式绑定 [::]:port
        match bind_dual_stack_socket(port) {
            Ok(listener) => {
                tracing::info!("TCP 监听器就绪: [::]:{} (IPv6 / IPv4 双栈模式)", port);
                return Ok(listener);
            }
            Err(e) => {
                tracing::warn!(
                    "IPv6 双栈监听绑定失败 ({})，正在优雅降级到 IPv4 监听 (0.0.0.0:{})",
                    e,
                    port
                );
            }
        }
        // 优雅降级到 IPv4 0.0.0.0
        let v4_addr =
            std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), port);
        return bind_single_socket(v4_addr);
    }

    // 精确地址绑定 (如 127.0.0.1、::1 或特定网卡 IP)
    use std::net::ToSocketAddrs;
    let addr_str = if clean_host.contains(':') {
        format!("[{}]:{}", clean_host, port)
    } else {
        format!("{}:{}", clean_host, port)
    };
    let socket_addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("无法解析地址 {}: {}", addr_str, e))?
        .next()
        .ok_or_else(|| format!("无法解析地址: {}", addr_str))?;

    bind_single_socket(socket_addr)
}

#[derive(Clone)]
pub struct AxumServer {
    cancel_token: tokio_util::sync::CancellationToken,
    custom_mapping: Arc<tokio::sync::RwLock<std::collections::HashMap<String, String>>>,
    security_state: Arc<RwLock<crate::proxy::ProxySecurityConfig>>,
    experimental: Arc<RwLock<crate::proxy::config::ExperimentalConfig>>,
    debug_logging: Arc<RwLock<crate::proxy::config::DebugLoggingConfig>>,
    pub is_running: Arc<RwLock<bool>>,
    pub host: String,
    pub port: u16,
    text_scheduler: Arc<crate::proxy::text_scheduler::TextScheduler>,
}

impl AxumServer {
    pub async fn update_mapping(&self, config: &crate::proxy::config::ProxyConfig) {
        {
            let mut m = self.custom_mapping.write().await;
            *m = config.custom_mapping.clone();
        }
        tracing::debug!("模型映射 (Custom) 已全量热更新");
    }

    pub async fn update_security(&self, config: &crate::proxy::config::ProxyConfig) {
        let mut sec = self.security_state.write().await;
        *sec = crate::proxy::ProxySecurityConfig::from_proxy_config(config);
        tracing::info!("反代服务安全配置已热更新");
    }

    pub async fn update_experimental(&self, config: &crate::proxy::config::ProxyConfig) {
        let mut exp = self.experimental.write().await;
        *exp = config.experimental.clone();
        tracing::info!("实验性配置已热更新");
    }

    pub async fn update_debug_logging(&self, config: &crate::proxy::config::ProxyConfig) {
        let mut dbg_cfg = self.debug_logging.write().await;
        *dbg_cfg = config.debug_logging.clone();
        tracing::info!("调试日志配置已热更新");
    }

    pub fn update_text_scheduler(&self, config: crate::proxy::config::TextSchedulerConfig) {
        self.text_scheduler.update_config(config);
    }

    pub async fn set_running(&self, running: bool) {
        let mut r = self.is_running.write().await;
        *r = running;
        tracing::info!("反代服务运行状态更新为: {}", running);
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        host: String,
        port: u16,
        custom_mapping: std::collections::HashMap<String, String>,
        request_timeout: u64,
        security_config: crate::proxy::ProxySecurityConfig,
        monitor: Arc<crate::proxy::monitor::ProxyMonitor>,
        experimental_config: crate::proxy::config::ExperimentalConfig,
        debug_logging: crate::proxy::config::DebugLoggingConfig,
        cloudflared_state: Arc<crate::commands::cloudflared::CloudflaredState>,
        image_scheduler_config: crate::proxy::config::ImageSchedulerConfig,
        text_scheduler_config: crate::proxy::config::TextSchedulerConfig,
    ) -> Result<(Self, tokio::task::JoinHandle<()>), String> {
        let custom_mapping_state = Arc::new(tokio::sync::RwLock::new(custom_mapping));
        let security_state = Arc::new(RwLock::new(security_config));
        let experimental_state = Arc::new(RwLock::new(experimental_config));
        let debug_logging_state = Arc::new(RwLock::new(debug_logging));
        let is_running_state = Arc::new(RwLock::new(false));

        let image_scheduler = Arc::new(tokio::sync::Semaphore::new(
            image_scheduler_config.per_account_concurrency.max(1),
        ));
        let text_scheduler =
            crate::proxy::text_scheduler::TextScheduler::new(text_scheduler_config);

        let state = AppState {
            custom_mapping: custom_mapping_state.clone(),
            request_timeout,
            monitor,
            experimental: experimental_state.clone(),
            debug_logging: debug_logging_state.clone(),
            security: security_state.clone(),
            cloudflared_state,
            is_running: is_running_state.clone(),
            port,
            image_scheduler,
            text_scheduler: text_scheduler.clone(),
        };

        let app = build_app_router(&state);

        // 静态文件托管 (用于 Headless/Docker 模式，可通过 ABV_DISABLE_WEB 显式关闭)
        let disable_web = std::env::var("ABV_DISABLE_WEB")
            .map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false);

        let app = if disable_web {
            tracing::info!("Web 管理控制台已通过配置或入参关闭 (Pure-Proxy 纯代理模式)");
            app
        } else {
            let dist_path = resolve_static_dist_path();
            if let Some(path_buf) = dist_path {
                let path_str = path_buf.to_string_lossy().to_string();
                tracing::info!("正在托管静态资源: {}", path_str);
                app.fallback_service(tower_http::services::ServeDir::new(&path_buf).fallback(
                    tower_http::services::ServeFile::new(path_buf.join("index.html")),
                ))
            } else {
                tracing::warn!("未找到前端静态资源目录 (dist)，Web 仪表盘静态托管未激活");
                app
            }
        };

        // 绑定地址（使用 socket2 开启 SO_REUSEADDR，通配地址自动开启 IPv6/IPv4 双栈支持）
        let listener = bind_tcp_listener(&host, port)?;
        let display_host = if host == "0.0.0.0" || host == "::" || host == "[::]" {
            "0.0.0.0 / [::] (IPv4/IPv6 Dual-Stack)".to_string()
        } else if host.contains(':') && !host.starts_with('[') {
            format!("[{}]", host)
        } else {
            host.to_string()
        };
        tracing::info!("反代服务器启动在 http://{}:{}", display_host, port);

        let cancel_token = tokio_util::sync::CancellationToken::new();
        let server_instance = Self {
            cancel_token: cancel_token.clone(),
            custom_mapping: custom_mapping_state,
            security_state,
            experimental: experimental_state,
            debug_logging: debug_logging_state,
            is_running: is_running_state,
            host,
            port,
            text_scheduler,
        };

        let server_cancel_token = cancel_token.clone();
        // 在新任务中启动服务器
        let handle = tokio::spawn(async move {
            use hyper::server::conn::http1;
            use hyper_util::rt::TokioIo;
            use hyper_util::service::TowerToHyperService;

            loop {
                tokio::select! {
                    _ = server_cancel_token.cancelled() => {
                        tracing::info!("反代服务器收到终止信号，停止监听并释放端口");
                        break;
                    }
                    res = listener.accept() => {
                        match res {
                            Ok((stream, remote_addr)) => {
                                let io = TokioIo::new(stream);

                                // 若为 IPv4 映射的 IPv6 地址 (如 ::ffff:192.168.1.1)，将其规范化为原生 IPv4 地址
                                let normalized_remote_addr = match remote_addr {
                                    std::net::SocketAddr::V6(v6_addr) => {
                                        if let Some(v4) = v6_addr.ip().to_ipv4_mapped() {
                                            std::net::SocketAddr::V4(std::net::SocketAddrV4::new(v4, v6_addr.port()))
                                        } else {
                                            std::net::SocketAddr::V6(v6_addr)
                                        }
                                    }
                                    v4_addr => v4_addr,
                                };

                                // 注入 ConnectInfo (用于获取真实 IP)
                                use tower::ServiceExt;
                                use hyper::body::Incoming;
                                let app_with_info = app.clone().map_request(move |mut req: axum::http::Request<Incoming>| {
                                    req.extensions_mut().insert(axum::extract::ConnectInfo(normalized_remote_addr));
                                    req
                                });

                                let service = TowerToHyperService::new(app_with_info);
                                let conn_cancel_token = server_cancel_token.clone();

                                tokio::task::spawn(async move {
                                    let conn = http1::Builder::new()
                                        .serve_connection(io, service)
                                        .with_upgrades();
                                    tokio::pin!(conn);

                                    tokio::select! {
                                        res = conn.as_mut() => {
                                            if let Err(err) = res {
                                                debug!("连接处理结束或出错: {:?}", err);
                                            }
                                        }
                                        _ = conn_cancel_token.cancelled() => {
                                            // 收到全局关闭通知，通知 Hyper 优雅终止连接
                                            conn.as_mut().graceful_shutdown();
                                            // 给予请求最多 500ms 缓冲，超时后自动强行断开并关闭底层套接字
                                            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), conn).await;
                                        }
                                    }
                                });
                            }
                            Err(e) => {
                                if server_cancel_token.is_cancelled() {
                                    break;
                                }
                                error!("接收连接失败: {:?}", e);
                            }
                        }
                    }
                }
            }
        });

        Ok((server_instance, handle))
    }

    pub fn stop(&self) {
        self.cancel_token.cancel();
        tracing::info!("Axum server 停止信号已发送");
    }

    pub fn stop_listener_only(&self) {
        self.cancel_token.cancel();
        tracing::info!("Axum server 监听已停止");
    }

    pub fn is_stopped(&self) -> bool {
        self.cancel_token.is_cancelled()
    }
}

#[derive(Debug, Default, Deserialize)]
struct HealthQuery {
    deep: Option<String>,
}

impl HealthQuery {
    fn is_deep(&self) -> bool {
        self.deep
            .as_deref()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
    }
}

#[derive(Debug, Clone, Copy)]
struct DeepHealthSnapshot {
    running: bool,
    locks: bool,
    db: bool,
}

impl DeepHealthSnapshot {
    fn ready(self) -> bool {
        self.running && self.locks && self.db
    }
}

const DEEP_HEALTH_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(3);

static DEEP_HEALTH_CACHE: once_cell::sync::Lazy<
    std::sync::Mutex<Option<(std::time::Instant, DeepHealthSnapshot)>>,
> = once_cell::sync::Lazy::new(|| std::sync::Mutex::new(None));

static DEEP_HEALTH_REFRESH_GATE: once_cell::sync::Lazy<tokio::sync::Mutex<()>> =
    once_cell::sync::Lazy::new(|| tokio::sync::Mutex::new(()));

static DEEP_DB_PING_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn shallow_health_response() -> Response {
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION")
    }))
    .into_response()
}

fn stopped_shallow_health_response() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "status": "stopped",
            "proxy_running": false,
            "admin_only": true,
            "version": env!("CARGO_PKG_VERSION")
        })),
    )
        .into_response()
}

async fn is_proxy_forwarding_running(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(500),
        state.is_running.read(),
    )
    .await
    .map(|guard| *guard)
    .unwrap_or(false)
}

async fn is_deep_health_allowed(
    state: &AppState,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &axum::http::HeaderMap,
    is_admin_route: bool,
) -> bool {
    let addr = peer.map(|axum::extract::Extension(axum::extract::ConnectInfo(addr))| addr);
    if crate::proxy::middleware::ip_filter::is_unproxied_direct_loopback_parts(addr, headers) {
        return true;
    }
    if is_admin_route {
        if let Ok(security) =
            tokio::time::timeout(std::time::Duration::from_millis(500), state.security.read()).await
        {
            return crate::proxy::middleware::auth::is_admin_headers_authorized(&security, headers);
        }
    }
    false
}

async fn evaluate_deep_health(state: &AppState) -> DeepHealthSnapshot {
    if let Ok(cache) = DEEP_HEALTH_CACHE.lock() {
        if let Some((captured_at, snapshot)) = *cache {
            if captured_at.elapsed() < DEEP_HEALTH_CACHE_TTL {
                return snapshot;
            }
        }
    }

    // Single-flight refresh gate: coalesce concurrent probes so Probe B waits for Probe A's
    // fresh snapshot instead of tripping a spurious 503 or poisoning DEEP_HEALTH_CACHE.
    let Ok(_refresh_guard) = tokio::time::timeout(
        std::time::Duration::from_millis(1200),
        DEEP_HEALTH_REFRESH_GATE.lock(),
    )
    .await
    else {
        return DeepHealthSnapshot {
            running: false,
            locks: false,
            db: false,
        };
    };

    // Double-check cache after acquiring the single-flight gate.
    if let Ok(cache) = DEEP_HEALTH_CACHE.lock() {
        if let Some((captured_at, snapshot)) = *cache {
            if captured_at.elapsed() < DEEP_HEALTH_CACHE_TTL {
                return snapshot;
            }
        }
    }

    let running = is_proxy_forwarding_running(state).await;

    let async_locks_ok = tokio::time::timeout(std::time::Duration::from_millis(500), async {
        let _mapping = state.custom_mapping.read().await;
        let _security = state.security.read().await;
    })
    .await
    .is_ok();
    let catalog_locks_ok = crate::models::official_model::OfficialModelCatalog::try_health_check();
    let locks = async_locks_ok && catalog_locks_ok;

    // Single-flight DB ping: never pile up blocking threads if a prior SQLite probe timed out.
    let (db, db_probe_executed) = if DEEP_DB_PING_IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_ok()
    {
        struct InFlightReset;
        impl Drop for InFlightReset {
            fn drop(&mut self) {
                DEEP_DB_PING_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        }
        // Construct guard before spawn_blocking so even a dropped/cancelled task clears the flag.
        let reset = InFlightReset;
        let ok = tokio::time::timeout(
            std::time::Duration::from_millis(1000),
            tokio::task::spawn_blocking(move || {
                let _reset = reset;
                crate::modules::proxy_db::ping().is_ok()
            }),
        )
        .await
        .ok()
        .and_then(|res| res.ok())
        .unwrap_or(false);
        (ok, true)
    } else {
        // A prior timed-out blocking ping is still stuck; report degraded without caching.
        (false, false)
    };

    let snapshot = DeepHealthSnapshot { running, locks, db };
    if db_probe_executed {
        if let Ok(mut cache) = DEEP_HEALTH_CACHE.lock() {
            *cache = Some((std::time::Instant::now(), snapshot));
        }
    }
    snapshot
}

async fn handle_health_check(
    state: AppState,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    query: Option<Query<HealthQuery>>,
    is_admin_route: bool,
) -> Response {
    let want_deep = query.as_ref().is_some_and(|Query(q)| q.is_deep());
    if !want_deep || !is_deep_health_allowed(&state, peer, &headers, is_admin_route).await {
        if !is_admin_route && !is_proxy_forwarding_running(&state).await {
            return stopped_shallow_health_response();
        }
        return shallow_health_response();
    }

    let snapshot = evaluate_deep_health(&state).await;
    let ready = snapshot.ready();
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(serde_json::json!({
            "status": if ready { "ok" } else { "degraded" },
            "version": env!("CARGO_PKG_VERSION"),
            "ready": ready,
            "checks": {
                "running": snapshot.running,
                "locks": snapshot.locks,
                "db": snapshot.db
            }
        })),
    )
        .into_response()
}

async fn health_check_handler(
    State(state): State<AppState>,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    query: Option<Query<HealthQuery>>,
) -> Response {
    handle_health_check(state, peer, headers, query, false).await
}

async fn admin_health_check_handler(
    State(state): State<AppState>,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    query: Option<Query<HealthQuery>>,
) -> Response {
    handle_health_check(state, peer, headers, query, true).await
}

async fn silent_ok_handler() -> Response {
    StatusCode::OK.into_response()
}

fn build_admin_routes(state: &AppState) -> Router<AppState> {
    use crate::proxy::middleware::{admin_auth_middleware, ip_filter_middleware};
    Router::new()
        .route("/health", get(admin_health_check_handler))
        .route("/stats/summary", get(admin_get_token_stats_summary))
        .route("/stats/minute", get(admin_get_token_stats_minute))
        .route("/stats/hourly", get(admin_get_token_stats_hourly))
        .route("/stats/daily", get(admin_get_token_stats_daily))
        .route("/stats/weekly", get(admin_get_token_stats_weekly))
        .route("/stats/models", get(admin_get_token_stats_by_model))
        .route("/config", get(admin_get_config).post(admin_save_config))
        .route("/proxy/cli/status", post(admin_get_cli_sync_status))
        .route("/proxy/cli/sync", post(admin_execute_cli_sync))
        .route("/proxy/cli/restore", post(admin_execute_cli_restore))
        .route("/proxy/cli/config", post(admin_get_cli_config_content))
        .route(
            "/proxy/opencode/status",
            post(admin_get_opencode_sync_status),
        )
        .route(
            "/proxy/opencode/providers",
            get(admin_get_opencode_providers),
        )
        .route("/proxy/opencode/sync", post(admin_execute_opencode_sync))
        .route(
            "/proxy/opencode/openai-sync",
            post(admin_execute_opencode_openai_sync),
        )
        .route(
            "/proxy/opencode/remove-provider",
            post(admin_execute_opencode_remove_provider),
        )
        .route(
            "/proxy/opencode/restore",
            post(admin_execute_opencode_restore),
        )
        .route("/proxy/opencode/clear", post(admin_execute_opencode_clear))
        .route(
            "/proxy/opencode/config",
            post(admin_get_opencode_config_content),
        )
        .route("/proxy/opencode/families", get(admin_get_opencode_families))
        .route("/proxy/hermes/status", post(admin_get_hermes_sync_status))
        .route("/proxy/hermes/sync", post(admin_execute_hermes_sync))
        .route("/proxy/hermes/restore", post(admin_execute_hermes_restore))
        .route("/proxy/hermes/clear", post(admin_execute_hermes_clear))
        .route(
            "/proxy/hermes/config",
            post(admin_get_hermes_config_content),
        )
        .route(
            "/proxy/openclaw/status",
            post(admin_get_openclaw_sync_status),
        )
        .route("/proxy/openclaw/sync", post(admin_execute_openclaw_sync))
        .route(
            "/proxy/openclaw/restore",
            post(admin_execute_openclaw_restore),
        )
        .route("/proxy/openclaw/clear", post(admin_execute_openclaw_clear))
        .route(
            "/proxy/openclaw/config",
            post(admin_get_openclaw_config_content),
        )
        .route("/proxy/droid/status", post(admin_get_droid_sync_status))
        .route("/proxy/droid/sync", post(admin_execute_droid_sync))
        .route("/proxy/droid/restore", post(admin_execute_droid_restore))
        .route("/proxy/droid/config", post(admin_get_droid_config_content))
        .route("/proxy/status", get(admin_get_proxy_status))
        .route("/proxy/acp/status", get(admin_get_acp_status))
        .route("/proxy/start", post(admin_start_proxy_service))
        .route("/proxy/stop", post(admin_stop_proxy_service))
        .route("/proxy/mapping", post(admin_update_model_mapping))
        .route("/proxy/api-key/generate", post(admin_generate_api_key))
        .route(
            "/proxy/monitor/toggle",
            post(admin_set_proxy_monitor_enabled),
        )
        .route(
            "/proxy/monitor/health-logs/toggle",
            post(admin_set_proxy_capture_health_logs),
        )
        .route(
            "/proxy/cloudflared/status",
            get(admin_cloudflared_get_status),
        )
        .route(
            "/proxy/cloudflared/install",
            post(admin_cloudflared_install),
        )
        .route("/proxy/cloudflared/start", post(admin_cloudflared_start))
        .route("/proxy/cloudflared/stop", post(admin_cloudflared_stop))
        .route("/system/open-folder", post(admin_open_folder))
        .route("/proxy/stats", get(admin_get_proxy_stats))
        .route("/proxy/test-model", post(admin_test_model))
        .route("/logs", get(admin_get_proxy_logs_filtered))
        .route("/logs/count", get(admin_get_proxy_logs_count_filtered))
        .route("/logs/disk-size", get(admin_get_proxy_db_disk_size))
        .route("/logs/clear", post(admin_clear_proxy_logs))
        .route(
            "/proxy/thinking-store/clear",
            post(admin_clear_thinking_store),
        )
        .route(
            "/proxy/thinking-store/count",
            get(admin_get_thinking_store_count),
        )
        .route(
            "/proxy/signature-cache/stats",
            get(admin_get_signature_cache_stats),
        )
        .route(
            "/proxy/signature-cache/clear",
            post(admin_clear_signature_cache),
        )
        .route("/logs/:logId", get(admin_get_proxy_log_detail))
        .route("/debug/enable", post(admin_enable_debug_console))
        .route("/debug/disable", post(admin_disable_debug_console))
        .route("/debug/enabled", get(admin_is_debug_console_enabled))
        .route("/debug/files/usage", get(admin_get_debug_file_usage))
        .route("/debug/files", delete(admin_clear_debug_files))
        .route("/debug/logs", get(admin_get_debug_console_logs))
        .route("/debug/logs/clear", post(admin_clear_debug_console_logs))
        .route("/stats/token/clear", post(admin_clear_token_stats))
        .route("/stats/token/local", get(admin_get_local_recorded_usage))
        .route("/stats/token/minute", get(admin_get_token_stats_minute))
        .route("/stats/token/hourly", get(admin_get_token_stats_hourly))
        .route("/stats/token/daily", get(admin_get_token_stats_daily))
        .route("/stats/token/weekly", get(admin_get_token_stats_weekly))
        .route("/stats/token/summary", get(admin_get_token_stats_summary))
        .route("/stats/token/by-model", get(admin_get_token_stats_by_model))
        .route(
            "/stats/token/model-trend/minute",
            get(admin_get_token_stats_model_trend_minute),
        )
        .route(
            "/stats/token/model-trend/hourly",
            get(admin_get_token_stats_model_trend_hourly),
        )
        .route(
            "/stats/token/model-trend/daily",
            get(admin_get_token_stats_model_trend_daily),
        )
        .route(
            "/system/data-dir",
            get(admin_get_data_dir_path).post(admin_set_data_dir),
        )
        .route(
            "/system/error-log-path",
            get(admin_get_internal_error_log_path),
        )
        .route(
            "/system/error-log-size",
            get(admin_get_internal_error_log_disk_size),
        )
        .route("/system/updates/settings", get(admin_get_update_settings))
        .route(
            "/system/updates/check-status",
            get(admin_should_check_updates),
        )
        .route("/system/updates/check", post(admin_check_for_updates))
        .route("/system/updates/touch", post(admin_update_last_check_time))
        .route("/system/updates/save", post(admin_save_update_settings))
        .route(
            "/system/timeouts/effective-first-byte",
            get(admin_get_effective_first_byte_timeouts),
        )
        .route(
            "/system/autostart/status",
            get(admin_is_auto_launch_enabled),
        )
        .route("/system/autostart/toggle", post(admin_toggle_auto_launch))
        .route("/system/logs/clear-cache", post(admin_clear_log_cache))
        .route("/system/memory", get(admin_get_system_memory))
        .route("/system/memory/trim", post(admin_trim_system_memory))
        .route("/security/logs", get(admin_get_ip_access_logs))
        .route("/security/logs/clear", post(admin_clear_ip_access_logs))
        .route("/security/stats", get(admin_get_ip_stats))
        .route("/security/token-stats", get(admin_get_ip_token_stats))
        .route(
            "/security/blacklist",
            get(admin_get_ip_blacklist)
                .post(admin_add_ip_to_blacklist)
                .delete(admin_remove_ip_from_blacklist),
        )
        .route("/security/blacklist/clear", post(admin_clear_ip_blacklist))
        .route(
            "/security/blacklist/check",
            get(admin_check_ip_in_blacklist),
        )
        .route(
            "/security/whitelist",
            get(admin_get_ip_whitelist)
                .post(admin_add_ip_to_whitelist)
                .delete(admin_remove_ip_from_whitelist),
        )
        .route("/security/whitelist/clear", post(admin_clear_ip_whitelist))
        .route(
            "/security/whitelist/check",
            get(admin_check_ip_in_whitelist),
        )
        .route(
            "/security/config",
            get(admin_get_security_config).post(admin_update_security_config),
        )
        .route(
            "/user-tokens",
            get(admin_list_user_tokens).post(admin_create_user_token),
        )
        .route("/user-tokens/summary", get(admin_get_user_token_summary))
        .route("/user-tokens/ranking", get(admin_get_user_tokens_ranking))
        .route("/user-tokens/:id/renew", post(admin_renew_user_token))
        .route("/user-tokens/:id/stats", get(admin_get_user_token_stats))
        .route(
            "/user-tokens/:id",
            delete(admin_delete_user_token).patch(admin_update_user_token),
        )
        // 应用管理特定鉴权层与 IP 黑白名单层 (洋葱模型外层先经过 ip_filter)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            admin_auth_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            ip_filter_middleware,
        ))
}

fn build_app_router(state: &AppState) -> Router {
    use crate::proxy::handlers;
    use crate::proxy::middleware::{
        auth_middleware, cors_layer, ip_filter_middleware, monitor_middleware,
        service_status_middleware,
    };
    use crate::proxy::stage_trace::stage_trace_middleware;

    let proxy_routes = Router::new()
        .route("/health", get(health_check_handler))
        .route("/healthz", get(health_check_handler))
        // Version endpoints (vLLM / Hermes / Agent compatibility)
        .route("/version", get(handlers::openai::handle_version))
        .route("/v1/version", get(handlers::openai::handle_version))
        // Props endpoints (llama.cpp / Hermes / Local probe compatibility)
        .route("/props", get(handlers::openai::handle_props))
        .route("/v1/props", get(handlers::openai::handle_props))
        // OpenAI Protocol (Chat & Universal Models)
        .route("/v1/models", get(handlers::openai::handle_list_models))
        .route(
            "/v1/models/:model",
            get(handlers::openai::handle_retrieve_model),
        )
        .route(
            "/v1/model/:model",
            get(handlers::openai::handle_retrieve_model),
        )
        .route(
            "/v1/chat/completions",
            post(handlers::openai::handle_chat_completions),
        )
        .route(
            "/v1/completions",
            post(handlers::openai::handle_completions),
        )
        // Responses Protocol (Codex / Responses)
        .route(
            "/v1/responses",
            post(handlers::openai::handle_completions)
                .get(handlers::openai::handle_responses_websocket),
        ) // 兼容 Codex CLI
        .route("/responses", post(handlers::openai::handle_completions))
        .route(
            "/responses/compact",
            post(handlers::openai::handle_completions),
        )
        .route(
            "/v1/responses/models",
            get(handlers::openai::handle_list_models),
        )
        .route(
            "/v1/responses/models/:model",
            get(handlers::openai::handle_retrieve_model),
        )
        .route(
            "/responses/models",
            get(handlers::openai::handle_list_models),
        )
        .route(
            "/responses/models/:model",
            get(handlers::openai::handle_retrieve_model),
        )
        .route(
            "/v1/images/generations",
            post(handlers::openai::handle_images_generations),
        ) // 图像生成 API
        .route(
            "/v1/images/edits",
            post(handlers::openai::handle_images_edits),
        ) // 图像编辑 API
        .route(
            "/v1/audio/transcriptions",
            post(handlers::audio::handle_audio_transcription),
        ) // 音频转录 API
        // Claude Protocol
        .route("/v1/messages", post(handlers::claude::handle_messages))
        .route(
            "/v1/messages/count_tokens",
            post(handlers::claude::handle_count_tokens),
        )
        .route(
            "/v1/models/claude",
            get(handlers::claude::handle_list_models),
        )
        .route(
            "/v1/models/claude/:model",
            get(handlers::claude::handle_retrieve_model),
        )
        // Gemini Protocol (Native)
        .route("/v1beta/models", get(handlers::gemini::handle_list_models))
        // Handle both GET (get info) and POST (generateContent with colon) at the same route
        .route(
            "/v1beta/models/:model",
            get(handlers::gemini::handle_get_model).post(handlers::gemini::handle_generate),
        )
        .route(
            "/v1beta/models/:model/countTokens",
            post(handlers::gemini::handle_count_tokens),
        ) // Specific route priority
        .route(
            "/v1/models/detect",
            post(handlers::common::handle_detect_model),
        )
        .route("/internal/warmup", post(handlers::warmup::handle_warmup)) // 内部预热端点
        .route("/v1/api/event_logging/batch", post(silent_ok_handler))
        .route("/v1/api/event_logging", post(silent_ok_handler))
        .route(
            "/v1/thinking/end",
            post(handlers::thinking::handle_end_session),
        )
        .route(
            "/v1/thinking/sessions/:session_id",
            axum::routing::get(handlers::thinking::handle_session_stats)
                .delete(handlers::thinking::handle_delete_session),
        )
        // 应用 AI 服务特定的层
        // 注意：Axum layer 执行顺序是从下往上（洋葱模型）
        // 请求: ip_filter -> auth -> decompression -> monitor -> handler
        // 响应: handler -> monitor -> decompression -> auth -> ip_filter
        // monitor 需要在 auth 之后执行才能获取 UserTokenIdentity
        // decompression 置于 auth 之后可防止未鉴权的大体积解压缩炸弹攻击，同时置于 monitor 之前确保审计层获得真实解码请求文本与模型字段
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            monitor_middleware,
        ))
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            ip_filter_middleware,
        ))
        // 阶段时间线中间件置于最外层：确保鉴权/IP 拦截也会留下“请求到过网关”的痕迹，
        // 且客户端中途断开时由 Drop 守卫落一条 canceled 到 error.log。
        .layer(axum::middleware::from_fn(stage_trace_middleware));

    let admin_routes = build_admin_routes(state);
    let max_body_size = resolve_max_body_size();
    Router::new()
        .nest("/api", admin_routes)
        .merge(proxy_routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            service_status_middleware,
        ))
        .layer(cors_layer())
        .layer(DefaultBodyLimit::max(max_body_size))
        .with_state(state.clone())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveConfigWrapper {
    config: AppConfig,
}

async fn admin_get_effective_first_byte_timeouts() -> impl IntoResponse {
    Json(crate::commands::proxy::get_effective_first_byte_timeouts())
}

async fn admin_get_config() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let cfg = config::load_app_config().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(cfg))
}

async fn admin_get_acp_status() -> impl IntoResponse {
    Json(crate::proxy::acp::status().await)
}

async fn admin_set_proxy_capture_health_logs(
    State(state): State<AppState>,
    Json(payload): Json<serde_json::Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let _publication = config::lock_config_publication().await.map_err(|error| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse { error }),
        )
    })?;
    let enabled = payload
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    config::update_app_config_if(|cfg| {
        if cfg.proxy.capture_health_logs != enabled {
            cfg.proxy.capture_health_logs = enabled;
            true
        } else {
            false
        }
    })
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    if state.monitor.is_capture_health_logs() != enabled {
        state.monitor.set_capture_health_logs(enabled);
        logger::log_info(&format!("[API] 捕获健康检查日志状态已设置为: {}", enabled));
    }

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateMappingWrapper {
    config: crate::proxy::config::ProxyConfig,
}

async fn admin_update_model_mapping(
    State(state): State<AppState>,
    Json(payload): Json<UpdateMappingWrapper>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let _publication = config::lock_config_publication().await.map_err(|error| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse { error }),
        )
    })?;
    let config = payload.config;

    // 2. 持久化到硬盘 (修复 #1149)
    let custom_mapping = config.custom_mapping;
    let custom_mapping_expose = config.custom_mapping_expose;
    let saved = crate::modules::config::update_app_config(|app_config| {
        app_config.proxy.custom_mapping = custom_mapping;
        app_config.proxy.custom_mapping_expose = custom_mapping_expose;
    })
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    *state.custom_mapping.write().await = saved.proxy.custom_mapping;

    logger::log_info("[API] 模型映射已通过 API 热更新并保存");
    Ok(StatusCode::OK)
}

async fn admin_generate_api_key() -> impl IntoResponse {
    let new_key = format!("sk-{}", uuid::Uuid::new_v4().to_string().replace("-", ""));
    Json(new_key)
}

async fn admin_set_proxy_monitor_enabled(
    State(state): State<AppState>,
    Json(payload): Json<serde_json::Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let _publication = config::lock_config_publication().await.map_err(|error| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse { error }),
        )
    })?;
    let enabled = payload
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    config::update_app_config_if(|cfg| {
        if cfg.proxy.enable_logging != enabled {
            cfg.proxy.enable_logging = enabled;
            true
        } else {
            false
        }
    })
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    // [FIX #1269] 只有在状态真正改变时才记录日志并设置，避免重复触发导致的"重启"错觉
    if state.monitor.is_enabled() != enabled {
        state.monitor.set_enabled(enabled);
        logger::log_info(&format!("[API] 监控状态已设置为: {}", enabled));
    }

    Ok(StatusCode::OK)
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct LogsRequest {
    #[serde(default)]
    filter: String,
    #[serde(default, alias = "errors_only")]
    errors_only: bool,
}

async fn admin_get_proxy_logs_count_filtered(
    Query(params): Query<LogsRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let res: Result<Result<u64, String>, tokio::task::JoinError> =
        tokio::task::spawn_blocking(move || {
            proxy_db::get_logs_count_filtered(&params.filter, params.errors_only)
        })
        .await;

    match res {
        Ok(Ok(count)) => Ok(Json(count)),
        Ok(Err(e)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )),
    }
}

async fn admin_clear_proxy_logs() -> impl IntoResponse {
    let _ = tokio::task::spawn_blocking(|| {
        if let Err(e) = proxy_db::clear_logs() {
            logger::log_error(&format!("[API] 清除反代日志失败: {}", e));
        }
    })
    .await;
    logger::log_info("[API] 已清除所有反代日志");
    StatusCode::OK
}

async fn admin_clear_thinking_store() -> impl IntoResponse {
    crate::proxy::thinking_store::ThinkingStore::global().clear();
    crate::proxy::SignatureCache::global().clear();
    let res = tokio::task::spawn_blocking(crate::modules::proxy_db::clear_all_thinking_data).await;
    match res {
        Ok(Ok(deleted)) => {
            logger::log_info(&format!(
                "[API] 已清空思考块存储 (共删除 {} 条记录)",
                deleted
            ));
            (StatusCode::OK, Json(json!({ "deleted": deleted })))
        }
        Ok(Err(e)) => {
            logger::log_error(&format!("[API] 清空思考块存储失败: {}", e));
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn admin_get_thinking_store_count() -> impl IntoResponse {
    let res =
        tokio::task::spawn_blocking(crate::modules::proxy_db::get_thinking_records_count).await;
    match res {
        Ok(Ok(count)) => (StatusCode::OK, Json(json!({ "count": count }))),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn admin_get_signature_cache_stats() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({
            "profile": crate::proxy::cache_profile(),
            "stats": crate::proxy::signature_cache::signature_cache_stats(),
            "thinking": crate::proxy::thinking_store::thinking_store_stats(),
            "process": crate::modules::memory_stats::collect_process_memory_stats(),
        })),
    )
}

async fn admin_trim_system_memory() -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(|| {
        let before = crate::modules::memory_stats::collect_process_memory_stats();
        let released = crate::modules::memory_stats::trim_process_heap();
        let after = crate::modules::memory_stats::collect_process_memory_stats();
        let allocator = crate::modules::memory_stats::collect_allocator_stats();
        (before, after, released, allocator)
    })
    .await;
    match res {
        Ok((before, after, released, allocator)) => (
            StatusCode::OK,
            Json(json!({
                "released": released,
                "before": before,
                "after": after,
                "allocator": allocator,
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn admin_clear_signature_cache() -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(|| {
        let before = crate::proxy::signature_cache::signature_cache_stats().l1_entries;
        crate::proxy::SignatureCache::global().clear();
        before
    })
    .await;
    match res {
        Ok(before) => (StatusCode::OK, Json(json!({ "cleared": before }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn admin_get_proxy_db_disk_size(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let res: Result<Result<u64, String>, tokio::task::JoinError> =
        tokio::task::spawn_blocking(move || proxy_db::get_proxy_db_disk_bytes()).await;

    match res {
        Ok(Ok(bytes)) => Ok(Json(bytes)),
        Ok(Err(e)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )),
    }
}

async fn admin_get_proxy_log_detail(
    Path(log_id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let res: Result<
        Result<crate::proxy::monitor::ProxyRequestLog, String>,
        tokio::task::JoinError,
    > = tokio::task::spawn_blocking(move || crate::modules::proxy_db::get_log_detail(&log_id))
        .await;

    match res {
        Ok(Ok(log)) => Ok(Json(log)),
        Ok(Err(e)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )),
    }
}

fn default_logs_limit() -> usize {
    20
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct LogsFilterQuery {
    #[serde(default)]
    filter: String,
    #[serde(default, alias = "errors_only")]
    errors_only: bool,
    #[serde(default = "default_logs_limit")]
    limit: usize,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct StatsPeriodQuery {
    minutes: Option<i64>,
    #[serde(alias = "step_minutes")]
    step_minutes: Option<i64>,
    hours: Option<i64>,
    days: Option<i64>,
    weeks: Option<i64>,
    #[serde(alias = "start_ts")]
    start_ts: Option<i64>,
    #[serde(alias = "view_mode")]
    view_mode: Option<String>,
}

async fn admin_get_proxy_logs_filtered(
    Query(params): Query<LogsFilterQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let res: Result<
        Result<Vec<crate::proxy::monitor::ProxyRequestLog>, String>,
        tokio::task::JoinError,
    > = tokio::task::spawn_blocking(move || {
        crate::modules::proxy_db::get_logs_filtered(
            &params.filter,
            params.errors_only,
            params.limit,
            params.offset,
        )
    })
    .await;

    match res {
        Ok(Ok(logs)) => Ok(Json(logs)),
        Ok(Err(e)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )),
    }
}

async fn admin_get_proxy_stats(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let stats = state.monitor.get_stats().await;
    Ok(Json(stats))
}

async fn admin_get_data_dir_path() -> impl IntoResponse {
    match crate::modules::data_dir::get_data_dir() {
        Ok(p) => Json(crate::modules::data_dir::format_data_dir_path(&p)),
        Err(e) => Json(format!("Error: {}", e)),
    }
}

async fn admin_get_internal_error_log_path() -> impl IntoResponse {
    match crate::modules::logger::internal_error_log_path() {
        Ok(p) => Json(crate::modules::data_dir::format_data_dir_path(&p)),
        Err(e) => Json(format!("Error: {}", e)),
    }
}

async fn admin_get_internal_error_log_disk_size() -> impl IntoResponse {
    match tokio::task::spawn_blocking(crate::modules::logger::internal_error_log_disk_size).await {
        Ok(Ok(bytes)) => Json(bytes).into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SetDataDirRequest {
    path: String,
}

fn require_unproxied_loopback(
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: &axum::http::HeaderMap,
) -> Result<(), (StatusCode, Json<ErrorResponse>)> {
    let addr = peer.map(|axum::extract::Extension(axum::extract::ConnectInfo(addr))| addr);
    if crate::proxy::middleware::ip_filter::is_unproxied_direct_loopback_parts(addr, headers) {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "Host filesystem operation requires direct loopback access".to_string(),
            }),
        ))
    }
}

async fn admin_set_data_dir(
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    Json(payload): Json<SetDataDirRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    require_unproxied_loopback(peer, &headers)?;
    let path = payload.path;
    let new_path = tokio::task::spawn_blocking(move || {
        crate::modules::data_dir::migrate_data_dir(std::path::PathBuf::from(path))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )
    })?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(crate::modules::data_dir::format_data_dir_path(
        &new_path,
    )))
}

async fn admin_list_user_tokens() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let tokens = crate::commands::user_token::list_user_tokens()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(tokens))
}

async fn admin_get_user_token_summary(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let summary = crate::commands::user_token::get_user_token_summary()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(summary))
}

async fn admin_create_user_token(
    Json(payload): Json<crate::commands::user_token::CreateTokenRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let token = crate::commands::user_token::create_user_token(payload)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(token))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenewTokenRequest {
    expires_type: String,
}

async fn admin_renew_user_token(
    Path(id): Path<String>,
    Json(payload): Json<RenewTokenRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::commands::user_token::renew_user_token(id, payload.expires_type)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(StatusCode::OK)
}

async fn admin_delete_user_token(
    Path(id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::commands::user_token::delete_user_token(id)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_update_user_token(
    Path(id): Path<String>,
    Json(payload): Json<crate::commands::user_token::UpdateTokenRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::commands::user_token::update_user_token(id, payload)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(StatusCode::OK)
}

#[derive(Deserialize, Debug, Default)]
struct TokenStatsQuery {
    time_range: Option<String>,
    #[serde(rename = "timeRange")]
    time_range_camel: Option<String>,
    start_ts: Option<i64>,
    #[serde(rename = "startTs")]
    start_ts_camel: Option<i64>,
}

impl TokenStatsQuery {
    fn resolved_time_range(self) -> Option<String> {
        self.time_range.or(self.time_range_camel)
    }

    fn resolved_parts(self) -> (Option<String>, Option<i64>) {
        (
            self.time_range.or(self.time_range_camel),
            self.start_ts.or(self.start_ts_camel),
        )
    }
}

async fn admin_get_user_token_stats(
    Path(id): Path<String>,
    Query(query): Query<TokenStatsQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let stats = crate::commands::user_token::get_user_token_stats(id, query.resolved_time_range())
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(stats))
}

async fn admin_get_user_tokens_ranking(
    Query(query): Query<TokenStatsQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let (time_range, start_ts) = query.resolved_parts();
    let list = crate::commands::user_token::get_user_tokens_ranking(time_range, start_ts)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(list))
}

async fn admin_should_check_updates() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)>
{
    let settings = crate::modules::update_checker::load_update_settings().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    let should = crate::modules::update_checker::should_check_for_updates(&settings);
    Ok(Json(should))
}

async fn admin_clear_log_cache() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::commands::clear_log_cache().await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalUsageQuery {
    #[serde(alias = "start_ts_ms")]
    start_ts_ms: Option<i64>,
    #[serde(alias = "end_ts_ms")]
    end_ts_ms: Option<i64>,
}

async fn admin_get_local_recorded_usage(
    query: Result<Query<LocalUsageQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    use crate::modules::local_usage::{get_report_async, LocalUsageAccess, ReportError};
    let result = match query {
        Ok(Query(query)) => {
            get_report_async(
                LocalUsageAccess::Server,
                am_local_usage::UsageRange {
                    start_ts_ms: query.start_ts_ms,
                    end_ts_ms: query.end_ts_ms,
                },
            )
            .await
        }
        Err(_) => Err(ReportError::InvalidRange),
    };
    let mut response = match result {
        Ok(report) => Json(report).into_response(),
        Err(error) => {
            let status = match error {
                ReportError::InvalidRange => StatusCode::BAD_REQUEST,
                ReportError::Busy => StatusCode::SERVICE_UNAVAILABLE,
                ReportError::ScanFailed => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (
                status,
                Json(ErrorResponse {
                    error: error.to_string(),
                }),
            )
                .into_response()
        }
    };
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

async fn run_blocking_json<T, F>(f: F) -> Result<Json<T>, (StatusCode, Json<ErrorResponse>)>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(val)) => Ok(Json(val)),
        Ok(Err(e)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )),
    }
}

async fn admin_get_token_stats_minute(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let minutes = p.minutes.unwrap_or(60);
    let step_minutes = p.step_minutes.unwrap_or(1);
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_minute_stats(minutes, step_minutes, start_ts)).await
}

async fn admin_get_token_stats_model_trend_minute(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let minutes = p.minutes.unwrap_or(60);
    let step_minutes = p.step_minutes.unwrap_or(1);
    let view_mode = p.view_mode;
    let start_ts = p.start_ts;
    run_blocking_json(move || {
        token_stats::get_model_trend_minute(minutes, step_minutes, view_mode.as_deref(), start_ts)
    })
    .await
}

async fn admin_get_token_stats_hourly(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let hours = p.hours.unwrap_or(24);
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_hourly_stats(hours, start_ts)).await
}

async fn admin_get_token_stats_daily(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let days = p.days.unwrap_or(7);
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_daily_stats(days, start_ts)).await
}

async fn admin_get_token_stats_weekly(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let weeks = p.weeks.unwrap_or(4);
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_weekly_stats(weeks, start_ts)).await
}

async fn admin_get_token_stats_summary(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let hours = p.hours.unwrap_or(168);
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_summary_stats(hours, start_ts)).await
}

async fn admin_get_token_stats_by_model(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let hours = p.hours.unwrap_or(168);
    let view_mode = p.view_mode;
    let start_ts = p.start_ts;
    run_blocking_json(move || token_stats::get_model_stats(hours, view_mode.as_deref(), start_ts))
        .await
}

async fn admin_get_token_stats_model_trend_hourly(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let hours = p.hours.unwrap_or(24);
    let view_mode = p.view_mode;
    let start_ts = p.start_ts;
    run_blocking_json(move || {
        token_stats::get_model_trend_hourly(hours, view_mode.as_deref(), start_ts)
    })
    .await
}

async fn admin_get_token_stats_model_trend_daily(
    Query(p): Query<StatsPeriodQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let days = p.days.unwrap_or(7);
    let view_mode = p.view_mode;
    let start_ts = p.start_ts;
    run_blocking_json(move || {
        token_stats::get_model_trend_daily(days, view_mode.as_deref(), start_ts)
    })
    .await
}

async fn admin_clear_token_stats() -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(|| {
        // Clear databases (brute force)
        if let Ok(path) = token_stats::get_db_path() {
            let _ = std::fs::remove_file(path);
        }
        let _ = token_stats::init_db();
    })
    .await;

    match res {
        Ok(_) => {
            logger::log_info("[API] 已清除所有 Token 统计数据");
            StatusCode::OK
        }
        Err(e) => {
            logger::log_error(&format!("[API] 清除 Token 统计数据失败: {}", e));
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

async fn admin_get_update_settings() -> impl IntoResponse {
    // 從真實模組加載設置
    match crate::modules::update_checker::load_update_settings() {
        Ok(s) => Json(serde_json::to_value(s).unwrap_or_default()),
        Err(_) => Json(serde_json::json!({
            "auto_check": true,
            "last_check_time": 0,
            "check_interval_hours": 24
        })),
    }
}

#[derive(Debug, Deserialize)]
struct AdminCheckForUpdatesPayload {
    channel: Option<crate::modules::update_checker::UpdateChannel>,
}

async fn admin_check_for_updates(
    payload: Option<Json<AdminCheckForUpdatesPayload>>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let target_channel = payload.and_then(|p| p.0.channel);
    let info_result = if let Some(ch) = target_channel {
        crate::modules::update_checker::check_for_updates_with_channel(ch).await
    } else {
        crate::modules::update_checker::check_for_updates().await
    };

    let info = info_result.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(info))
}

async fn admin_update_last_check_time(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::modules::update_checker::update_last_check_time().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(StatusCode::OK)
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SaveUpdateSettingsPayload {
    Wrapped {
        settings: crate::modules::update_checker::UpdateSettingsPatch,
    },
    Flat(crate::modules::update_checker::UpdateSettingsPatch),
}

impl SaveUpdateSettingsPayload {
    fn into_patch(self) -> crate::modules::update_checker::UpdateSettingsPatch {
        match self {
            Self::Wrapped { settings } => settings,
            Self::Flat(settings) => settings,
        }
    }
}

async fn admin_save_update_settings(
    Json(payload): Json<SaveUpdateSettingsPayload>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let patch = payload.into_patch();
    if patch.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "Empty update settings patch: expected at least one of \
                        auto_check, last_check_time, check_interval_hours, update_channel"
                    .to_string(),
            }),
        ));
    }

    // 局部合并后落盘，并把无效的持久化错误如实返回，避免“写了但没生效”的静默成功。
    let settings = crate::modules::update_checker::patch_update_settings(patch).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(Json(settings))
}

async fn admin_is_auto_launch_enabled() -> impl IntoResponse {
    // Note: Autostart requires tauri::AppHandle, which is not available in Axum State easily.
    // For now, return false in Web mode.
    Json(false)
}

async fn admin_toggle_auto_launch(Json(_payload): Json<serde_json::Value>) -> impl IntoResponse {
    // Note: Autostart requires tauri::AppHandle.
    StatusCode::NOT_IMPLEMENTED
}

async fn admin_cloudflared_get_status(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    state
        .cloudflared_state
        .ensure_manager()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    let lock = state.cloudflared_state.manager.read().await;
    if let Some(manager) = lock.as_ref() {
        let (installed, version) = manager.check_installed().await;
        let mut status = manager.get_status().await;
        status.installed = installed;
        status.version = version;
        if !installed {
            status.running = false;
            status.url = None;
        }
        Ok(Json(status))
    } else {
        Ok(Json(
            crate::modules::cloudflared::CloudflaredStatus::default(),
        ))
    }
}

async fn admin_cloudflared_install(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    state
        .cloudflared_state
        .ensure_manager()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    let lock = state.cloudflared_state.manager.read().await;
    if let Some(manager) = lock.as_ref() {
        let status = manager.install().await.map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
        Ok(Json(status))
    } else {
        Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Manager not initialized".to_string(),
            }),
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloudflaredStartRequest {
    config: crate::modules::cloudflared::CloudflaredConfig,
}

async fn admin_cloudflared_start(
    State(state): State<AppState>,
    Json(payload): Json<CloudflaredStartRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    state
        .cloudflared_state
        .ensure_manager()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    let lock = state.cloudflared_state.manager.read().await;
    if let Some(manager) = lock.as_ref() {
        let status = manager.start(payload.config).await.map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
        Ok(Json(status))
    } else {
        Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Manager not initialized".to_string(),
            }),
        ))
    }
}

async fn admin_cloudflared_stop(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    state
        .cloudflared_state
        .ensure_manager()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    let lock = state.cloudflared_state.manager.read().await;
    if let Some(manager) = lock.as_ref() {
        let status = manager.stop().await.map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
        Ok(Json(status))
    } else {
        Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Manager not initialized".to_string(),
            }),
        ))
    }
}

async fn admin_open_folder(
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    require_unproxied_loopback(peer, &headers)?;
    // Note: In Web mode, this may not actually open a local folder unless the backend handles it.
    // For ABV_Refactor, the backend should use opener to open it on the server (the desktop).
    crate::commands::open_data_folder().await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliSyncStatusRequest {
    app_type: crate::proxy::cli_sync::CliApp,
    proxy_url: String,
}

async fn admin_get_cli_sync_status(
    Json(payload): Json<CliSyncStatusRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::cli_sync::get_cli_sync_status(payload.app_type, payload.proxy_url)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliSyncRequest {
    app_type: crate::proxy::cli_sync::CliApp,
    proxy_url: String,
    api_key: String,
    pub model: Option<String>,
}

async fn admin_execute_cli_sync(
    Json(payload): Json<CliSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::cli_sync::execute_cli_sync(
        payload.app_type,
        payload.proxy_url,
        payload.api_key,
        payload.model,
    )
    .await
    .map(|_| StatusCode::OK)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliRestoreRequest {
    app_type: crate::proxy::cli_sync::CliApp,
}

async fn admin_execute_cli_restore(
    Json(payload): Json<CliRestoreRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::cli_sync::execute_cli_restore(payload.app_type)
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliConfigContentRequest {
    app_type: crate::proxy::cli_sync::CliApp,
    file_name: Option<String>,
}

async fn admin_get_cli_config_content(
    Json(payload): Json<CliConfigContentRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::cli_sync::get_cli_config_content(payload.app_type, payload.file_name)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IpAccessLogQuery {
    #[serde(default = "default_page")]
    page: usize,
    #[serde(default = "default_page_size")]
    page_size: usize,
    search: Option<String>,
    #[serde(default)]
    blocked_only: bool,
}

fn default_page() -> usize {
    1
}

fn default_page_size() -> usize {
    50
}

#[derive(Serialize)]
struct IpAccessLogResponse {
    logs: Vec<crate::modules::security_db::IpAccessLog>,
    total: usize,
}

async fn admin_get_ip_access_logs(
    Query(q): Query<IpAccessLogQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let offset = (q.page.max(1) - 1) * q.page_size;
    let logs =
        security_db::get_ip_access_logs(q.page_size, offset, q.search.as_deref(), q.blocked_only)
            .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    let total = logs.len(); // Simple total

    Ok(Json(IpAccessLogResponse { logs, total }))
}

async fn admin_clear_ip_access_logs() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)>
{
    security_db::clear_ip_access_logs().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(StatusCode::OK)
}

#[derive(Serialize)]
struct IpStatsResponse {
    total_requests: usize,
    unique_ips: usize,
    blocked_requests: usize,
    top_ips: Vec<crate::modules::security_db::IpRanking>,
}

async fn admin_get_ip_stats() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let stats = security_db::get_ip_stats().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    let top_ips = security_db::get_top_ips(10, 24).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    let response = IpStatsResponse {
        total_requests: stats.total_requests as usize,
        unique_ips: stats.unique_ips as usize,
        blocked_requests: stats.blocked_count as usize,
        top_ips,
    };
    Ok(Json(response))
}

#[derive(Deserialize)]
struct IpTokenStatsQuery {
    limit: Option<usize>,
    hours: Option<i64>,
}

async fn admin_get_ip_token_stats(
    Query(q): Query<IpTokenStatsQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let stats = proxy_db::get_token_usage_by_ip(q.limit.unwrap_or(100), q.hours.unwrap_or(720))
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    Ok(Json(stats))
}

async fn admin_get_ip_blacklist() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let list = security_db::get_blacklist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddBlacklistRequest {
    ip_pattern: String,
    reason: Option<String>,
    expires_at: Option<i64>,
}

async fn admin_add_ip_to_blacklist(
    Json(req): Json<AddBlacklistRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    security_db::add_to_blacklist(
        &req.ip_pattern,
        req.reason.as_deref(),
        req.expires_at,
        "manual",
    )
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveIpRequest {
    ip_pattern: String,
}

async fn admin_remove_ip_from_blacklist(
    Query(q): Query<RemoveIpRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let entries = security_db::get_blacklist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    if let Some(entry) = entries.iter().find(|e| e.ip_pattern == q.ip_pattern) {
        security_db::remove_from_blacklist(&entry.id).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    } else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("IP pattern {} not found", q.ip_pattern),
            }),
        ));
    }

    Ok(StatusCode::OK)
}

async fn admin_clear_ip_blacklist() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)>
{
    let entries = security_db::get_blacklist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    for entry in entries {
        security_db::remove_from_blacklist(&entry.id).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    }
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckIpQuery {
    ip: String,
}

async fn admin_check_ip_in_blacklist(
    Query(q): Query<CheckIpQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let result = security_db::is_ip_in_blacklist(&q.ip).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(serde_json::json!({ "result": result })))
}

async fn admin_get_ip_whitelist() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let list = security_db::get_whitelist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddWhitelistRequest {
    ip_pattern: String,
    description: Option<String>,
}

async fn admin_add_ip_to_whitelist(
    Json(req): Json<AddWhitelistRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    security_db::add_to_whitelist(&req.ip_pattern, req.description.as_deref()).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(StatusCode::CREATED)
}

async fn admin_remove_ip_from_whitelist(
    Query(q): Query<RemoveIpRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let entries = security_db::get_whitelist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    if let Some(entry) = entries.iter().find(|e| e.ip_pattern == q.ip_pattern) {
        security_db::remove_from_whitelist(&entry.id).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    } else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("IP pattern {} not found", q.ip_pattern),
            }),
        ));
    }
    Ok(StatusCode::OK)
}

async fn admin_clear_ip_whitelist() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)>
{
    let entries = security_db::get_whitelist().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    for entry in entries {
        security_db::remove_from_whitelist(&entry.id).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;
    }
    Ok(StatusCode::OK)
}

async fn admin_check_ip_in_whitelist(
    Query(q): Query<CheckIpQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let result = security_db::is_ip_in_whitelist(&q.ip).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;
    Ok(Json(serde_json::json!({ "result": result })))
}

async fn admin_get_security_config(
    State(_state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let app_config = crate::modules::config::load_app_config().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )
    })?;

    Ok(Json(app_config.proxy.security_monitor))
}

#[derive(Deserialize)]
struct UpdateSecurityConfigWrapper {
    config: crate::proxy::config::SecurityMonitorConfig,
}

async fn admin_update_security_config(
    State(state): State<AppState>,
    Json(payload): Json<UpdateSecurityConfigWrapper>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let _publication = config::lock_config_publication().await.map_err(|error| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse { error }),
        )
    })?;
    let security_cfg = payload.config;
    let app_config = crate::modules::config::update_app_config(|app_config| {
        app_config.proxy.security_monitor = security_cfg;
    })
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    {
        let mut sec = state.security.write().await;
        *sec = crate::proxy::ProxySecurityConfig::from_proxy_config(&app_config.proxy);
        tracing::info!("[Security] Runtime security config hot-reloaded via Web API");
    }

    Ok(StatusCode::OK)
}

async fn admin_enable_debug_console() -> impl IntoResponse {
    crate::modules::log_bridge::enable_log_bridge();
    StatusCode::OK
}

async fn admin_disable_debug_console() -> impl IntoResponse {
    crate::modules::log_bridge::disable_log_bridge();
    StatusCode::OK
}

async fn admin_is_debug_console_enabled() -> impl IntoResponse {
    Json(crate::modules::log_bridge::is_log_bridge_enabled())
}

async fn admin_get_debug_file_usage(
    State(state): State<AppState>,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    require_unproxied_loopback(peer, &headers)?;
    let cfg = state.debug_logging.read().await.clone();
    run_blocking_json(move || crate::proxy::debug_logger::debug_file_usage(&cfg)).await
}

#[derive(Deserialize)]
struct ClearDebugFilesRequest {
    #[serde(alias = "expectedDir")]
    expected_dir: String,
}

async fn admin_clear_debug_files(
    State(state): State<AppState>,
    peer: Option<axum::extract::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: axum::http::HeaderMap,
    body: Option<Json<ClearDebugFilesRequest>>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    require_unproxied_loopback(peer, &headers)?;
    let expected_dir = body.map(|Json(req)| req.expected_dir).unwrap_or_default();
    let cfg = state.debug_logging.read().await.clone();
    run_blocking_json(move || crate::proxy::debug_logger::clear_debug_files(&cfg, &expected_dir))
        .await
}

async fn admin_get_debug_console_logs() -> impl IntoResponse {
    let logs = crate::modules::log_bridge::get_buffered_logs();
    Json(logs)
}

async fn admin_clear_debug_console_logs() -> impl IntoResponse {
    crate::modules::log_bridge::clear_log_buffer();
    StatusCode::OK
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpencodeSyncStatusRequest {
    proxy_url: String,
}

async fn admin_get_opencode_sync_status(
    Json(payload): Json<OpencodeSyncStatusRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::get_opencode_sync_status(payload.proxy_url)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_get_opencode_families() -> impl IntoResponse {
    Json(crate::proxy::opencode_sync::get_canonical_families())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpencodeOpenaiSyncRequest {
    proxy_url: String,
    api_key: String,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    provider_name: Option<String>,
    models: Option<Vec<crate::proxy::opencode_sync::ModelInput>>,
}

async fn admin_execute_opencode_openai_sync(
    Json(payload): Json<OpencodeOpenaiSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::execute_opencode_openai_sync(
        payload.proxy_url,
        payload.api_key,
        payload.provider_id,
        payload.provider_name,
        payload.models,
    )
    .await
    .map(|_| StatusCode::OK)
    .map_err(|e| {
        let status = if crate::proxy::opencode_sync::is_provider_validation_error(&e) {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        (status, Json(ErrorResponse { error: e }))
    })
}

async fn admin_get_opencode_providers(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::get_opencode_providers()
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpencodeRemoveProviderRequest {
    provider_id: String,
}

async fn admin_execute_opencode_remove_provider(
    Json(payload): Json<OpencodeRemoveProviderRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::execute_opencode_remove_provider(payload.provider_id)
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            let status = if crate::proxy::opencode_sync::is_provider_validation_error(&e) {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            (status, Json(ErrorResponse { error: e }))
        })
}

async fn admin_execute_opencode_restore(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::execute_opencode_restore()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetOpencodeConfigRequest {
    file_name: Option<String>,
}

async fn admin_get_opencode_config_content(
    Json(payload): Json<GetOpencodeConfigRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let file_name = payload.file_name;
    tokio::task::spawn_blocking(move || {
        crate::proxy::opencode_sync::read_opencode_config_content(file_name)
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: e.to_string(),
            }),
        )
    })?
    .map(Json)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpencodeClearRequest {
    proxy_url: Option<String>,
    clear_legacy: Option<bool>,
}

async fn admin_execute_opencode_clear(
    Json(payload): Json<OpencodeClearRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::execute_opencode_clear(payload.proxy_url, payload.clear_legacy)
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HermesSyncStatusRequest {
    #[serde(default)]
    proxy_url: Option<String>,
}

async fn admin_get_hermes_sync_status(
    Json(payload): Json<HermesSyncStatusRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::hermes_sync::get_hermes_sync_status(payload.proxy_url)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HermesSyncRequest {
    proxy_url: String,
    api_key: String,
    discover_models: bool,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    activate: bool,
    #[serde(default)]
    default_model: Option<String>,
}

async fn admin_execute_hermes_sync(
    Json(payload): Json<HermesSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::hermes_sync::execute_hermes_sync(
        payload.proxy_url,
        payload.api_key,
        payload.discover_models,
        payload.models,
        payload.activate,
        payload.default_model,
    )
    .await
    .map(|_| StatusCode::OK)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })
}

async fn admin_execute_hermes_restore(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::hermes_sync::execute_hermes_restore()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_execute_hermes_clear() -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)>
{
    crate::proxy::hermes_sync::execute_hermes_clear()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_get_hermes_config_content(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::hermes_sync::get_hermes_config_content()
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenClawSyncStatusRequest {
    #[serde(default)]
    proxy_url: Option<String>,
}

async fn admin_get_openclaw_sync_status(
    Json(payload): Json<OpenClawSyncStatusRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::openclaw_sync::get_openclaw_sync_status(payload.proxy_url)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenClawSyncRequest {
    proxy_url: String,
    api_key: String,
    #[serde(default = "default_openclaw_target_version")]
    target_version: String,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    activate: bool,
    #[serde(default)]
    default_model: Option<String>,
}

fn default_openclaw_target_version() -> String {
    "v2".to_string()
}

async fn admin_execute_openclaw_sync(
    Json(payload): Json<OpenClawSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::openclaw_sync::execute_openclaw_sync(
        payload.proxy_url,
        payload.api_key,
        payload.target_version,
        payload.models,
        payload.activate,
        payload.default_model,
    )
    .await
    .map(|_| StatusCode::OK)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })
}

async fn admin_execute_openclaw_restore(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::openclaw_sync::execute_openclaw_restore()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_execute_openclaw_clear(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::openclaw_sync::execute_openclaw_clear()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_get_openclaw_config_content(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::openclaw_sync::get_openclaw_config_content()
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DroidSyncStatusRequest {
    #[serde(alias = "proxy_url")]
    proxy_url: String,
}

async fn admin_get_droid_sync_status(
    Json(payload): Json<DroidSyncStatusRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::droid_sync::get_droid_sync_status(payload.proxy_url)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DroidSyncRequest {
    #[serde(alias = "custom_models")]
    custom_models: Vec<serde_json::Value>,
}

async fn admin_execute_droid_sync(
    Json(payload): Json<DroidSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::droid_sync::execute_droid_sync(payload.custom_models)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_execute_droid_restore(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::droid_sync::execute_droid_restore()
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_get_droid_config_content(
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::droid_sync::get_droid_config_content()
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })
}

async fn admin_save_config(
    State(state): State<AppState>,
    Json(payload): Json<SaveConfigWrapper>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let _publication = config::lock_config_publication().await.map_err(|error| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse { error }),
        )
    })?;
    let new_config = config::save_generic_app_config(payload.config).map_err(|e| {
        (
            if e.starts_with("CONFIG_CONFLICT:") {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            Json(ErrorResponse { error: e }),
        )
    })?;

    crate::modules::logger::set_internal_error_log_budget_bytes(
        new_config.proxy.internal_error_log_retention.budget_bytes(),
    );
    if let Ok(Err(e)) =
        tokio::task::spawn_blocking(crate::modules::logger::apply_internal_error_log_retention)
            .await
    {
        tracing::warn!("Failed to apply internal error log retention: {}", e);
    }

    {
        let mut mapping = state.custom_mapping.write().await;
        *mapping = new_config.proxy.custom_mapping.clone();
    }
    {
        let mut security = state.security.write().await;
        *security = crate::proxy::ProxySecurityConfig::from_proxy_config(&new_config.proxy);
    }
    {
        let mut exp = state.experimental.write().await;
        *exp = new_config.proxy.experimental.clone();
    }
    {
        let mut dbg = state.debug_logging.write().await;
        *dbg = new_config.proxy.debug_logging.clone();
    }
    state
        .text_scheduler
        .update_config(new_config.proxy.text_scheduler);
    state.monitor.set_enabled(new_config.proxy.enable_logging);
    state
        .monitor
        .set_capture_health_logs(new_config.proxy.capture_health_logs);

    crate::commands::proxy::apply_global_proxy_configs(&new_config.proxy);
    crate::utils::http::invalidate_shared_clients();
    crate::proxy::acp::configure(&new_config.proxy)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: e }),
            )
        })?;

    Ok(Json(new_config))
}

async fn admin_get_proxy_status(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    let is_running = { *state.is_running.read().await };
    Ok(Json(serde_json::json!({
        "running": is_running,
        "port": state.port,
        "base_url": format!("http://127.0.0.1:{}", state.port),
    })))
}

async fn admin_start_proxy_service(State(state): State<AppState>) -> impl IntoResponse {
    let _ = crate::modules::config::update_app_config(|config| {
        config.proxy.auto_start = true;
    });

    match crate::modules::config::load_app_config() {
        Ok(config) => {
            if let Err(e) = crate::proxy::acp::configure(&config.proxy).await {
                logger::log_error(&format!("[API] 应用 ACP 上游配置失败: {}", e));
            }
        }
        Err(e) => logger::log_error(&format!("[API] 读取配置失败，沿用当前上游: {}", e)),
    }

    let mut running = state.is_running.write().await;
    *running = true;
    logger::log_info("[API] 反代服务功能已启用 (持久化已同步)");
    StatusCode::OK
}

async fn admin_stop_proxy_service(State(state): State<AppState>) -> impl IntoResponse {
    let _ = crate::modules::config::update_app_config(|config| {
        config.proxy.auto_start = false;
    });

    crate::proxy::acp::shutdown().await;
    let mut running = state.is_running.write().await;
    *running = false;
    logger::log_info("[API] 反代服务功能已禁用 (Axum 模式 / 持久化已同步)");
    StatusCode::OK
}

async fn admin_get_system_memory() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({
            "process": crate::modules::memory_stats::collect_process_memory_stats(),
            "allocator": crate::modules::memory_stats::collect_allocator_stats(),
            "caches": {
                "profile": crate::proxy::cache_profile(),
                "signature_cache": crate::proxy::signature_cache::signature_cache_stats(),
                "thinking_store": crate::proxy::thinking_store::thinking_store_stats(),
                "websocket_tool_calls": crate::proxy::handlers::openai::websocket_tool_call_cache_len(),
            },
        })),
    )
}

#[derive(serde::Deserialize)]
struct AdminTestModelRequest {
    model: String,
}

async fn admin_test_model(
    State(state): State<AppState>,
    Json(payload): Json<AdminTestModelRequest>,
) -> Result<Json<crate::proxy::handlers::warmup::WarmupResponse>, (StatusCode, Json<ErrorResponse>)>
{
    if !*state.is_running.read().await {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "反代服务未运行，请先启动反代服务".to_string(),
            }),
        ));
    }
    let warmup_url = format!("http://127.0.0.1:{}/internal/warmup", state.port);
    let body = serde_json::json!({
        "model": payload.model,
        "probe_intent": true
    });

    let client = rquest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .no_proxy()
        .build()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: format!("创建客户端失败: {}", e),
                }),
            )
        })?;

    let resp = client
        .post(&warmup_url)
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: format!("发送预热检测请求失败: {}", e),
                }),
            )
        })?;

    let result = resp
        .json::<crate::proxy::handlers::warmup::WarmupResponse>()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: format!("解析预热检测结果失败: {}", e),
                }),
            )
        })?;

    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpencodeSyncRequest {
    proxy_url: String,
    api_key: String,
    pub models: Option<Vec<crate::proxy::opencode_sync::ModelInput>>,
}

async fn admin_execute_opencode_sync(
    Json(payload): Json<OpencodeSyncRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorResponse>)> {
    crate::proxy::opencode_sync::execute_opencode_sync(
        payload.proxy_url,
        payload.api_key,
        payload.models,
    )
    .await
    .map(|_| StatusCode::OK)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })
}

#[cfg(test)]
mod stats_query_deserialization_tests {
    use super::*;
    use axum::http::Uri;

    #[test]
    fn test_stats_period_query_camel_and_snake_case() {
        let camel_uri: Uri =
            "/stats/token/minute?minutes=1440&stepMinutes=5&startTs=1700000000&viewMode=requested"
                .parse()
                .unwrap();
        let Query(camel) = Query::<StatsPeriodQuery>::try_from_uri(&camel_uri).unwrap();
        assert_eq!(camel.minutes, Some(1440));
        assert_eq!(camel.step_minutes, Some(5));
        assert_eq!(camel.start_ts, Some(1_700_000_000));
        assert_eq!(camel.view_mode.as_deref(), Some("requested"));

        let snake_uri: Uri =
            "/stats/token/minute?minutes=60&step_minutes=1&start_ts=1700000100&view_mode=routed"
                .parse()
                .unwrap();
        let Query(snake) = Query::<StatsPeriodQuery>::try_from_uri(&snake_uri).unwrap();
        assert_eq!(snake.minutes, Some(60));
        assert_eq!(snake.step_minutes, Some(1));
        assert_eq!(snake.start_ts, Some(1_700_000_100));
        assert_eq!(snake.view_mode.as_deref(), Some("routed"));
    }

    #[test]
    fn test_token_stats_query_camel_snake_and_dual_keys() {
        let camel_uri: Uri = "/user-tokens/ranking?timeRange=daily&startTs=1700000000"
            .parse()
            .unwrap();
        let Query(camel) = Query::<TokenStatsQuery>::try_from_uri(&camel_uri).unwrap();
        assert_eq!(
            camel.resolved_parts(),
            (Some("daily".to_string()), Some(1_700_000_000))
        );

        let snake_uri: Uri = "/user-tokens/ranking?time_range=weekly&start_ts=1700000200"
            .parse()
            .unwrap();
        let Query(snake) = Query::<TokenStatsQuery>::try_from_uri(&snake_uri).unwrap();
        assert_eq!(
            snake.resolved_parts(),
            (Some("weekly".to_string()), Some(1_700_000_200))
        );

        // Legacy / dual-key clients sending both camelCase and snake_case must not 400
        let dual_uri: Uri =
            "/user-tokens/ranking?timeRange=daily&time_range=daily&startTs=1700000300&start_ts=1700000300"
                .parse()
                .unwrap();
        let Query(dual) = Query::<TokenStatsQuery>::try_from_uri(&dual_uri).unwrap();
        assert_eq!(
            dual.resolved_parts(),
            (Some("daily".to_string()), Some(1_700_000_300))
        );
    }
}

#[cfg(test)]
pub(crate) mod admin_parity_tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    pub(crate) fn build_test_app_state(_data_dir: std::path::PathBuf) -> AppState {
        let mut cfg = crate::proxy::config::ProxyConfig::default();
        cfg.auth_mode = crate::proxy::ProxyAuthMode::Strict;
        cfg.api_key = "test-admin-key".to_string();
        AppState {
            custom_mapping: Arc::new(tokio::sync::RwLock::new(cfg.custom_mapping.clone())),
            request_timeout: cfg.request_timeout,
            monitor: Arc::new(crate::proxy::monitor::ProxyMonitor::new_for_test(64)),
            experimental: Arc::new(RwLock::new(cfg.experimental.clone())),
            debug_logging: Arc::new(RwLock::new(cfg.debug_logging.clone())),
            security: Arc::new(RwLock::new(
                crate::proxy::ProxySecurityConfig::from_proxy_config(&cfg),
            )),
            cloudflared_state: Arc::new(crate::commands::cloudflared::CloudflaredState::new()),
            is_running: Arc::new(RwLock::new(true)),
            port: 18045,
            image_scheduler: Arc::new(tokio::sync::Semaphore::new(2)),
            text_scheduler: crate::proxy::text_scheduler::TextScheduler::new(cfg.text_scheduler),
        }
    }

    fn loopback_request(method: &str, path: &str, with_auth: bool) -> Request<Body> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        if with_auth {
            req.headers_mut().insert(
                axum::http::header::AUTHORIZATION,
                axum::http::HeaderValue::from_static("Bearer test-admin-key"),
            );
        }
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                12345,
            )));
        req
    }

    async fn oneshot_status(app: &Router, req: Request<Body>) -> StatusCode {
        tokio::time::timeout(std::time::Duration::from_secs(10), app.clone().oneshot(req))
            .await
            .expect("request timed out")
            .expect("router oneshot error")
            .status()
    }

    #[tokio::test]
    async fn removed_routes_return_404_on_real_router() {
        let _guard = crate::modules::config::TestDataDirGuard::new("server_404");
        let state = build_test_app_state(_guard.dir.clone());
        let app = build_app_router(&state);

        let removed_cases = [
            ("GET", "/api/accounts"),
            ("GET", "/api/accounts/current"),
            ("POST", "/api/accounts/oauth/prepare"),
            ("POST", "/api/accounts/oauth/start"),
            ("POST", "/api/accounts/import/v1"),
            ("POST", "/api/accounts/import/db"),
            ("GET", "/api/accounts/acc-1/device-profiles"),
            ("POST", "/api/accounts/acc-1/warmup"),
            ("GET", "/api/stats/accounts"),
            ("GET", "/api/stats/token/by-account"),
            ("GET", "/api/stats/token/account-trend/minute"),
            ("GET", "/api/proxy/pool/config"),
            ("GET", "/api/proxy/preferred-account"),
            ("DELETE", "/api/proxy/rate-limits"),
            ("POST", "/api/proxy/session-bindings/clear"),
            ("POST", "/api/proxy/health-check/trigger"),
            ("GET", "/api/system/hub/fingerprint"),
            ("POST", "/api/system/hub/detect-fingerprint"),
            ("GET", "/api/system/antigravity/path"),
            ("GET", "/api/system/antigravity/args"),
            ("POST", "/api/system/cache/clear"),
            ("GET", "/api/system/cache/paths"),
            ("GET", "/api/system/timeouts/effective-upload"),
            ("GET", "/api/auth/url"),
            ("GET", "/auth/callback"),
            ("GET", "/v1/quota"),
        ];

        for (method, path) in removed_cases {
            let status = oneshot_status(&app, loopback_request(method, path, true)).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{method} {path} should be removed (404), got {status}"
            );
        }
    }

    #[tokio::test]
    async fn kept_routes_are_registered_and_contracts_hold() {
        let guard = crate::modules::config::TestDataDirGuard::new("server_kept");
        let state = build_test_app_state(guard.dir.clone());
        let app = build_app_router(&state);

        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            app.clone()
                .oneshot(loopback_request("GET", "/api/proxy/status", true)),
        )
        .await
        .expect("proxy status timed out")
        .expect("proxy status router error");
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body.get("running").is_some());
        assert_eq!(body["port"], 18045);
        assert!(body.get("base_url").is_some());
        assert!(
            body.get("active_accounts").is_none(),
            "active_accounts must be removed"
        );

        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            app.clone()
                .oneshot(loopback_request("GET", "/api/proxy/acp/status", true)),
        )
        .await
        .expect("acp status timed out")
        .expect("acp status router error");
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body.get("running").is_some());
        assert!(
            body.get("enabled").is_none(),
            "AcpStatus must not have enabled"
        );

        let kept_gets = [
            "/api/health",
            "/api/config",
            "/api/proxy/stats",
            "/api/stats/token/summary",
            "/api/stats/token/by-model",
            "/api/user-tokens/summary",
            "/api/system/data-dir",
            "/api/system/error-log-path",
            "/api/system/updates/settings",
            "/api/system/timeouts/effective-first-byte",
            "/api/system/memory",
            "/api/security/config",
            "/api/security/blacklist",
            "/api/proxy/thinking-store/count",
            "/api/proxy/signature-cache/stats",
        ];
        for path in kept_gets {
            let status = oneshot_status(&app, loopback_request("GET", path, true)).await;
            assert_ne!(
                status,
                StatusCode::NOT_FOUND,
                "kept route {path} must be registered"
            );
            assert_ne!(
                status,
                StatusCode::UNAUTHORIZED,
                "kept route {path} must accept admin key"
            );
        }

        // Also confirm admin auth is enforced on a kept protected route
        let unauth =
            oneshot_status(&app, loopback_request("GET", "/api/proxy/status", false)).await;
        assert_eq!(unauth, StatusCode::UNAUTHORIZED);
    }
}
