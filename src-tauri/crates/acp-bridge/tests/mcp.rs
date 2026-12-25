use acp_bridge::mcp::{McpEndpoint, McpServer, ToolCall, ToolDef, ToolResult};
use bytes::Bytes;
use futures::{Stream, StreamExt};
use serde_json::{json, Value};
use std::{collections::HashMap, pin::Pin, sync::Once, time::Duration};
use tokio::{sync::oneshot, time::timeout};

fn init_keepalive_env() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // 所有测试共用一个较短的保活间隔，避免任何用例真等 15 秒。
        std::env::set_var("ACP_BRIDGE_MCP_KEEPALIVE_MS", "50");
    });
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        // 禁用空闲连接复用，确保 drop 响应/客户端时立即关闭底层 TCP 连接。
        .pool_max_idle_per_host(0)
        .build()
        .expect("build reqwest client")
}

fn sample_tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "alpha".to_string(),
            description: "first tool".to_string(),
            input_schema: json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "type": "object",
                "properties": {"topic": {"type": "string"}},
                "required": ["topic"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "not_object".to_string(),
            description: "schema must fall back".to_string(),
            input_schema: json!({"type": "string", "minLength": 3}),
        },
        ToolDef {
            name: "null_schema".to_string(),
            description: "null schema".to_string(),
            input_schema: Value::Null,
        },
    ]
}

async fn post(
    client: &reqwest::Client,
    endpoint: &McpEndpoint,
    auth: Option<&str>,
    accept: Option<&str>,
    body: Value,
) -> reqwest::Response {
    let mut builder = client.post(&endpoint.url).json(&body);
    if let Some(key) = auth {
        builder = builder.header(&endpoint.header_name, key);
    }
    if let Some(accept) = accept {
        builder = builder.header(reqwest::header::ACCEPT, accept);
    }
    builder.send().await.expect("POST request failed")
}

async fn call_rpc(
    client: &reqwest::Client,
    endpoint: &McpEndpoint,
    method: &str,
    params: Value,
    id: Value,
) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let resp = post(client, endpoint, Some(&endpoint.header_value), None, body).await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    resp.json::<Value>().await.expect("valid JSON-RPC body")
}

type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>;

struct SseStream {
    stream: ByteStream,
    buf: String,
}

impl SseStream {
    fn new(resp: reqwest::Response) -> Self {
        Self {
            stream: Box::pin(resp.bytes_stream()),
            buf: String::new(),
        }
    }

    async fn next_frame(&mut self) -> Option<String> {
        loop {
            if let Some(pos) = self.buf.find("\n\n") {
                let frame: String = self.buf.drain(..pos + 2).collect();
                return Some(frame);
            }
            match self.stream.next().await {
                Some(Ok(chunk)) => self.buf.push_str(&String::from_utf8_lossy(&chunk)),
                Some(Err(err)) => panic!("SSE stream read error: {err}"),
                None => return None,
            }
        }
    }
}

fn frame_data(frame: &str) -> Option<Value> {
    let mut data_lines = Vec::new();
    for line in frame.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if data_lines.is_empty() {
        return None;
    }
    Some(serde_json::from_str(&data_lines.join("\n")).expect("valid SSE data JSON"))
}

/// 读取挂起调用直到最终 JSON-RPC 响应；返回 (响应, 期间的 progress 通知, 保活注释数)。
async fn read_call_result(resp: reqwest::Response) -> (Value, Vec<Value>, usize) {
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if content_type.contains("text/event-stream") {
        let mut sse = SseStream::new(resp);
        let mut notifications = Vec::new();
        let mut keepalives = 0_usize;
        while let Some(frame) = timeout(Duration::from_secs(5), sse.next_frame())
            .await
            .expect("timed out waiting for SSE frame")
        {
            if frame.contains(": keep-alive") || frame.contains(": connected") {
                keepalives += 1;
            }
            if let Some(msg) = frame_data(&frame) {
                if msg.get("method").and_then(Value::as_str) == Some("notifications/progress") {
                    notifications.push(msg);
                } else if msg.get("result").is_some() || msg.get("error").is_some() {
                    return (msg, notifications, keepalives);
                }
            }
        }
        panic!("SSE stream ended without final result message");
    }

    assert!(
        content_type.contains("application/json"),
        "content-type={content_type}"
    );
    let value = timeout(Duration::from_secs(5), resp.json::<Value>())
        .await
        .expect("timed out waiting for JSON response")
        .expect("decode JSON response");
    (value, Vec::new(), 0)
}

