use acp_bridge::bridge::ChunkStream;
use acp_bridge::{Bridge, BridgeConfig, BridgeError};
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::Duration;

static BUILD_FAKE_ACP: Once = Once::new();

fn target_dir() -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) => {
            let p = PathBuf::from(dir);
            if p.is_absolute() {
                p
            } else {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(p)
            }
        }
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"),
    }
}

fn fake_acp_program() -> PathBuf {
    let dir = target_dir();
    let bin = dir
        .join("debug")
        .join("examples")
        .join(format!("fake_acp{}", std::env::consts::EXE_SUFFIX));
    if !bin.exists() {
        BUILD_FAKE_ACP.call_once(|| {
            let status = std::process::Command::new(env!("CARGO"))
                .args(["build", "--example", "fake_acp"])
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .env("CARGO_TARGET_DIR", &dir)
                .status()
                .expect("执行 cargo build --example fake_acp 失败");
            assert!(status.success(), "编译 fake_acp 失败: {status}");
        });
    }
    assert!(bin.exists(), "fake_acp 可执行文件不存在: {}", bin.display());
    bin
}

struct TestCtx {
    bridge: Arc<Bridge>,
    work: PathBuf,
    _dir: tempfile::TempDir,
}

async fn new_bridge() -> TestCtx {
    fake_acp_program();
    let dir = tempfile::tempdir().expect("tempdir");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).expect("create work dir");
    let bridge = Bridge::start(BridgeConfig {
        agy_path: fake_acp_program(),
        gemini_dir: dir.path().join("gemini"),
        work_dir: work.clone(),
        proxy: None,
    })
    .await
    .expect("Bridge::start");
    TestCtx {
        bridge,
        work,
        _dir: dir,
    }
}

impl TestCtx {
    fn log(&self) -> Vec<Value> {
        let Ok(text) = std::fs::read_to_string(self.work.join("fake_acp.jsonl")) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect()
    }

    fn calls_of(&self, method: &str) -> Vec<Value> {
        self.log()
            .into_iter()
            .filter(|v| v["dir"] == "in" && v["method"] == method)
            .collect()
    }

    fn prompts(&self) -> Vec<Value> {
        self.calls_of("session/prompt")
            .into_iter()
            .map(|v| v["params"]["prompt"].clone())
            .collect()
    }

    fn last_prompt_session(&self) -> String {
        let prompts = self.calls_of("session/prompt");
        prompts
            .last()
            .and_then(|v| v["params"]["sessionId"].as_str())
            .unwrap_or("")
            .to_string()
    }

    fn last_prompt_text(&self) -> String {
        let prompts = self.prompts();
        prompt_text(prompts.last().unwrap_or(&Value::Null))
    }

    fn new_session_count(&self) -> usize {
        self.calls_of("session/new").len()
    }

    async fn shutdown(self) {
        self.bridge.shutdown().await;
    }
}

fn prompt_text(prompt: &Value) -> String {
    prompt
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn wait_until<F>(timeout: Duration, desc: &str, mut f: F) -> Value
where
    F: FnMut() -> Option<Value>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "等待超时: {desc}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn user(text: &str) -> Value {
    json!({"role": "user", "parts": [{"text": text}]})
}

fn model_text(text: &str) -> Value {
    json!({"role": "model", "parts": [{"text": text}]})
}

fn chat_body(model: &str, contents: Value) -> Value {
    json!({"model": model, "request": {"contents": contents}})
}

fn with_system(mut body: Value, system: &str) -> Value {
    body["request"]["systemInstruction"] = json!({"parts": [{"text": system}]});
    body
}

fn with_tools(mut body: Value, names: &[&str]) -> Value {
    let decls: Vec<Value> = names
        .iter()
        .map(|n| {
            json!({
                "name": n,
                "description": format!("test tool {n}"),
                "parameters": {"type": "OBJECT", "properties": {}}
            })
        })
        .collect();
    body["request"]["tools"] = json!([{"functionDeclarations": decls}]);
    body
}

fn call_marker(name: &str, args: Value) -> String {
    call_marker_value(&json!({"name": name, "arguments": args}))
}

fn call_marker_value(spec: &Value) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(spec.to_string().as_bytes());
    format!("[[TOOL_CALL_B64:{b64}]]")
}

fn fc_part(id: &Value, name: &str, args: &Value) -> Value {
    json!({"functionCall": {"id": id, "name": name, "args": args}})
}

fn fr_part(id: &Value, name: &str, output: &str) -> Value {
    json!({"functionResponse": {"id": id, "name": name, "response": {"output": output}}})
}

struct GenOut {
    text: String,
    thought: String,
    calls: Vec<Value>,
    finish: Option<String>,
    usage: Value,
}

