use acp_bridge::{BridgeConfig, ImageBackend};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

const TIMEOUT_ENV: &str = "ACP_BRIDGE_IMAGE_TIMEOUT_MS";
const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn fake_agent_path() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            // 只跑 `--test media` 时 Cargo 不会编译 examples，构建锁在测试运行前已释放，可在测试内补建。
            // 可执行文件位置以 cargo 报告为准：不同版本的 target 目录结构不同。
            let output = std::process::Command::new(env!("CARGO"))
                .args(["build", "--quiet", "--example", "fake_media"])
                .arg("--message-format=json")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .stderr(std::process::Stdio::inherit())
                .output()
                .expect("invoke cargo build for fake_media");
            assert!(
                output.status.success(),
                "failed to build fake_media example"
            );
            let candidate = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|message| message["target"]["name"] == "fake_media")
                .find_map(|message| message["executable"].as_str().map(PathBuf::from))
                .expect("cargo did not report the fake_media executable");
            assert!(candidate.is_file(), "missing {}", candidate.display());
            candidate
        })
        .clone()
}

fn make_backend(config: BridgeConfig, timeout_ms: Option<u64>) -> Arc<ImageBackend> {
    // ImageBackend::new 只在构造时同步读取环境变量；所有构造都经同一把锁串行化，避免并行测试互相污染。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match timeout_ms {
        Some(ms) => std::env::set_var(TIMEOUT_ENV, ms.to_string()),
        None => std::env::remove_var(TIMEOUT_ENV),
    }
    let backend = ImageBackend::new(config);
    std::env::remove_var(TIMEOUT_ENV);
    backend
}

fn test_config(root: &Path) -> BridgeConfig {
    let work = root.join("work");
    let gemini = root.join("gemini");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&gemini).unwrap();
    BridgeConfig {
        agy_path: fake_agent_path(),
        gemini_dir: gemini,
        work_dir: work,
        proxy: None,
    }
}

fn body(prompt: &str, ratio: Option<&str>) -> Value {
    let generation_config = ratio.map_or_else(
        || json!({}),
        |r| json!({"imageConfig": {"aspectRatio": r, "imageSize": "2K"}}),
    );
    json!({
        "model": "gemini-3-pro-image",
        "request": {
            "contents": [{"role": "user", "parts": [{"text": prompt}]}],
            "generationConfig": generation_config,
        },
    })
}

fn log_path(config: &BridgeConfig) -> PathBuf {
    config.gemini_dir.join("fake_media_log.jsonl")
}