fn assert_tool_ok(resp: &Value, expected_text: &str) {
    let result = &resp["result"];
    assert_eq!(
        result["isError"],
        json!(false),
        "unexpected isError in {resp}"
    );
    let texts: Vec<&str> = result["content"]
        .as_array()
        .expect("content array")
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(
        texts.contains(&expected_text),
        "expected text {expected_text} in {resp}"
    );
}

fn assert_tool_error(resp: &Value) {
    let result = &resp["result"];
    assert_eq!(result["isError"], json!(true), "expected isError in {resp}");
    let has_text = result["content"]
        .as_array()
        .expect("content array")
        .iter()
        .filter_map(|c| c["text"].as_str())
        .any(|s| !s.is_empty());
    assert!(has_text, "expected explanatory text in {resp}");
}

#[tokio::test]
async fn handshake_methods_and_schema() {
    init_keepalive_env();
    let server = McpServer::start().await.expect("start MCP server");
    let (ep, _rx) = server.register(sample_tools());
    let client = http_client();

    for version in ["2025-11-25", "2025-06-18"] {
        let init = call_rpc(
            &client,
            &ep,
            "initialize",
            json!({
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"}
            }),
            json!(1),
        )
        .await;
        assert_eq!(init["id"], json!(1));
        assert_eq!(init["result"]["protocolVersion"], json!(version));
        assert!(init["result"]["capabilities"]["tools"].is_object());

        let resp = post(
            &client,
            &ep,
            Some(&ep.header_value),
            None,
            json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        )
        .await;
        assert_eq!(resp.status(), reqwest::StatusCode::ACCEPTED);

        let resp = post(
            &client,
            &ep,
            Some(&ep.header_value),
            None,
            json!({"jsonrpc": "2.0", "method": "notifications/roots/list_changed"}),
        )
        .await;
        assert_eq!(resp.status(), reqwest::StatusCode::ACCEPTED);

        let ping = call_rpc(&client, &ep, "ping", json!({}), json!("ping-1")).await;
        assert_eq!(ping["result"], json!({}));
    }

    let list = call_rpc(&client, &ep, "tools/list", json!({}), json!(2)).await;
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 3);
    assert_eq!(tools[0]["name"], json!("alpha"));
    assert_eq!(tools[0]["description"], json!("first tool"));
    assert_eq!(tools[0]["inputSchema"], sample_tools()[0].input_schema);
    let fallback = json!({"type": "object", "properties": {}});
    assert_eq!(tools[1]["inputSchema"], fallback);
    assert_eq!(tools[2]["inputSchema"], fallback);

    for method in ["server/discover", "completely/unknown"] {
        let unknown = call_rpc(&client, &ep, method, json!({}), json!(99)).await;
        assert_eq!(unknown["id"], json!(99));
        assert_eq!(unknown["error"]["code"], json!(-32601));
    }

    let raw_bad = client
        .post(&ep.url)
        .header(&ep.header_name, &ep.header_value)
        .body("{ this is not valid json")
        .send()
        .await
        .unwrap();
    assert_eq!(raw_bad.status(), reqwest::StatusCode::OK);
    let bad_val: Value = raw_bad.json().await.unwrap();
    assert_eq!(bad_val["error"]["code"], json!(-32700));

    let get = client
        .get(&ep.url)
        .header(&ep.header_name, &ep.header_value)
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);

    let delete = client
        .delete(&ep.url)
        .header(&ep.header_name, &ep.header_value)
        .send()
        .await
        .unwrap();
    assert_eq!(delete.status(), reqwest::StatusCode::OK);

    let unknown_path = client
        .post(format!("{}/mcp/nonexistent", root_of(&ep.url)))
        .header(&ep.header_name, &ep.header_value)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown_path.status(), reqwest::StatusCode::NOT_FOUND);

    server.shutdown().await;
}