fn summarize_chunks<'a>(chunks: impl Iterator<Item = &'a Value>) -> GenOut {
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls = Vec::new();
    let mut finish = None;
    let mut usage = Value::Null;
    for chunk in chunks {
        for part in chunk
            .pointer("/response/candidates/0/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                if let Some(t) = part.get("text").and_then(Value::as_str) {
                    thought.push_str(t);
                }
            } else if let Some(t) = part.get("text").and_then(Value::as_str) {
                text.push_str(t);
            }
            if part.get("functionCall").is_some() {
                calls.push(part["functionCall"].clone());
            }
        }
        if let Some(fr) = chunk
            .pointer("/response/candidates/0/finishReason")
            .and_then(Value::as_str)
        {
            finish = Some(fr.to_string());
            usage = chunk["response"]["usageMetadata"].clone();
        }
    }
    GenOut {
        text,
        thought,
        calls,
        finish,
        usage,
    }
}

async fn run_stream(bridge: &Arc<Bridge>, body: &Value) -> Result<GenOut, BridgeError> {
    let mut stream: ChunkStream = bridge.generate(body).await?;
    let mut chunks = Vec::new();
    while let Some(item) = stream.next().await {
        chunks.push(item?);
    }
    Ok(summarize_chunks(chunks.iter()))
}

async fn run_once(bridge: &Arc<Bridge>, body: &Value) -> Result<GenOut, BridgeError> {
    let merged = bridge.generate_once(body).await?;
    Ok(summarize_chunks(std::iter::once(&merged)))
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(0x0800_0000)
            .output();
        match output {
            Ok(out) => String::from_utf8_lossy(&out.stdout)
                .split(',')
                .nth(1)
                .map(|f| f.trim_matches('"').trim() == pid.to_string())
                .unwrap_or(false),
            Err(_) => false,
        }
    }
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .creation_flags(0x0800_0000)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

fn last_fake_pid(ctx: &TestCtx) -> u32 {
    ctx.log()
        .into_iter()
        .rfind(|v| v["dir"] == "sys" && v["event"] == "started")
        .and_then(|v| v["pid"].as_u64())
        .expect("日志里应有 started pid") as u32
}

async fn crash_fake_agent(ctx: &TestCtx) {
    let pid = last_fake_pid(ctx);
    kill_pid(pid);
    wait_until(Duration::from_secs(5), "旧 fake_acp 进程消失", || {
        (!pid_alive(pid)).then_some(Value::Bool(true))
    })
    .await;
    // 给 RPC 读任务留出处理 EOF 并置 is_closed 的时间。
    tokio::time::sleep(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn plain_text_thought_finish_and_usage() {
    let ctx = new_bridge().await;

    let status = ctx.bridge.status().await;
    assert!(
        status.running && status.logged_in,
        "status 应就绪: {status:?}"
    );
    assert_eq!(status.agy_version.as_deref(), Some("1.6.4"));
    assert!(status.models.contains(&"gemini-4-neon".to_string()));
    assert!(status.models.contains(&"claude-sonnet-5-5".to_string()));

    let body = with_system(
        chat_body("gemini-4-neon-low", json!([user("hello world")])),
        "Be concise.",
    );
    let out = run_stream(&ctx.bridge, &body)
        .await
        .expect("流式生成应成功");
    assert!(!out.thought.is_empty(), "应有思考输出");
    assert_eq!(out.finish.as_deref(), Some("STOP"));
    assert!(
        out.text.ends_with("]: hello world"),
        "正文不匹配: {}",
        out.text
    );
    assert!(
        out.text.contains("|gemini-4-neon|low"),
        "模型档位不符: {}",
        out.text
    );
    assert_eq!(
        out.usage,
        json!({
            "promptTokenCount": 120,
            "candidatesTokenCount": 20,
            "thoughtsTokenCount": 10,
            "cachedContentTokenCount": 20,
            "totalTokenCount": 150
        })
    );

    let body2 = chat_body("gemini-4-neon", json!([user("second question")]));
    let once = run_once(&ctx.bridge, &body2)
        .await
        .expect("generate_once 应成功");
    assert_eq!(once.finish.as_deref(), Some("STOP"));
    assert!(once.text.ends_with("]: second question"));
    assert!(!once.thought.is_empty());

    ctx.shutdown().await;
}

#[tokio::test]
async fn session_reuse_and_invalidation_on_history_system_tools() {
    let ctx = new_bridge().await;
    let sys = "System prompt v1";

    // 基线会话：首轮建 session/new，第二轮带完整历史应复用且只发新增内容。
    let b1 = with_system(
        chat_body("gemini-4-neon-low", json!([user("alpha q1")])),
        sys,
    );
    let r1 = run_once(&ctx.bridge, &b1).await.expect("t1");
    let n_after_t1 = ctx.new_session_count();
    assert_eq!(
        n_after_t1, 2,
        "首轮应只有探测 session/new + 会话 session/new"
    );

    let history1 = json!([user("alpha q1"), model_text(&r1.text)]);
    let mut b2_turns: Vec<Value> = history1.as_array().unwrap().clone();
    b2_turns.push(user("alpha q2 new content"));
    let b2 = with_system(
        chat_body("gemini-4-neon-low", Value::Array(b2_turns.clone())),
        sys,
    );
    run_once(&ctx.bridge, &b2).await.expect("t2");
    assert_eq!(ctx.new_session_count(), n_after_t1, "第二轮不应新建会话");
    let sent2 = ctx.last_prompt_text();
    assert!(sent2.contains("alpha q2 new content"));
    assert!(
        !sent2.contains("alpha q1"),
        "续用会话不应重发旧内容: {sent2}"
    );
    assert!(!sent2.contains("<conversation_history>"));

    // 1) 历史被改写 -> 新建会话并重放完整历史。
    let n_before = ctx.new_session_count();
    let b_rew = with_system(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user("alpha q1 REWRITTEN"),
                model_text(&r1.text),
                user("alpha q3")
            ]),
        ),
        sys,
    );
    run_once(&ctx.bridge, &b_rew).await.expect("改写历史请求");
    assert_eq!(ctx.new_session_count(), n_before + 1, "历史改写应新建会话");
    let rew_sent = ctx.last_prompt_text();
    assert!(rew_sent.contains("<conversation_history>"));
    assert!(rew_sent.contains("alpha q1 REWRITTEN") && rew_sent.contains("alpha q3"));

    // 2) 系统提示词改变 -> 新建会话并重放完整历史。
    let n_before = ctx.new_session_count();
    let b_sys1 = with_system(
        chat_body("gemini-4-neon-low", json!([user("beta q1")])),
        "SYS_ONE",
    );
    let r_sys1 = run_once(&ctx.bridge, &b_sys1).await.expect("beta t1");
    let n_after_beta1 = ctx.new_session_count();
    assert_eq!(n_after_beta1, n_before + 1);
    let b_sys2 = with_system(
        chat_body(
            "gemini-4-neon-low",
            json!([user("beta q1"), model_text(&r_sys1.text), user("beta q2")]),
        ),
        "SYS_TWO",
    );
    run_once(&ctx.bridge, &b_sys2).await.expect("beta t2");
    assert_eq!(
        ctx.new_session_count(),
        n_after_beta1 + 1,
        "系统提示词改变应新建会话"
    );
    let sys_sent = ctx.last_prompt_text();
    assert!(sys_sent.contains("<conversation_history>"));
    assert!(sys_sent.contains("beta q1") && sys_sent.contains("beta q2"));

    // 3) 工具清单改变 -> 新建会话并重放完整历史。
    let n_before = ctx.new_session_count();
    let b_tool2 = with_tools(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user("beta q1"),
                model_text(&r_sys1.text),
                user("beta q3 with tools")
            ]),
        ),
        &["calc"],
    );
    run_once(&ctx.bridge, &b_tool2)
        .await
        .expect("tools changed");
    assert_eq!(
        ctx.new_session_count(),
        n_before + 1,
        "工具清单改变应新建会话"
    );
    let tool_sent = ctx.last_prompt_text();
    assert!(tool_sent.contains("<conversation_history>"));
    assert!(tool_sent.contains("beta q3 with tools"));
    assert!(b_tool2["request"]["tools"].is_array());

    ctx.shutdown().await;
}

