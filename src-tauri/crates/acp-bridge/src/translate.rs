//! Gemini 报文与 ACP prompt / Gemini SSE 之间的纯函数转换，不做任何 I/O。

use crate::mcp::{ToolDef, ToolResult};
use crate::BridgeError;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub type Fingerprint = [u8; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Model,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Text(String),
    Media {
        mime: String,
        data: String,
    },
    Call {
        id: String,
        name: String,
        args: Value,
    },
    Response {
        id: String,
        name: String,
        text: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub role: Role,
    pub items: Vec<Item>,
}

/// 归一化后的 Gemini 请求：思考块已剔除，相邻同角色内容已合并。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedRequest {
    pub model: String,
    pub effort: Option<String>,
    pub system: String,
    pub tools: Vec<ToolDef>,
    pub turns: Vec<Turn>,
}

/// 解析 v1internal 包装体（`{model, request: {...}}`）或裸 Gemini 请求体。
pub fn parse_request(body: &Value) -> Result<ParsedRequest, BridgeError> {
    let inner = body
        .get("request")
        .filter(|r| r.is_object())
        .unwrap_or(body);
    let model = body
        .get("model")
        .or_else(|| inner.get("model"))
        .and_then(Value::as_str)
        .map(|m| m.trim_start_matches("models/").to_string())
        .filter(|m| !m.is_empty())
        .ok_or_else(|| BridgeError::bad_request("missing model"))?;

    let mut turns: Vec<Turn> = Vec::new();
    for content in inner
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        push_content(&mut turns, content);
    }
    if turns.last().map(|t| t.role) != Some(Role::User) {
        return Err(BridgeError::bad_request(
            "the conversation must end with a user message or a tool result",
        ));
    }

    Ok(ParsedRequest {
        model,
        effort: parse_effort(inner),
        system: join_text_parts(field(inner, "systemInstruction", "system_instruction")),
        tools: parse_tools(inner),
        turns,
    })
}

fn field<'a>(value: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    value.get(camel).or_else(|| value.get(snake))
}

fn join_text_parts(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn push_content(turns: &mut Vec<Turn>, content: &Value) {
    let declared_model = content.get("role").and_then(Value::as_str) == Some("model");
    for part in content
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(item) = parse_part(part) else {
            continue;
        };
        // 适配器会把工具结果放进 role=model（对齐官方客户端格式），语义上它始终属于用户侧。
        let role = match item {
            Item::Response { .. } => Role::User,
            Item::Call { .. } => Role::Model,
            _ if declared_model => Role::Model,
            _ => Role::User,
        };
        match turns.last_mut() {
            Some(last) if last.role == role => push_item(&mut last.items, item),
            _ => turns.push(Turn {
                role,
                items: vec![item],
            }),
        }
    }
}

/// 追加条目；相邻文本合并，避免分块方式不同导致指纹不同。
pub fn push_item(items: &mut Vec<Item>, item: Item) {
    if let (Some(Item::Text(prev)), Item::Text(next)) = (items.last_mut(), &item) {
        if !prev.is_empty() && !next.is_empty() {
            prev.push('\n');
        }
        prev.push_str(next);
        return;
    }
    items.push(item);
}

fn parse_part(part: &Value) -> Option<Item> {
    if part.get("thought").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if let Some(call) = field(part, "functionCall", "function_call") {
        return Some(Item::Call {
            id: string_field(call, "id"),
            name: string_field(call, "name"),
            args: call.get("args").cloned().unwrap_or_else(|| json!({})),
        });
    }
    if let Some(resp) = field(part, "functionResponse", "function_response") {
        let (text, is_error) = response_text(resp.get("response").unwrap_or(&Value::Null));
        return Some(Item::Response {
            id: string_field(resp, "id"),
            name: string_field(resp, "name"),
            text,
            is_error,
        });
    }
    if let Some(blob) = field(part, "inlineData", "inline_data") {
        let mime = field(blob, "mimeType", "mime_type")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream");
        let data = string_field(blob, "data");
        return (!data.is_empty()).then(|| Item::Media {
            mime: mime.to_string(),
            data,
        });
    }
    part.get("text")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(|t| Item::Text(t.to_string()))
}

