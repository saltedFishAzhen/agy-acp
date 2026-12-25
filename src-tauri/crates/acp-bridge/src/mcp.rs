//! 回环 MCP 服务（Streamable HTTP）：把客户端声明的工具提供给 agy。
//!
//! 每个 ACP 会话对应一个独立端点，拥有唯一的 URL、鉴权头与服务名。
//! 服务名必须唯一：agy 按服务名把工具定义缓存到磁盘，重名会互相覆盖。

use crate::BridgeError;
use axum::{
    body::{to_bytes, Body},
    extract::{DefaultBodyLimit, Request, State},
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use bytes::Bytes;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};
use uuid::Uuid;

const DEFAULT_KEEPALIVE_SECS: u64 = 15;
const AUTH_HEADER_NAME: &str = "x-mcp-auth";
const KEEPALIVE_ENV: &str = "ACP_BRIDGE_MCP_KEEPALIVE_MS";

/// 客户端声明的一个工具。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// JSON Schema（object）。
    pub input_schema: Value,
}

/// 工具执行结果；`content` 是 MCP content block 数组（text / image ...）。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub content: Vec<Value>,
    pub is_error: bool,
}

/// agy 发起的一次工具调用。HTTP 响应一直挂起，直到 `reply` 被发送或丢弃。
/// `reply` 被丢弃时，向 agy 返回 `isError: true` 的结果，而不是断开连接。
#[derive(Debug)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Value,
    pub reply: oneshot::Sender<ToolResult>,
}

/// 传给 `session/new` 的端点信息。
#[derive(Debug, Clone, PartialEq)]
pub struct McpEndpoint {
    pub server_name: String,
    pub url: String,
    pub header_name: String,
    pub header_value: String,
}

struct EndpointState {
    server_name: String,
    header_name: String,
    header_value: String,
    tools: Vec<ToolDef>,
    tool_names: HashSet<String>,
    calls_tx: mpsc::UnboundedSender<ToolCall>,
    unregister_tx: watch::Sender<bool>,
}

#[derive(Default)]
struct Registry {
    by_path: HashMap<String, Arc<EndpointState>>,
    by_name: HashMap<String, String>,
}

struct ServerInner {
    port: u16,
    registry: Mutex<Registry>,
    shutdown_tx: watch::Sender<bool>,
    is_shutdown: AtomicBool,
}

pub struct McpServer {
    inner: Arc<ServerInner>,
    serve_task: Mutex<Option<JoinHandle<()>>>,
}