fn root_of(url: &str) -> String {
    let parsed = reqwest::Url::parse(url).unwrap();
    format!("{}://{}", parsed.scheme(), parsed.host_str().unwrap())
        + &format!(":{}", parsed.port().unwrap())
}

#[tokio::test]
async fn auth_and_endpoint_isolation() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let server2 = McpServer::start().await.unwrap();
    let (ep_a, _rx_a) = server.register(vec![ToolDef {
        name: "tool_a".to_string(),
        description: "A".to_string(),
        input_schema: json!({"type": "object"}),
    }]);
    let (ep_b, _rx_b) = server.register(vec![ToolDef {
        name: "tool_b".to_string(),
        description: "B".to_string(),
        input_schema: json!({"type": "object"}),
    }]);
    let (ep_other_server, _rx_other) = server2.register(vec![]);

    for name in [
        &ep_a.server_name,
        &ep_b.server_name,
        &ep_other_server.server_name,
    ] {
        assert!(name.starts_with("gw_"), "server_name={name}");
        assert!(name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
    }
    let names = [
        ep_a.server_name.as_str(),
        ep_b.server_name.as_str(),
        ep_other_server.server_name.as_str(),
    ];
    for (i, a) in names.iter().enumerate() {
        for b in names.iter().skip(i + 1) {
            assert_ne!(a, b, "server names must be globally unique");
        }
    }
    assert_ne!(ep_a.url, ep_b.url);
    assert_ne!(ep_a.header_value, ep_b.header_value);

    let client = http_client();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});

    let no_auth = post(&client, &ep_a, None, None, ping.clone()).await;
    assert_eq!(no_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

    let bad_auth = post(&client, &ep_a, Some("wrong-secret"), None, ping.clone()).await;
    assert_eq!(bad_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

    let cross_b_to_a = post(&client, &ep_a, Some(&ep_b.header_value), None, ping.clone()).await;
    assert_eq!(cross_b_to_a.status(), reqwest::StatusCode::UNAUTHORIZED);

    let cross_a_to_b = post(&client, &ep_b, Some(&ep_a.header_value), None, ping.clone()).await;
    assert_eq!(cross_a_to_b.status(), reqwest::StatusCode::UNAUTHORIZED);

    let list_a = post(
        &client,
        &ep_a,
        Some(&ep_a.header_value),
        None,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .await
    .json::<Value>()
    .await
    .unwrap();
    let names_a: Vec<&str> = list_a["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names_a, vec!["tool_a"]);

    let list_b = post(
        &client,
        &ep_b,
        Some(&ep_b.header_value),
        None,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
    )
    .await
    .json::<Value>()
    .await
    .unwrap();
    let names_b: Vec<&str> = list_b["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names_b, vec!["tool_b"]);

    server.shutdown().await;
    server2.shutdown().await;
}

#[tokio::test]
async fn tool_arguments_and_large_body_passthrough() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(vec![ToolDef {
        name: "echo".to_string(),
        description: "echo args".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "big": {"type": "string"},
                "nested": {"type": "object"},
                "flag": {"type": "boolean"},
                "nothing": {"type": "null"}
            }
        }),
    }]);
    let client = http_client();

    let big_str = "x".repeat(3 * 1024 * 1024);
    let args = json!({
        "big": big_str,
        "nested": {"arr": [1, -2.5, "中文测试", {"k": true}]},
        "flag": false,
        "nothing": null
    });
    let expected_args = args.clone();

    let handler = tokio::spawn(async move {
        let call: ToolCall = timeout(Duration::from_secs(5), calls_rx.recv())
            .await
            .unwrap()
            .expect("received tool call");
        assert_eq!(call.name, "echo");
        assert_eq!(call.arguments, expected_args);
        call.reply
            .send(ToolResult {
                content: vec![json!({"type": "text", "text": "received-big-payload"})],
                is_error: false,
            })
            .unwrap();
    });

    let resp = post(
        &client,
        &ep,
        Some(&ep.header_value),
        Some("application/json"),
        json!({"jsonrpc": "2.0", "id": "big-1", "method": "tools/call", "params": {"name": "echo", "arguments": args}}),
    )
    .await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_tool_ok(&body, "received-big-payload");
    assert_eq!(body["id"], json!("big-1"));
    handler.await.unwrap();

    // 不存在的工具返回 -32602（即便 Accept 带 SSE 也直接返回 JSON 错误）。
    let unknown_tool = post(
        &client,
        &ep,
        Some(&ep.header_value),
        Some("application/json, text/event-stream"),
        json!({"jsonrpc": "2.0", "id": 77, "method": "tools/call", "params": {"name": "missing_tool", "arguments": {}}}),
    )
    .await;
    assert_eq!(unknown_tool.status(), reqwest::StatusCode::OK);
    let body: Value = unknown_tool.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!(-32602));

    server.shutdown().await;
}