fn string_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn response_text(response: &Value) -> (String, bool) {
    if let Some(obj) = response.as_object() {
        if obj.len() == 1 {
            for (key, is_error) in [("output", false), ("result", false), ("error", true)] {
                if let Some(value) = obj.get(key) {
                    return (plain_text(value), is_error);
                }
            }
        }
    }
    (plain_text(response), false)
}

fn plain_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn parse_effort(inner: &Value) -> Option<String> {
    let config = field(inner, "generationConfig", "generation_config")?;
    let thinking = field(config, "thinkingConfig", "thinking_config")?;
    if let Some(level) = field(thinking, "thinkingLevel", "thinking_level").and_then(Value::as_str)
    {
        return Some(level.to_ascii_lowercase());
    }
    // 精确预算在 ACP 里没有对应项，按量级折算成档位；-1 表示由模型决定。
    match field(thinking, "thinkingBudget", "thinking_budget").and_then(Value::as_i64)? {
        i64::MIN..=-1 => None,
        0..=2_048 => Some("low".into()),
        2_049..=12_288 => Some("medium".into()),
        _ => Some("high".into()),
    }
}

fn parse_tools(inner: &Value) -> Vec<ToolDef> {
    let mode = field(inner, "toolConfig", "tool_config")
        .and_then(|c| field(c, "functionCallingConfig", "function_calling_config"))
        .and_then(|c| c.get("mode"))
        .and_then(Value::as_str);
    if mode.is_some_and(|m| m.eq_ignore_ascii_case("NONE")) {
        return Vec::new();
    }
    inner
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| field(t, "functionDeclarations", "function_declarations"))
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|decl| {
            let name = string_field(decl, "name");
            if name.is_empty() {
                return None;
            }
            let mut input_schema = field(decl, "parametersJsonSchema", "parameters_json_schema")
                .or_else(|| decl.get("parameters"))
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            lowercase_types(&mut input_schema);
            Some(ToolDef {
                name,
                description: string_field(decl, "description"),
                input_schema,
            })
        })
        .collect()
}