#[tokio::test]
async fn tool_roundtrip_two_calls_per_turn_and_usage_delta() {
    let ctx = new_bridge().await;
    let prompt1 = format!(
        "weather for two cities {} {}",
        call_marker("get_weather", json!({"city": "Paris"})),
        call_marker("get_weather", json!({"city": "Oslo"}))
    );
    let body1 = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&prompt1)])),
        &["get_weather"],
    );

    let r1 = run_stream(&ctx.bridge, &body1)
        .await
        .expect("第一轮工具调用");
    assert_eq!(r1.calls.len(), 1);
    assert_eq!(r1.calls[0]["name"], "get_weather");
    assert_eq!(r1.calls[0]["args"]["city"], "Paris");
    assert_eq!(r1.finish.as_deref(), Some("STOP"));
    assert_eq!(
        r1.usage,
        json!({
            "promptTokenCount": 110,
            "candidatesTokenCount": 15,
            "thoughtsTokenCount": 5,
            "cachedContentTokenCount": 10,
            "totalTokenCount": 130
        })
    );
    let n_sessions = ctx.new_session_count();

    let id1 = r1.calls[0]["id"].clone();
    let model_part1 = fc_part(&id1, "get_weather", &r1.calls[0]["args"]);
    let mut turns2 = vec![
        user(&prompt1),
        json!({"role": "model", "parts": [model_part1]}),
        json!({"role": "user", "parts": [fr_part(&id1, "get_weather", "sunny in Paris")]}),
    ];
    let body2 = with_tools(
        chat_body("gemini-4-neon-low", json!(turns2)),
        &["get_weather"],
    );

    let r2 = run_stream(&ctx.bridge, &body2)
        .await
        .expect("第二个工具调用");
    assert_eq!(r2.calls.len(), 1);
    assert_eq!(r2.calls[0]["name"], "get_weather");
    assert_eq!(r2.calls[0]["args"]["city"], "Oslo");
    assert_ne!(r2.calls[0]["id"], id1, "同名工具的两次调用应有不同 call id");
    assert_eq!(r2.finish.as_deref(), Some("STOP"));
    assert_eq!(
        r2.usage,
        json!({
            "promptTokenCount": 70,
            "candidatesTokenCount": 12,
            "thoughtsTokenCount": 3,
            "cachedContentTokenCount": 10,
            "totalTokenCount": 85
        }),
        "第二次响应应报告增量用量"
    );

    let id2 = r2.calls[0]["id"].clone();
    turns2.push(
        json!({"role": "model", "parts": [fc_part(&id2, "get_weather", &r2.calls[0]["args"])]}),
    );
    turns2.push(json!({"role": "user", "parts": [fr_part(&id2, "get_weather", "rainy in Oslo")]}));
    let body3 = with_tools(
        chat_body("gemini-4-neon-low", json!(turns2)),
        &["get_weather"],
    );

    let r3 = run_stream(&ctx.bridge, &body3)
        .await
        .expect("工具结果后的最终回答");
    assert!(r3.calls.is_empty());
    assert!(r3.text.contains("sunny in Paris") && r3.text.contains("rainy in Oslo"));
    assert_eq!(r3.finish.as_deref(), Some("STOP"));
    assert_eq!(
        r3.usage,
        json!({
            "promptTokenCount": 55,
            "candidatesTokenCount": 11,
            "thoughtsTokenCount": 4,
            "cachedContentTokenCount": 5,
            "totalTokenCount": 70
        }),
        "第三次响应应报告增量用量"
    );
    assert_eq!(
        ctx.new_session_count(),
        n_sessions,
        "工具往返应复用同一会话"
    );

    let mcp_results: Vec<Value> = ctx
        .log()
        .into_iter()
        .filter(|v| v["dir"] == "mcp_result")
        .collect();
    assert_eq!(mcp_results.len(), 2);
    assert!(mcp_results.iter().all(|v| v["isError"] == false));

    ctx.shutdown().await;
}

