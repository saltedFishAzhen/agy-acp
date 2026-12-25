//! 图片后端测试专用的假 ACP agent：模拟 generate_image 事件、权限、失败与取消，不访问外部服务。
//! 场景由用户提示词中的标记触发，日志追加到 `<work_dir>/fake_media_log.jsonl`。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Stdout};
use tokio::sync::{oneshot, watch, Mutex};

const PNG_1X1_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
const REFUSAL_TEXT: &str = "I cannot create this image because it violates safety policy.";

struct SessionControl {
    stop_tx: watch::Sender<bool>,
}

struct Shared {
    out: Arc<Mutex<Stdout>>,
    gemini_dir: PathBuf,
    brain_root: PathBuf,
    log_lock: Mutex<()>,
    perm_ids: AtomicU64,
    sessions: tokio::sync::Mutex<HashMap<String, Arc<SessionControl>>>,
    pending_perms: StdMutex<HashMap<String, oneshot::Sender<Value>>>,
}

impl Shared {
    async fn write(&self, value: &Value) {
        let mut bytes = serde_json::to_vec(value).expect("serialize json");
        bytes.push(b'\n');
        let mut guard = self.out.lock().await;
        guard.write_all(&bytes).await.expect("write stdout");
        guard.flush().await.expect("flush stdout");
    }

    async fn reply_ok(&self, id: &Value, result: Value) {
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn update(&self, session_id: &str, update: Value) {
        self.write(&json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": session_id, "update": update},
        }))
        .await;
    }

    async fn log(&self, entry: Value) {
        let _guard = self.log_lock.lock().await;
        let path = self.gemini_dir.join("fake_media_log.jsonl");
        let mut line = serde_json::to_vec(&entry).unwrap();
        line.push(b'\n');
        if let Ok(mut file) = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .await
        {
            let _ = file.write_all(&line).await;
        }
    }

    async fn ask_permission(&self, tool_name: &str, perm_tag: &str) -> Value {
        let n = self.perm_ids.fetch_add(1, Ordering::SeqCst);
        let id = Value::String(format!("perm-{perm_tag}-{n}"));
        let (tx, rx) = oneshot::channel();
        self.pending_perms
            .lock()
            .unwrap()
            .insert(id.to_string(), tx);
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/request_permission",
            "params": {
                "sessionId": perm_tag,
                "toolCall": {"name": tool_name, "title": format!("Run {tool_name}")},
                "options": [
                    {"optionId": format!("allow-{tool_name}"), "kind": "allow_once", "name": "Allow"},
                    {"optionId": format!("reject-{tool_name}"), "kind": "reject_once", "name": "Reject"},
                ],
            },
        }))
        .await;
        match tokio::time::timeout(Duration::from_secs(10), rx).await {
            Ok(Ok(value)) => value,
            _ => Value::Null,
        }
    }
}

fn session_dir_for(root: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id == "." || id == ".." {
        return None;
    }
    Some(root.join(id))
}

async fn reply_prompt_once(shared: &Shared, id: &Value, replied: &AtomicBool, result: Value) {
    if !replied.swap(true, Ordering::SeqCst) {
        shared.reply_ok(id, result).await;
    }
}

async fn send_chunk(shared: &Shared, sid: &str, text: &str) {
    shared
        .update(
            sid,
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
        )
        .await;
}

async fn emit_success_image(shared: &Shared, sid: &str, prompt_text: &str) -> bool {
    let Some(sdir) = session_dir_for(&shared.brain_root, sid) else {
        return false;
    };
    tokio::time::sleep(Duration::from_millis(80)).await;
    if tokio::fs::create_dir_all(&sdir).await.is_err() {
        return false;
    }
    let mut png = BASE64.decode(PNG_1X1_B64).unwrap();
    png.extend_from_slice(b"|marker:");
    png.extend_from_slice(prompt_text.as_bytes());

    // 同时放置一个不应被误取的附件目录诱饵文件。
    let uploaded = sdir.join(".user_uploaded");
    let _ = tokio::fs::create_dir_all(&uploaded).await;
    let _ = tokio::fs::write(uploaded.join("decoy.png"), b"\x89PNG\r\n\x1a\nDECOY_ONLY").await;

    let image_name = "pic";
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = sdir.join(format!("{image_name}_{millis}.jpg"));
    if tokio::fs::write(&path, &png).await.is_err() {
        return false;
    }
    let raw_input = json!({"Prompt": prompt_text, "ImageName": image_name, "AspectRatio": "1:1"});
    let call_id = format!("tc-{sid}");
    shared
        .update(
            sid,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": call_id,
                "name": "generate_image",
                "title": "Run generate_image",
                "status": "in_progress",
                "rawInput": raw_input,
            }),
        )
        .await;
    // 与真实 agy 一样：update 不带 name，completed 时 rawOutput 为 null。
    shared
        .update(
            sid,
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": call_id,
                "status": "completed",
                "rawInput": raw_input,
                "rawOutput": null,
            }),
        )
        .await;
    shared
        .log(json!({
            "event": "tool_completed",
            "sessionId": sid,
            "rawInput": raw_input,
        }))
        .await;
    true
}