/// Gemini 的 schema 类型是大写（`OBJECT`），JSON Schema 要求小写。
fn lowercase_types(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match value {
                    Value::String(s)
                        if key == "type"
                            && matches!(
                                s.as_str(),
                                "OBJECT"
                                    | "ARRAY"
                                    | "STRING"
                                    | "NUMBER"
                                    | "INTEGER"
                                    | "BOOLEAN"
                                    | "NULL"
                            ) =>
                    {
                        *s = s.to_ascii_lowercase();
                    }
                    other => lowercase_types(other),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(lowercase_types),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 指纹：判断一个请求是否是某个已有会话的延续
// ---------------------------------------------------------------------------

pub fn tools_fingerprint(tools: &[ToolDef]) -> Fingerprint {
    let mut hasher = Sha256::new();
    for tool in tools {
        hash_str(&mut hasher, &tool.name);
        hash_str(&mut hasher, &tool.description);
        hash_str(&mut hasher, &tool.input_schema.to_string());
    }
    hasher.finalize().into()
}

pub fn history_fingerprint(system: &str, tools: &Fingerprint, turns: &[Turn]) -> Fingerprint {
    let mut hasher = Sha256::new();
    hash_str(&mut hasher, system);
    hasher.update(tools);
    for turn in turns {
        hasher.update([match turn.role {
            Role::User => 1u8,
            Role::Model => 2u8,
        }]);
        for item in &turn.items {
            match item {
                Item::Text(text) => {
                    // 客户端常会改动首尾空白或换行，只比较非空白内容。
                    let compact: String = text.split_whitespace().collect();
                    if !compact.is_empty() {
                        hasher.update([3u8]);
                        hash_str(&mut hasher, &compact);
                    }
                }
                Item::Media { mime, data } => {
                    hasher.update([4u8]);
                    hash_str(&mut hasher, mime);
                    hash_str(&mut hasher, data);
                }
                // 调用参数会被适配器按 schema 修正，ID 是网关随机生成的，足以定位。
                Item::Call { id, name, .. } => {
                    hasher.update([5u8]);
                    hash_str(&mut hasher, if id.is_empty() { name } else { id });
                }
                Item::Response { id, name, text, .. } => {
                    hasher.update([6u8]);
                    hash_str(&mut hasher, if id.is_empty() { name } else { id });
                    let compact: String = text.split_whitespace().collect();
                    hash_str(&mut hasher, &compact);
                }
            }
        }
    }
    hasher.finalize().into()
}

fn hash_str(hasher: &mut Sha256, value: &str) {
    hasher.update((value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}

// ---------------------------------------------------------------------------
// 生成 ACP 输入
// ---------------------------------------------------------------------------

/// 会话级系统提示词：客户端的系统提示词加工具清单。
/// agy 不会把 MCP 工具的参数定义展示给模型，必须在这里写全，否则模型会漏填必填字段。
pub fn system_append(system: &str, tools: &[ToolDef], server_name: &str) -> String {
    let mut out = system.trim().to_string();
    if tools.is_empty() {
        return out;
    }
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&format!(
        "# Tools\n\
         The tools below are the only way to act on the user's environment. Wherever the \
         instructions above mention one of them, invoke it through `call_mcp_tool` with \
         ServerName \"{server_name}\", ToolName set to the tool's exact name, and Arguments set to \
         an object that satisfies its JSON Schema, including every required field. The schemas are \
         complete; do not look them up anywhere else.\n"
    ));
    for tool in tools {
        out.push_str(&format!(
            "\n## {}\n{}\nJSON Schema: {}\n",
            tool.name,
            tool.description.trim(),
            tool.input_schema
        ));
    }
    out
}

/// 把最新一轮用户内容转成 ACP content block。
pub fn prompt_blocks(items: &[Item]) -> Vec<Value> {
    shield_slash_commands(content_blocks(items))
}

fn content_blocks(items: &[Item]) -> Vec<Value> {
    let mut blocks: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Item::Text(text) => Some(text_block(text)),
            Item::Media { mime, data } => Some(media_block(mime, data)),
            Item::Response { name, text, .. } => {
                Some(text_block(&format!("[Result of tool {name}]\n{text}")))
            }
            Item::Call { .. } => None,
        })
        .collect();
    if blocks.is_empty() {
        blocks.push(text_block("Continue."));
    }
    blocks
}

/// agy 会在第一个文本块里查找 `/plan` 之类的命令并展开执行，后续文本块则原样传给模型。
/// 用户文本里出现疑似命令时，垫一个中性的首块，正文保持不变。
fn shield_slash_commands(mut blocks: Vec<Value>) -> Vec<Value> {
    let looks_like_command = blocks
        .iter()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .flat_map(str::split_whitespace)
        .any(|word| {
            word.strip_prefix('/')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()))
        });
    if looks_like_command {
        blocks.insert(0, text_block("Conversation input:"));
    }
    blocks
}