#[tokio::test]
async fn new_user_message_while_tool_suspended_cancels_old_session() {
    let ctx = new_bridge().await;
    let prompt1 = format!("please {}", call_marker("do_work", json!({"step": 1})));
    let body1 = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&prompt1)])),
        &["do_work"],
    );
    let r1 = run_stream(&ctx.bridge, &body1).await.expect("挂起工具调用");
    assert_eq!(r1.calls.len(), 1);
    let id1 = r1.calls[0]["id"].clone();
    let old_sid = ctx.last_prompt_session();

    // 客户端跳过工具结果直接发新消息（历史里带着旧的 functionCall）。
    let body2 = with_tools(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user(&prompt1),
                json!({"role": "model", "parts": [fc_part(&id1, "do_work", &r1.calls[0]["args"])]}),
                user("ignore that tool and just say hi")
            ]),
        ),
        &["do_work"],
    );
    let r2 = run_stream(&ctx.bridge, &body2)
        .await
        .expect("新消息应正常完成");
    assert!(r2.calls.is_empty(), "新消息应直接文本回答而非重复工具");
    assert!(r2.text.contains("ignore that tool and just say hi"));
    let new_sid = ctx.last_prompt_session();
    assert_ne!(new_sid, old_sid);

    // 旧会话应被取消并关闭。
    let sid_for_check = old_sid.clone();
    wait_until(
        Duration::from_secs(4),
        "旧会话收到 session/cancel 与 session/close",
        || {
            let calls = ctx.calls_of("session/cancel");
            let has_cancel = calls
                .iter()
                .any(|v| v["params"]["sessionId"] == sid_for_check);
            let closes = ctx.calls_of("session/close");
            let has_close = closes
                .iter()
                .any(|v| v["params"]["sessionId"] == sid_for_check);
            (has_cancel && has_close).then_some(Value::Bool(true))
        },
    )
    .await;

    ctx.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_same_history_requests_do_not_interfere() {
    let ctx = new_bridge().await;
    let sys = "shared system";
    let seed = with_system(
        chat_body("gemini-4-neon-low", json!([user("shared seed")])),
        sys,
    );
    let r_seed = run_once(&ctx.bridge, &seed).await.expect("seed turn");
    let n_after_seed = ctx.new_session_count();

    let b_a = with_system(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user("shared seed"),
                model_text(&r_seed.text),
                user("alpha branch only")
            ]),
        ),
        sys,
    );
    let b_b = with_system(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user("shared seed"),
                model_text(&r_seed.text),
                user("beta branch only")
            ]),
        ),
        sys,
    );

    let bridge_a = Arc::clone(&ctx.bridge);
    let bridge_b = Arc::clone(&ctx.bridge);
    let ha = tokio::spawn(async move { run_once(&bridge_a, &b_a).await });
    let hb = tokio::spawn(async move { run_once(&bridge_b, &b_b).await });
    let a = ha.await.unwrap().expect("branch A 成功");
    let b = hb.await.unwrap().expect("branch B 成功");

    assert!(
        a.text.ends_with("]: alpha branch only"),
        "A 串扰: {}",
        a.text
    );
    assert!(
        b.text.ends_with("]: beta branch only"),
        "B 串扰: {}",
        b.text
    );
    assert!(!a.text.contains("beta branch") && !b.text.contains("alpha branch"));
    assert_eq!(a.usage["promptTokenCount"], 120);
    assert_eq!(b.usage["promptTokenCount"], 120);
    // 一个复用 idle 会话，另一个并发冲突新建会话；两个请求都成功且不串历史。
    assert_eq!(ctx.new_session_count(), n_after_seed + 1);

    ctx.shutdown().await;
}