impl McpServer {
    /// 绑定 `127.0.0.1` 随机端口并开始服务。
    pub async fn start() -> Result<Arc<Self>, BridgeError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| BridgeError::new(500, format!("failed to bind MCP loopback port: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| BridgeError::new(500, format!("failed to read MCP local addr: {e}")))?
            .port();

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let inner = Arc::new(ServerInner {
            port,
            registry: Mutex::new(Registry::default()),
            shutdown_tx,
            is_shutdown: AtomicBool::new(false),
        });

        let app = Router::new()
            .fallback(dispatch)
            .with_state(Arc::clone(&inner))
            // 显式关闭 axum 默认 2MB 限制，配合 to_bytes(usize::MAX) 允许大参数报文。
            .layer(DefaultBodyLimit::disable());

        let handle = tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = shutdown_rx.changed().await;
            });
            if let Err(err) = server.await {
                tracing::warn!(error = %err, "MCP server accept loop exited with error");
            }
        });

        Ok(Arc::new(Self {
            inner,
            serve_task: Mutex::new(Some(handle)),
        }))
    }

    /// 注册一组工具，返回端点与调用接收端。
    pub fn register(
        &self,
        tools: Vec<ToolDef>,
    ) -> (McpEndpoint, mpsc::UnboundedReceiver<ToolCall>) {
        let mut registry = lock_registry(&self.inner.registry);
        let server_name = loop {
            let candidate = format!("gw_{}", Uuid::new_v4().simple());
            if !registry.by_name.contains_key(&candidate) {
                break candidate;
            }
        };
        let path = loop {
            let candidate = format!("/mcp/{}", Uuid::new_v4().simple());
            if !registry.by_path.contains_key(&candidate) {
                break candidate;
            }
        };
        // 64 个十六进制字符（256 bit）随机密钥作为自定义头值，agy 会原样透传给回环端点。
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

        let (calls_tx, calls_rx) = mpsc::unbounded_channel();
        let (unregister_tx, _) = watch::channel(false);
        let tool_names = tools.iter().map(|t| t.name.clone()).collect();

        let endpoint = Arc::new(EndpointState {
            server_name: server_name.clone(),
            header_name: AUTH_HEADER_NAME.to_string(),
            header_value: secret.clone(),
            tools,
            tool_names,
            calls_tx,
            unregister_tx,
        });

        registry.by_name.insert(server_name.clone(), path.clone());
        registry.by_path.insert(path.clone(), endpoint);

        (
            McpEndpoint {
                server_name,
                url: format!("http://127.0.0.1:{}{}", self.inner.port, path),
                header_name: AUTH_HEADER_NAME.to_string(),
                header_value: secret,
            },
            calls_rx,
        )
    }

    /// 注销端点：之后的请求返回 404，仍挂起的调用立即以 `isError: true` 结束。幂等。
    pub fn unregister(&self, server_name: &str) {
        let removed = {
            let mut registry = lock_registry(&self.inner.registry);
            match registry.by_name.remove(server_name) {
                Some(path) => registry.by_path.remove(&path),
                None => None,
            }
        };
        if let Some(endpoint) = removed {
            endpoint.unregister_tx.send_replace(true);
        }
    }

    /// 停止监听并结束所有挂起调用。幂等。
    pub async fn shutdown(&self) {
        if !self.inner.is_shutdown.swap(true, Ordering::AcqRel) {
            self.inner.shutdown_tx.send_replace(true);
        }
        let handle = match self.serve_task.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(mut handle) = handle {
            // 所有挂起调用都会响应 shutdown 信号自行收尾；超时兜底防止异常空闲连接拖住关闭。
            if tokio::time::timeout(Duration::from_secs(5), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
            }
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.inner.shutdown_tx.send_replace(true);
        if let Ok(mut guard) = self.serve_task.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

fn lock_registry(mutex: &Mutex<Registry>) -> MutexGuard<'_, Registry> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn dispatch(State(inner): State<Arc<ServerInner>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let endpoint = {
        let registry = lock_registry(&inner.registry);
        registry.by_path.get(parts.uri.path()).cloned()
    };
    let Some(endpoint) = endpoint else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match parts.method {
        Method::GET => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
        Method::DELETE => return StatusCode::OK.into_response(),
        Method::POST => {}
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }

    let authenticated = parts
        .headers
        .get(endpoint.header_name.as_str())
        .and_then(|value| value.to_str().ok())
        .map(|value| constant_time_eq(value.as_bytes(), endpoint.header_value.as_bytes()))
        .unwrap_or(false);
    if !authenticated {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    if inner.is_shutdown.load(Ordering::Acquire) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }

    let bytes = match to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(_) => return json_rpc_response(error_value(Value::Null, -32700, "Parse error")),
    };
    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return json_rpc_response(error_value(Value::Null, -32700, "Parse error")),
    };

    let accept_sse = parts
        .headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.contains("text/event-stream"))
        .unwrap_or(false);

    if let Some(items) = value.as_array() {
        if items.is_empty() {
            return json_rpc_response(error_value(
                Value::Null,
                -32600,
                "Invalid Request: empty batch",
            ));
        }
        // 批量请求共用一个 HTTP 响应，无法拆成多条 SSE 流，统一聚合为 JSON 数组返回。
        let results = futures::future::join_all(
            items
                .iter()
                .map(|item| process_batch_item(&inner, &endpoint, item)),
        )
        .await;
        let responses: Vec<Value> = results.into_iter().flatten().collect();
        if responses.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return json_rpc_response(Value::Array(responses));
    }

    match classify(&endpoint, &value) {
        RpcAction::Notification => StatusCode::ACCEPTED.into_response(),
        RpcAction::Respond(response) => json_rpc_response(response),
        RpcAction::CallTool {
            id,
            name,
            arguments,
            progress_token,
        } => {
            if !endpoint.tool_names.contains(&name) {
                return json_rpc_response(error_value(
                    id,
                    -32602,
                    &format!("Unknown tool: {name}"),
                ));
            }
            execute_call(
                &inner,
                &endpoint,
                id,
                name,
                arguments,
                progress_token,
                accept_sse,
            )
            .await
        }
    }
}

