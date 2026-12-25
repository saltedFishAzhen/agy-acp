//! 会话引擎：把无状态的 Gemini 请求映射到有状态的 ACP 会话。
//!
//! 一个 [`Session`] 在任一时刻只有一个持有者，靠所有权转移代替加锁：
//! - 流式输出期间归驱动任务所有；
//! - 等待客户端执行工具时放进 `suspended`，以工具调用 ID 为键；
//! - 一轮正常结束后放进 `idle`，以“历史指纹”为键，下一个请求前缀吻合即可续用。
//!
//! 取不到可复用的会话时，新建会话并重放完整历史，因此丢失会话只影响速度，不影响正确性。

use crate::mcp::{McpEndpoint, McpServer, ToolCall};
use crate::rpc::{Incoming, RpcClient, RpcOptions};
use crate::translate::{self as tr, ChunkMeta, Fingerprint, Item, ModelFamily, Role, Turn, Usage};
use crate::BridgeError;
use bytes::Bytes;
use futures::Stream;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const GATEWAY_AGENT: AgentSpec = AgentSpec {
    name: "gateway",
    definition: "---\n\
        name: gateway\n\
        description: Model endpoint behind the protocol gateway\n\
        mainAgent: true\n\
        subagent: false\n\
        tools: []\n\
        ---\n\
        You are the model behind an API endpoint. The client's own system instructions, when \
        present, are appended below and take precedence over everything else.\n",
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);
/// 客户端执行工具可能要等人确认，保留得比空闲会话久。
/// agy 1.6.4 对 MCP 工具调用有 180 秒硬超时，保活与进度通知都无法延长。到点前主动放弃会话，
/// 否则模型会带着超时错误自行往下跑；客户端的结果晚到时由 [`Bridge::open`] 用完整历史重放。
const SUSPENDED_TTL: Duration = Duration::from_secs(170);
const IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_PARKED: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct BridgeConfig {
    pub agy_path: PathBuf,
    /// agy 的独立配置目录，与用户自己的 `~/.gemini` 隔离，避免全局 MCP 与规则混入。
    pub gemini_dir: PathBuf,
    /// 会话工作目录的父目录；目录里只有代理定义，不含任何用户文件。
    pub work_dir: PathBuf,
    /// agy 访问外网使用的代理；`None` 表示直连，不沿用网关进程自身的代理环境变量。
    pub proxy: Option<String>,
}

