//! 测试用的假 ACP agent：按固定方法名回固定报文，不连接任何外部服务。

use serde_json::{json, Value};
use std::io::Write as _;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Stdout};
use tokio::sync::Mutex;

async fn write_bytes(out: &Arc<Mutex<Stdout>>, bytes: &[u8]) {
    let mut guard = out.lock().await;
    guard.write_all(bytes).await.expect("写 stdout 失败");
    guard.flush().await.expect("刷新 stdout 失败");
}

async fn write_json(out: &Arc<Mutex<Stdout>>, value: &Value) {
    let mut bytes = serde_json::to_vec(value).expect("序列化失败");
    bytes.push(b'\n');
    write_bytes(out, &bytes).await;
}

async fn reply_ok(out: &Arc<Mutex<Stdout>>, id: &Value, result: Value) {
    write_json(out, &json!({"jsonrpc": "2.0", "id": id, "result": result})).await;
}

async fn reply_err(out: &Arc<Mutex<Stdout>>, id: &Value, error: Value) {
    write_json(out, &json!({"jsonrpc": "2.0", "id": id, "error": error})).await;
}

#[tokio::main]
async fn main() {
    if let Some(pid_file) = std::env::args().nth(1) {
        std::fs::write(&pid_file, std::process::id().to_string()).expect("写 pid 文件失败");
    }

    let out = Arc::new(Mutex::new(tokio::io::stdout()));
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut line = Vec::new();

    // 保存本地状态，等客户端把两个对端请求都答回来后一并回给 ask_peer 调用方。
    let mut ask_peer_id: Option<Value> = None;
    let mut peer_replies: Vec<Value> = Vec::new();

    loop {
        line.clear();
        match stdin.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let Some(obj) = msg.as_object() else { continue };

        let method = obj.get("method").and_then(Value::as_str);
        let id = obj.get("id").filter(|v| !v.is_null());
        match (method, id) {
            (Some(method), Some(id)) => {
                let params = obj.get("params").cloned().unwrap_or(Value::Null);
                match method {
                    "echo" => reply_ok(&out, id, params).await,
                    "slow" => {
                        let ms = params.get("ms").and_then(Value::as_u64).unwrap_or(100);
                        let out = Arc::clone(&out);
                        let id = id.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                            reply_ok(&out, &id, json!({"slept_ms": ms})).await;
                        });
                    }
                    "err" => {
                        let mut error = json!({
                            "code": params.get("code").and_then(Value::as_i64).unwrap_or(-32603),
                            "message": params.get("message").and_then(Value::as_str).unwrap_or("err"),
                        });
                        if let Some(data) = params.get("data") {
                            error["data"] = data.clone();
                        }
                        reply_err(&out, id, error).await;
                    }
                    "bad_then_ok" => {
                        write_bytes(&out, b"{this is not valid json\n").await;
                        write_json(
                            &out,
                            &json!({"jsonrpc": "2.0", "id": 999999, "result": {"unknown": true}}),
                        )
                        .await;
                        write_json(
                            &out,
                            &json!({"jsonrpc": "2.0", "method": "after_bad", "params": {"ok": true}}),
                        )
                        .await;
                        reply_ok(&out, id, json!({"survived": true})).await;
                    }
                    "inband_notify_first" => {
                        write_json(
                            &out,
                            &json!({"jsonrpc": "2.0", "method": "order.before", "params": params}),
                        )
                        .await;
                        reply_ok(&out, id, json!({"mode": "notify_first"})).await;
                    }
                    "inband_resp_first" => {
                        reply_ok(&out, id, json!({"mode": "resp_first"})).await;
                        write_json(
                            &out,
                            &json!({"jsonrpc": "2.0", "method": "order.after", "params": params}),
                        )
                        .await;
                    }
                    "ask_peer" => {
                        ask_peer_id = Some(id.clone());
                        write_json(
                            &out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": "peer-string-id",
                                "method": "peer/do_string",
                                "params": {"which": "str"}
                            }),
                        )
                        .await;
                        write_json(
                            &out,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": 123,
                                "method": "peer/do_num",
                                "params": {"which": "num"}
                            }),
                        )
                        .await;
                    }
                    "crash" => {
                        eprintln!("{}", "x".repeat(3000));
                        eprintln!("fatal-crash-tail");
                        let _ = std::io::stderr().flush();
                        std::process::exit(42);
                    }
                    _ => {
                        reply_err(
                            &out,
                            id,
                            json!({"code": -32601, "message": "method not found"}),
                        )
                        .await;
                    }
                }
            }
            (None, Some(_)) => {
                // 客户端对 peer/do_* 请求的应答。
                peer_replies.push(msg.clone());
                if peer_replies.len() >= 2 {
                    if let Some(ask_id) = ask_peer_id.take() {
                        reply_ok(&out, &ask_id, json!({"replies": peer_replies})).await;
                        peer_replies.clear();
                    }
                }
            }
            (Some("client.ping"), None) => {
                let params = obj.get("params").cloned().unwrap_or(Value::Null);
                write_json(
                    &out,
                    &json!({"jsonrpc": "2.0", "method": "agent.pong", "params": params}),
                )
                .await;
            }
            _ => {}
        }
    }
}
