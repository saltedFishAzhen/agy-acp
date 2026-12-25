//! ACP 上游端到端回归：启动真实的 `antigravity-server`，由本测试程序自己扮演 `agy`。
//!
//! 覆盖环境变量开关、启动顺序、鉴权、选号、模型路由和四种协议；
//! 数据目录里没有任何账号，请求若误走 OAuth 账号池必然失败。

#[path = "../crates/acp-bridge/examples/fake_acp.rs"]
mod fake_acp;
#[path = "../crates/acp-bridge/examples/fake_media.rs"]
mod fake_media;

use base64::Engine as _;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const KEY: &str = "sk-acp-regression";
const MODEL: &str = "gemini-4-neon";

fn main() {
    if std::env::args().nth(1).as_deref() == Some("acp") {
        // 图片走独立的代理定义，由另一个假实现应答
        if std::env::args().any(|arg| arg == "media_image") {
            fake_media::main();
        } else {
            fake_acp::main();
        }
        return;
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let whole = async {
            tokio::join!(
                serves_every_protocol(),
                prompt_rewrite_rules_reach_agy(),
                reports_failures_explicitly()
            );
        };
        tokio::time::timeout(Duration::from_secs(120), whole)
            .await
            .expect("ACP regression suite timed out");
    });
    println!("acp_upstream: ok");
}

struct Gateway {
    _process: tokio::process::Child,
    _data: tempfile::TempDir,
    base: String,
    http: reqwest::Client,
}