#[tokio::test]
async fn dropping_stream_cancels_and_closes_session() {
    let ctx = new_bridge().await;
    let body = chat_body("gemini-4-neon-low", json!([user("start [HOLD] stream")]));

    let stream = ctx.bridge.generate(&body).await.expect("首个事件后返回流");
    let sid = ctx.last_prompt_session();
    assert!(!sid.is_empty());
    drop(stream);

    let sid_check = sid.clone();
    wait_until(
        Duration::from_secs(4),
        "丢弃流后收到 cancel 和 close",
        || {
            let has_cancel = ctx
                .calls_of("session/cancel")
                .iter()
                .any(|v| v["params"]["sessionId"] == sid_check);
            let has_close = ctx
                .calls_of("session/close")
                .iter()
                .any(|v| v["params"]["sessionId"] == sid_check);
            (has_cancel && has_close).then_some(Value::Bool(true))
        },
    )
    .await;

    // 进程本身没有被杀，后续请求仍可正常进行。
    let next = run_once(
        &ctx.bridge,
        &chat_body("gemini-4-neon-low", json!([user("after drop")])),
    )
    .await
    .expect("后续请求正常");
    assert!(next.text.contains("after drop"));

    ctx.shutdown().await;
}

#[tokio::test]
async fn pre_first_event_errors_and_unauthenticated() {
    let ctx = new_bridge().await;

    for code in [429u16, 400u16] {
        let body = chat_body(
            "gemini-4-neon-low",
            json!([user(&format!("trigger [UPSTREAM_ERR:{code}]"))]),
        );
        match ctx.bridge.generate(&body).await {
            Ok(_) => panic!("code {code} 应返回 Err"),
            Err(e) => {
                assert_eq!(e.status, code, "错误状态码不符: {e}");
                assert!(e.message.contains(&code.to_string()));
            }
        }
        let err_once = ctx
            .bridge
            .generate_once(&body)
            .await
            .expect_err("generate_once 同样应在首事件前报错");
        assert_eq!(err_once.status, code);
    }
    ctx.shutdown().await;

    // 未登录场景需要独立 Bridge 目录与全新进程。
    let ctx401 = new_bridge().await;
    std::fs::write(
        ctx401.work.join("fake_acp_control.json"),
        serde_json::to_vec(&json!({"fail_session_new": true, "fail_session_new_code": -32000}))
            .unwrap(),
    )
    .unwrap();

    let st = ctx401.bridge.status().await;
    assert!(
        !st.logged_in,
        "未登录时 status.logged_in 应为 false: {st:?}"
    );
    assert!(
        st.error
            .as_deref()
            .is_some_and(|m| m.contains("acp --login")),
        "未登录时 status.error 应含登录命令: {st:?}"
    );

    let body = chat_body("gemini-4-neon-low", json!([user("hi")]));
    match ctx401.bridge.generate(&body).await {
        Ok(_) => panic!("未登录应返回 Err"),
        Err(e) => {
            assert_eq!(e.status, 401, "未登录应映射 401: {e}");
            assert!(
                e.message.contains("acp --login --gemini-dir"),
                "401 消息应含登录命令: {}",
                e.message
            );
        }
    }
    ctx401.shutdown().await;
}

#[tokio::test]
async fn restart_after_crash_and_replay_suspended_session() {
    let ctx = new_bridge().await;

    let b1 = chat_body("gemini-4-neon-low", json!([user("before crash question")]));
    let r1 = run_once(&ctx.bridge, &b1).await.expect("崩溃前首轮成功");
    let first_pid = last_fake_pid(&ctx);
    let n_sessions = ctx.new_session_count();

    crash_fake_agent(&ctx).await;

    // 下一个请求自动重启新进程，且旧 idle 会话不可用时重放历史成功。
    let b2 = chat_body(
        "gemini-4-neon-low",
        json!([
            user("before crash question"),
            model_text(&r1.text),
            user("after crash new question")
        ]),
    );
    let r2 = run_once(&ctx.bridge, &b2)
        .await
        .expect("崩溃后应自动重启成功");
    assert!(r2.text.contains("after crash new question"));
    let second_pid = last_fake_pid(&ctx);
    assert_ne!(first_pid, second_pid, "应启动新的 fake_acp 进程");
    assert!(ctx.new_session_count() > n_sessions);

    // 工具挂起时进程崩溃，客户端带回结果后走重放。
    let crash_tool_prompt = format!("crash tool {}", call_marker("do_work", json!({"k": 1})));
    let b3 = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&crash_tool_prompt)])),
        &["do_work"],
    );
    let r3 = run_stream(&ctx.bridge, &b3)
        .await
        .expect("挂起工具发起成功");
    assert_eq!(r3.calls.len(), 1);
    let call_id = r3.calls[0]["id"].clone();
    let session_before_crash = ctx.last_prompt_session();

    crash_fake_agent(&ctx).await;

    let b4 = with_tools(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user(&crash_tool_prompt),
                json!({"role": "model", "parts": [fc_part(&call_id, "do_work", &r3.calls[0]["args"])]}),
                json!({"role": "user", "parts": [fr_part(&call_id, "do_work", "CRASH_RESULT_PAYLOAD_42")]})
            ]),
        ),
        &["do_work"],
    );
    let r4 = run_once(&ctx.bridge, &b4)
        .await
        .expect("崩溃恢复后重放应成功");
    assert!(
        r4.text.contains("CRASH_RESULT_PAYLOAD_42") || r4.text.contains("crash tool"),
        "重放应包含历史与工具结果: text={:?} calls={:?} finish={:?} last_sent={:?}",
        r4.text,
        r4.calls,
        r4.finish,
        ctx.last_prompt_text()
    );
    assert_ne!(last_fake_pid(&ctx), second_pid, "重放由恢复后的新进程执行");
    let replay_prompts: Vec<String> = ctx
        .prompts()
        .iter()
        .map(prompt_text)
        .filter(|t| t.contains("<conversation_history>") && t.contains("CRASH_RESULT_PAYLOAD_42"))
        .collect();
    assert!(
        !replay_prompts.is_empty(),
        "应找到包含工具结果的完整重放 prompt"
    );
    let sid_after = ctx.last_prompt_session();
    assert_ne!(sid_after, session_before_crash);

    ctx.shutdown().await;
}