/// 没有可复用的会话时，把完整历史重放成一次 prompt。
pub fn replay_blocks(turns: &[Turn]) -> Vec<Value> {
    let Some((last, history)) = turns.split_last() else {
        return vec![text_block("Continue.")];
    };
    if history.is_empty() {
        return prompt_blocks(&last.items);
    }

    let mut transcript = String::from("<conversation_history>\n");
    let mut media = Vec::new();
    // 末轮若是工具结果，它属于历史的一部分，没有新的用户发言。
    let ends_with_result = last
        .items
        .iter()
        .any(|i| matches!(i, Item::Response { .. }));
    let replayed: Vec<&Turn> = if ends_with_result {
        turns.iter().collect()
    } else {
        history.iter().collect()
    };
    for turn in replayed {
        for item in &turn.items {
            match item {
                Item::Text(text) => {
                    let who = match turn.role {
                        Role::User => "user",
                        Role::Model => "assistant",
                    };
                    transcript.push_str(&format!("[{who}]\n{text}\n\n"));
                }
                Item::Media { mime, data } => {
                    media.push(media_block(mime, data));
                    transcript.push_str(&format!("[user attachment #{}: {mime}]\n\n", media.len()));
                }
                Item::Call { name, args, .. } => {
                    transcript.push_str(&format!("[assistant called tool {name}]\n{args}\n\n"));
                }
                Item::Response {
                    name,
                    text,
                    is_error,
                    ..
                } => {
                    let label = if *is_error { "error from" } else { "result of" };
                    transcript.push_str(&format!("[{label} tool {name}]\n{text}\n\n"));
                }
            }
        }
    }
    transcript.push_str(
        "</conversation_history>\n\n\
         This is the conversation so far; any attachments follow in order. ",
    );
    transcript.push_str(if ends_with_result {
        "Continue from the last tool result without repeating finished work."
    } else {
        "Reply to the user's new message below, which comes last."
    });

    let mut blocks = vec![text_block(&transcript)];
    blocks.extend(media);
    if !ends_with_result {
        blocks.extend(content_blocks(&last.items));
    }
    shield_slash_commands(blocks)
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn media_block(mime: &str, data: &str) -> Value {
    if mime.starts_with("image/") {
        json!({"type": "image", "mimeType": mime, "data": data})
    } else if mime.starts_with("audio/") {
        json!({"type": "audio", "mimeType": mime, "data": data})
    } else {
        json!({"type": "resource", "resource": {
            "uri": format!("attachment:///{}", uuid::Uuid::new_v4().simple()),
            "mimeType": mime,
            "blob": data,
        }})
    }
}

/// 把针对 `call_id` 的工具结果，连同同一轮里附带的媒体与文字，转成 MCP 结果。
pub fn tool_result(items: &[Item], call_id: &str) -> Option<ToolResult> {
    let mut content = Vec::new();
    let mut error = None;
    for item in items {
        match item {
            Item::Response {
                id, text, is_error, ..
            } if id == call_id => {
                error = Some(*is_error);
                content.push(json!({"type": "text", "text": text}));
            }
            Item::Media { mime, data } if mime.starts_with("image/") => {
                content.push(json!({"type": "image", "mimeType": mime, "data": data}));
            }
            Item::Text(text) => {
                content.push(json!({"type": "text", "text": format!("[User message]\n{text}")}));
            }
            _ => {}
        }
    }
    error.map(|is_error| ToolResult { content, is_error })
}

// ---------------------------------------------------------------------------
// 模型与思考档位
// ---------------------------------------------------------------------------

/// agy 提供的一个模型族及其可用档位（从低到高；没有档位的模型为空）。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFamily {
    pub id: String,
    pub levels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelChoice {
    pub family: String,
    pub level: Option<String>,
}

const LEVELS: [&str; 6] = ["none", "minimal", "low", "medium", "high", "xhigh"];

fn level_rank(level: &str) -> Option<usize> {
    if level == "max" {
        return Some(LEVELS.len());
    }
    LEVELS.iter().position(|l| *l == level)
}

/// 从 `session/new` 结果解析模型目录。`configOptions` 给出模型族，`availableModels` 给出档位。
pub fn parse_catalog(session: &Value) -> Vec<ModelFamily> {
    let ids: Vec<&str> = session
        .pointer("/models/availableModels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("modelId").and_then(Value::as_str))
        .collect();
    session
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|o| o.get("id").and_then(Value::as_str) == Some("model"))
        .filter_map(|o| o.get("options").and_then(Value::as_array))
        .flatten()
        .filter_map(|o| o.get("value").and_then(Value::as_str))
        .map(|family| {
            let mut levels: Vec<String> = ids
                .iter()
                .filter_map(|id| id.strip_prefix(family)?.strip_prefix('-'))
                .filter(|suffix| level_rank(suffix).is_some())
                .map(str::to_string)
                .collect();
            levels.sort_by_key(|l| level_rank(l));
            ModelFamily {
                id: family.to_string(),
                levels,
            }
        })
        .collect()
}

/// 对外公布的模型 ID：族名本身，加上每个档位的完整名。
pub fn catalog_ids(catalog: &[ModelFamily]) -> Vec<String> {
    catalog
        .iter()
        .flat_map(|f| {
            std::iter::once(f.id.clone())
                .chain(f.levels.iter().map(move |l| format!("{}-{l}", f.id)))
        })
        .collect()
}

/// 名称里的档位后缀优先于请求里的思考档位；档位不受支持时取不超过它的最高档。
pub fn choose_model(
    catalog: &[ModelFamily],
    requested: &str,
    effort: Option<&str>,
) -> Result<ModelChoice, BridgeError> {
    let requested = requested.to_ascii_lowercase();
    let (base, suffix) = match requested.rsplit_once('-') {
        Some((base, last)) if level_rank(last).is_some() => (base.to_string(), Some(last)),
        _ => (requested.clone(), None),
    };
    let family = catalog
        .iter()
        .find(|f| f.id == requested)
        .or_else(|| catalog.iter().find(|f| f.id == base))
        .or_else(|| claude_fallback(catalog, &base))
        .ok_or_else(|| {
            BridgeError::new(
                404,
                format!(
                    "model '{requested}' is not available in agy; available: {}",
                    catalog
                        .iter()
                        .map(|f| f.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })?;
    let wanted = suffix.or(effort).and_then(level_rank);
    let level = match wanted {
        _ if family.levels.is_empty() => None,
        Some(rank) => family
            .levels
            .iter()
            .rev()
            .find(|l| level_rank(l).is_some_and(|r| r <= rank))
            .or_else(|| family.levels.first())
            .cloned(),
        None => family
            .levels
            .iter()
            .find(|l| *l == "high")
            .or_else(|| family.levels.last())
            .cloned(),
    };
    Ok(ModelChoice {
        family: family.id.clone(),
        level,
    })
}

/// Claude 客户端会写死具体版本号，agy 只提供当前版本；同系列内就近匹配。
fn claude_fallback<'a>(catalog: &'a [ModelFamily], base: &str) -> Option<&'a ModelFamily> {
    if !base.starts_with("claude") {
        return None;
    }
    let series: &[&str] = if base.contains("opus") {
        &["opus"]
    } else if base.contains("sonnet") {
        &["sonnet"]
    } else if base.contains("haiku") {
        &["haiku", "sonnet"]
    } else {
        return None;
    };
    series.iter().find_map(|name| {
        catalog
            .iter()
            .find(|f| f.id.starts_with("claude") && f.id.contains(name))
    })
}

// ---------------------------------------------------------------------------
// 生成 Gemini 输出
// ---------------------------------------------------------------------------

/// agy 的 `turnUsage`，在一轮 prompt 内单调累加。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cached: u64,
    pub thought: u64,
}

impl Usage {
    pub fn parse(value: &Value) -> Option<Self> {
        let get = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
        value.is_object().then(|| Self {
            input: get("inputTokens"),
            output: get("outputTokens"),
            cached: get("cachedReadTokens"),
            thought: get("thoughtTokens"),
        })
    }

    /// 一轮 prompt 会跨多个 HTTP 响应，每个响应只报告自己新增的部分。
    pub fn since(&self, earlier: &Usage) -> Usage {
        Usage {
            input: self.input.saturating_sub(earlier.input),
            output: self.output.saturating_sub(earlier.output),
            cached: self.cached.saturating_sub(earlier.cached),
            thought: self.thought.saturating_sub(earlier.thought),
        }
    }

    pub fn to_gemini(self) -> Value {
        let prompt = self.input + self.cached;
        json!({
            "promptTokenCount": prompt,
            // agy 的 output 含思考，Gemini 的 candidates 不含。
            "candidatesTokenCount": self.output.saturating_sub(self.thought),
            "thoughtsTokenCount": self.thought,
            "cachedContentTokenCount": self.cached,
            "totalTokenCount": prompt + self.output,
        })
    }
}

pub fn finish_reason(stop_reason: &str) -> &'static str {
    match stop_reason {
        "max_tokens" => "MAX_TOKENS",
        "refusal" => "SAFETY",
        _ => "STOP",
    }
}

