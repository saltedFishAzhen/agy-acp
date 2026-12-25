//! `agy acp` 子进程的 JSON-RPC 2.0（NDJSON over stdio）客户端。
//!
//! 契约（对外签名不得改动，见各项文档）：本层不解析 ACP 语义，只保证收发与顺序。

use crate::BridgeError;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

/// 子进程启动参数。
#[derive(Debug, Clone)]
pub struct RpcOptions {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// 从子进程收到的消息，严格按 stdout 的行顺序投递。
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    /// 对端发来的请求，调用方必须用 [`RpcClient::respond`] 恰好应答一次。
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// [`RpcClient::call_in_band`] 的响应，与通知走同一条通道以保证先后顺序。
    Response {
        id: u64,
        result: Result<Value, BridgeError>,
    },
    /// 子进程已退出或 stdout 已关闭；这是最后一条消息，且恰好投递一次。
    Closed {
        reason: String,
    },
}

/// 同步锁只保护内存表，任何 `.await` 之前都必须释放守卫。
type SharedMutex<T> = Mutex<T>;

fn lock_shared<T>(m: &SharedMutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct PendingState {
    closed: bool,
    next_id: u64,
    pending: HashMap<u64, oneshot::Sender<Result<Value, BridgeError>>>,
    in_band: HashSet<u64>,
    timed_out: HashSet<u64>,
}

impl PendingState {
    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }
}

enum WriteCmd {
    Line(Vec<u8>),
    CloseStdin,
}

struct Inner {
    state: Arc<SharedMutex<PendingState>>,
    write_tx: mpsc::UnboundedSender<WriteCmd>,
    child: Arc<SharedMutex<Child>>,
    shutdown_lock: tokio::sync::Mutex<()>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // 只发同步 kill 信号，不在 Drop 里 await；收尾与 Closed 由持有弱资源的读任务完成。
        kill_child(&self.child);
    }
}

/// 可廉价克隆的句柄；最后一个句柄被丢弃时必须杀掉子进程。
#[derive(Clone)]
pub struct RpcClient {
    inner: Arc<Inner>,
}