#[tokio::test]
async fn switch_model_and_effort_uses_set_config_only() {
    let ctx = new_bridge().await;

    let b1 = chat_body("gemini-4-neon-low", json!([user("switch base q1")]));
    let r1 = run_once(&ctx.bridge, &b1).await.expect("t1");
    let sid = ctx.last_prompt_session();
    let n_sessions = ctx.new_session_count();
    let n_cfg_after_t1 = ctx.calls_of("session/set_config_option").len();

    // 换模型（claude）+ 档位 medium。
    let mut b2 = chat_body(
        "claude-sonnet-5-5",
        json!([
            user("switch base q1"),
            model_text(&r1.text),
            user("switch q2")
        ]),
    );
    b2["request"]["generationConfig"] = json!({"thinkingConfig": {"thinkingLevel": "MEDIUM"}});
    let r2 = run_once(&ctx.bridge, &b2).await.expect("换模型 t2");
    assert!(r2.text.contains("claude-sonnet-5-5") && r2.text.contains("medium"));
    assert_eq!(
        ctx.new_session_count(),
        n_sessions,
        "切模型不应新建 session/new"
    );
    assert_eq!(ctx.last_prompt_session(), sid, "仍是同一会话");

    let cfg_after_t2 = ctx.calls_of("session/set_config_option");
    assert_eq!(
        cfg_after_t2.len(),
        n_cfg_after_t1 + 2,
        "应设置 model 和 thought_level"
    );
    assert!(cfg_after_t2.iter().all(|v| v["params"]["sessionId"] == sid));
    assert!(
        cfg_after_t2
            .iter()
            .any(|v| v["params"]["configId"] == "model"
                && v["params"]["value"] == "claude-sonnet-5-5")
    );
    assert!(cfg_after_t2
        .iter()
        .any(|v| v["params"]["configId"] == "thought_level" && v["params"]["value"] == "medium"));

    // 模型不变、档位也不变 -> 不再发 set_config_option。
    let r2_hist = b2["request"]["contents"].clone();
    let mut b3_turns: Vec<Value> = r2_hist.as_array().unwrap().clone();
    b3_turns.push(model_text(&r2.text));
    b3_turns.push(user("switch q3 same model and level"));
    let mut b3 = chat_body("claude-sonnet-5-5-medium", json!(b3_turns.clone()));
    b3["request"]["generationConfig"] = json!({"thinkingConfig": {"thinkingLevel": "MEDIUM"}});

    let n_cfg = ctx.calls_of("session/set_config_option").len();
    let r3 = run_once(&ctx.bridge, &b3).await.expect("同档位 t3");
    assert_eq!(
        ctx.calls_of("session/set_config_option").len(),
        n_cfg,
        "模型与档位未变时不应重复 set_config_option"
    );
    assert_eq!(ctx.new_session_count(), n_sessions);

    // 同模型换思考档位（后缀不变模型族，thought_level 变 high）仍复用会话。
    let mut b4_turns: Vec<Value> = b3_turns.clone();
    b4_turns.push(model_text(&r3.text));
    b4_turns.push(user("switch q4 to high"));
    let mut b4 = chat_body("claude-sonnet-5-5", json!(b4_turns));
    b4["request"]["generationConfig"] = json!({"thinkingConfig": {"thinkingLevel": "HIGH"}});
    let r4 = run_once(&ctx.bridge, &b4).await.expect("换档位 t4");
    assert!(r4.text.contains("claude-sonnet-5-5|high"));
    assert_eq!(ctx.new_session_count(), n_sessions, "换档位仍复用会话");
    let cfg_after_t4 = ctx.calls_of("session/set_config_option");
    assert_eq!(cfg_after_t4.len(), n_cfg + 2);
    assert!(
        cfg_after_t4.last().unwrap()["params"]["value"] == "high"
            || cfg_after_t4[cfg_after_t4.len() - 2]["params"]["value"] == "high"
    );

    ctx.shutdown().await;
}

