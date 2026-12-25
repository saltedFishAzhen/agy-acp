//! 用真实 agy 手动验证会话引擎：`cargo run --example live -- <gemini-dir> <work-dir>`

use acp_bridge::{Bridge, BridgeConfig};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

async fn turn(bridge: &Arc<Bridge>, label: &str, body: &Value) -> Value {
    let started = Instant::now();
    let mut stream = match bridge.generate(body).await {
        Ok(stream) => stream,
        Err(e) => {
            println!("[{label}] error {} {}", e.status, e.message);
            return Value::Null;
        }
    };
    let first = started.elapsed();
    let mut parts = Vec::new();
    let mut usage = Value::Null;
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(chunk) => {
                let candidate = &chunk["response"]["candidates"][0];
                for part in candidate["content"]["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if part["thought"] != true && part["text"] != "" {
                        parts.push(part.clone());
                    }
                }
                if candidate.get("finishReason").is_some() {
                    usage = chunk["response"]["usageMetadata"].clone();
                }
            }
            Err(e) => println!("[{label}] stream error {} {}", e.status, e.message),
        }
    }
    println!(
        "[{label}] first={:.1}s total={:.1}s {}\n    usage={usage}",
        first.as_secs_f32(),
        started.elapsed().as_secs_f32(),
        Value::from(parts.clone())
    );
    json!({"role": "model", "parts": parts})
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let mut args = std::env::args().skip(1);
    let bridge = Bridge::start(BridgeConfig {
        agy_path: "agy".into(),
        gemini_dir: args.next().expect("gemini-dir").into(),
        work_dir: args.next().expect("work-dir").into(),
        proxy: std::env::var("HTTPS_PROXY").ok(),
    })
    .await
    .unwrap();
    println!("status {:?}", bridge.status().await);

    let user = |text: &str| json!({"role": "user", "parts": [{"text": text}]});
    let tools = json!([{"functionDeclarations": [{
        "name": "get_weather",
        "description": "Get weather for a city",
        "parameters": {"type": "OBJECT", "properties": {
            "city": {"type": "STRING"},
            "unit_code": {"type": "STRING", "enum": ["U1", "U2"], "description": "U1 = celsius, U2 = fahrenheit"}
        }, "required": ["city", "unit_code"]}
    }]}]);

    let chat = async {
        let mut contents = vec![user("Remember the word MANGO. Reply with just: ok")];
        let body = |c: &Vec<Value>, model: &str| {
            json!({"model": model, "request": {"contents": c,
            "systemInstruction": {"parts": [{"text": "You are terse."}]},
            "generationConfig": {"thinkingConfig": {"thinkingLevel": "LOW"}}}})
        };
        contents.push(turn(&bridge, "chat-1", &body(&contents, "gemini-4-neon")).await);
        contents.push(user("Which word did I ask you to remember?"));
        contents.push(
            turn(
                &bridge,
                "chat-2 reuse+switch model",
                &body(&contents, "claude-sonnet-5-5"),
            )
            .await,
        );
        contents[0] = user("Remember the word PAPAYA. Reply with just: ok");
        contents.push(user("Say the remembered word again."));
        turn(
            &bridge,
            "chat-3 replay",
            &body(&contents, "gemini-4-neon-low"),
        )
        .await;
    };
    let tool = async {
        let mut contents = vec![user(
            "Compare the weather in Paris and Oslo in celsius, then answer in one line.",
        )];
        for step in 1..=4 {
            let body = json!({"model": "gemini-4-neon-low", "request": {"contents": contents, "tools": tools}});
            let reply = turn(&bridge, &format!("tool-{step}"), &body).await;
            let results: Vec<Value> = reply["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.get("functionCall"))
                .map(|c| {
                    json!({"functionResponse": {"id": c["id"], "name": c["name"],
                    "response": {"output": format!("{}: 7 degrees, rain", c["args"]["city"])}}})
                })
                .collect();
            contents.push(reply);
            if results.is_empty() {
                break;
            }
            contents.push(json!({"role": "user", "parts": results}));
        }
    };
    tokio::join!(chat, tool);
    bridge.shutdown().await;
}