impl BridgeConfig {
    /// 本机回环必须直连，否则 agy 访问网关提供的 MCP 工具时会绕到代理上。
    fn proxy_env(&self) -> Vec<(String, String)> {
        let proxy = self.proxy.clone().unwrap_or_default();
        let mut bypass: Vec<String> = ["NO_PROXY", "no_proxy"]
            .iter()
            .find_map(|key| std::env::var(key).ok())
            .map(|value| value.split(',').map(|v| v.trim().to_string()).collect())
            .unwrap_or_default();
        bypass.retain(|host| !host.is_empty());
        for host in ["127.0.0.1", "localhost", "::1"] {
            if !bypass.iter().any(|h| h == host) {
                bypass.push(host.to_string());
            }
        }
        let bypass = bypass.join(",");
        ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]
            .into_iter()
            .map(|key| (key, &proxy))
            .chain([("NO_PROXY", &bypass)])
            .flat_map(|(key, value)| {
                [
                    (key.to_string(), value.clone()),
                    (key.to_ascii_lowercase(), value.clone()),
                ]
            })
            .collect()
    }

    /// 用户需要在终端里执行的登录命令；登录态保存在 `gemini_dir`，路径必须与运行时一致。
    pub fn login_command(&self) -> String {
        let agy = self.agy_path.display().to_string();
        let agy = if agy.contains(' ') {
            format!("\"{agy}\"")
        } else {
            agy
        };
        format!(
            "{agy} acp --login --gemini-dir \"{}\"",
            self.gemini_dir.display()
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BridgeStatus {
    pub running: bool,
    pub logged_in: bool,
    pub agy_version: Option<String>,
    pub models: Vec<String>,
    pub error: Option<String>,
}

/// 一次请求的输出，每个元素是一条完整的 Gemini 响应块。丢弃它会取消仍在进行的生成。
pub struct ChunkStream {
    first: Option<Value>,
    rest: mpsc::UnboundedReceiver<Result<Value, BridgeError>>,
}

impl ChunkStream {
    pub async fn next(&mut self) -> Option<Result<Value, BridgeError>> {
        match self.first.take() {
            Some(first) => Some(Ok(first)),
            None => self.rest.recv().await,
        }
    }

    /// 编码为 `alt=sse` 字节流。中途出错时以 Google 风格的 error 事件收尾。
    pub fn into_sse(mut self) -> impl Stream<Item = Result<Bytes, Infallible>> + Send {
        async_stream::stream! {
            while let Some(chunk) = self.next().await {
                let event = chunk.unwrap_or_else(|e| e.to_google_error());
                yield Ok(Bytes::from(format!("data: {event}\n\n")));
            }
        }
    }
}

pub struct Bridge {
    config: BridgeConfig,
    mcp: Arc<McpServer>,
    agent: tokio::sync::Mutex<Option<Arc<Agent>>>,
    parked: Mutex<Parked>,
}

#[derive(Default)]
struct Parked {
    suspended: Shelf<String>,
    idle: Shelf<Fingerprint>,
}

/// 带过期时间和容量上限的会话存放处。取出或淘汰时交还所有权，由调用方在锁外析构。
struct Shelf<K> {
    entries: HashMap<K, (Instant, Session)>,
}

impl<K> Default for Shelf<K> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> Shelf<K> {
    #[must_use]
    fn insert(&mut self, key: K, session: Session, ttl: Duration) -> Vec<Session> {
        let mut evicted = self.take_expired(ttl);
        if self.entries.len() >= MAX_PARKED {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (since, _))| *since)
                .map(|(k, _)| k.clone());
            evicted.extend(oldest.and_then(|k| self.entries.remove(&k)).map(|(_, s)| s));
        }
        evicted.extend(
            self.entries
                .insert(key, (Instant::now(), session))
                .map(|(_, s)| s),
        );
        evicted
    }

    fn take(&mut self, key: &K) -> Option<Session> {
        self.entries.remove(key).map(|(_, s)| s)
    }

    #[must_use]
    fn take_expired(&mut self, ttl: Duration) -> Vec<Session> {
        let expired: Vec<K> = self
            .entries
            .iter()
            .filter(|(_, (since, session))| since.elapsed() > ttl || session.agent.rpc.is_closed())
            .map(|(k, _)| k.clone())
            .collect();
        expired.iter().filter_map(|k| self.take(k)).collect()
    }
}

/// 自定义代理定义，决定模型能用哪些 agy 内置工具。
pub(crate) struct AgentSpec {
    pub name: &'static str,
    pub definition: &'static str,
}

/// 一个存活的 agy 进程。
pub(crate) struct Agent {
    pub rpc: RpcClient,
    routes: Arc<Mutex<Routes>>,
    catalog: Vec<ModelFamily>,
    version: Option<String>,
    cwd: PathBuf,
}

#[derive(Default)]
struct Routes {
    sessions: HashMap<String, mpsc::UnboundedSender<Event>>,
    prompts: HashMap<u64, String>,
    /// 请求 id 在发送后才知道，响应可能先于登记到达，暂存在这里。
    early: HashMap<u64, Result<Value, BridgeError>>,
}

#[derive(Debug)]
pub(crate) enum Event {
    Update(Value),
    Permission { id: Value, params: Value },
    PromptDone(Result<Value, BridgeError>),
    Closed(String),
}

struct Session {
    id: String,
    agent: Arc<Agent>,
    mcp: Arc<McpServer>,
    endpoint: Option<McpEndpoint>,
    events: mpsc::UnboundedReceiver<Event>,
    calls: mpsc::UnboundedReceiver<ToolCall>,
    system: String,
    tools: Fingerprint,
    /// 已经被该会话“看过”的完整历史，用于计算续用指纹。
    turns: Vec<Turn>,
    choice: Option<tr::ModelChoice>,
    /// 本轮 prompt 的累计用量，以及已经报告给客户端的部分。
    usage: Usage,
    reported: Usage,
    prompting: bool,
    pending: Option<(String, oneshot::Sender<crate::mcp::ToolResult>)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.agent.unsubscribe(&self.id);
        if let Some(endpoint) = &self.endpoint {
            self.mcp.unregister(&endpoint.server_name);
        }
        let (rpc, id, prompting) = (self.agent.rpc.clone(), self.id.clone(), self.prompting);
        if rpc.is_closed() {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if prompting {
                    let _ = rpc.notify("session/cancel", json!({"sessionId": id})).await;
                }
                let _ = rpc
                    .call("session/close", json!({"sessionId": id}), CONTROL_TIMEOUT)
                    .await;
            });
        }
    }
}