#[tokio::test]
async fn null_tool_args_same_name_and_1mb_unicode_roundtrip() {
    let ctx = new_bridge().await;

    // 1) 工具参数为 null -> functionCall.args 为 {}。
    let p_null = format!("call null {}", call_marker("do_thing", Value::Null));
    let b_null = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&p_null)])),
        &["do_thing"],
    );
    let r_null = run_stream(&ctx.bridge, &b_null)
        .await
        .expect("null 参数工具");
    assert_eq!(r_null.calls.len(), 1);
    assert_eq!(r_null.calls[0]["args"], json!({}));

    // 2) 同名工具连续两次调用 + 1MB 中文/emoji 参数与结果原样往返。
    let mut big_in = String::from("起始🌟");
    while big_in.len() < 1024 * 1024 {
        big_in.push_str("中文内容🚀🌈é");
    }
    let mut big_out = String::from("返回🌟");
    while big_out.len() < 1024 * 1024 {
        big_out.push_str("工具回执🎉🍀é");
    }
    let args1 = json!({"text": big_in, "seq": 1});
    let args2 = json!({"text": "第二次参数中文🎯", "seq": 2});
    let p_two = format!(
        "two same tools {} {}",
        call_marker("echo_big", args1.clone()),
        call_marker("echo_big", args2.clone())
    );
    let base_body = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&p_two)])),
        &["echo_big"],
    );

    let t1 = run_stream(&ctx.bridge, &base_body)
        .await
        .expect("同名工具第一次");
    assert_eq!(t1.calls.len(), 1);
    assert_eq!(t1.calls[0]["name"], "echo_big");
    assert_eq!(t1.calls[0]["args"], args1, "1MB 中文 emoji 参数应原样到达");
    let cid1 = t1.calls[0]["id"].clone();

    let mut turns = vec![
        user(&p_two),
        json!({"role": "model", "parts": [fc_part(&cid1, "echo_big", &args1)]}),
        json!({"role": "user", "parts": [fr_part(&cid1, "echo_big", &big_out)]}),
    ];
    let b_next = with_tools(
        chat_body("gemini-4-neon-low", json!(turns.clone())),
        &["echo_big"],
    );
    let t2 = run_stream(&ctx.bridge, &b_next)
        .await
        .expect("同名工具第二次");
    assert_eq!(t2.calls.len(), 1);
    assert_eq!(t2.calls[0]["args"], args2);
    let cid2 = t2.calls[0]["id"].clone();
    assert_ne!(cid1, cid2);

    turns.push(json!({"role": "model", "parts": [fc_part(&cid2, "echo_big", &args2)]}));
    turns.push(json!({"role": "user", "parts": [fr_part(&cid2, "echo_big", "第二次结果✅")]}));
    let b_final = with_tools(chat_body("gemini-4-neon-low", json!(turns)), &["echo_big"]);
    let t3 = run_stream(&ctx.bridge, &b_final)
        .await
        .expect("同名工具收尾");
    assert!(t3.calls.is_empty() && t3.text.starts_with("TOOLS_DONE["));
    assert!(t3.text.ends_with("第二次结果✅]"));

    // 在 fake_acp 的 MCP HTTP 返回记录里验证 1MB 工具结果逐字节一致。
    let results: Vec<Value> = ctx
        .log()
        .into_iter()
        .filter(|v| v["dir"] == "mcp_result" && v["toolName"] == "echo_big")
        .collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["text"].as_str().unwrap(), big_out);
    assert_eq!(results[1]["text"], json!("第二次结果✅"));

    ctx.shutdown().await;
}

#[tokio::test]
async fn closed_session_mcp_endpoint_is_unregistered() {
    let ctx = new_bridge().await;

    let p = format!(
        "tool before close {}",
        call_marker("do_work", json!({"x": 1}))
    );
    let body = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&p)])),
        &["do_work"],
    );
    let r1 = run_stream(&ctx.bridge, &body).await.expect("工具挂起");
    assert_eq!(r1.calls.len(), 1);
    let id1 = r1.calls[0]["id"].clone();
    let sid = ctx.last_prompt_session();

    // 从 session/new 日志里找到该会话对应的 MCP 端点信息。
    let mcp_entry = ctx
        .calls_of("session/new")
        .into_iter()
        .rfind(|v| {
            v["params"]["mcpServers"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        })
        .expect("应有带 MCP 的 session/new");
    let server = &mcp_entry["params"]["mcpServers"][0];
    let url = server["url"].as_str().unwrap().to_string();
    let hname = server["headers"][0]["name"].as_str().unwrap().to_string();
    let hval = server["headers"][0]["value"].as_str().unwrap().to_string();

    let http = reqwest::Client::new();
    let before = http
        .post(&url)
        .header(&hname, &hval)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))
        .send()
        .await
        .expect("注销前请求 MCP");
    assert_eq!(before.status(), reqwest::StatusCode::OK);

    // 跳过工具结果发新消息使旧会话关闭，而 Bridge 与其 MCP 服务继续存活。
    let next_body = with_tools(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user(&p),
                json!({"role": "model", "parts": [fc_part(&id1, "do_work", &r1.calls[0]["args"])]}),
                user("new topic after tool skip")
            ]),
        ),
        &["do_work"],
    );
    let r2 = run_once(&ctx.bridge, &next_body).await.expect("新请求正常");
    assert!(r2.text.contains("new topic after tool skip"));

    let sid_check = sid.clone();
    wait_until(
        Duration::from_secs(4),
        "fake_acp 收到 session/close",
        || {
            let closed = ctx
                .calls_of("session/close")
                .iter()
                .any(|v| v["params"]["sessionId"] == sid_check);
            closed.then_some(Value::Bool(true))
        },
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    let last_status = loop {
        let status = http
            .post(&url)
            .header(&hname, &hval)
            .json(&json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {}}))
            .send()
            .await
            .map(|r| r.status())
            .unwrap_or(reqwest::StatusCode::INTERNAL_SERVER_ERROR);
        if status == reqwest::StatusCode::NOT_FOUND {
            break status;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "注销后旧 MCP 端点应返回 404，最后状态 {status}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(last_status, reqwest::StatusCode::NOT_FOUND);

    ctx.shutdown().await;
}

