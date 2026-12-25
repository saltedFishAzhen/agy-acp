//! 图片生成后端：独立的 `agy` 进程与只含 `generate_image` 的代理，每次请求独立会话。

use crate::bridge::{agent_error, Agent, AgentSpec, BridgeConfig, Event, CONTROL_TIMEOUT};
use crate::translate::{self as tr, Usage};
use crate::BridgeError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);
/// 仅测试用来缩短总超时的环境变量；构造实例时读取一次，不影响并发请求。
const TIMEOUT_ENV: &str = "ACP_BRIDGE_IMAGE_TIMEOUT_MS";

const IMAGE_AGENT: AgentSpec = AgentSpec {
    name: "media_image",
    definition: "---\n\
        name: media_image\n\
        description: Generates and edits images with generate_image\n\
        mainAgent: true\n\
        subagent: false\n\
        tools: [generate_image]\n\
        ---\n\
        You are an image generation worker. You must call generate_image exactly once for each user \
        request, and never answer with a text-only drawing or a description instead.\n\
        - Pass the user prompt text to Prompt verbatim, character for character. Never rewrite, \
        translate, summarize, or append aspect-ratio instructions to Prompt.\n\
        - Choose a short descriptive ImageName without path separators.\n\
        - Set AspectRatio to the session setting when given; otherwise omit AspectRatio so the tool \
        uses its default.\n\
        - When user attachments are present, agy lists their uploaded file paths in additional \
        metadata; pass those exact paths in ImagePaths for edits or reference images. Never invent \
        file paths.\n\
        - If you must refuse, do not call generate_image; reply briefly with the reason.\n\
        - After generate_image completes, stop without extra commentary.\n",
};

pub struct ImageBackend {
    config: BridgeConfig,
    agent: tokio::sync::Mutex<Option<Arc<Agent>>>,
    timeout: Duration,
}

impl ImageBackend {
    /// 不启动进程；首次生成时才启动 agy，进程退出后下次请求自动重启。
    pub fn new(config: BridgeConfig) -> Arc<Self> {
        let timeout = std::env::var(TIMEOUT_ENV)
            .ok()
            .and_then(|raw| raw.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_TIMEOUT);
        Arc::new(Self {
            config,
            agent: tokio::sync::Mutex::new(None),
            timeout,
        })
    }

    /// body 为 Gemini 请求体（支持 v1internal 包装），返回带 inlineData 的 Gemini 响应。
    pub async fn generate(&self, body: &Value) -> Result<Value, BridgeError> {
        let inner = body
            .get("request")
            .filter(|r| r.is_object())
            .unwrap_or(body);
        let request = tr::parse_request(body)?;
        let items = request
            .turns
            .last()
            .map(|t| t.items.as_slice())
            .unwrap_or(&[]);
        let prompt = tr::prompt_blocks(items);

        // generate_image 的参数只有 Prompt、ImageName、AspectRatio、ImagePaths（agy 1.6.4 实测），
        // 不支持 Gemini 的 imageSize 分辨率档位，因此这里有意忽略 imageSize。
        let aspect_ratio = extract_aspect_ratio(inner)?;
        let mut system = String::new();
        if let Some(ratio) = aspect_ratio {
            system.push_str(&format!(
                "Session AspectRatio setting: {ratio}. Use AspectRatio \"{ratio}\" for generate_image; do not append it to Prompt."
            ));
        }

        let deadline = tokio::time::Instant::now() + self.timeout;
        let agent = match tokio::time::timeout_at(deadline, self.agent()).await {
            Ok(result) => result?,
            Err(_) => return Err(timeout_error(self.timeout)),
        };

        let (id, created) =
            match tokio::time::timeout_at(deadline, agent.new_session(None, Some(system))).await {
                Ok(result) => result?,
                Err(_) => return Err(timeout_error(self.timeout)),
            };
        let dir = session_dir(&self.brain_root(), &id);
        let cleanup = SessionCleanup::new(agent.clone(), id.clone(), dir.clone());
        let model_label = body
            .get("model")
            .or_else(|| inner.get("model"))
            .and_then(Value::as_str)
            .unwrap_or(&request.model)
            .to_string();

        let result = match tokio::time::timeout_at(
            deadline,
            run_session(&agent, &id, &created, prompt, model_label, dir),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(timeout_error(self.timeout)),
        };
        // 超时或出错时也先尝试关闭会话与清理目录，但给收尾设上限以免拖过总超时太久。
        let _ = tokio::time::timeout(Duration::from_secs(10), cleanup.finish()).await;
        result
    }