impl Gateway {
    async fn start(agy: &Path, control: Option<Value>) -> Self {
        let data = tempfile::tempdir().unwrap();
        let work = data.path().join("acp").join("work");
        std::fs::create_dir_all(&work).unwrap();
        if let Some(control) = control {
            std::fs::write(work.join("fake_acp_control.json"), control.to_string()).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let process = tokio::process::Command::new(env!("CARGO_BIN_EXE_antigravity-server"))
            .args(["--port", &port.to_string(), "--host", "127.0.0.1"])
            .env("ABV_DATA_DIR", data.path())
            .env("ABV_ACP_ENABLED", "1")
            .env("ABV_AGY_PATH", agy)
            .env("ABV_API_KEY", KEY)
            .env("ABV_AUTH_MODE", "all_except_health")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let gateway = Self {
            _process: process,
            _data: data,
            base: format!("http://127.0.0.1:{port}"),
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap(),
        };
        for _ in 0..300 {
            // 管理接口先可用，反代服务随后才启用；两者都就绪才算启动完成
            if gateway.get("/api/proxy/acp/status").await.0 == 200
                && !gateway
                    .get("/v1/models")
                    .await
                    .1
                    .contains("Proxy service is currently disabled")
            {
                return gateway;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("gateway did not start");
    }

    /// 假 agy 逐条记录收到的消息。
    fn received_by_agy(&self) -> String {
        let work = self._data.path().join("acp").join("work");
        std::fs::read_to_string(work.join("fake_acp.jsonl")).unwrap()
    }

    async fn get(&self, path: &str) -> (u16, String) {
        Self::read(self.http.get(format!("{}{path}", self.base))).await
    }

    async fn post(&self, path: &str, body: Value) -> (u16, String) {
        Self::read(self.http.post(format!("{}{path}", self.base)).json(&body)).await
    }

    async fn read(request: reqwest::RequestBuilder) -> (u16, String) {
        let request = request.bearer_auth(KEY).header("x-api-key", KEY);
        match request.send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                (status, response.text().await.unwrap_or_default())
            }
            Err(e) => (0, e.to_string()),
        }
    }
}

fn parse((status, body): (u16, String)) -> Value {
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"))
}

fn assert_contains(text: &str, expected: &str) {
    assert!(text.contains(expected), "missing {expected:?} in: {text}");
}

async fn serves_every_protocol() {
    let gateway = Gateway::start(&std::env::current_exe().unwrap(), None).await;

    let status = parse(gateway.get("/api/proxy/acp/status").await);
    assert_eq!(status["enabled"], true);
    assert_eq!(status["logged_in"], true);
    assert_eq!(status["agy_version"], "1.6.4");

    let models = parse(gateway.get("/v1/models").await).to_string();
    assert_contains(&models, "gemini-4-neon");
    assert_contains(&models, "claude-sonnet-5-5");

    let ask = |text: &str| json!([{"role": "user", "content": text}]);
    let native = format!("/v1beta/models/{MODEL}-xhigh:generateContent");
    let (claude, chat, responses, gemini) = tokio::join!(
        gateway.post(
            "/v1/messages",
            json!({"model": "claude-sonnet-5-5-low", "max_tokens": 1024, "messages": ask("via claude")}),
        ),
        gateway.post(
            "/v1/chat/completions",
            json!({"model": MODEL, "reasoning_effort": "low", "stream": true, "messages": ask("via chat")}),
        ),
        gateway.post(
            "/v1/responses",
            json!({"model": MODEL, "reasoning": {"effort": "medium"}, "input": "via responses"}),
        ),
        gateway.post(
            &native,
            json!({"contents": [{"role": "user", "parts": [{"text": "via gemini"}]}]}),
        ),
    );
    let claude = parse(claude).to_string();
    assert_contains(&claude, "claude-sonnet-5-5|low");
    assert_contains(&claude, "via claude");
    assert_eq!(chat.0, 200, "{}", chat.1);
    assert_contains(&chat.1, "via chat");
    assert_contains(&chat.1, "|low");
    let responses = parse(responses).to_string();
    assert_contains(&responses, "gemini-4-neon|medium");
    assert_contains(&responses, "via responses");
    let gemini = parse(gemini).to_string();
    assert_contains(&gemini, "gemini-4-neon|xhigh");

    client_tools_round_trip(&gateway).await;

    let image =
        json!({"prompt": "a red circle", "size": "1024x1024", "response_format": "b64_json"});
    let image = parse(gateway.post("/v1/images/generations", image).await);
    assert!(
        image["data"][0]["b64_json"]
            .as_str()
            .is_some_and(|d| !d.is_empty()),
        "{image}"
    );

    let count = parse(
        gateway
            .post(
                &format!("/v1beta/models/{MODEL}:countTokens"),
                json!({"contents": [{"role": "user", "parts": [{"text": "count these tokens"}]}]}),
            )
            .await,
    );
    assert!(count["totalTokens"].as_u64().unwrap() > 0, "{count}");

    let warmup = |model: &str| json!({"email": "", "model": model});
    let ok = parse(gateway.post("/internal/warmup", warmup(MODEL)).await);
    assert_eq!(ok["success"], true, "{ok}");
    let missing = gateway
        .post("/internal/warmup", warmup("no-such-model"))
        .await;
    assert_eq!(missing.0, 404, "{}", missing.1);

    let missing = gateway
        .post(
            "/v1/messages",
            json!({"model": "no-such-model", "max_tokens": 16, "messages": ask("hi")}),
        )
        .await;
    assert_eq!(missing.0, 404, "{}", missing.1);
    rate_limits_are_returned_at_once(&gateway).await;
}

/// 用户的提示词改写规则必须作用于每种协议真正发给 agy 的系统提示词。
async fn prompt_rewrite_rules_reach_agy() {
    let gateway = Gateway::start(&std::env::current_exe().unwrap(), None).await;
    let mut config = parse(gateway.get("/api/config").await);
    config["proxy"]["prompt_rewrite"]["enabled"] = json!(true);
    config["proxy"]["prompt_rewrite"]["rules"] = json!([{
        "id": "regression", "pattern": "LegacyBanner", "replacement": "NeutralBanner",
        "scope": "prompt", "enabled": true
    }]);
    let saved = gateway.post("/api/config", json!({"config": config})).await;
    assert_eq!(saved.0, 200, "{}", saved.1);

    let system = |tag: &str| format!("{tag} LegacyBanner: answer briefly.");
    let native = format!("/v1beta/models/{MODEL}:generateContent");
    let requests = [
        (
            "via-claude",
            "/v1/messages",
            json!({"model": MODEL, "max_tokens": 64,
            "system": system("via-claude"), "messages": [{"role": "user", "content": "hi"}]}),
        ),
        (
            "via-chat",
            "/v1/chat/completions",
            json!({"model": MODEL, "messages": [
            {"role": "system", "content": system("via-chat")}, {"role": "user", "content": "hi"}]}),
        ),
        (
            "via-responses",
            "/v1/responses",
            json!({"model": MODEL,
            "instructions": system("via-responses"), "input": "hi"}),
        ),
        (
            "via-gemini",
            native.as_str(),
            json!({
            "systemInstruction": {"parts": [{"text": system("via-gemini")}]},
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}]}),
        ),
    ];
    for (tag, path, body) in requests {
        let (status, reply) = gateway.post(path, body).await;
        assert_eq!(status, 200, "{path}: {reply}");
        let received = gateway.received_by_agy();
        assert_contains(&received, &format!("{tag} NeutralBanner"));
        assert!(
            !received.contains("LegacyBanner"),
            "{path}: rule not applied"
        );
    }
}