impl RpcClient {
    /// 启动子进程并开始读写。程序不存在或启动失败返回 `BridgeError::unavailable`。
    pub async fn spawn(
        options: RpcOptions,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Incoming>), BridgeError> {
        let mut cmd = Command::new(&options.program);
        cmd.args(&options.args)
            .current_dir(&options.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &options.env {
            cmd.env(key, value);
        }
        #[cfg(windows)]
        {
            // 避免 Windows 下为控制台子进程弹出黑窗口。
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| {
            BridgeError::unavailable(format!(
                "启动子进程 {} 失败: {e}",
                options.program.display()
            ))
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| BridgeError::unavailable("无法获取子进程 stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BridgeError::unavailable("无法获取子进程 stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| BridgeError::unavailable("无法获取子进程 stderr"))?;

        let state = Arc::new(SharedMutex::new(PendingState {
            closed: false,
            next_id: 1,
            pending: HashMap::new(),
            in_band: HashSet::new(),
            timed_out: HashSet::new(),
        }));
        let child = Arc::new(SharedMutex::new(child));
        let stderr_tail = Arc::new(SharedMutex::new(Vec::with_capacity(2048)));

        let (write_tx, write_rx) = mpsc::unbounded_channel::<WriteCmd>();
        let (incoming_tx, incoming_rx) = mpsc::unbounded_channel::<Incoming>();

        // 单一写任务串行整行写 stdin，天然避免并发调用交错且无需跨 await 持锁。
        tokio::spawn(run_stdin_writer(stdin, write_rx, Arc::clone(&child)));
        tokio::spawn(run_stderr_reader(stderr, Arc::clone(&stderr_tail)));
        // 读写任务只持有 Arc 化的内部零件，不持有 Arc<Inner>，否则句柄全部丢弃后子进程永不释放。
        tokio::spawn(run_stdout_reader(
            stdout,
            incoming_tx,
            Arc::clone(&state),
            Arc::clone(&child),
            Arc::clone(&stderr_tail),
        ));

        Ok((
            Self {
                inner: Arc::new(Inner {
                    state,
                    write_tx,
                    child,
                    shutdown_lock: tokio::sync::Mutex::new(()),
                }),
            },
            incoming_rx,
        ))
    }

    /// 发请求并等待响应。超时返回 504；进程退出返回 503；对端 error 见模块测试约定。
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BridgeError> {
        let (id, rx) = {
            let mut st = lock_shared(&self.inner.state);
            if st.closed {
                return Err(closed_error());
            }
            let id = st.alloc_id();
            let (tx, rx) = oneshot::channel();
            st.pending.insert(id, tx);
            (id, rx)
        };

        let line = serialize_line(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;

        if self.inner.write_tx.send(WriteCmd::Line(line)).is_err() {
            lock_shared(&self.inner.state).pending.remove(&id);
            kill_child(&self.inner.child);
            return Err(closed_error());
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_dropped)) => Err(closed_error()),
            Err(_elapsed) => {
                let mut st = lock_shared(&self.inner.state);
                if st.pending.remove(&id).is_some() {
                    // 记录超时 id 只为迟到响应静默丢弃，不影响后续正常请求。
                    st.timed_out.insert(id);
                }
                Err(BridgeError::timeout(format!(
                    "请求 {method} 超时（{} ms）",
                    timeout.as_millis()
                )))
            }
        }
    }

    /// 发请求但不等待；返回请求 id，响应稍后以 [`Incoming::Response`] 投递（无超时）。
    pub async fn call_in_band(&self, method: &str, params: Value) -> Result<u64, BridgeError> {
        let id = {
            let mut st = lock_shared(&self.inner.state);
            if st.closed {
                return Err(closed_error());
            }
            let id = st.alloc_id();
            st.in_band.insert(id);
            id
        };

        let line = serialize_line(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;

        if self.inner.write_tx.send(WriteCmd::Line(line)).is_err() {
            lock_shared(&self.inner.state).in_band.remove(&id);
            kill_child(&self.inner.child);
            return Err(closed_error());
        }
        Ok(id)
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), BridgeError> {
        self.send_only(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .await
    }

    /// 应答对端请求。`Err((code, message))` 会编码成 JSON-RPC error。
    pub async fn respond(
        &self,
        id: Value,
        result: Result<Value, (i64, String)>,
    ) -> Result<(), BridgeError> {
        let body = match result {
            Ok(value) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": value,
            }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message },
            }),
        };
        self.send_only(&body).await
    }

    pub fn is_closed(&self) -> bool {
        lock_shared(&self.inner.state).closed
    }