/// 一条响应里所有 SSE 块共享的标识。
#[derive(Debug, Clone)]
pub struct ChunkMeta {
    pub response_id: String,
    pub model: String,
}

impl ChunkMeta {
    fn wrap(&self, candidate: Value, usage: Option<Usage>) -> Value {
        let mut response = Map::new();
        response.insert("candidates".into(), json!([candidate]));
        if let Some(usage) = usage {
            response.insert("usageMetadata".into(), usage.to_gemini());
        }
        response.insert("modelVersion".into(), json!(self.model));
        response.insert("responseId".into(), json!(self.response_id));
        json!({ "response": response })
    }

    pub fn part(&self, part: Value) -> Value {
        self.wrap(
            json!({"index": 0, "content": {"role": "model", "parts": [part]}}),
            None,
        )
    }

    pub fn finish(&self, reason: &str, usage: Usage) -> Value {
        self.wrap(
            json!({
                "index": 0,
                "content": {"role": "model", "parts": [{"text": ""}]},
                "finishReason": reason,
            }),
            Some(usage),
        )
    }
}

/// 把流式块合并成一次性的 `generateContent` 响应。
pub fn merge_chunks(chunks: &[Value]) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    let mut last = json!({});
    for chunk in chunks {
        for part in chunk
            .pointer("/response/candidates/0/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let text = part.get("text").and_then(Value::as_str);
            if text == Some("") {
                continue;
            }
            let same_kind = parts.last().is_some_and(|p| {
                p.get("text").is_some() && text.is_some() && p.get("thought") == part.get("thought")
            });
            match (same_kind, parts.last_mut(), text) {
                (true, Some(prev), Some(text)) => {
                    let joined = format!("{}{text}", prev["text"].as_str().unwrap_or_default());
                    prev["text"] = json!(joined);
                }
                _ => parts.push(part.clone()),
            }
        }
        last = chunk.clone();
    }
    if let Some(content) = last.pointer_mut("/response/candidates/0/content") {
        content["parts"] = json!(parts);
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Turn {
        Turn {
            role: Role::User,
            items: vec![Item::Text(text.into())],
        }
    }

    fn model(text: &str) -> Turn {
        Turn {
            role: Role::Model,
            items: vec![Item::Text(text.into())],
        }
    }

    fn catalog() -> Vec<ModelFamily> {
        parse_catalog(&json!({
            "models": {"availableModels": [
                {"modelId": "gemini-4-neon-high"}, {"modelId": "gemini-4-neon-xhigh"},
                {"modelId": "gemini-4-neon-low"}, {"modelId": "gemini-4-neon-medium"},
                {"modelId": "gemini-pro-orchestrator-neon"}, {"modelId": "gemini-pro-orchestrator"},
                {"modelId": "claude-opus-5-5-low"}, {"modelId": "claude-opus-5-5-high"},
                {"modelId": "claude-sonnet-5-5-medium"}
            ]},
            "configOptions": [{"id": "model", "options": [
                {"value": "gemini-4-neon"}, {"value": "gemini-pro-orchestrator-neon"},
                {"value": "gemini-pro-orchestrator"}, {"value": "claude-opus-5-5"},
                {"value": "claude-sonnet-5-5"}
            ]}]
        }))
    }

    #[test]
    fn parses_wrapped_request_and_drops_thoughts() {
        let parsed = parse_request(&json!({
            "model": "gemini-4-neon",
            "request": {
                "systemInstruction": {"parts": [{"text": "A"}, {"text": "B"}]},
                "contents": [
                    {"role": "user", "parts": [{"text": "hi"}]},
                    {"role": "model", "parts": [
                        {"text": "secret", "thought": true},
                        {"functionCall": {"id": "c1", "name": "ls", "args": {"p": 1}}}]},
                    {"role": "model", "parts": [
                        {"functionResponse": {"id": "c1", "name": "ls", "response": {"output": "x"}}}]}
                ],
                "tools": [{"functionDeclarations": [{"name": "ls", "description": "d",
                    "parameters": {"type": "OBJECT", "properties": {"type": {"type": "STRING"}}}}]}],
                "generationConfig": {"thinkingConfig": {"thinkingLevel": "HIGH"}}
            }
        }))
        .unwrap();
        assert_eq!(parsed.system, "A\n\nB");
        assert_eq!(parsed.effort.as_deref(), Some("high"));
        assert_eq!(parsed.turns.len(), 3);
        assert_eq!(parsed.turns[1].items.len(), 1);
        assert_eq!(parsed.turns[2].role, Role::User);
        assert_eq!(
            parsed.tools[0].input_schema,
            json!({"type": "object", "properties": {"type": {"type": "string"}}})
        );
    }

    #[test]
    fn rejects_conversation_ending_with_model() {
        let err = parse_request(&json!({"model": "m", "contents": [
            {"role": "model", "parts": [{"text": "x"}]}]}))
        .unwrap_err();
        assert_eq!(err.status, 400);
    }

    #[test]
    fn tool_mode_none_hides_tools() {
        let parsed = parse_request(&json!({"model": "m",
            "contents": [{"role": "user", "parts": [{"text": "x"}]}],
            "toolConfig": {"functionCallingConfig": {"mode": "NONE"}},
            "tools": [{"functionDeclarations": [{"name": "ls"}]}]}))
        .unwrap();
        assert!(parsed.tools.is_empty());
    }

    #[test]
    fn fingerprint_ignores_whitespace_but_not_content() {
        let tools = tools_fingerprint(&[]);
        let base = history_fingerprint("s", &tools, &[user("a b"), model("c\n")]);
        assert_eq!(
            base,
            history_fingerprint("s", &tools, &[user("a  b"), model("c")])
        );
        assert_ne!(
            base,
            history_fingerprint("s", &tools, &[user("a b"), model("d")])
        );
        assert_ne!(
            base,
            history_fingerprint("t", &tools, &[user("a b"), model("c")])
        );
        // 角色边界不能被文本拼接抹掉
        assert_ne!(
            history_fingerprint("s", &tools, &[user("a"), model("b")]),
            history_fingerprint("s", &tools, &[user("ab")])
        );
    }

    #[test]
    fn replay_keeps_order_and_separates_new_message() {
        let blocks = replay_blocks(&[user("one"), model("two"), user("three")]);
        assert_eq!(blocks.len(), 2);
        let history = blocks[0]["text"].as_str().unwrap();
        assert!(history.find("[user]\none").unwrap() < history.find("[assistant]\ntwo").unwrap());
        assert!(!history.contains("three"));
        assert_eq!(blocks[1]["text"], "three");
    }

    #[test]
    fn replay_ending_with_tool_result_puts_result_in_history() {
        let turns = [
            user("go"),
            Turn {
                role: Role::Model,
                items: vec![Item::Call {
                    id: "c".into(),
                    name: "ls".into(),
                    args: json!({}),
                }],
            },
            Turn {
                role: Role::User,
                items: vec![Item::Response {
                    id: "c".into(),
                    name: "ls".into(),
                    text: "FILES".into(),
                    is_error: false,
                }],
            },
        ];
        let blocks = replay_blocks(&turns);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0]["text"].as_str().unwrap().contains("FILES"));
    }

    #[test]
    fn slash_text_is_not_sent_as_agent_command() {
        let blocks = prompt_blocks(&[Item::Text("/compact now".into())]);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[1]["text"], "/compact now");
        assert_eq!(prompt_blocks(&[Item::Text("1 / 2".into())]).len(), 1);

        let replayed = replay_blocks(&[user("/plan"), model("ok"), user("go")]);
        assert_eq!(replayed.len(), 3);
        assert!(!replayed[0]["text"].as_str().unwrap().contains('/'));
    }

    #[test]
    fn tool_result_carries_extra_text_and_images() {
        let items = [
            Item::Response {
                id: "a".into(),
                name: "t".into(),
                text: "ok".into(),
                is_error: true,
            },
            Item::Media {
                mime: "image/png".into(),
                data: "AA".into(),
            },
            Item::Text("note".into()),
        ];
        let result = tool_result(&items, "a").unwrap();
        assert!(result.is_error);
        assert_eq!(result.content.len(), 3);
        assert!(tool_result(&items, "b").is_none());
    }

    #[test]
    fn chooses_model_and_level() {
        let c = catalog();
        let pick = |m: &str, e: Option<&str>| {
            let r = choose_model(&c, m, e).unwrap();
            (r.family, r.level.unwrap_or_default())
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(pick("gemini-4-neon", None), s("gemini-4-neon", "high"));
        assert_eq!(
            pick("gemini-4-neon-low", Some("high")),
            s("gemini-4-neon", "low")
        );
        assert_eq!(
            pick("gemini-4-neon", Some("max")),
            s("gemini-4-neon", "xhigh")
        );
        assert_eq!(
            pick("gemini-4-neon", Some("minimal")),
            s("gemini-4-neon", "low")
        );
        assert_eq!(
            pick("claude-opus-5-5", Some("medium")),
            s("claude-opus-5-5", "low")
        );
        assert_eq!(
            pick("claude-opus-4-6-20260205", Some("xhigh")),
            s("claude-opus-5-5", "high")
        );
        assert_eq!(
            pick("claude-haiku-4-5", None),
            s("claude-sonnet-5-5", "medium")
        );
        assert_eq!(
            pick("gemini-pro-orchestrator", Some("high")),
            s("gemini-pro-orchestrator", "")
        );
        assert_eq!(choose_model(&c, "gpt-9", None).unwrap_err().status, 404);
    }

    #[test]
    fn usage_is_reported_per_response() {
        let first = Usage {
            input: 100,
            output: 20,
            cached: 0,
            thought: 15,
        };
        let second = Usage {
            input: 110,
            output: 30,
            cached: 90,
            thought: 15,
        };
        let delta = second.since(&first).to_gemini();
        assert_eq!(delta["promptTokenCount"], 100);
        assert_eq!(delta["cachedContentTokenCount"], 90);
        assert_eq!(delta["candidatesTokenCount"], 10);
        assert_eq!(delta["totalTokenCount"], 110);
    }

    #[test]
    fn merges_stream_into_single_response() {
        let meta = ChunkMeta {
            response_id: "r".into(),
            model: "m".into(),
        };
        let merged = merge_chunks(&[
            meta.part(json!({"text": "t1", "thought": true})),
            meta.part(json!({"text": "a"})),
            meta.part(json!({"text": "b"})),
            meta.part(json!({"functionCall": {"name": "f"}})),
            meta.finish("STOP", Usage::default()),
        ]);
        let candidate = &merged["response"]["candidates"][0];
        assert_eq!(candidate["content"]["parts"].as_array().unwrap().len(), 3);
        assert_eq!(candidate["content"]["parts"][1]["text"], "ab");
        assert_eq!(candidate["finishReason"], "STOP");
    }
}