async fn read_log(config: &BridgeConfig) -> Vec<Value> {
    let raw = tokio::fs::read_to_string(log_path(config))
        .await
        .unwrap_or_default();
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

fn brain_dir(config: &BridgeConfig, session_id: impl AsRef<str>) -> PathBuf {
    config
        .gemini_dir
        .join("antigravity-cli")
        .join("brain")
        .join(session_id.as_ref())
}

async fn wait_until<F, Fut>(timeout_ms: u64, mut check: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if check().await {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn session_for_prompt(config: &BridgeConfig, prompt: &str) -> Option<String> {
    read_log(config)
        .await
        .into_iter()
        .find(|e| e["event"] == "prompt_received" && e["promptText"] == prompt)
        .and_then(|e| e["sessionId"].as_str().map(str::to_string))
}

fn decode_image(response: &Value) -> (String, Vec<u8>) {
    let inline = &response["response"]["candidates"][0]["content"]["parts"][0]["inlineData"];
    let mime = inline["mimeType"].as_str().expect("mimeType").to_string();
    let data = BASE64
        .decode(inline["data"].as_str().expect("data"))
        .unwrap();
    (mime, data)
}

#[tokio::test]
async fn success_preserves_prompt_and_uses_header_mime() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);
    let prompt = "画一只戴蓝色帽子的猫，\"红围巾\"\n保留尾部空格  ";

    let response = timeout(
        Duration::from_secs(30),
        backend.generate(&body(prompt, Some("16:9"))),
    )
    .await
    .expect("not hung")
    .expect("image generated");

    assert_eq!(
        response["response"]["candidates"][0]["finishReason"],
        "STOP"
    );
    assert!(response["response"]["usageMetadata"].is_object());
    assert_eq!(response["response"]["modelVersion"], "gemini-3-pro-image");
    assert!(response["response"]["responseId"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    let (mime, bytes) = decode_image(&response);
    // 文件扩展名故意是 .jpg，但内容头是 PNG，必须按文件头判定。
    assert_eq!(mime, "image/png");
    assert!(bytes.starts_with(PNG_SIG));
    assert!(bytes.ends_with(format!("|marker:{prompt}").as_bytes()));

    let log = read_log(&config).await;
    let done = log
        .iter()
        .find(|e| e["event"] == "tool_completed")
        .expect("tool_completed logged");
    assert_eq!(done["rawInput"]["Prompt"], prompt);
    let sid = done["sessionId"].as_str().unwrap();
    assert!(
        !brain_dir(&config, sid).exists(),
        "session dir should be removed"
    );
    assert!(log
        .iter()
        .any(|e| e["event"] == "close" && e["sessionId"] == sid));

    backend.shutdown().await;
}

#[tokio::test]
async fn concurrent_sessions_are_isolated() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);

    let mut handles = Vec::new();
    for i in 0..4usize {
        let backend = Arc::clone(&backend);
        handles.push(tokio::spawn(async move {
            let prompt = format!("concurrent-{i}-{}", "z".repeat(i * 17));
            let ratio = if i % 2 == 0 { "1:1" } else { "16:9" };
            let response = timeout(
                Duration::from_secs(30),
                backend.generate(&body(&prompt, Some(ratio))),
            )
            .await
            .unwrap()
            .unwrap();
            (prompt, decode_image(&response).1)
        }));
    }
    let mut results = Vec::new();
    for handle in handles {
        results.push(handle.await.unwrap());
    }
    for (prompt, bytes) in &results {
        assert!(bytes.ends_with(format!("|marker:{prompt}").as_bytes()));
        assert!(!bytes
            .windows(b"DECOY_ONLY".len())
            .any(|w| w == b"DECOY_ONLY"));
    }

    let log = read_log(&config).await;
    assert_eq!(
        log.iter().filter(|e| e["event"] == "start").count(),
        1,
        "concurrent calls should share one agy process"
    );
    for e in log.iter().filter(|e| e["event"] == "tool_completed") {
        let sid = e["sessionId"].as_str().unwrap();
        assert!(
            !brain_dir(&config, sid).exists(),
            "session dir leaked: {sid}"
        );
    }

    backend.shutdown().await;
}

#[tokio::test]
async fn refusal_returns_safety_with_text() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);
    let prompt = "draw something [[refuse]]";

    let response = backend.generate(&body(prompt, None)).await.unwrap();
    let candidate = &response["response"]["candidates"][0];
    assert_eq!(candidate["finishReason"], "SAFETY");
    let parts = candidate["content"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(
        parts[0]["text"],
        "I cannot create this image because it violates safety policy."
    );
    assert!(parts[0].get("inlineData").is_none());

    let sid = session_for_prompt(&config, prompt).await.unwrap();
    assert!(!brain_dir(&config, sid).exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn tool_failure_returns_502() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);
    let prompt = "trigger [[tool_fail]]";

    let err = backend.generate(&body(prompt, None)).await.unwrap_err();
    assert_eq!(err.status, 502);
    assert!(err.message.contains("simulated image tool failure"));

    let sid = session_for_prompt(&config, prompt).await.unwrap();
    assert!(!brain_dir(&config, sid).exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn agent_error_text_is_classified_by_agent_error() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);
    let prompt = "trigger [[agent_error]]";

    let err = backend.generate(&body(prompt, None)).await.unwrap_err();
    assert_eq!(err.status, 429);

    let sid = session_for_prompt(&config, prompt).await.unwrap();
    assert!(!brain_dir(&config, sid).exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn timeout_returns_504_and_cleans_up() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), Some(400));

    let prompt = "hang request [[hang]]";
    let started = Instant::now();
    let err = timeout(
        Duration::from_secs(15),
        backend.generate(&body(prompt, None)),
    )
    .await
    .expect("backend timeout must fire")
    .unwrap_err();
    assert_eq!(err.status, 504);
    assert!(started.elapsed() < Duration::from_secs(10));

    let cleaned = wait_until(5000, || async {
        match session_for_prompt(&config, prompt).await {
            Some(sid) => !brain_dir(&config, sid).exists(),
            None => false,
        }
    })
    .await;
    assert!(cleaned, "timed out session dir should be cleaned");
    backend.shutdown().await;
}