    /// 关闭 stdin，最多等 2 秒让其自行退出，之后强制结束；返回时进程必须已不存在。幂等。
    pub async fn shutdown(&self) {
        let _guard = self.inner.shutdown_lock.lock().await;
        let _ = self.inner.write_tx.send(WriteCmd::CloseStdin);

        if wait_exit(&self.inner.child, Duration::from_secs(2))
            .await
            .is_none()
        {
            kill_child(&self.inner.child);
            wait_exit(&self.inner.child, Duration::from_secs(5)).await;
        }

        // 收尾（投递 Err 与 Closed）统一交给 stdout 读任务在 EOF 后执行以保证顺序，这里只等标志位。
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.is_closed() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn send_only(&self, value: &Value) -> Result<(), BridgeError> {
        if self.is_closed() {
            return Err(closed_error());
        }
        let line = serialize_line(value)?;
        self.inner
            .write_tx
            .send(WriteCmd::Line(line))
            .map_err(|_| BridgeError::unavailable("子进程 stdin 已关闭"))?;
        Ok(())
    }
}

fn closed_error() -> BridgeError {
    BridgeError::unavailable("子进程已退出或连接已关闭")
}

fn serialize_line(value: &Value) -> Result<Vec<u8>, BridgeError> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|e| BridgeError::upstream(format!("序列化请求失败: {e}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn kill_child(child: &Arc<SharedMutex<Child>>) {
    let mut guard = lock_shared(child);
    let _ = guard.start_kill();
}

/// 轮询 try_wait 避免跨 await 持有 Child 的可变借用锁；守卫在循环块结束时即释放。
async fn wait_exit(child: &Arc<SharedMutex<Child>>, timeout: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        let status = {
            let mut guard = lock_shared(child);
            guard.try_wait()
        };
        match status {
            Ok(Some(st)) => return Some(st),
            Ok(None) => {}
            Err(e) => {
                tracing::debug!("try_wait 失败: {e}");
                return None;
            }
        }
        if start.elapsed() >= timeout {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn run_stdin_writer(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<WriteCmd>,
    child: Arc<SharedMutex<Child>>,
) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            WriteCmd::Line(bytes) => {
                if let Err(e) = stdin.write_all(&bytes).await {
                    tracing::warn!("写入子进程 stdin 失败: {e}");
                    kill_child(&child);
                    break;
                }
                if let Err(e) = stdin.flush().await {
                    tracing::warn!("刷新子进程 stdin 失败: {e}");
                    kill_child(&child);
                    break;
                }
            }
            WriteCmd::CloseStdin => break,
        }
    }
    // 函数退出 drop stdin，关闭管道写端。
    drop(stdin);
}

async fn run_stderr_reader(
    mut stderr: tokio::process::ChildStderr,
    tail: Arc<SharedMutex<Vec<u8>>>,
) {
    let mut buf = [0u8; 4096];
    loop {
        match stderr.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let chunk = &buf[..n];
                tracing::debug!("agy stderr: {}", String::from_utf8_lossy(chunk).trim_end());
                let mut guard = lock_shared(&tail);
                guard.extend_from_slice(chunk);
                if guard.len() > 2048 {
                    let excess = guard.len() - 2048;
                    guard.drain(..excess);
                }
            }
        }
    }
}

async fn run_stdout_reader(
    stdout: ChildStdout,
    incoming_tx: mpsc::UnboundedSender<Incoming>,
    state: Arc<SharedMutex<PendingState>>,
    child: Arc<SharedMutex<Child>>,
    stderr_tail: Arc<SharedMutex<Vec<u8>>>,
) {
    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let mut line: Vec<u8> = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) => break,
            Ok(_) => handle_line(&line, &state, &incoming_tx),
            Err(e) => {
                tracing::warn!("读取子进程 stdout 失败: {e}");
                break;
            }
        }
    }

    // stdout 关闭后给子进程极短退出窗口以拿到真实退出码（正常崩溃场景首次 try_wait 即返回）。
    let status = wait_exit(&child, Duration::from_secs(2)).await;
    let tail = String::from_utf8_lossy(&lock_shared(&stderr_tail)).into_owned();
    let code_str = status
        .as_ref()
        .and_then(|s| s.code())
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let reason = format!("子进程退出 (exit code: {code_str})，stderr 最后输出:\n{tail}");
    finish_close(&state, &incoming_tx, reason);
    // incoming_tx 只由本任务持有，drop 后通道关闭，保证 Closed 是最后一条消息。
}