#[tokio::test]
async fn closed_tool_reply_replays_history_in_new_session() {
    let ctx = new_bridge().await;

    let marker = call_marker_value(&json!({
        "name": "do_work",
        "arguments": {"job": "disconnect-test"},
        "dropHttp": true
    }));
    let prompt1 = format!("start tool {marker}");
    let body1 = with_tools(
        chat_body("gemini-4-neon-low", json!([user(&prompt1)])),
        &["do_work"],
    );

    let r1 = run_stream(&ctx.bridge, &body1)
        .await
        .expect("工具调用应先到达客户端");
    assert_eq!(r1.calls.len(), 1);
    let id1 = r1.calls[0]["id"].clone();
    let old_sid = ctx.last_prompt_session();
    let n_sessions = ctx.new_session_count();

    // 等 fake_acp 主动断开工具 HTTP 连接，bridge 侧 reply Sender 随之关闭。
    wait_until(
        Duration::from_secs(4),
        "fake_acp 断开工具 HTTP 请求",
        || {
            let dropped = ctx
                .log()
                .into_iter()
                .any(|v| v["dir"] == "sys" && v["event"] == "dropped_tool_http");
            dropped.then_some(Value::Bool(true))
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    // 客户端随后带着工具结果回来：旧会话 reply 已关闭，必须新建会话并重放工具调用与结果，不能 502。
    let result_text = "TOOL_RESULT_AFTER_HTTP_DISCONNECT_99";
    let body2 = with_tools(
        chat_body(
            "gemini-4-neon-low",
            json!([
                user(&prompt1),
                json!({"role": "model", "parts": [fc_part(&id1, "do_work", &r1.calls[0]["args"])]}),
                json!({"role": "user", "parts": [fr_part(&id1, "do_work", result_text)]})
            ]),
        ),
        &["do_work"],
    );
    let r2 = run_once(&ctx.bridge, &body2)
        .await
        .expect("agy 先断开工具 HTTP 后带结果回来应走重放成功而不是报错");
    assert!(
        r2.text.contains(result_text),
        "重放后的响应应包含重放历史中的工具结果: {}",
        r2.text
    );
    assert_eq!(ctx.new_session_count(), n_sessions + 1, "必须新建会话");
    let new_sid = ctx.last_prompt_session();
    assert_ne!(new_sid, old_sid);

    let sent = ctx.last_prompt_text();
    assert!(
        sent.contains("<conversation_history>"),
        "应走完整重放: {sent}"
    );
    assert!(
        sent.contains("[assistant called tool do_work]"),
        "重放应含工具调用: {sent}"
    );
    assert!(sent.contains(result_text), "重放应含工具结果: {sent}");

    ctx.shutdown().await;
}

#[tokio::test]
async fn resolve_model_family_level_and_not_found() {
    let ctx = new_bridge().await;

    assert_eq!(
        ctx.bridge.resolve_model("gemini-4-neon").await.unwrap(),
        "gemini-4-neon-high"
    );
    assert_eq!(
        ctx.bridge.resolve_model("gemini-4-neon-low").await.unwrap(),
        "gemini-4-neon-low"
    );
    assert_eq!(
        ctx.bridge
            .resolve_model("gemini-4-neon-xhigh")
            .await
            .unwrap(),
        "gemini-4-neon-xhigh"
    );
    assert_eq!(
        ctx.bridge.resolve_model("claude-sonnet-5-5").await.unwrap(),
        "claude-sonnet-5-5-high"
    );
    assert_eq!(
        ctx.bridge
            .resolve_model("claude-sonnet-5-5-medium")
            .await
            .unwrap(),
        "claude-sonnet-5-5-medium"
    );

    for missing in ["not-a-real-model-xyz", "gpt-4o", "gemini-9-ultra"] {
        let err = ctx
            .bridge
            .resolve_model(missing)
            .await
            .expect_err("不存在的模型应返回 404");
        assert_eq!(err.status, 404, "{missing} 应 404: {err}");
    }

    ctx.shutdown().await;
}