impl Bridge {
    /// 启动本地 MCP 服务并准备目录。agy 进程在首次使用或调用 [`Bridge::status`] 时才启动。
    pub async fn start(config: BridgeConfig) -> Result<Arc<Self>, BridgeError> {
        let bridge = Arc::new(Self {
            config,
            mcp: McpServer::start().await?,
            agent: tokio::sync::Mutex::new(None),
            parked: Mutex::new(Parked::default()),
        });
        tokio::spawn(sweep(Arc::downgrade(&bridge)));
        Ok(bridge)
    }

    pub fn config(&self) -> &BridgeConfig {
        &self.config
    }

    /// 必要时启动 agy，返回登录状态与可用模型。
    pub async fn status(&self) -> BridgeStatus {
        match self.agent().await {
            Ok(agent) => BridgeStatus {
                running: true,
                logged_in: true,
                agy_version: agent.version.clone(),
                models: tr::catalog_ids(&agent.catalog),
                error: None,
            },
            Err(e) => BridgeStatus {
                logged_in: false,
                running: e.status == 401,
                error: Some(e.message),
                ..BridgeStatus::default()
            },
        }
    }

    /// 把请求的模型名解析为 agy 的“模型族-档位”；不存在时返回 404。
    pub async fn resolve_model(&self, requested: &str) -> Result<String, BridgeError> {
        let agent = self.agent().await?;
        let choice = tr::choose_model(&agent.catalog, requested, None)?;
        Ok(match choice.level {
            Some(level) => format!("{}-{level}", choice.family),
            None => choice.family,
        })
    }

    pub async fn shutdown(&self) {
        let parked = std::mem::take(&mut *self.parked.lock().unwrap());
        drop(parked);
        if let Some(agent) = self.agent.lock().await.take() {
            agent.rpc.shutdown().await;
        }
        self.mcp.shutdown().await;
    }

