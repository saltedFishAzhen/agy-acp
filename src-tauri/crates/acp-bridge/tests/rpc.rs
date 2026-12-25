use acp_bridge::rpc::{Incoming, RpcClient, RpcOptions};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;
use tokio::sync::mpsc;

static BUILD_FAKE_AGENT: Once = Once::new();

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

fn fake_agent_program() -> PathBuf {
    let dir = target_dir();
    let bin = dir
        .join("debug")
        .join("examples")
        .join(format!("fake_agent{}", std::env::consts::EXE_SUFFIX));
    if !bin.exists() {
        BUILD_FAKE_AGENT.call_once(|| {
            let status = std::process::Command::new(env!("CARGO"))
                .args(["build", "--example", "fake_agent"])
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .env("CARGO_TARGET_DIR", &dir)
                .status()
                .expect("执行 cargo build --example fake_agent 失败");
            assert!(status.success(), "编译 fake_agent 失败: {status}");
        });
    }
    assert!(
        bin.exists(),
        "fake_agent 可执行文件不存在: {}",
        bin.display()
    );
    bin
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match output {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                text.split(',')
                    .nth(1)
                    .map(|field| field.trim_matches('"').trim() == pid.to_string())
                    .unwrap_or(false)
            }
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

async fn wait_pid_dead(pid: u32, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if !pid_alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("进程 {pid} 未在 {timeout:?} 内消失");
}

async fn spawn_fake() -> (
    RpcClient,
    mpsc::UnboundedReceiver<Incoming>,
    tempfile::TempDir,
    u32,
) {
    fake_agent_program();
    let dir = tempfile::tempdir().expect("创建临时目录失败");
    let pid_file = dir.path().join("pid.txt");
    let options = RpcOptions {
        program: fake_agent_program(),
        args: vec![pid_file.to_string_lossy().into_owned()],
        cwd: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        env: Vec::new(),
    };
    let (client, rx) = RpcClient::spawn(options)
        .await
        .expect("启动 fake_agent 失败");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                break pid;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "读取 fake_agent pid 超时"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    (client, rx, dir, pid)
}

async fn recv_in(rx: &mut mpsc::UnboundedReceiver<Incoming>) -> Incoming {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("等待 Incoming 超时")
        .expect("Incoming 通道意外关闭")
}

async fn expect_no_in(rx: &mut mpsc::UnboundedReceiver<Incoming>, wait: Duration) {
    assert!(
        tokio::time::timeout(wait, rx.recv()).await.is_err(),
        "不应在此时间窗内收到 Incoming"
    );
}

#[tokio::test]
async fn normal_roundtrip_and_notify() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let params = json!({"hello": "世界", "n": 42});
    let result = client
        .call("echo", params.clone(), Duration::from_secs(5))
        .await
        .expect("echo 调用应成功");
    assert_eq!(result, params);
    assert!(!client.is_closed());

    client
        .notify("client.ping", json!({"ping": 1}))
        .await
        .expect("notify 应成功");
    let msg = recv_in(&mut rx).await;
    assert_eq!(
        msg,
        Incoming::Notification {
            method: "agent.pong".to_string(),
            params: json!({"ping": 1}),
        }
    );

    client.shutdown().await;
}

#[tokio::test]
async fn concurrent_200_calls_no_mixup() {
    let (client, _rx, _dir, _pid) = spawn_fake().await;

    let mut handles = Vec::new();
    for i in 0..200u32 {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            let params = json!({"idx": i, "label": format!("req-{i}")});
            let got = c
                .call("echo", params.clone(), Duration::from_secs(10))
                .await
                .expect("并发 call 应成功");
            assert_eq!(got, params, "第 {i} 个请求串号");
        }));
    }

    tokio::time::timeout(Duration::from_secs(15), async {
        for h in handles {
            h.await.expect("子任务 panic");
        }
    })
    .await
    .expect("200 并发 call 超时");

    client.shutdown().await;
}

#[tokio::test]
async fn call_in_band_preserves_notification_order() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let id1 = client
        .call_in_band("inband_notify_first", json!({"seq": 1}))
        .await
        .expect("call_in_band 1 失败");
    assert_eq!(
        recv_in(&mut rx).await,
        Incoming::Notification {
            method: "order.before".to_string(),
            params: json!({"seq": 1}),
        }
    );
    assert_eq!(
        recv_in(&mut rx).await,
        Incoming::Response {
            id: id1,
            result: Ok(json!({"mode": "notify_first"})),
        }
    );

    let id2 = client
        .call_in_band("inband_resp_first", json!({"seq": 2}))
        .await
        .expect("call_in_band 2 失败");
    assert_eq!(
        recv_in(&mut rx).await,
        Incoming::Response {
            id: id2,
            result: Ok(json!({"mode": "resp_first"})),
        }
    );
    assert_eq!(
        recv_in(&mut rx).await,
        Incoming::Notification {
            method: "order.after".to_string(),
            params: json!({"seq": 2}),
        }
    );

    // in_band 响应对端 error 也走同一 mpsc 通道并映射状态码。
    let id3 = client
        .call_in_band("err", json!({"code": -32601, "message": "nope"}))
        .await
        .expect("call_in_band 3 失败");
    match recv_in(&mut rx).await {
        Incoming::Response { id, result } => {
            assert_eq!(id, id3);
            assert_eq!(result.unwrap_err().status, 501);
        }
        other => panic!("期望 in_band Response，实际 {other:?}"),
    }

    client.shutdown().await;
}