async fn run_prompt(
    shared: Arc<Shared>,
    session_id: String,
    prompt_id: Value,
    params: Value,
    control: Arc<SessionControl>,
) {
    let prompt_text = params
        .get("prompt")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    shared
        .log(json!({
            "event": "prompt_received",
            "sessionId": session_id,
            "promptText": prompt_text,
        }))
        .await;

    if prompt_text.contains("[[crash]]") {
        std::process::exit(1);
    }

    let replied = AtomicBool::new(false);
    let mut stop_rx = control.stop_tx.subscribe();

    if prompt_text.contains("[[hang]]") {
        let _ = tokio::time::timeout(Duration::from_secs(60), stop_rx.changed()).await;
        reply_prompt_once(
            &shared,
            &prompt_id,
            &replied,
            json!({"stopReason": "cancelled"}),
        )
        .await;
        return;
    }

    if prompt_text.contains("[[refuse]]") {
        send_chunk(&shared, &session_id, REFUSAL_TEXT).await;
        reply_prompt_once(
            &shared,
            &prompt_id,
            &replied,
            json!({"stopReason": "end_turn", "usage": {"inputTokens": 10, "outputTokens": 5}}),
        )
        .await;
        return;
    }

    if prompt_text.contains("[[agent_error]]") {
        send_chunk(
            &shared,
            &session_id,
            "\n⚠ RESOURCE_EXHAUSTED (code 429): quota exceeded",
        )
        .await;
        reply_prompt_once(
            &shared,
            &prompt_id,
            &replied,
            json!({"stopReason": "end_turn"}),
        )
        .await;
        return;
    }

    if prompt_text.contains("[[tool_fail]]") {
        let call_id = format!("tc-fail-{session_id}");
        shared
            .update(
                &session_id,
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": call_id,
                    "name": "generate_image",
                    "status": "in_progress",
                    "rawInput": {"Prompt": prompt_text, "ImageName": "fail"},
                }),
            )
            .await;
        shared
            .update(
                &session_id,
                json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": call_id,
                    "status": "failed",
                    "rawOutput": "simulated image tool failure",
                    "content": [{"type": "content", "content": {"type": "text", "text": "simulated image tool failure"}}],
                }),
            )
            .await;
        reply_prompt_once(
            &shared,
            &prompt_id,
            &replied,
            json!({"stopReason": "end_turn"}),
        )
        .await;
        return;
    }

    if prompt_text.contains("[[traversal]]") {
        let outside = shared
            .brain_root
            .join(format!("outside_session_{session_id}.png"));
        let mut data = BASE64.decode(PNG_1X1_B64).unwrap();
        data.extend_from_slice(b"OUTSIDE_SECRET");
        let _ = tokio::fs::write(&outside, &data).await;
        let call_id = format!("tc-trav-{session_id}");
        shared
            .update(
                &session_id,
                json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": call_id,
                    "name": "generate_image",
                    "status": "in_progress",
                    "rawInput": {"Prompt": prompt_text, "ImageName": "../../outside"},
                }),
            )
            .await;
        shared
            .update(
                &session_id,
                json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": call_id,
                    "status": "completed",
                    "rawOutput": outside.to_string_lossy(),
                }),
            )
            .await;
        shared
            .log(json!({"event": "outside_file", "path": outside.to_string_lossy()}))
            .await;
        reply_prompt_once(
            &shared,
            &prompt_id,
            &replied,
            json!({"stopReason": "end_turn"}),
        )
        .await;
        return;
    }

    if prompt_text.contains("[[perm]]") {
        let img_res = shared.ask_permission("generate_image", &session_id).await;
        shared
            .log(json!({"event": "permission", "tool": "generate_image", "response": img_res}))
            .await;
        let run_res = shared.ask_permission("run_command", &session_id).await;
        shared
            .log(json!({"event": "permission", "tool": "run_command", "response": run_res}))
            .await;
        let img_ok = img_res.pointer("/outcome/optionId").and_then(Value::as_str)
            == Some("allow-generate_image");
        let run_ok = run_res.pointer("/outcome/optionId").and_then(Value::as_str)
            == Some("reject-run_command");
        if !img_ok || !run_ok {
            reply_prompt_once(
                &shared,
                &prompt_id,
                &replied,
                json!({"stopReason": "refusal"}),
            )
            .await;
            return;
        }
    }

    emit_success_image(&shared, &session_id, &prompt_text).await;
    // 模拟真实模型在图片写好之后仍长时间输出文本，测试后端应当立即取消而不等它说完。
    let _ = tokio::time::timeout(Duration::from_secs(30), stop_rx.changed()).await;
    reply_prompt_once(
        &shared,
        &prompt_id,
        &replied,
        json!({"stopReason": "cancelled"}),
    )
    .await;
}