fn handle_line(
    line: &[u8],
    state: &Arc<SharedMutex<PendingState>>,
    incoming_tx: &mpsc::UnboundedSender<Incoming>,
) {
    let value: Value = match serde_json::from_slice(line) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("跳过非法 JSON 行: {e}");
            return;
        }
    };
    let Some(obj) = value.as_object() else {
        tracing::warn!("跳过非 JSON 对象的行");
        return;
    };

    let id = obj.get("id").filter(|v| !v.is_null());
    let method = obj.get("method").and_then(Value::as_str);
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    match (id, method) {
        (None, Some(method)) => {
            let _ = incoming_tx.send(Incoming::Notification {
                method: method.to_string(),
                params,
            });
        }
        (Some(id), Some(method)) => {
            let _ = incoming_tx.send(Incoming::Request {
                id: id.clone(),
                method: method.to_string(),
                params,
            });
        }
        (Some(id), None) => route_response(id, obj, state, incoming_tx),
        (None, None) => {
            tracing::warn!("跳过既无 id 又无 method 的消息");
        }
    }
}

fn route_response(
    id: &Value,
    obj: &serde_json::Map<String, Value>,
    state: &Arc<SharedMutex<PendingState>>,
    incoming_tx: &mpsc::UnboundedSender<Incoming>,
) {
    let Some(id_u64) = id.as_u64() else {
        tracing::warn!("响应 id 非本端分配的整数，跳过: {id}");
        return;
    };

    let result = match obj.get("error").filter(|v| !v.is_null()) {
        Some(err) => Err(map_rpc_error(err)),
        None => Ok(obj.get("result").cloned().unwrap_or(Value::Null)),
    };

    enum Destination {
        Oneshot(oneshot::Sender<Result<Value, BridgeError>>),
        InBand,
        TimedOut,
        Unknown,
    }

    let dest = {
        let mut st = lock_shared(state);
        if let Some(tx) = st.pending.remove(&id_u64) {
            Destination::Oneshot(tx)
        } else if st.in_band.remove(&id_u64) {
            Destination::InBand
        } else if st.timed_out.remove(&id_u64) {
            Destination::TimedOut
        } else {
            Destination::Unknown
        }
    };

    match dest {
        Destination::Oneshot(tx) => {
            let _ = tx.send(result);
        }
        Destination::InBand => {
            let _ = incoming_tx.send(Incoming::Response { id: id_u64, result });
        }
        Destination::TimedOut => {
            // 超时后迟到的响应静默丢弃。
        }
        Destination::Unknown => {
            tracing::warn!("忽略未知 id 的响应: {id_u64}");
        }
    }
}

fn map_rpc_error(err: &Value) -> BridgeError {
    let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
    let status: u16 = match code {
        -32000 => 401,
        -32602 => 400,
        -32601 => 501,
        _ => 502,
    };
    let base_msg = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("上游返回错误");
    let detail = extract_data_text(err.get("data"));
    let message = match detail {
        Some(text) if !text.is_empty() => format!("{base_msg}: {text}"),
        _ => base_msg.to_string(),
    };
    BridgeError::new(status, message)
}

fn extract_data_text(data: Option<&Value>) -> Option<String> {
    match data {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Object(map)) => {
            if let Some(msg) = map.get("message").and_then(Value::as_str) {
                Some(msg.to_string())
            } else {
                serde_json::to_string(&Value::Object(map.clone())).ok()
            }
        }
        Some(other) => Some(other.to_string()),
    }
}

fn finish_close(
    state: &Arc<SharedMutex<PendingState>>,
    incoming_tx: &mpsc::UnboundedSender<Incoming>,
    reason: String,
) {
    let (waiters, mut in_band_ids) = {
        let mut st = lock_shared(state);
        if st.closed {
            return;
        }
        st.closed = true;
        let waiters: Vec<_> = st.pending.drain().map(|(_, tx)| tx).collect();
        let ids: Vec<u64> = st.in_band.drain().collect();
        (waiters, ids)
    };
    in_band_ids.sort_unstable();

    for tx in waiters {
        let _ = tx.send(Err(BridgeError::unavailable(reason.clone())));
    }
    for id in in_band_ids {
        let _ = incoming_tx.send(Incoming::Response {
            id,
            result: Err(BridgeError::unavailable(reason.clone())),
        });
    }
    let _ = incoming_tx.send(Incoming::Closed { reason });
}