    /// 流式生成。返回时首个事件已到达，因此启动、鉴权、配额类错误都能体现为 `Err`。
    pub async fn generate(self: &Arc<Self>, body: &Value) -> Result<ChunkStream, BridgeError> {
        let request = tr::parse_request(body)?;
        let agent = self.agent().await?;
        let choice = tr::choose_model(&agent.catalog, &request.model, request.effort.as_deref())?;
        let tools = tr::tools_fingerprint(&request.tools);

        let mut session = match self.resume(&request, &tools) {
            Some(session) => session,
            None => self.open(&agent, &request, tools, &choice).await?,
        };
        session.apply_model(&choice).await?;
        session.deliver(&request.turns).await?;

        let meta = ChunkMeta {
            response_id: uuid::Uuid::new_v4().simple().to_string(),
            model: request.model,
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(drive(Arc::downgrade(self), session, meta, tx));

        match rx.recv().await {
            Some(Ok(first)) => Ok(ChunkStream {
                first: Some(first),
                rest: rx,
            }),
            Some(Err(e)) => Err(e),
            None => Err(BridgeError::upstream("agy ended the turn without output")),
        }
    }

    /// 非流式生成。
    pub async fn generate_once(self: &Arc<Self>, body: &Value) -> Result<Value, BridgeError> {
        let mut stream = self.generate(body).await?;
        let mut chunks = Vec::new();
        while let Some(chunk) = stream.next().await {
            chunks.push(chunk?);
        }
        Ok(tr::merge_chunks(&chunks))
    }

    fn resume(&self, request: &tr::ParsedRequest, tools: &Fingerprint) -> Option<Session> {
        let (last, history) = request.turns.split_last()?;
        let mut stale = Vec::new();
        let found = {
            let mut parked = self.parked.lock().unwrap();
            let answered = last.items.iter().find_map(|item| match item {
                Item::Response { id, .. } => parked.suspended.take(id),
                _ => None,
            });
            // 客户端跳过了某个挂起的调用直接往下聊，那个会话不会再被用到。
            for item in history.iter().flat_map(|t| &t.items) {
                if let Item::Call { id, .. } = item {
                    stale.extend(parked.suspended.take(id));
                }
            }
            match answered {
                Some(session) => Some(session),
                None => parked
                    .idle
                    .take(&tr::history_fingerprint(&request.system, tools, history)),
            }
        };
        drop(stale);
        // 工具清单在一轮中途变化时，旧会话的提示词里没有新工具，只能重放；
        // agy 已不再等待结果的会话同样如此。
        found.filter(|s| {
            s.tools == *tools
                && !s.agent.rpc.is_closed()
                && s.pending
                    .as_ref()
                    .is_none_or(|(_, reply)| !reply.is_closed())
        })
    }

    async fn open(
        &self,
        agent: &Arc<Agent>,
        request: &tr::ParsedRequest,
        tools: Fingerprint,
        choice: &tr::ModelChoice,
    ) -> Result<Session, BridgeError> {
        let (endpoint, calls) = if request.tools.is_empty() {
            (None, mpsc::unbounded_channel().1)
        } else {
            let (endpoint, calls) = self.mcp.register(request.tools.clone());
            (Some(endpoint), calls)
        };
        let server_name = endpoint.as_ref().map_or("", |e| e.server_name.as_str());
        let system = tr::system_append(&request.system, &request.tools, server_name);
        let created = agent
            .new_session(endpoint.as_ref(), (!system.is_empty()).then_some(system))
            .await;
        let id = match created {
            Ok(created) => created.0,
            Err(e) => {
                if let Some(endpoint) = &endpoint {
                    self.mcp.unregister(&endpoint.server_name);
                }
                return Err(e);
            }
        };
        let events = agent.subscribe(&id);
        tracing::debug!(session = %id, model = %choice.family, turns = request.turns.len(), "opened ACP session");
        Ok(Session {
            id,
            agent: agent.clone(),
            mcp: self.mcp.clone(),
            endpoint,
            events,
            calls,
            system: request.system.clone(),
            tools,
            turns: Vec::new(),
            choice: None,
            usage: Usage::default(),
            reported: Usage::default(),
            prompting: false,
            pending: None,
        })
    }

    async fn agent(&self) -> Result<Arc<Agent>, BridgeError> {
        let mut slot = self.agent.lock().await;
        if let Some(agent) = slot.as_ref().filter(|a| !a.rpc.is_closed()) {
            return Ok(agent.clone());
        }
        *slot = None;
        let agent = Agent::launch(&self.config, &GATEWAY_AGENT).await?;
        *slot = Some(agent.clone());
        Ok(agent)
    }

    fn park_suspended(self: &Arc<Self>, call_id: String, session: Session) {
        let evicted =
            self.parked
                .lock()
                .unwrap()
                .suspended
                .insert(call_id.clone(), session, SUSPENDED_TTL);
        drop(evicted);
        let bridge = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(SUSPENDED_TTL).await;
            let Some(bridge) = bridge.upgrade() else {
                return;
            };
            let expired = bridge.parked.lock().unwrap().suspended.take(&call_id);
            if expired.is_some() {
                tracing::info!(call = %call_id, "tool result is taking too long; the session will be replayed");
            }
        });
    }

    fn park_idle(&self, session: Session) {
        let key = tr::history_fingerprint(&session.system, &session.tools, &session.turns);
        let evicted = self
            .parked
            .lock()
            .unwrap()
            .idle
            .insert(key, session, IDLE_TTL);
        drop(evicted);
    }
}

/// 定期清理过期会话；只持弱引用，不阻止 Bridge 释放。
async fn sweep(bridge: Weak<Bridge>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let Some(bridge) = bridge.upgrade() else {
            return;
        };
        let expired = {
            let mut parked = bridge.parked.lock().unwrap();
            let mut expired = parked.suspended.take_expired(SUSPENDED_TTL);
            expired.extend(parked.idle.take_expired(IDLE_TTL));
            expired
        };
        drop(expired);
    }
}