async fn process_batch_item(
    inner: &Arc<ServerInner>,
    endpoint: &Arc<EndpointState>,
    item: &Value,
) -> Option<Value> {
    match classify(endpoint, item) {
        RpcAction::Notification => None,
        RpcAction::Respond(response) => Some(response),
        RpcAction::CallTool {
            id,
            name,
            arguments,
            ..
        } => {
            if !endpoint.tool_names.contains(&name) {
                return Some(error_value(id, -32602, &format!("Unknown tool: {name}")));
            }
            let (reply_tx, reply_rx) = oneshot::channel();
            let reply_rx = match endpoint.calls_tx.send(ToolCall {
                name,
                arguments,
                reply: reply_tx,
            }) {
                Ok(()) => reply_rx,
                Err(_) => {
                    let (tx, rx) = oneshot::channel();
                    let _ = tx.send(error_tool_result(
                        "tool call receiver has been dropped on the client side",
                    ));
                    rx
                }
            };
            let result = await_call_result(reply_rx, endpoint, inner).await;
            Some(success_value(id, tool_result_value(&result)))
        }
    }
}

enum RpcAction {
    Notification,
    Respond(Value),
    CallTool {
        id: Value,
        name: String,
        arguments: Value,
        progress_token: Option<Value>,
    },
}

fn classify(endpoint: &EndpointState, msg: &Value) -> RpcAction {
    let Some(obj) = msg.as_object() else {
        return RpcAction::Respond(error_value(
            Value::Null,
            -32600,
            "Invalid Request: expected object",
        ));
    };
    let method = obj.get("method").and_then(Value::as_str);
    // JSON-RPC 通知不带 id；以 notifications/ 开头的方法也一律按通知处理。
    if !obj.contains_key("id") || method.is_some_and(|m| m.starts_with("notifications/")) {
        return RpcAction::Notification;
    }
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = method else {
        return RpcAction::Respond(error_value(id, -32600, "Invalid Request: missing method"));
    };

    match method {
        "initialize" => {
            let protocol_version = obj
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or("2025-11-25");
            RpcAction::Respond(success_value(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {
                        "name": endpoint.server_name,
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            ))
        }
        "ping" => RpcAction::Respond(success_value(id, json!({}))),
        "tools/list" => {
            let tools: Vec<Value> = endpoint
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": normalize_schema(&tool.input_schema),
                    })
                })
                .collect();
            RpcAction::Respond(success_value(id, json!({"tools": tools})))
        }
        "tools/call" => {
            let params = obj.get("params");
            let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
                return RpcAction::Respond(error_value(
                    id,
                    -32602,
                    "Invalid params: missing tool name",
                ));
            };
            let arguments = params
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let progress_token = params
                .and_then(|p| p.get("_meta"))
                .and_then(|m| m.get("progressToken"))
                .cloned()
                .filter(|v| !v.is_null());
            RpcAction::CallTool {
                id,
                name: name.to_string(),
                arguments,
                progress_token,
            }
        }
        _ => RpcAction::Respond(error_value(
            id,
            -32601,
            &format!("Method not found: {method}"),
        )),
    }
}

