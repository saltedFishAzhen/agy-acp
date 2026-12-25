//! 测试用的假 `agy acp`：模拟 ACP stdio、权限确认、MCP HTTP 调用、流式用量与错误行为。
//!
//! 忽略命令行参数（bridge 会传 `acp --agent ... --gemini-dir ...`）。
//! 日志写到当前工作目录的 `fake_acp.jsonl`（每行一个 JSON），配置覆盖读 `fake_acp_control.json`。

use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Stdout};
use tokio::sync::{oneshot, watch, Mutex as TokioMutex};

#[derive(Clone)]
struct McpInfo {
    name: String,
    url: String,
    headers: Vec<(String, String)>,
}

struct SessionInfo {
    mcp: Vec<McpInfo>,
    model: String,
    level: Option<String>,
}

struct ToolSpec {
    name: String,
    arguments: Value,
    drop_http: bool,
}

struct App {
    out: TokioMutex<Stdout>,
    log: Mutex<std::fs::File>,
    sessions: Mutex<HashMap<String, SessionInfo>>,
    cancels: Mutex<HashMap<String, watch::Sender<u64>>>,
    pending_perms: TokioMutex<HashMap<String, oneshot::Sender<Value>>>,
    next_session: std::sync::atomic::AtomicU64,
    http: reqwest::Client,
    cwd: PathBuf,
}

fn lock_std<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl App {
    fn log(&self, value: &Value) {
        let mut bytes = serde_json::to_vec(value).expect("log serialize");
        bytes.push(b'\n');
        let mut file = lock_std(&self.log);
        let _ = file.write_all(&bytes);
    }

    async fn send_json(&self, value: &Value) {
        let mut bytes = serde_json::to_vec(value).expect("json serialize");
        bytes.push(b'\n');
        let mut out = self.out.lock().await;
        out.write_all(&bytes).await.expect("write stdout");
        out.flush().await.expect("flush stdout");
    }

    async fn reply(&self, id: &Value, result: Value) {
        self.send_json(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn reply_err(&self, id: &Value, code: i64, message: &str) {
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message}
        }))
        .await;
    }

    async fn update(&self, sid: &str, update: Value) {
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": sid, "update": update}
        }))
        .await;
    }

    async fn text_chunk(&self, sid: &str, text: &str) {
        self.update(
            sid,
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
        )
        .await;
    }

    async fn thought_chunk(&self, sid: &str, text: &str) {
        self.update(
            sid,
            json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}}),
        )
        .await;
    }

    async fn usage_update(&self, sid: &str, usage: &Value) {
        self.update(
            sid,
            json!({"sessionUpdate": "usage_update", "_meta": {"antigravity": {"turnUsage": usage}}}),
        )
        .await;
    }

    fn bump_cancel(&self, sid: &str) {
        if let Some(tx) = lock_std(&self.cancels).get(sid) {
            tx.send_modify(|v| *v += 1);
        }
    }

    fn control(&self) -> Value {
        std::fs::read_to_string(self.cwd.join("fake_acp_control.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null)
    }
}

fn usage_json(input: u64, output: u64, cached: u64, thought: u64) -> Value {
    json!({
        "inputTokens": input,
        "outputTokens": output,
        "cachedReadTokens": cached,
        "thoughtTokens": thought
    })
}

fn session_new_result(sid: &str) -> Value {
    json!({
        "sessionId": sid,
        "models": {
            "availableModels": [
                {"modelId": "gemini-4-neon-high"},
                {"modelId": "gemini-4-neon-low"},
                {"modelId": "gemini-4-neon-medium"},
                {"modelId": "gemini-4-neon-xhigh"},
                {"modelId": "claude-sonnet-5-5-low"},
                {"modelId": "claude-sonnet-5-5-medium"},
                {"modelId": "claude-sonnet-5-5-high"}
            ]
        },
        "configOptions": [
            {"id": "model", "name": "Model", "type": "select", "options": [
                {"value": "gemini-4-neon"},
                {"value": "claude-sonnet-5-5"}
            ]}
        ]
    })
}

fn parse_tool_specs(text: &str) -> Vec<ToolSpec> {
    const START: &str = "[[TOOL_CALL_B64:";
    let mut specs = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find(START) {
        rest = &rest[pos + START.len()..];
        let Some(end) = rest.find("]]") else { break };
        let b64 = &rest[..end];
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                specs.push(ToolSpec {
                    name: v
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_string(),
                    arguments: v.get("arguments").cloned().unwrap_or(Value::Null),
                    drop_http: v.get("dropHttp").and_then(Value::as_bool).unwrap_or(false),
                });
            }
        }
        rest = &rest[end + 2..];
    }
    specs
}