/// 单账号限流时重试没有意义，网关不得退避后再试。
async fn rate_limits_are_returned_at_once(gateway: &Gateway) {
    let text = "[UPSTREAM_ERR:429]";
    let messages = json!([{"role": "user", "content": text}]);
    let native = format!("/v1beta/models/{MODEL}:generateContent");
    let requests = [
        (
            "/v1/messages",
            json!({"model": MODEL, "max_tokens": 16, "messages": messages}),
        ),
        (
            "/v1/chat/completions",
            json!({"model": MODEL, "messages": messages}),
        ),
        ("/v1/responses", json!({"model": MODEL, "input": text})),
        (
            native.as_str(),
            json!({"contents": [{"role": "user", "parts": [{"text": text}]}]}),
        ),
    ];
    for (path, body) in requests {
        let started = std::time::Instant::now();
        let (status, reply) = gateway.post(path, body).await;
        assert_eq!(status, 429, "{path}: {reply}");
        assert_contains(&reply, "simulated upstream 429");
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(2), "{path} took {elapsed:?}");
    }
}

/// 工具由客户端执行，结果通过第二个 HTTP 请求送回同一轮。
async fn client_tools_round_trip(gateway: &Gateway) {
    let call = json!({"name": "lookup", "arguments": {"city": "Paris"}}).to_string();
    let call = base64::engine::general_purpose::STANDARD.encode(call);
    let question = json!({"role": "user", "content": format!("[[TOOL_CALL_B64:{call}]]")});
    let tools = json!([{
        "name": "lookup",
        "description": "Look up a city",
        "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}
    }]);
    let request = |messages: Value| json!({"model": MODEL, "max_tokens": 1024, "tools": tools.clone(), "messages": messages});
    let first = parse(
        gateway
            .post("/v1/messages", request(json!([question])))
            .await,
    );
    assert_eq!(first["stop_reason"], "tool_use", "{first}");
    let blocks = first["content"].as_array().unwrap();
    let tool_use = blocks.iter().find(|b| b["type"] == "tool_use").unwrap();
    assert_eq!(tool_use["name"], "lookup");
    assert_eq!(tool_use["input"]["city"], "Paris");

    let result = json!({"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tool_use["id"], "content": "sunny, 21C"}
    ]});
    let messages = json!([question, {"role": "assistant", "content": blocks}, result]);
    let second = parse(gateway.post("/v1/messages", request(messages)).await).to_string();
    assert_contains(&second, "TOOLS_DONE[sunny, 21C]");
}

/// 登录失效或 agy 缺失时必须把原因告诉客户端，不得改走账号池。
async fn reports_failures_explicitly() {
    let ask =
        json!({"model": MODEL, "max_tokens": 16, "messages": [{"role": "user", "content": "hi"}]});

    let agy = std::env::current_exe().unwrap();
    let logged_out = Gateway::start(&agy, Some(json!({"fail_session_new": true}))).await;
    let status = parse(logged_out.get("/api/proxy/acp/status").await);
    assert_eq!(status["logged_in"], false);
    assert_contains(
        status["login_command"].as_str().unwrap(),
        "acp --login --gemini-dir",
    );
    let reply = logged_out.post("/v1/messages", ask.clone()).await;
    assert_eq!(reply.0, 401, "{}", reply.1);
    assert_contains(&reply.1, "agy is not logged in");

    let missing = Gateway::start(Path::new("agy-does-not-exist"), None).await;
    let reply = missing.post("/v1/messages", ask).await;
    assert_eq!(reply.0, 503, "{}", reply.1);
    assert_contains(&reply.1, "agy-does-not-exist");
}