#[tokio::test]
async fn peer_requests_with_string_and_number_ids() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let caller = client.clone();
    let handle = tokio::spawn(async move {
        caller
            .call("ask_peer", json!({}), Duration::from_secs(5))
            .await
            .expect("ask_peer 应成功")
    });

    let first = recv_in(&mut rx).await;
    let second = recv_in(&mut rx).await;

    let (first_id, second_id) = match (first, second) {
        (
            Incoming::Request {
                id: id1,
                method: m1,
                ..
            },
            Incoming::Request {
                id: id2,
                method: m2,
                ..
            },
        ) => {
            assert_eq!(id1, json!("peer-string-id"));
            assert_eq!(m1, "peer/do_string");
            assert_eq!(id2, json!(123));
            assert_eq!(m2, "peer/do_num");
            (id1, id2)
        }
        other => panic!("期望两条对端 Request，实际 {other:?}"),
    };

    client
        .respond(first_id, Ok(json!({"answer": "str-ok"})))
        .await
        .expect("respond 字符串 id 失败");
    client
        .respond(second_id, Err((-32602, "拒绝数字请求".to_string())))
        .await
        .expect("respond 数字 id 失败");

    let got = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("ask_peer 超时")
        .expect("ask_peer join 失败");

    let replies = got["replies"].as_array().expect("replies 应为数组");
    assert_eq!(replies.len(), 2);
    let str_reply = replies
        .iter()
        .find(|r| r["id"] == json!("peer-string-id"))
        .expect("应有字符串 id 应答");
    assert_eq!(str_reply["result"], json!({"answer": "str-ok"}));

    let num_reply = replies
        .iter()
        .find(|r| r["id"] == json!(123))
        .expect("应有数字 id 应答");
    assert_eq!(num_reply["error"]["code"], json!(-32602));
    assert_eq!(num_reply["error"]["message"], json!("拒绝数字请求"));

    client.shutdown().await;
}

#[tokio::test]
async fn rpc_error_code_mappings() {
    let (client, _rx, _dir, _pid) = spawn_fake().await;

    let cases: Vec<(i64, &str, Option<Value>, u16, &str)> = vec![
        (
            -32000,
            "auth required",
            Some(json!("please run agy auth login")),
            401,
            "please run agy auth login",
        ),
        (-32602, "bad params", None, 400, "bad params"),
        (-32601, "method not found", None, 501, "method not found"),
        (
            -32603,
            "internal boom",
            Some(json!({"message": "trace detail"})),
            502,
            "trace detail",
        ),
        (
            -32099,
            "custom upstream err",
            None,
            502,
            "custom upstream err",
        ),
    ];

    for (code, msg, data, want_status, want_in_msg) in cases {
        let mut params = json!({"code": code, "message": msg});
        if let Some(d) = data {
            params["data"] = d;
        }
        let err = client
            .call("err", params, Duration::from_secs(5))
            .await
            .expect_err("应返回对端错误");
        assert_eq!(err.status, want_status, "code={code} 映射状态码错误: {err}");
        assert!(err.message.contains(msg), "错误消息应含对端 message: {err}");
        assert!(
            err.message.contains(want_in_msg),
            "错误消息缺少 {want_in_msg}: {err}"
        );
    }

    client.shutdown().await;
}

#[tokio::test]
async fn bad_json_and_unknown_id_do_not_break_reader() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let result = client
        .call("bad_then_ok", json!({}), Duration::from_secs(5))
        .await
        .expect("坏 JSON 后请求仍应成功");
    assert_eq!(result, json!({"survived": true}));
    assert_eq!(
        recv_in(&mut rx).await,
        Incoming::Notification {
            method: "after_bad".to_string(),
            params: json!({"ok": true}),
        }
    );

    let again = client
        .call("echo", json!(7), Duration::from_secs(5))
        .await
        .expect("后续调用应正常");
    assert_eq!(again, json!(7));

    client.shutdown().await;
}

#[tokio::test]
async fn timeout_removes_waiter_and_drops_late_response() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let err = client
        .call("slow", json!({"ms": 300}), Duration::from_millis(50))
        .await
        .expect_err("短超时应返回 504");
    assert_eq!(err.status, 504);

    // 等迟到响应到达被静默丢弃；它不应串到后续请求或进入 Incoming 通道。
    tokio::time::sleep(Duration::from_millis(400)).await;
    expect_no_in(&mut rx, Duration::from_millis(50)).await;

    let ok = client
        .call("echo", json!({"after": "timeout"}), Duration::from_secs(5))
        .await
        .expect("超时后后续请求应正常");
    assert_eq!(ok, json!({"after": "timeout"}));

    client.shutdown().await;
}