impl Agent {
    /// 写入代理定义、启动 agy、确认已登录并取得模型目录。
    pub async fn launch(config: &BridgeConfig, spec: &AgentSpec) -> Result<Arc<Self>, BridgeError> {
        let cwd = absolute(&config.work_dir);
        let gemini_dir = absolute(&config.gemini_dir);
        let agents = cwd.join(".agents").join("agents");
        let prepare = async {
            tokio::fs::create_dir_all(&gemini_dir).await?;
            tokio::fs::create_dir_all(&agents).await?;
            tokio::fs::write(agents.join(format!("{}.md", spec.name)), spec.definition).await
        };
        prepare.await.map_err(|e: std::io::Error| {
            BridgeError::unavailable(format!("cannot prepare the ACP working directory: {e}"))
        })?;
        let (rpc, incoming) = RpcClient::spawn(RpcOptions {
            program: config.agy_path.clone(),
            args: vec![
                "acp".into(),
                "--agent".into(),
                spec.name.into(),
                "--gemini-dir".into(),
                gemini_dir.to_string_lossy().into_owned(),
            ],
            cwd: cwd.clone(),
            // 上下文由客户端管理；用户为自己的 agy 设置的压缩阈值会让网关会话提前丢失历史。
            // 上游限流时 agy 默认会静默退避重试数分钟，期间客户端收不到任何信息；直接把错误交给客户端处理。
            env: [
                ("AGY_CLI_AUTO_COMPACT_OVERRIDE".into(), "95%".into()),
                ("AGY_CLI_MODEL_API_MAX_RETRIES".into(), "0".into()),
            ]
            .into_iter()
            .chain(config.proxy_env())
            .collect(),
        })
        .await?;
        let routes = Arc::new(Mutex::new(Routes::default()));
        tokio::spawn(dispatch(incoming, routes.clone()));

        let init = rpc
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": {"readTextFile": false, "writeTextFile": false},
                        "terminal": false
                    },
                    "clientInfo": {"name": "acp-bridge", "version": env!("CARGO_PKG_VERSION")}
                }),
                STARTUP_TIMEOUT,
            )
            .await?;
        let mut agent = Self {
            rpc,
            routes,
            catalog: Vec::new(),
            version: init
                .pointer("/agentInfo/version")
                .and_then(Value::as_str)
                .map(str::to_string),
            cwd,
        };
        // 模型目录只随 session/new 返回，同时借此确认已登录。
        let (id, created) = match agent.new_session(None, None).await {
            Ok(created) => created,
            Err(e) => {
                agent.rpc.shutdown().await;
                return Err(if e.status == 401 {
                    BridgeError::new(
                        401,
                        format!("agy is not logged in; run: {}", config.login_command()),
                    )
                } else {
                    e
                });
            }
        };
        agent.catalog = tr::parse_catalog(&created);
        let _ = agent
            .rpc
            .call("session/close", json!({"sessionId": id}), CONTROL_TIMEOUT)
            .await;
        if agent.catalog.is_empty() {
            agent.rpc.shutdown().await;
            return Err(BridgeError::upstream("agy reported no available models"));
        }
        Ok(Arc::new(agent))
    }

    /// 新建会话并返回其 id 与 `session/new` 的原始结果。调用方负责最终 `session/close`。
    pub async fn new_session(
        &self,
        endpoint: Option<&McpEndpoint>,
        system: Option<String>,
    ) -> Result<(String, Value), BridgeError> {
        let servers: Vec<Value> = endpoint
            .iter()
            .map(|e| {
                json!({
                    "type": "http",
                    "name": e.server_name,
                    "url": e.url,
                    "headers": [{"name": e.header_name, "value": e.header_value}],
                })
            })
            .collect();
        let mut params = json!({"cwd": self.cwd, "mcpServers": servers});
        if let Some(system) = system {
            params["_meta"] = json!({"antigravity": {"systemPrompt": {"append": system}}});
        }
        let created = self
            .rpc
            .call("session/new", params, STARTUP_TIMEOUT)
            .await?;
        let id = created
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::upstream("session/new returned no sessionId"))?
            .to_string();
        Ok((id, created))
    }

    /// 订阅某个会话的事件；必须在发送 prompt 之前调用，用完以 [`Agent::unsubscribe`] 撤销。
    pub fn subscribe(&self, session: &str) -> mpsc::UnboundedReceiver<Event> {
        let (tx, events) = mpsc::unbounded_channel();
        let mut routes = self.routes.lock().unwrap();
        // 进程可能恰好在建会话之后退出，此时 dispatch 已结束，不会再有人关闭这个通道。
        if !self.rpc.is_closed() {
            routes.sessions.insert(session.to_string(), tx);
        }
        events
    }

    pub fn unsubscribe(&self, session: &str) {
        self.routes.lock().unwrap().sessions.remove(session);
    }

    /// 发出一轮 prompt，结果以 [`Event::PromptDone`] 与其他事件按序送达。
    pub async fn prompt(&self, session: &str, prompt: Vec<Value>) -> Result<(), BridgeError> {
        let id = self
            .rpc
            .call_in_band(
                "session/prompt",
                json!({"sessionId": session, "prompt": prompt}),
            )
            .await?;
        let mut routes = self.routes.lock().unwrap();
        match routes.early.remove(&id) {
            Some(result) => {
                if let Some(tx) = routes.sessions.get(session) {
                    let _ = tx.send(Event::PromptDone(result));
                }
            }
            None => {
                routes.prompts.insert(id, session.to_string());
            }
        }
        Ok(())
    }
}