#[tokio::test]
async fn sse_and_json_results() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(sample_tools());
    let client = http_client();

    // SSE：响应头必须在 reply 之前立即到达。
    let sse_call = tokio::spawn({
        let client = client.clone();
        let ep = ep.clone();
        async move {
            post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some("application/json, text/event-stream"),
                json!({
                    "jsonrpc": "2.0",
                    "id": 11,
                    "method": "tools/call",
                    "params": {"name": "alpha", "arguments": {"topic": "quantum"}}
                }),
            )
            .await
        }
    });

    let call = timeout(Duration::from_secs(5), calls_rx.recv())
        .await
        .expect("timeout receiving ToolCall")
        .expect("calls channel open");
    assert_eq!(call.name, "alpha");
    assert_eq!(call.arguments, json!({"topic": "quantum"}));

    let sse_resp = timeout(Duration::from_secs(2), sse_call)
        .await
        .expect("SSE headers must arrive immediately before reply")
        .unwrap();
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);
    assert!(sse_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));

    call.reply
        .send(ToolResult {
            content: vec![json!({"type": "text", "text": "sse-ok"})],
            is_error: false,
        })
        .unwrap();

    let (msg, _, _) = read_call_result(sse_resp).await;
    assert_eq!(msg["id"], json!(11));
    assert_tool_ok(&msg, "sse-ok");

    // 普通 JSON：Accept 不含 text/event-stream。
    let client_task = tokio::spawn({
        let client = client.clone();
        let ep = ep.clone();
        async move {
            let resp = post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some("application/json"),
                json!({
                    "jsonrpc": "2.0",
                    "id": 12,
                    "method": "tools/call",
                    "params": {"name": "alpha", "arguments": {"topic": "json"}}
                }),
            )
            .await;
            let ct = resp.headers()[reqwest::header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .to_string();
            (ct, resp.json::<Value>().await.unwrap())
        }
    });
    let call = timeout(Duration::from_secs(5), calls_rx.recv())
        .await
        .unwrap()
        .unwrap();
    call.reply
        .send(ToolResult {
            content: vec![json!({"type": "text", "text": "json-ok"})],
            is_error: false,
        })
        .unwrap();
    let (ct, body) = timeout(Duration::from_secs(5), client_task)
        .await
        .unwrap()
        .unwrap();
    assert!(ct.starts_with("application/json"), "ct={ct}");
    assert_eq!(body["id"], json!(12));
    assert_tool_ok(&body, "json-ok");

    server.shutdown().await;
}