#[tokio::test]
async fn crash_wakes_waiters_and_closed_once() {
    let (client, mut rx, _dir, _pid) = spawn_fake().await;

    let mut handles = Vec::new();
    for i in 0..8u32 {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            c.call(
                "slow",
                json!({"ms": 10000, "i": i}),
                Duration::from_secs(30),
            )
            .await
        }));
    }
    // 给一个未完成的 call_in_band，验证关闭前先收到 Err(503) Response。
    let in_band_id = client
        .call_in_band("slow", json!({"ms": 10000}))
        .await
        .expect("in_band 发送失败");

    // 确保所有请求已写入子进程并进入等待表。
    tokio::time::sleep(Duration::from_millis(150)).await;

    let crash_err = client
        .call("crash", json!({}), Duration::from_secs(10))
        .await
        .expect_err("crash 请求应返回 503");
    assert_eq!(crash_err.status, 503);

    tokio::time::timeout(Duration::from_secs(5), async {
        for h in handles {
            let err = h
                .await
                .expect("join 失败")
                .expect_err("等待中的 call 应返回 Err");
            assert_eq!(err.status, 503);
        }
    })
    .await
    .expect("崩溃后等待者未被立即唤醒");

    // 收尾阶段：in_band Err(503) Response 在前，Closed 恰好一次且在最后，随后通道关闭。
    let mut saw_in_band_err = false;
    let closed_reason = loop {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Some(Incoming::Response { id, result })) => {
                assert_eq!(id, in_band_id);
                assert_eq!(result.unwrap_err().status, 503);
                saw_in_band_err = true;
            }
            Ok(Some(Incoming::Closed { reason })) => break reason,
            Ok(Some(other)) => panic!("关闭阶段收到意外消息: {other:?}"),
            Ok(None) => panic!("Closed 之前就关闭了通道"),
            Err(_) => panic!("未收到 Closed"),
        }
    };
    assert!(
        saw_in_band_err,
        "Closed 之前应投递未完成的 in_band Err(503)"
    );
    assert!(
        closed_reason.contains("42"),
        "reason 应含退出码: {closed_reason}"
    );
    assert!(
        closed_reason.contains("fatal-crash-tail"),
        "reason 应含 stderr 末尾: {closed_reason}"
    );
    assert!(
        closed_reason.len() < 4096,
        "stderr 尾部应限制在 2KB 左右: len={}",
        closed_reason.len()
    );
    assert!(client.is_closed());

    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), rx.recv()).await,
        Ok(None),
        "Closed 之后不应再有任何消息且通道应关闭"
    );
}

#[tokio::test]
async fn dropping_all_handles_kills_process() {
    let (client, mut rx, _dir, pid) = spawn_fake().await;
    let c1 = client.clone();
    let c2 = client.clone();

    drop(client);
    drop(c1);
    assert!(pid_alive(pid), "仍有句柄时进程不应退出");

    drop(c2);
    wait_pid_dead(pid, Duration::from_secs(5)).await;

    let closed = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("drop 后应收到 Closed");
    assert!(matches!(closed, Some(Incoming::Closed { .. })));
}

#[tokio::test]
async fn shutdown_is_idempotent_and_waits_exit() {
    let (client, _rx, _dir, pid) = spawn_fake().await;
    let c2 = client.clone();

    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(client.shutdown(), c2.shutdown());
        client.shutdown().await;
    })
    .await
    .expect("shutdown 幂等执行超时");

    assert!(!pid_alive(pid), "shutdown 返回时进程必须已不存在");
    assert!(client.is_closed());

    let err = client
        .call("echo", json!(1), Duration::from_secs(1))
        .await
        .expect_err("shutdown 后 call 应失败");
    assert_eq!(err.status, 503);
}

#[tokio::test]
async fn two_megabyte_single_line_roundtrip() {
    let (client, _rx, _dir, _pid) = spawn_fake().await;

    let mut blob = String::with_capacity(2 * 1024 * 1024 + 4096);
    blob.push_str("图片数据前缀🚀");
    while blob.len() < 2 * 1024 * 1024 + 4096 {
        blob.push_str("abcdefghij0123456789");
    }
    let params = json!({"image": blob});

    let got = client
        .call("echo", params.clone(), Duration::from_secs(15))
        .await
        .expect("2MB 单行 echo 应成功");
    assert_eq!(
        got["image"].as_str().map(str::len),
        params["image"].as_str().map(str::len)
    );
    assert_eq!(got, params);

    client.shutdown().await;
}

#[tokio::test]
async fn missing_program_returns_503() {
    let dir = tempfile::tempdir().expect("创建临时目录失败");
    let missing: &Path = &dir.path().join("nonexistent-ag y-binary-9f3c");
    let options = RpcOptions {
        program: missing.to_path_buf(),
        args: Vec::new(),
        cwd: dir.path().to_path_buf(),
        env: Vec::new(),
    };
    let err = match RpcClient::spawn(options).await {
        Ok(_) => panic!("程序不存在应失败"),
        Err(e) => e,
    };
    assert_eq!(err.status, 503);
}