/// agy 要求绝对路径；Windows 的 `\\?\` 前缀会被它拒绝，因此不用 canonicalize。
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 把单一的 stdout 消息流分发给各会话，保持每个会话内的先后顺序。
async fn dispatch(mut incoming: mpsc::UnboundedReceiver<Incoming>, routes: Arc<Mutex<Routes>>) {
    while let Some(message) = incoming.recv().await {
        let mut routes = routes.lock().unwrap();
        match message {
            Incoming::Notification { method, mut params } if method == "session/update" => {
                let update = params["update"].take();
                if let Some(tx) = session_of(&params).and_then(|id| routes.sessions.get(id)) {
                    let _ = tx.send(Event::Update(update));
                }
            }
            Incoming::Notification { .. } => {}
            Incoming::Request { id, method, params } => {
                // 会话已被丢弃时无人应答，但 session/cancel 会让 agy 放弃该请求。
                if let Some(tx) = session_of(&params).and_then(|sid| routes.sessions.get(sid)) {
                    if method == "session/request_permission" {
                        let _ = tx.send(Event::Permission { id, params });
                    } else {
                        tracing::warn!(%method, "unexpected request from agy");
                    }
                }
            }
            Incoming::Response { id, result } => {
                let Some(sid) = routes.prompts.remove(&id) else {
                    routes.early.insert(id, result);
                    continue;
                };
                if let Some(tx) = routes.sessions.get(&sid) {
                    let _ = tx.send(Event::PromptDone(result));
                }
            }
            Incoming::Closed { reason } => {
                tracing::warn!(%reason, "agy exited");
                for tx in routes.sessions.values() {
                    let _ = tx.send(Event::Closed(reason.clone()));
                }
                routes.sessions.clear();
                routes.prompts.clear();
                routes.early.clear();
                return;
            }
        }
    }
}

fn session_of(params: &Value) -> Option<&str> {
    params.get("sessionId").and_then(Value::as_str)
}

impl Session {
    async fn apply_model(&mut self, choice: &tr::ModelChoice) -> Result<(), BridgeError> {
        // 挂起中的一轮已经在用某个模型，等这一轮结束再切换。
        if self.choice.as_ref() == Some(choice) || self.pending.is_some() {
            return Ok(());
        }
        let mut settings = vec![("model", choice.family.as_str())];
        if let Some(level) = &choice.level {
            settings.push(("thought_level", level));
        }
        for (config_id, value) in settings {
            self.agent
                .rpc
                .call(
                    "session/set_config_option",
                    json!({"sessionId": self.id, "configId": config_id, "value": value}),
                    CONTROL_TIMEOUT,
                )
                .await?;
        }
        self.choice = Some(choice.clone());
        Ok(())
    }