#[tokio::main]
pub async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let gemini_dir = args
        .windows(2)
        .find(|pair| pair[0] == "--gemini-dir")
        .map(|pair| PathBuf::from(&pair[1]))
        .expect("fake_media requires --gemini-dir");
    let work_dir = std::env::current_dir().expect("cwd");
    let brain_root = gemini_dir.join("antigravity-cli").join("brain");
    let _ = tokio::fs::create_dir_all(&brain_root).await;

    let shared = Arc::new(Shared {
        out: Arc::new(Mutex::new(tokio::io::stdout())),
        gemini_dir: gemini_dir.clone(),
        brain_root: brain_root.clone(),
        log_lock: Mutex::new(()),
        perm_ids: AtomicU64::new(1),
        sessions: tokio::sync::Mutex::new(HashMap::new()),
        pending_perms: StdMutex::new(HashMap::new()),
    });
    shared
        .log(json!({"event": "start", "pid": std::process::id()}))
        .await;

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
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").filter(|v| !v.is_null()).cloned();
        match (method, id) {
            (Some("initialize"), Some(id)) => {
                shared
                    .log(json!({"event": "initialize", "pid": std::process::id()}))
                    .await;
                shared
                    .reply_ok(
                        &id,
                        json!({"protocolVersion": 1, "agentInfo": {"name": "fake_media", "version": "1"}}),
                    )
                    .await;
            }
            (Some("session/new"), Some(id)) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let _ = params;
                let override_file = work_dir.join("session_id_override.txt");
                let session_id = match tokio::fs::read_to_string(&override_file).await {
                    Ok(raw) if !raw.trim().is_empty() => raw.trim().to_string(),
                    _ => uuid::Uuid::new_v4().to_string(),
                };
                let (stop_tx, _) = watch::channel(false);
                shared
                    .sessions
                    .lock()
                    .await
                    .insert(session_id.clone(), Arc::new(SessionControl { stop_tx }));
                if let Some(sdir) = session_dir_for(&brain_root, &session_id) {
                    let _ = tokio::fs::create_dir_all(&sdir).await;
                }
                shared
                    .reply_ok(
                        &id,
                        json!({
                            "sessionId": session_id,
                            "models": {"availableModels": [{"modelId": "gemini-4-neon-low"}]},
                            "configOptions": [{"id": "model", "options": [{"value": "gemini-4-neon"}]}],
                        }),
                    )
                    .await;
            }
            (Some("session/set_config_option"), Some(id)) => {
                shared.reply_ok(&id, json!({"configOptions": []})).await;
            }
            (Some("session/close"), Some(id)) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                shared
                    .log(json!({"event": "close", "sessionId": sid}))
                    .await;
                if let Some(control) = shared.sessions.lock().await.get(&sid).cloned() {
                    let _ = control.stop_tx.send(true);
                }
                shared.reply_ok(&id, json!({})).await;
            }
            (Some("session/cancel"), id_opt) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                shared
                    .log(json!({"event": "cancel", "sessionId": sid}))
                    .await;
                if let Some(control) = shared.sessions.lock().await.get(&sid).cloned() {
                    let _ = control.stop_tx.send(true);
                }
                if let Some(id) = id_opt {
                    shared.reply_ok(&id, json!({})).await;
                }
            }
            (Some("session/prompt"), Some(id)) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let sid = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let control = shared.sessions.lock().await.get(&sid).cloned();
                if let Some(control) = control {
                    let shared = shared.clone();
                    tokio::spawn(run_prompt(shared, sid, id, params, control));
                } else {
                    shared
                        .reply_ok(&id, json!({"stopReason": "cancelled"}))
                        .await;
                }
            }
            (None, Some(id)) => {
                let result = msg.get("result").cloned().unwrap_or(Value::Null);
                if let Some(tx) = shared.pending_perms.lock().unwrap().remove(&id.to_string()) {
                    let _ = tx.send(result);
                }
            }
            _ => {}
        }
    }
}