#[tokio::test]
async fn sse_keepalive_and_progress() {
    init_keepalive_env();
    std::env::set_var("ACP_BRIDGE_MCP_KEEPALIVE_MS", "60");
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(sample_tools());
    let client = http_client();

    let client_task = tokio::spawn({
        let client = client.clone();
        let ep = ep.clone();
        async move {
            post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some("text/event-stream"),
                json!({
                    "jsonrpc": "2.0",
                    "id": "prog-call",
                    "method": "tools/call",
                    "params": {
                        "name": "alpha",
                        "arguments": {"topic": "slow"},
                        "_meta": {"progressToken": "token-xyz"}
                    }
                }),
            )
            .await
        }
    });

    let call = timeout(Duration::from_secs(5), calls_rx.recv())
        .await
        .unwrap()
        .unwrap();
    let sse_resp = timeout(Duration::from_secs(5), client_task)
        .await
        .unwrap()
        .unwrap();

    // 先读若干帧确认保活与递增 progress，再发送 reply。
    let mut sse = SseStream::new(sse_resp);
    let mut progresses = Vec::new();
    let mut saw_keepalive = false;
    timeout(Duration::from_secs(5), async {
        while progresses.len() < 3 {
            let frame = sse.next_frame().await.expect("SSE still open");
            if frame.contains(": keep-alive") {
                saw_keepalive = true;
            }
            if let Some(msg) = frame_data(&frame) {
                if msg["method"] == json!("notifications/progress") {
                    progresses.push(msg);
                }
            }
        }
    })
    .await
    .expect("received keepalive progress within 5s");

    assert!(saw_keepalive, "expected SSE keepalive comment frame");
    for msg in &progresses {
        assert_eq!(msg["params"]["progressToken"], json!("token-xyz"));
    }
    let p0 = progresses[0]["params"]["progress"].as_u64().unwrap();
    let p1 = progresses[1]["params"]["progress"].as_u64().unwrap();
    let p2 = progresses[2]["params"]["progress"].as_u64().unwrap();
    assert!(
        p0 < p1 && p1 < p2,
        "progress must increase: {p0}, {p1}, {p2}"
    );

    call.reply
        .send(ToolResult {
            content: vec![json!({"type": "text", "text": "after-progress"})],
            is_error: false,
        })
        .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            let frame = sse.next_frame().await.expect("stream yields final");
            if let Some(msg) = frame_data(&frame) {
                if msg.get("id").is_some() {
                    assert_eq!(msg["id"], json!("prog-call"));
                    assert_tool_ok(&msg, "after-progress");
                    break;
                }
            }
        }
        assert!(
            sse.next_frame().await.is_none(),
            "SSE stream closes after result"
        );
    })
    .await
    .expect("final SSE message received promptly");

    // 不带 progressToken 时只有保活，不应伪造 progress 通知。
    let mut call2_client = tokio::spawn({
        let client = client.clone();
        let ep = ep.clone();
        async move {
            let resp = post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some("text/event-stream"),
                json!({"jsonrpc": "2.0", "id": 901, "method": "tools/call", "params": {"name": "alpha", "arguments": {}}}),
            )
            .await;
            read_call_result(resp).await
        }
    });
    let call2 = timeout(Duration::from_secs(5), calls_rx.recv())
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(180)).await;
    call2
        .reply
        .send(ToolResult {
            content: vec![json!({"type": "text", "text": "no-progress"})],
            is_error: false,
        })
        .unwrap();
    let (msg2, notifications2, keepalive2) = timeout(Duration::from_secs(5), &mut call2_client)
        .await
        .unwrap()
        .unwrap();
    assert_tool_ok(&msg2, "no-progress");
    assert!(
        notifications2.is_empty(),
        "unexpected progress without token: {notifications2:?}"
    );
    assert!(keepalive2 > 0, "expected keepalive comments during wait");

    std::env::set_var("ACP_BRIDGE_MCP_KEEPALIVE_MS", "50");
    server.shutdown().await;
}

#[tokio::test]
async fn concurrent_calls_out_of_order() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(sample_tools());
    let client = http_client();

    let mut tasks = Vec::new();
    for i in 0..10_u64 {
        let client = client.clone();
        let ep = ep.clone();
        tasks.push(tokio::spawn(async move {
            let accept = if i % 2 == 0 {
                "text/event-stream"
            } else {
                "application/json"
            };
            let resp = post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some(accept),
                json!({
                    "jsonrpc": "2.0",
                    "id": 1000 + i,
                    "method": "tools/call",
                    "params": {"name": "alpha", "arguments": {"index": i}}
                }),
            )
            .await;
            (i, resp)
        }));
    }

    let mut pending = HashMap::new();
    for _ in 0..10 {
        let call = timeout(Duration::from_secs(5), calls_rx.recv())
            .await
            .expect("receive all concurrent calls")
            .unwrap();
        let index = call.arguments["index"].as_u64().unwrap();
        pending.insert(index, call);
    }
    assert_eq!(pending.len(), 10);

    let mut responses = HashMap::new();
    for i in (0..10_u64).rev() {
        let call = pending.remove(&i).unwrap();
        call.reply
            .send(ToolResult {
                content: vec![json!({"type": "text", "text": format!("done-{i}")})],
                is_error: false,
            })
            .unwrap();
    }

    for task in tasks {
        let (i, resp) = timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        responses.insert(i, read_call_result(resp).await.0);
    }
    assert_eq!(responses.len(), 10);
    for (i, body) in &responses {
        assert_eq!(body["id"], json!(1000 + i));
        assert_tool_ok(body, &format!("done-{i}"));
    }

    server.shutdown().await;
}