    /// 把请求中该会话还没看过的部分交给 agy。
    async fn deliver(&mut self, turns: &[Turn]) -> Result<(), BridgeError> {
        let last = turns.last().map(|t| t.items.as_slice()).unwrap_or(&[]);
        if let Some((call_id, reply)) = self.pending.take() {
            let result = tr::tool_result(last, &call_id)
                .ok_or_else(|| BridgeError::upstream("tool result does not match the session"))?;
            reply
                .send(result)
                .map_err(|_| BridgeError::upstream("agy stopped waiting for the tool result"))?;
        } else {
            let prompt = if self.turns.is_empty() {
                tr::replay_blocks(turns)
            } else {
                tr::prompt_blocks(last)
            };
            self.usage = Usage::default();
            self.reported = Usage::default();
            self.prompting = true;
            self.agent.prompt(&self.id, prompt).await?;
        }
        self.turns = turns.to_vec();
        Ok(())
    }
}

/// 持有会话并把一段输出推给客户端，直到本轮结束、需要客户端执行工具、出错或客户端断开。
/// 提前返回即丢弃会话，由 `Drop` 负责取消与关闭。
async fn drive(
    bridge: Weak<Bridge>,
    mut session: Session,
    meta: ChunkMeta,
    tx: mpsc::UnboundedSender<Result<Value, BridgeError>>,
) {
    let mut answer = String::new();
    loop {
        // 先处理完事件再看工具调用：文本与用量总是先于对应的调用产生。
        let event = tokio::select! {
            biased;
            _ = tx.closed() => return,
            event = session.events.recv() => match event {
                Some(event) => event,
                None => return,
            },
            Some(call) = session.calls.recv() => {
                if call.reply.is_closed() {
                    continue;
                }
                let id = format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..24]);
                let args = if call.arguments.is_object() { call.arguments } else { json!({}) };
                let part = json!({"functionCall": {"id": id, "name": call.name, "args": args}});
                session.finish_segment(answer, Some(Item::Call { id: id.clone(), name: call.name, args }));
                session.pending = Some((id.clone(), call.reply));
                let usage = session.take_usage();
                // 先存放再输出：客户端可能在收到最后一块的瞬间就带着结果回来。
                let Some(bridge) = bridge.upgrade() else { return };
                bridge.park_suspended(id, session);
                let _ = tx.send(Ok(meta.part(part)));
                let _ = tx.send(Ok(meta.finish("STOP", usage)));
                return;
            }
        };
        match event {
            Event::Update(update) => {
                let text = || update.pointer("/content/text").and_then(Value::as_str);
                match update.get("sessionUpdate").and_then(Value::as_str) {
                    Some("agent_message_chunk") => {
                        let Some(text) = text() else { continue };
                        if let Some(error) = agent_error(text) {
                            let _ = tx.send(Err(error));
                            return;
                        }
                        answer.push_str(text);
                        let _ = tx.send(Ok(meta.part(json!({"text": text}))));
                    }
                    Some("agent_thought_chunk") => {
                        if let Some(text) = text() {
                            let _ = tx.send(Ok(meta.part(json!({"text": text, "thought": true}))));
                        }
                    }
                    Some("usage_update") => {
                        session.observe_usage(update.pointer("/_meta/antigravity/turnUsage"));
                    }
                    _ => {}
                }
            }
            Event::Permission { id, params } => session.answer_permission(id, &params).await,
            Event::PromptDone(Ok(result)) => {
                session.prompting = false;
                session.observe_usage(result.get("usage"));
                let usage = session.take_usage();
                let stop = result
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn");
                let reason = tr::finish_reason(stop);
                if stop == "end_turn" && !answer.trim().is_empty() {
                    session.finish_segment(answer, None);
                    if let Some(bridge) = bridge.upgrade() {
                        bridge.park_idle(session);
                    }
                }
                let _ = tx.send(Ok(meta.finish(reason, usage)));
                return;
            }
            Event::PromptDone(Err(e)) => {
                session.prompting = false;
                let _ = tx.send(Err(e));
                return;
            }
            Event::Closed(reason) => {
                let _ = tx.send(Err(BridgeError::unavailable(format!(
                    "agy exited unexpectedly: {reason}"
                ))));
                return;
            }
        }
    }
}