async fn execute_call(
    inner: &Arc<ServerInner>,
    endpoint: &Arc<EndpointState>,
    id: Value,
    name: String,
    arguments: Value,
    progress_token: Option<Value>,
    accept_sse: bool,
) -> Response {
    let (reply_tx, reply_rx) = oneshot::channel();
    let reply_rx = match endpoint.calls_tx.send(ToolCall {
        name,
        arguments,
        reply: reply_tx,
    }) {
        Ok(()) => reply_rx,
        Err(_) => {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(error_tool_result(
                "tool call receiver has been dropped on the client side",
            ));
            rx
        }
    };

    if accept_sse {
        let endpoint = Arc::clone(endpoint);
        let inner = Arc::clone(inner);
        let stream = async_stream::stream! {
            // 必须先 subscribe 再检查当前值：若先检查后 subscribe，期间发生的注销/关闭会被 subscribe 当成已读基线而漏掉。
            let mut unreg_rx = endpoint.unregister_tx.subscribe();
            let mut shut_rx = inner.shutdown_tx.subscribe();
            let closed = { *unreg_rx.borrow() };
            if closed {
                let tool_result = error_tool_result("MCP endpoint is closed");
                yield Ok::<Bytes, std::io::Error>(sse_message_frame(&success_value(
                    id,
                    tool_result_value(&tool_result),
                )));
                return;
            }
            let shutdown = { *shut_rx.borrow() };
            if shutdown {
                let tool_result = error_tool_result("MCP server is shutting down");
                yield Ok::<Bytes, std::io::Error>(sse_message_frame(&success_value(
                    id,
                    tool_result_value(&tool_result),
                )));
                return;
            }

            // 先写一行 SSE 注释，确保响应头与首批字节立即到达客户端，而不是等首个 15s 保活。
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(b": connected\n\n"));

            let keepalive = keepalive_interval();
            let mut interval = tokio::time::interval(keepalive);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;

            let mut progress = 0_u64;
            let mut reply_rx = reply_rx;

            loop {
                tokio::select! {
                    biased;
                    result = &mut reply_rx => {
                        let tool_result = match result {
                            Ok(tool_result) => tool_result,
                            Err(_) => error_tool_result(
                                "tool call reply sender was dropped before returning a result",
                            ),
                        };
                        yield Ok(sse_message_frame(&success_value(id, tool_result_value(&tool_result))));
                        break;
                    }
                    _ = unreg_rx.changed() => {
                        let tool_result = error_tool_result(
                            "MCP endpoint was unregistered before the tool call completed",
                        );
                        yield Ok(sse_message_frame(&success_value(id, tool_result_value(&tool_result))));
                        break;
                    }
                    _ = shut_rx.changed() => {
                        let tool_result = error_tool_result("MCP server is shutting down");
                        yield Ok(sse_message_frame(&success_value(id, tool_result_value(&tool_result))));
                        break;
                    }
                    _ = interval.tick() => {
                        progress += 1;
                        let mut chunk = String::from(": keep-alive\n\n");
                        if let Some(token) = &progress_token {
                            let notice = json!({
                                "jsonrpc": "2.0",
                                "method": "notifications/progress",
                                "params": {
                                    "progressToken": token,
                                    "progress": progress,
                                },
                            });
                            chunk.push_str(&format!("event: message\ndata: {notice}\n\n"));
                        }
                        yield Ok(Bytes::from(chunk));
                    }
                }
            }
        };

        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from_stream(stream))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let result = await_call_result(reply_rx, endpoint, inner).await;
    json_rpc_response(success_value(id, tool_result_value(&result)))
}

async fn await_call_result(
    mut reply_rx: oneshot::Receiver<ToolResult>,
    endpoint: &EndpointState,
    inner: &ServerInner,
) -> ToolResult {
    let mut unreg_rx = endpoint.unregister_tx.subscribe();
    let mut shut_rx = inner.shutdown_tx.subscribe();
    let closed = { *unreg_rx.borrow() };
    if closed {
        return error_tool_result("MCP endpoint is closed");
    }
    let shutdown = { *shut_rx.borrow() };
    if shutdown {
        return error_tool_result("MCP server is shutting down");
    }
    tokio::select! {
        biased;
        result = &mut reply_rx => match result {
            Ok(tool_result) => tool_result,
            Err(_) => error_tool_result("tool call reply sender was dropped before returning a result"),
        },
        _ = unreg_rx.changed() => {
            error_tool_result("MCP endpoint was unregistered before the tool call completed")
        }
        _ = shut_rx.changed() => {
            error_tool_result("MCP server is shutting down")
        }
    }
}

fn keepalive_interval() -> Duration {
    std::env::var(KEEPALIVE_ENV)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(DEFAULT_KEEPALIVE_SECS))
}

fn normalize_schema(schema: &Value) -> Value {
    if schema.is_object() && schema.get("type").and_then(Value::as_str) == Some("object") {
        schema.clone()
    } else {
        json!({"type": "object", "properties": {}})
    }
}

fn error_tool_result(message: &str) -> ToolResult {
    ToolResult {
        content: vec![json!({"type": "text", "text": message})],
        is_error: true,
    }
}

fn tool_result_value(result: &ToolResult) -> Value {
    json!({
        "content": result.content,
        "isError": result.is_error,
    })
}

fn success_value(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_value(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    })
}

fn sse_message_frame(message: &Value) -> Bytes {
    Bytes::from(format!("event: message\ndata: {message}\n\n"))
}

fn json_rpc_response(value: Value) -> Response {
    Json(value).into_response()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    // 先各自做 SHA-256 再逐字节比较，避免泄漏密钥长度并消除逐字符提前退出的时序差异。
    let digest_a = Sha256::digest(a);
    let digest_b = Sha256::digest(b);
    let mut diff = 0_u8;
    for (x, y) in digest_a.iter().zip(digest_b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