#[tokio::test]
async fn dropped_reply_and_dropped_receiver_finish_with_error() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(sample_tools());
    let client = http_client();

    for accept in ["text/event-stream", "application/json"] {
        let req = tokio::spawn({
            let client = client.clone();
            let ep = ep.clone();
            async move {
                post(
                    &client,
                    &ep,
                    Some(&ep.header_value),
                    Some(accept),
                    json!({"jsonrpc": "2.0", "id": 55, "method": "tools/call", "params": {"name": "alpha", "arguments": {}}}),
                )
                .await
            }
        });
        let call = timeout(Duration::from_secs(5), calls_rx.recv())
            .await
            .unwrap()
            .unwrap();
        drop(call); // 直接丢弃 reply sender。
        let resp = timeout(Duration::from_secs(5), req).await.unwrap().unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let (msg, _, _) = read_call_result(resp).await;
        assert_tool_error(&msg);
    }

    drop(calls_rx);
    for accept in ["text/event-stream", "application/json"] {
        let resp = post(
            &client,
            &ep,
            Some(&ep.header_value),
            Some(accept),
            json!({"jsonrpc": "2.0", "id": 56, "method": "tools/call", "params": {"name": "alpha", "arguments": {}}}),
        )
        .await;
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let (msg, _, _) = read_call_result(resp).await;
        assert_tool_error(&msg);
    }

    server.shutdown().await;
}

#[tokio::test]
async fn unregister_and_shutdown_terminate_pending() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep1, mut rx1) = server.register(sample_tools());
    let (ep2, mut rx2) = server.register(sample_tools());
    let client = http_client();

    let spawn_call = |ep: McpEndpoint, id: i64, accept: &'static str| {
        let client = client.clone();
        tokio::spawn(async move {
            let resp = post(
                &client,
                &ep,
                Some(&ep.header_value),
                Some(accept),
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "alpha", "arguments": {}}}),
            )
            .await;
            (resp.status(), read_call_result(resp).await.0)
        })
    };

    let task_sse = spawn_call(ep1.clone(), 1, "text/event-stream");
    let task_json = spawn_call(ep1.clone(), 2, "application/json");
    let task_other = spawn_call(ep2.clone(), 3, "application/json");

    let _c1 = timeout(Duration::from_secs(5), rx1.recv())
        .await
        .unwrap()
        .unwrap();
    let _c2 = timeout(Duration::from_secs(5), rx1.recv())
        .await
        .unwrap()
        .unwrap();
    let c3 = timeout(Duration::from_secs(5), rx2.recv())
        .await
        .unwrap()
        .unwrap();

    let started = std::time::Instant::now();
    server.unregister(&ep1.server_name);
    server.unregister(&ep1.server_name); // 幂等

    let (status1, msg1) = timeout(Duration::from_secs(2), task_sse)
        .await
        .unwrap()
        .unwrap();
    let (status2, msg2) = timeout(Duration::from_secs(2), task_json)
        .await
        .unwrap()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(status1, reqwest::StatusCode::OK);
    assert_eq!(status2, reqwest::StatusCode::OK);
    assert_tool_error(&msg1);
    assert_tool_error(&msg2);

    // ep1 注销后请求 404；ep2 不受影响，且 ep2 上挂起的调用此时仍然挂起。
    let after_unreg = post(
        &client,
        &ep1,
        Some(&ep1.header_value),
        None,
        json!({"jsonrpc": "2.0", "id": 9, "method": "ping"}),
    )
    .await;
    assert_eq!(after_unreg.status(), reqwest::StatusCode::NOT_FOUND);
    assert!(
        !task_other.is_finished(),
        "other endpoint call must remain pending"
    );

    // 完成 ep2 当前调用，再测 shutdown。
    c3.reply
        .send(ToolResult {
            content: vec![json!({"type": "text", "text": "ep2-alive"})],
            is_error: false,
        })
        .unwrap();
    let (_, other_msg) = timeout(Duration::from_secs(2), task_other)
        .await
        .unwrap()
        .unwrap();
    assert_tool_ok(&other_msg, "ep2-alive");

    let task_shutdown = spawn_call(ep2.clone(), 4, "text/event-stream");
    let _c4 = timeout(Duration::from_secs(5), rx2.recv())
        .await
        .unwrap()
        .unwrap();

    timeout(Duration::from_secs(5), server.shutdown())
        .await
        .expect("shutdown finishes promptly");
    server.shutdown().await; // 幂等

    let (status4, msg4) = timeout(Duration::from_secs(2), task_shutdown)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status4, reqwest::StatusCode::OK);
    assert_tool_error(&msg4);

    let port = reqwest::Url::parse(&ep2.url).unwrap().port().unwrap();
    let rebind = std::net::TcpListener::bind(("127.0.0.1", port));
    assert!(
        rebind.is_ok(),
        "listener port should be released after shutdown"
    );
    drop(rebind);

    let fresh_client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let after_shutdown = fresh_client
        .post(&ep2.url)
        .header(&ep2.header_name, &ep2.header_value)
        .json(&json!({"jsonrpc": "2.0", "id": 99, "method": "ping"}))
        .send()
        .await;
    assert!(after_shutdown.is_err(), "requests must fail after shutdown");
}