impl Session {
    fn observe_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage.and_then(Usage::parse) {
            self.usage = usage;
        }
    }

    fn take_usage(&mut self) -> Usage {
        let delta = self.usage.since(&self.reported);
        self.reported = self.usage;
        delta
    }

    /// 把本段模型输出记入历史，使指纹与客户端下次发来的历史一致。
    fn finish_segment(&mut self, answer: String, call: Option<Item>) {
        let mut items = Vec::new();
        if !answer.trim().is_empty() {
            items.push(Item::Text(answer));
        }
        items.extend(call);
        self.turns.push(Turn {
            role: Role::Model,
            items,
        });
    }

    /// 只放行本会话自己的 MCP 工具；代理没有内置工具，其余请求一律拒绝。
    async fn answer_permission(&self, id: Value, params: &Value) {
        let call = &params["toolCall"];
        let ours = self.endpoint.as_ref().is_some_and(|e| {
            call["name"] == "call_mcp_tool" && call["args"]["ServerName"] == e.server_name.as_str()
        });
        if !ours {
            tracing::warn!(tool = %call["name"], "rejected a tool that does not belong to the client");
        }
        let wanted = if ours { "allow_once" } else { "reject_once" };
        let option = params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["kind"] == wanted)
            .map(|o| o["optionId"].clone());
        let outcome = match option {
            Some(option) => json!({"outcome": "selected", "optionId": option}),
            None => json!({"outcome": "cancelled"}),
        };
        let _ = self
            .agent
            .rpc
            .respond(id, Ok(json!({ "outcome": outcome })))
            .await;
    }
}

/// agy 把上游错误当作普通回复文本输出，形如 `\n⚠ INVALID_ARGUMENT (code 400): ...`。
pub(crate) fn agent_error(text: &str) -> Option<BridgeError> {
    let message = text.strip_prefix("\n⚠ ")?.trim();
    let code = message
        .split_once("(code ")
        .and_then(|(_, rest)| rest.split_once(')'))
        .and_then(|(code, _)| code.parse::<u16>().ok())
        .filter(|code| (400..600).contains(code));
    let lower = message.to_ascii_lowercase();
    let status = code.unwrap_or_else(|| {
        if ["quota", "exhausted", "rate limit"]
            .iter()
            .any(|k| lower.contains(k))
        {
            429
        } else if ["log in", "login", "sign in", "unauthenticated"]
            .iter()
            .any(|k| lower.contains(k))
        {
            401
        } else {
            502
        }
    });
    Some(BridgeError::new(status, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_proxy_never_comes_from_the_gateway_environment() {
        let config = |proxy: Option<&str>| BridgeConfig {
            agy_path: "agy".into(),
            gemini_dir: "gemini".into(),
            work_dir: "work".into(),
            proxy: proxy.map(str::to_string),
        };
        let value = |proxy: Option<&str>, key: &str| {
            let env = config(proxy).proxy_env();
            env.into_iter().find(|(name, _)| name == key).unwrap().1
        };
        for key in ["HTTP_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            assert_eq!(value(Some("http://127.0.0.1:7890"), key), "http://127.0.0.1:7890");
            // 直连必须显式置空，否则 agy 会继承网关进程自己的代理变量。
            assert_eq!(value(None, key), "");
        }
        // 本机 MCP 端点不能走代理。
        for key in ["NO_PROXY", "no_proxy"] {
            let bypass = value(Some("http://127.0.0.1:7890"), key);
            for host in ["127.0.0.1", "localhost", "::1"] {
                assert!(bypass.split(',').any(|item| item == host), "{bypass}");
            }
        }
    }

    #[test]
    fn recognises_agent_errors_only_in_their_own_format() {
        let e = agent_error("\n⚠ INVALID_ARGUMENT (code 400): bad media\n").unwrap();
        assert_eq!(e.status, 400);
        assert_eq!(
            agent_error("\n⚠ You have exhausted your quota")
                .unwrap()
                .status,
            429
        );
        assert_eq!(
            agent_error("\n⚠ failed to construct executor")
                .unwrap()
                .status,
            502
        );
        assert!(agent_error("⚠ Be careful with this command").is_none());
    }
}