fn tool_call_message(sid: &str, mcp_name: &str, spec: &ToolSpec) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": format!("perm-req-{}", uuid::Uuid::new_v4().simple()),
        "method": "session/request_permission",
        "params": {
            "sessionId": sid,
            "toolCall": {
                "name": "call_mcp_tool",
                "args": {
                    "ServerName": mcp_name,
                    "ToolName": spec.name,
                    "Arguments": spec.arguments
                }
            },
            "options": [
                {"optionId": "opt-allow-once", "kind": "allow_once", "name": "Allow once"},
                {"optionId": "opt-allow", "kind": "allow", "name": "Allow"},
                {"optionId": "opt-reject-once", "kind": "reject_once", "name": "Reject once"},
                {"optionId": "opt-deny", "kind": "deny", "name": "Deny"}
            ]
        }
    })
}

async fn run_prompt(
    app: Arc<App>,
    sid: String,
    prompt_id: Value,
    prompt: Vec<Value>,
    mut cancel_rx: watch::Receiver<u64>,
) {
    let last_text = prompt
        .iter()
        .rev()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .next()
        .unwrap_or("")
        .to_string();

    // 上游错误以普通文本块下发，再由 bridge 识别为错误。
    if let Some(pos) = last_text.find("[UPSTREAM_ERR:") {
        let after = &last_text[pos + "[UPSTREAM_ERR:".len()..];
        let code: u16 = after
            .split(']')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(502);
        let label = match code {
            429 => "RESOURCE_EXHAUSTED",
            400 => "INVALID_ARGUMENT",
            _ => "INTERNAL",
        };
        app.text_chunk(
            &sid,
            &format!("\n⚠ {label} (code {code}): simulated upstream {code}\n"),
        )
        .await;
        let usage = usage_json(50, 5, 0, 0);
        app.usage_update(&sid, &usage).await;
        app.reply(
            &prompt_id,
            json!({"stopReason": "end_turn", "usage": usage}),
        )
        .await;
        return;
    }

    if last_text.contains("[HOLD]") {
        app.thought_chunk(&sid, "holding").await;
        app.text_chunk(&sid, "HOLDING_FIRST_CHUNK").await;
        tokio::select! {
            _ = cancel_rx.changed() => {
                app.reply(&prompt_id, json!({"stopReason": "cancelled", "usage": usage_json(10, 2, 0, 1)})).await;
            }
            _ = tokio::time::sleep(Duration::from_secs(30)) => {
                app.reply(&prompt_id, json!({"stopReason": "end_turn", "usage": usage_json(10, 2, 0, 1)})).await;
            }
        }
        return;
    }

    let spec_text = match last_text.rfind("</conversation_history>") {
        Some(pos) => &last_text[pos + "</conversation_history>".len()..],
        None => last_text.as_str(),
    };
    let specs = parse_tool_specs(spec_text);
    if !specs.is_empty() {
        let mcp_info = {
            let sessions = lock_std(&app.sessions);
            sessions.get(&sid).and_then(|s| s.mcp.first()).cloned()
        };
        let Some(mcp_info) = mcp_info else {
            app.text_chunk(&sid, "NO_MCP_CONFIGURED").await;
            app.reply(&prompt_id, json!({"stopReason": "end_turn"}))
                .await;
            return;
        };

        let mut totals = (100u64, 20u64, 10u64, 5u64);
        let mut outputs: Vec<String> = Vec::new();
        for (idx, spec) in specs.iter().enumerate() {
            if idx > 0 {
                totals = (totals.0 + 60, totals.1 + 15, totals.2 + 10, totals.3 + 3);
            }
            let usage = usage_json(totals.0, totals.1, totals.2, totals.3);
            app.usage_update(&sid, &usage).await;
            app.thought_chunk(&sid, &format!("calling {} step {idx}", spec.name))
                .await;

            let perm_msg = tool_call_message(&sid, &mcp_info.name, spec);
            let perm_key = perm_msg["id"].to_string();
            let (perm_tx, perm_rx) = oneshot::channel();
            app.pending_perms
                .lock()
                .await
                .insert(perm_key.clone(), perm_tx);
            app.send_json(&perm_msg).await;

            let perm_result = tokio::select! {
                _ = cancel_rx.changed() => None,
                r = perm_rx => r.ok(),
            };
            app.pending_perms.lock().await.remove(&perm_key);
            let Some(perm_result) = perm_result else {
                app.reply(
                    &prompt_id,
                    json!({"stopReason": "cancelled", "usage": usage}),
                )
                .await;
                return;
            };

            let selected = perm_result
                .pointer("/result/outcome/outcome")
                .and_then(Value::as_str)
                == Some("selected");
            let option_id = perm_result
                .pointer("/result/outcome/optionId")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !selected || option_id != "opt-allow-once" {
                app.text_chunk(&sid, "TOOL_REJECTED").await;
                app.reply(
                    &prompt_id,
                    json!({"stopReason": "end_turn", "usage": usage}),
                )
                .await;
                return;
            }

            let call_body = json!({
                "jsonrpc": "2.0",
                "id": format!("mcp-http-{}", uuid::Uuid::new_v4().simple()),
                "method": "tools/call",
                "params": {"name": spec.name, "arguments": spec.arguments}
            });
            let mut req = app.http.post(&mcp_info.url).json(&call_body);
            for (hk, hv) in &mcp_info.headers {
                req = req.header(hk.as_str(), hv.as_str());
            }
            if spec.drop_http {
                // 模拟 agy 主动断开工具 HTTP 请求：select 分支未选中时 req.send() 被 drop 即断开连接。
                tokio::select! {
                    r = req.send() => {
                        // 若提前完成也继续正常消费结果路径之外直接断开等待。
                        drop(r);
                    }
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
                app.log(&json!({
                    "dir": "sys",
                    "event": "dropped_tool_http",
                    "sessionId": sid,
                    "toolName": spec.name
                }));
                tokio::select! {
                    _ = cancel_rx.changed() => {
                        app.reply(&prompt_id, json!({"stopReason": "cancelled", "usage": usage})).await;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                }
                return;
            }
            let http_result = tokio::select! {
                _ = cancel_rx.changed() => None,
                r = tokio::time::timeout(Duration::from_secs(20), req.send()) => r.ok(),
            };
            let Some(send_res) = http_result else {
                app.reply(
                    &prompt_id,
                    json!({"stopReason": "cancelled", "usage": usage}),
                )
                .await;
                return;
            };
            let resp_json: Value = match send_res {
                Ok(resp) => resp.json().await.unwrap_or(Value::Null),
                Err(e) => json!({"error": e.to_string()}),
            };
            let result_obj = resp_json.get("result").cloned().unwrap_or(resp_json);
            let is_error = result_obj
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let tool_text = result_obj
                .get("content")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| c.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_else(|| result_obj.to_string());
            app.log(&json!({
                "dir": "mcp_result",
                "sessionId": sid,
                "toolName": spec.name,
                "text": tool_text,
                "isError": is_error
            }));
            outputs.push(tool_text);
        }

        totals = (totals.0 + 50, totals.1 + 15, totals.2 + 5, totals.3 + 4);
        let final_usage = usage_json(totals.0, totals.1, totals.2, totals.3);
        app.usage_update(&sid, &final_usage).await;
        app.text_chunk(&sid, &format!("TOOLS_DONE[{}]", outputs.join("||")))
            .await;
        app.reply(
            &prompt_id,
            json!({"stopReason": "end_turn", "usage": final_usage}),
        )
        .await;
        return;
    }

    // 默认回复：思考块 + 两段正文（验证流式合并）+ 用量。
    let (model, level) = {
        let sessions = lock_std(&app.sessions);
        sessions
            .get(&sid)
            .map(|s| (s.model.clone(), s.level.clone().unwrap_or_default()))
            .unwrap_or_default()
    };
    let usage = usage_json(100, 30, 20, 10);
    app.thought_chunk(&sid, &format!("thinking on {model} ({level})"))
        .await;
    app.usage_update(&sid, &usage).await;
    let answer = format!("ANSWER[{sid}|{model}|{level}]: {last_text}");
    let mid = answer.floor_char_boundary(answer.len() / 2);
    app.text_chunk(&sid, &answer[..mid]).await;
    app.text_chunk(&sid, &answer[mid..]).await;
    app.reply(
        &prompt_id,
        json!({"stopReason": "end_turn", "usage": usage}),
    )
    .await;
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
pub async fn main() {
    let cwd = std::env::current_dir().expect("cwd");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cwd.join("fake_acp.jsonl"))
        .expect("open log file");

    let app = Arc::new(App {
        out: TokioMutex::new(tokio::io::stdout()),
        log: Mutex::new(file),
        sessions: Mutex::new(HashMap::new()),
        cancels: Mutex::new(HashMap::new()),
        pending_perms: TokioMutex::new(HashMap::new()),
        next_session: std::sync::atomic::AtomicU64::new(1),
        http: reqwest::Client::new(),
        cwd,
    });
    app.log(&json!({"dir": "sys", "event": "started", "pid": std::process::id()}));

    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut line = Vec::new();
    loop {
        line.clear();
        match stdin.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let mut log_rec = msg.clone();
        if let Some(obj) = log_rec.as_object_mut() {
            obj.insert("dir".to_string(), json!("in"));
        }
        app.log(&log_rec);

        let Some(obj) = msg.as_object() else { continue };
        let id = obj.get("id").filter(|v| !v.is_null()).cloned();
        let method = obj.get("method").and_then(Value::as_str);

        match (method, id) {
            (Some("initialize"), Some(id)) => {
                app.reply(
                    &id,
                    json!({
                        "protocolVersion": 1,
                        "agentInfo": {"name": "fake-acp", "version": "1.6.4"},
                        "agentCapabilities": {}
                    }),
                )
                .await;
            }
            (Some("session/new"), Some(id)) => {
                let ctrl = app.control();
                if ctrl.get("fail_session_new").and_then(Value::as_bool) == Some(true) {
                    let code = ctrl
                        .get("fail_session_new_code")
                        .and_then(Value::as_i64)
                        .unwrap_or(-32000);
                    app.reply_err(&id, code, "Authentication required: login needed")
                        .await;
                    continue;
                }
                let sid = format!(
                    "sess-{}",
                    app.next_session
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                );
                let mcp: Vec<McpInfo> = obj
                    .get("params")
                    .and_then(|p| p.get("mcpServers"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        Some(McpInfo {
                            name: s.get("name")?.as_str()?.to_string(),
                            url: s.get("url")?.as_str()?.to_string(),
                            headers: s
                                .get("headers")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .filter_map(|h| {
                                    Some((
                                        h.get("name")?.as_str()?.to_string(),
                                        h.get("value")?.as_str()?.to_string(),
                                    ))
                                })
                                .collect(),
                        })
                    })
                    .collect();
                lock_std(&app.sessions).insert(
                    sid.clone(),
                    SessionInfo {
                        mcp,
                        model: "gemini-4-neon".to_string(),
                        level: Some("high".to_string()),
                    },
                );
                let (cancel_tx, _) = watch::channel(0u64);
                lock_std(&app.cancels).insert(sid.clone(), cancel_tx);
                app.reply(&id, session_new_result(&sid)).await;
            }
            (Some("session/set_config_option"), Some(id)) => {
                if let Some(params) = obj.get("params") {
                    if let Some(sid) = params.get("sessionId").and_then(Value::as_str) {
                        let mut sessions = lock_std(&app.sessions);
                        if let Some(s) = sessions.get_mut(sid) {
                            match params.get("configId").and_then(Value::as_str) {
                                Some("model") => {
                                    if let Some(v) = params.get("value").and_then(Value::as_str) {
                                        s.model = v.to_string();
                                    }
                                }
                                Some("thought_level") => {
                                    s.level = params
                                        .get("value")
                                        .and_then(Value::as_str)
                                        .map(str::to_string);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                app.reply(&id, json!({})).await;
            }
            (Some("session/close"), Some(id)) => {
                if let Some(sid) = obj
                    .get("params")
                    .and_then(|p| p.get("sessionId"))
                    .and_then(Value::as_str)
                {
                    lock_std(&app.sessions).remove(sid);
                    app.bump_cancel(sid);
                }
                app.reply(&id, json!({})).await;
            }
            (Some("session/cancel"), _) => {
                if let Some(sid) = obj
                    .get("params")
                    .and_then(|p| p.get("sessionId"))
                    .and_then(Value::as_str)
                {
                    app.bump_cancel(sid);
                }
            }
            (Some("session/prompt"), Some(id)) => {
                let params = obj.get("params").cloned().unwrap_or(Value::Null);
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let prompt = params
                    .get("prompt")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let cancel_rx = lock_std(&app.cancels)
                    .get(&sid)
                    .map(|tx| tx.subscribe())
                    .unwrap_or_else(|| watch::channel(0u64).1);
                let app2 = Arc::clone(&app);
                tokio::spawn(run_prompt(app2, sid, id, prompt, cancel_rx));
            }
            (None, Some(id)) => {
                let key = id.to_string();
                let sender = app.pending_perms.lock().await.remove(&key);
                if let Some(tx) = sender {
                    let _ = tx.send(msg.clone());
                }
            }
            _ => {}
        }
    }
}