#[tokio::test]
async fn dropped_future_closes_session_and_cleans_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);

    let prompt = "cancelled in flight [[hang]]";
    let task_backend = Arc::clone(&backend);
    let request_body = body(prompt, Some("1:1"));
    let handle = tokio::spawn(async move { task_backend.generate(&request_body).await });
    let prompt_owned = prompt.to_string();
    assert!(
        wait_until(10_000, || {
            let prompt = prompt_owned.clone();
            let config = &config;
            async move { session_for_prompt(config, &prompt).await.is_some() }
        })
        .await,
        "fake agent did not receive prompt"
    );
    let sid = session_for_prompt(&config, prompt).await.unwrap();
    assert!(brain_dir(&config, &sid).is_dir());

    handle.abort();
    let _ = handle.await;

    let cleaned = wait_until(10_000, || async {
        let log = read_log(&config).await;
        !brain_dir(&config, &sid).exists()
            && log
                .iter()
                .any(|e| e["event"] == "close" && e["sessionId"] == sid)
            && log
                .iter()
                .any(|e| e["event"] == "cancel" && e["sessionId"] == sid)
    })
    .await;
    assert!(
        cleaned,
        "dropped future must cancel/close session and delete dir"
    );

    // 清理之后同一个后端仍能继续服务新请求。
    let ok = backend
        .generate(&body("after cancel", Some("1:1")))
        .await
        .unwrap();
    assert_eq!(ok["response"]["candidates"][0]["finishReason"], "STOP");
    backend.shutdown().await;
}

#[tokio::test]
async fn path_traversal_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);

    // 1) 工具报告会话目录外的路径且目录内没有图片：必须失败，不能读取外部文件。
    let prompt = "escape via output [[traversal]]";
    let err = timeout(
        Duration::from_secs(20),
        backend.generate(&body(prompt, None)),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(err.status, 502);
    let log = read_log(&config).await;
    let outside = log
        .iter()
        .find(|e| e["event"] == "outside_file")
        .and_then(|e| e["path"].as_str())
        .expect("outside path logged");
    let outside_path = PathBuf::from(outside);
    assert!(
        outside_path.exists(),
        "outside file must not be deleted or touched"
    );
    assert!(std::fs::read(&outside_path)
        .unwrap()
        .ends_with(b"OUTSIDE_SECRET"));
    let sid = session_for_prompt(&config, prompt).await.unwrap();
    assert!(!brain_dir(&config, sid).exists());

    // 2) session/new 返回带 ../ 的恶意 sessionId：绝不删除会话目录之外的路径。
    let sentinel_dir = config
        .gemini_dir
        .join("antigravity-cli")
        .join("outside_sentinel");
    std::fs::create_dir_all(&sentinel_dir).unwrap();
    std::fs::write(sentinel_dir.join("keep.txt"), b"keep me").unwrap();
    tokio::fs::write(
        config.work_dir.join("session_id_override.txt"),
        "../outside_sentinel",
    )
    .await
    .unwrap();
    let err = backend
        .generate(&body("bad session id", None))
        .await
        .unwrap_err();
    assert_eq!(err.status, 502);
    assert_eq!(
        std::fs::read_to_string(sentinel_dir.join("keep.txt")).unwrap(),
        "keep me"
    );
    tokio::fs::remove_file(config.work_dir.join("session_id_override.txt"))
        .await
        .unwrap();

    backend.shutdown().await;
}

#[tokio::test]
async fn permission_allows_only_generate_image() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);

    let prompt = "[[perm]] make an icon";
    let response = timeout(
        Duration::from_secs(20),
        backend.generate(&body(prompt, Some("1:1"))),
    )
    .await
    .unwrap()
    .expect("permission flow succeeds");
    assert_eq!(
        response["response"]["candidates"][0]["finishReason"],
        "STOP"
    );

    let log = read_log(&config).await;
    for (tool, expected) in [
        ("generate_image", "allow-generate_image"),
        ("run_command", "reject-run_command"),
    ] {
        let entry = log
            .iter()
            .find(|e| e["event"] == "permission" && e["tool"] == tool)
            .unwrap_or_else(|| panic!("missing permission log for {tool}"));
        assert_eq!(entry["response"]["outcome"]["optionId"], expected);
    }
    backend.shutdown().await;
}

#[tokio::test]
async fn restarts_after_agent_process_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path());
    let backend = make_backend(config.clone(), None);

    let err = timeout(
        Duration::from_secs(20),
        backend.generate(&body("crash [[crash]]", None)),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(err.status == 503 || err.status == 502);

    let response = timeout(
        Duration::from_secs(20),
        backend.generate(&body("after crash", Some("1:1"))),
    )
    .await
    .unwrap()
    .expect("restarts on next request");
    assert_eq!(
        response["response"]["candidates"][0]["finishReason"],
        "STOP"
    );
    let log = read_log(&config).await;
    assert_eq!(log.iter().filter(|e| e["event"] == "start").count(), 2);
    backend.shutdown().await;
}