#[tokio::test]
async fn http_disconnect_releases_reply_sender() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, mut calls_rx) = server.register(sample_tools());

    let (drop_tx, drop_rx) = oneshot::channel::<()>();
    let (headers_tx, headers_rx) = oneshot::channel::<()>();

    let client_task = tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap();
        let resp = client
            .post(&ep.url)
            .header(&ep.header_name, &ep.header_value)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": 88, "method": "tools/call", "params": {"name": "alpha", "arguments": {}}}))
            .send()
            .await
            .expect("send SSE call");
        let _ = headers_tx.send(());
        // 持有 resp 直到收到关闭信号；随后连同 client 一起 drop 关闭 TCP。
        let _ = drop_rx.await;
        drop(resp);
        drop(client);
    });

    timeout(Duration::from_secs(5), headers_rx)
        .await
        .expect("headers arrived")
        .unwrap();
    let call = timeout(Duration::from_secs(5), calls_rx.recv())
        .await
        .expect("ToolCall delivered")
        .unwrap();

    assert!(
        !call.reply.is_closed(),
        "reply should still be open while HTTP alive"
    );

    drop(drop_tx); // 通知客户端任务断开连接。
    timeout(Duration::from_secs(5), async {
        while !call.reply.is_closed() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("reply.is_closed() became true after HTTP disconnect");

    client_task.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn batch_requests() {
    init_keepalive_env();
    let server = McpServer::start().await.unwrap();
    let (ep, _rx) = server.register(sample_tools());
    let client = http_client();

    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "ping"},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/list"},
        {"jsonrpc": "2.0", "id": 4, "method": "server/discover"},
        {"jsonrpc": "2.0", "id": "call-unknown", "method": "tools/call", "params": {"name": "nope", "arguments": {}}}
    ]);
    let resp = post(&client, &ep, Some(&ep.header_value), None, batch).await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    let arr = body.as_array().expect("batch response array");
    assert_eq!(arr.len(), 5);

    let mut by_id: HashMap<String, &Value> = HashMap::new();
    for item in arr {
        let key = item["id"].to_string();
        by_id.insert(key, item);
    }
    assert_eq!(by_id["1"]["result"]["protocolVersion"], json!("2025-11-25"));
    assert_eq!(by_id["2"]["result"], json!({}));
    assert!(by_id["3"]["result"]["tools"].is_array());
    assert_eq!(by_id["4"]["error"]["code"], json!(-32601));
    assert_eq!(by_id["\"call-unknown\""]["error"]["code"], json!(-32602));

    let all_notifications = json!([
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "method": "notifications/roots/list_changed"}
    ]);
    let resp = post(
        &client,
        &ep,
        Some(&ep.header_value),
        None,
        all_notifications,
    )
    .await;
    assert_eq!(resp.status(), reqwest::StatusCode::ACCEPTED);

    server.shutdown().await;
}