    pub async fn shutdown(&self) {
        if let Some(agent) = self.agent.lock().await.take() {
            agent.rpc.shutdown().await;
        }
    }

    fn brain_root(&self) -> PathBuf {
        absolute(&self.config.gemini_dir)
            .join("antigravity-cli")
            .join("brain")
    }

    async fn agent(&self) -> Result<Arc<Agent>, BridgeError> {
        let mut slot = self.agent.lock().await;
        if let Some(agent) = slot.as_ref().filter(|a| !a.rpc.is_closed()) {
            return Ok(agent.clone());
        }
        *slot = None;
        let agent = Agent::launch(&self.config, &IMAGE_AGENT).await?;
        *slot = Some(agent.clone());
        Ok(agent)
    }
}

async fn run_session(
    agent: &Arc<Agent>,
    id: &str,
    created: &Value,
    prompt: Vec<Value>,
    model_label: String,
    dir: Option<PathBuf>,
) -> Result<Value, BridgeError> {
    let Some(dir) = dir else {
        return Err(BridgeError::upstream(
            "session/new returned an invalid sessionId",
        ));
    };

    let catalog = tr::parse_catalog(created);
    let choice = tr::choose_model(&catalog, &model_label, None)
        .ok()
        .or_else(|| {
            catalog
                .first()
                .and_then(|family| tr::choose_model(&catalog, &family.id, None).ok())
        });
    if let Some(choice) = choice {
        set_config(agent, id, "model", &choice.family).await?;
        if choice.level.is_some() {
            set_config(agent, id, "thought_level", "low").await?;
        }
    }

    let mut events = agent.subscribe(id);
    agent.prompt(id, prompt).await?;

    let mut tool_kinds: HashMap<String, bool> = HashMap::new();
    let mut answer = String::new();
    let mut usage = Usage::default();

    loop {
        let event = events.recv().await.ok_or_else(|| {
            if agent.rpc.is_closed() {
                BridgeError::unavailable("agy exited unexpectedly")
            } else {
                BridgeError::upstream("agy event stream closed unexpectedly")
            }
        })?;
        match event {
            Event::Update(update) => match update.get("sessionUpdate").and_then(Value::as_str) {
                Some("agent_message_chunk") => {
                    if let Some(text) = update.pointer("/content/text").and_then(Value::as_str) {
                        if let Some(err) =
                            agent_error(text).or_else(|| agent_error(&(answer.clone() + text)))
                        {
                            return Err(err);
                        }
                        answer.push_str(text);
                    }
                }
                Some("usage_update") => {
                    if let Some(parsed) = update
                        .pointer("/_meta/antigravity/turnUsage")
                        .and_then(Usage::parse)
                    {
                        usage = parsed;
                    }
                }
                Some("tool_call") | Some("tool_call_update") => {
                    let kind = update
                        .get("sessionUpdate")
                        .and_then(Value::as_str)
                        .unwrap_or("tool_call");
                    let call_id = update
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let is_image_tool = if kind == "tool_call" {
                        let ours =
                            update.get("name").and_then(Value::as_str) == Some("generate_image");
                        if !call_id.is_empty() {
                            tool_kinds.insert(call_id.to_string(), ours);
                        }
                        ours
                    } else {
                        if call_id.is_empty() {
                            false
                        } else if let Some(known) = tool_kinds.get(call_id) {
                            *known
                        } else {
                            let ours = update.get("name").and_then(Value::as_str)
                                == Some("generate_image");
                            tool_kinds.insert(call_id.to_string(), ours);
                            ours
                        }
                    };
                    if !is_image_tool {
                        continue;
                    }
                    match update.get("status").and_then(Value::as_str) {
                        Some("failed") | Some("rejected") => {
                            return Err(BridgeError::upstream(tool_error_message(&update)));
                        }
                        Some("completed") => {
                            // 真实 completed 的 rawOutput 为 null，图片只按约定落在会话目录根部。
                            let retry_until = tokio::time::Instant::now() + Duration::from_secs(3);
                            loop {
                                if let Some((mime, bytes)) = read_root_image(&dir).await {
                                    return Ok(image_response(&mime, &bytes, &model_label, usage));
                                }
                                if tokio::time::Instant::now() >= retry_until {
                                    return Err(BridgeError::upstream(
                                        "generate_image completed without a valid image file",
                                    ));
                                }
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            Event::Permission { id: req_id, params } => {
                answer_permission(agent, req_id, &params).await;
            }
            Event::PromptDone(Ok(result)) => {
                if let Some(parsed) = result.get("usage").and_then(Usage::parse) {
                    usage = parsed;
                }
                return Ok(text_safety_response(&answer, &model_label, usage));
            }
            Event::PromptDone(Err(err)) => return Err(err),
            Event::Closed(reason) => {
                return Err(BridgeError::unavailable(format!(
                    "agy exited unexpectedly: {reason}"
                )));
            }
        }
    }
}

fn extract_aspect_ratio(inner: &Value) -> Result<Option<&str>, BridgeError> {
    let generation = inner
        .get("generationConfig")
        .or_else(|| inner.get("generation_config"));
    let config = generation.and_then(|g| g.get("imageConfig").or_else(|| g.get("image_config")));
    let ratio = config
        .and_then(|c| c.get("aspectRatio").or_else(|| c.get("aspect_ratio")))
        .and_then(Value::as_str);
    match ratio {
        Some(value)
            if value.len() <= 16
                && value.contains(':')
                && value.chars().all(|c| c.is_ascii_digit() || c == ':') =>
        {
            Ok(Some(value))
        }
        Some(_) => Err(BridgeError::bad_request("invalid imageConfig.aspectRatio")),
        None => Ok(None),
    }
}

async fn set_config(
    agent: &Agent,
    session_id: &str,
    key: &str,
    value: &str,
) -> Result<(), BridgeError> {
    agent
        .rpc
        .call(
            "session/set_config_option",
            json!({"sessionId": session_id, "configId": key, "value": value}),
            CONTROL_TIMEOUT,
        )
        .await?;
    Ok(())
}

/// 只放行 `generate_image`，其余内置工具一律拒绝。
async fn answer_permission(agent: &Agent, id: Value, params: &Value) {
    let ours = params.pointer("/toolCall/name").and_then(Value::as_str) == Some("generate_image");
    let wanted = if ours { "allow_once" } else { "reject_once" };
    let option = params
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|o| o.get("kind").and_then(Value::as_str) == Some(wanted))
        .and_then(|o| o.get("optionId").cloned());
    let outcome = match option {
        Some(option_id) => json!({"outcome": "selected", "optionId": option_id}),
        None => json!({"outcome": "cancelled"}),
    };
    let _ = agent.rpc.respond(id, Ok(json!({"outcome": outcome}))).await;
}

fn tool_error_message(update: &Value) -> String {
    if let Some(text) = update.get("rawOutput").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return text.to_string();
        }
    }
    let from_content: String = update
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.pointer("/content/text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if !from_content.trim().is_empty() {
        return from_content;
    }
    if let Some(raw) = update.get("rawOutput").filter(|v| !v.is_null()) {
        return raw.to_string();
    }
    "generate_image failed".to_string()
}

fn image_response(mime: &str, bytes: &[u8], model: &str, usage: Usage) -> Value {
    json!({
        "response": {
            "candidates": [{
                "content": {"role": "model", "parts": [{"inlineData": {
                    "mimeType": mime,
                    "data": BASE64.encode(bytes),
                }}]},
                "finishReason": "STOP",
            }],
            "usageMetadata": usage.to_gemini(),
            "modelVersion": model,
            "responseId": uuid::Uuid::new_v4().simple().to_string(),
        }
    })
}

fn text_safety_response(text: &str, model: &str, usage: Usage) -> Value {
    json!({
        "response": {
            "candidates": [{
                "content": {"role": "model", "parts": [{"text": text}]},
                "finishReason": "SAFETY",
            }],
            "usageMetadata": usage.to_gemini(),
            "modelVersion": model,
            "responseId": uuid::Uuid::new_v4().simple().to_string(),
        }
    })
}

/// 只检查会话目录第一层的普通文件，并用 canonical 路径与文件头双重约束，避免符号链接或文件名越界。
async fn read_root_image(dir: &Path) -> Option<(String, Vec<u8>)> {
    let dir_canon = tokio::fs::canonicalize(dir).await.ok()?;
    // 防止会话目录本身被替换成指向外部目录的符号链接。
    let root_canon = tokio::fs::canonicalize(dir.parent()?).await.ok()?;
    if dir_canon.parent() != Some(root_canon.as_path()) {
        return None;
    }
    let mut entries = tokio::fs::read_dir(&dir_canon).await.ok()?;
    let mut candidates = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let modified = entry.metadata().await.ok().and_then(|m| m.modified().ok());
        candidates.push((modified, entry.path()));
    }
    candidates.sort_by_key(|entry| std::cmp::Reverse(entry.0));

    for (_, path) in candidates {
        let Ok(canonical) = tokio::fs::canonicalize(&path).await else {
            continue;
        };
        if canonical.parent() != Some(dir_canon.as_path()) {
            continue;
        }
        let Ok(meta) = tokio::fs::metadata(&canonical).await else {
            continue;
        };
        if meta.len() > 64 * 1024 * 1024 {
            continue;
        }
        let Ok(bytes) = tokio::fs::read(&canonical).await else {
            continue;
        };
        if let Some(mime) = sniff_image_mime(&bytes) {
            return Some((mime.to_string(), bytes));
        }
    }
    None
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn session_dir(brain_root: &Path, session_id: &str) -> Option<PathBuf> {
    if session_id.is_empty()
        || session_id == "."
        || session_id == ".."
        || session_id.contains('/')
        || session_id.contains('\\')
    {
        return None;
    }
    let mut components = Path::new(session_id).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return None;
    }
    Some(brain_root.join(session_id))
}

struct SessionCleanup {
    agent: Arc<Agent>,
    id: String,
    dir: Option<PathBuf>,
    done: bool,
}

impl SessionCleanup {
    fn new(agent: Arc<Agent>, id: String, dir: Option<PathBuf>) -> Self {
        Self {
            agent,
            id,
            dir,
            done: false,
        }
    }

    async fn finish(mut self) {
        cleanup_session(&self.agent, &self.id, self.dir.as_deref()).await;
        self.done = true;
    }
}

impl Drop for SessionCleanup {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        self.agent.unsubscribe(&self.id);
        if self.agent.rpc.is_closed() {
            return;
        }
        let agent = self.agent.clone();
        let id = self.id.clone();
        let dir = self.dir.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                cleanup_session(&agent, &id, dir.as_deref()).await;
            });
        }
    }
}

async fn cleanup_session(agent: &Arc<Agent>, id: &str, dir: Option<&Path>) {
    agent.unsubscribe(id);
    if !agent.rpc.is_closed() {
        let _ = agent
            .rpc
            .notify("session/cancel", json!({"sessionId": id}))
            .await;
        let _ = agent
            .rpc
            .call("session/close", json!({"sessionId": id}), CONTROL_TIMEOUT)
            .await;
    }
    if let Some(dir) = dir {
        remove_dir_retry(dir).await;
    }
}

async fn remove_dir_retry(dir: &Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::fs::remove_dir_all(dir).await {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                if tokio::time::Instant::now() >= deadline {
                    tracing::warn!(dir = %dir.display(), error = %err, "failed to remove image session dir");
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn timeout_error(timeout: Duration) -> BridgeError {
    BridgeError::timeout(format!(
        "image generation timed out after {} ms",
        timeout.as_millis()
    ))
}
