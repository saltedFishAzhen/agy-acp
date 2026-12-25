//! 用真实 `agy` 手动验证图片生成与音频转写（默认使用临时目录，结束后自动清理，不写 `~/.gemini`）。
//!
//! 用法：
//!   cargo run --example live_media -- [all|images|audio] [--out-dir DIR]
//!       [--gemini-dir DIR] [--work-dir DIR] [--agy PATH]
//! 可选环境变量：`FFMPEG` 指定本地 ffmpeg 可执行文件，用于把系统合成的 WAV 转成 mp3/m4a/ogg。

use acp_bridge::{Bridge, BridgeConfig, BridgeError, ImageBackend};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const SPEECH_TEXT: &str = "The quick brown fox jumps over the lazy dog.";

fn main() {
    let code = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run());
    if code != 0 {
        std::process::exit(code);
    }
}

async fn run() -> i32 {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = String::from("all");
    let mut mode_set = false;
    let mut agy_path = PathBuf::from("agy");
    let mut explicit_gemini: Option<PathBuf> = None;
    let mut explicit_work: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--agy" if i + 1 < raw.len() => {
                agy_path = PathBuf::from(&raw[i + 1]);
                i += 2;
            }
            "--gemini-dir" if i + 1 < raw.len() => {
                explicit_gemini = Some(PathBuf::from(&raw[i + 1]));
                i += 2;
            }
            "--work-dir" if i + 1 < raw.len() => {
                explicit_work = Some(PathBuf::from(&raw[i + 1]));
                i += 2;
            }
            "--out-dir" if i + 1 < raw.len() => {
                out_dir = Some(PathBuf::from(&raw[i + 1]));
                i += 2;
            }
            value if !value.starts_with("--") && !mode_set => {
                mode = value.to_string();
                mode_set = true;
                i += 1;
            }
            other => {
                eprintln!("unknown or incomplete argument: {other}");
                return 2;
            }
        }
    }

    if !matches!(mode.as_str(), "all" | "images" | "audio") {
        eprintln!("mode must be all, images or audio");
        return 2;
    }

    // 每次运行默认隔离的临时目录，登录凭据仍由 agy 从系统凭据库读取。
    let temp_root =
        std::env::temp_dir().join(format!("agy-live-media-{}", uuid::Uuid::new_v4().simple()));
    let keep_temp = explicit_gemini.is_some() || explicit_work.is_some();
    let gemini_dir = explicit_gemini.unwrap_or_else(|| temp_root.join("gemini"));
    let work_dir = explicit_work.unwrap_or_else(|| temp_root.join("work"));
    let out_dir = out_dir.unwrap_or_else(|| temp_root.join("saved"));
    for dir in [&gemini_dir, &work_dir, &out_dir] {
        if let Err(err) = std::fs::create_dir_all(dir) {
            eprintln!("cannot create {}: {err}", dir.display());
            return 2;
        }
    }
    println!("temp root: {}", temp_root.display());

    let config = BridgeConfig {
        agy_path,
        gemini_dir,
        work_dir,
        proxy: std::env::var("HTTPS_PROXY").ok(),
    };
    let mut ok = true;
    if mode == "all" || mode == "images" {
        match run_images(config.clone(), &out_dir).await {
            Ok(passed) => ok &= passed,
            Err(err) => {
                eprintln!("[images] fatal: {err}");
                ok = false;
            }
        }
    }
    if mode == "all" || mode == "audio" {
        match run_audio(config, &temp_root).await {
            Ok(passed) => ok &= passed,
            Err(err) => {
                eprintln!("[audio] fatal: {err}");
                ok = false;
            }
        }
    }

    if !keep_temp {
        let _ = tokio::fs::remove_dir_all(&temp_root).await;
    }
    if ok {
        println!("LIVE MEDIA CHECKS PASSED");
        0
    } else {
        println!("LIVE MEDIA CHECKS FAILED");
        1
    }
}

fn image_body(prompt: &str, aspect_ratio: &str, extra_images: &[(&str, &str)]) -> Value {
    let mut parts: Vec<Value> = extra_images
        .iter()
        .map(|(mime, data)| json!({"inlineData": {"mimeType": mime, "data": data}}))
        .collect();
    parts.push(json!({"text": prompt}));
    json!({
        "model": "gemini-3-pro-image",
        "request": {
            "contents": [{"role": "user", "parts": parts}],
            "generationConfig": {"imageConfig": {"aspectRatio": aspect_ratio, "imageSize": "1K"}},
        }
    })
}

async fn generate_with_retry(
    backend: &ImageBackend,
    body: &Value,
    label: &str,
) -> Result<Value, BridgeError> {
    let mut last = None;
    for attempt in 1..=4 {
        let started = Instant::now();
        match tokio::time::timeout(Duration::from_secs(200), backend.generate(body)).await {
            Ok(Ok(value)) => {
                if extract_inline(&value).is_some() {
                    println!(
                        "[{label}] attempt {attempt} returned inline image in {:.1}s",
                        started.elapsed().as_secs_f32()
                    );
                    return Ok(value);
                }
                last = Some(BridgeError::upstream("response had no inlineData image"));
            }
            Ok(Err(err)) => {
                println!(
                    "[{label}] attempt {attempt} error status={} after {:.1}s: {}",
                    err.status,
                    started.elapsed().as_secs_f32(),
                    err.message
                );
                last = Some(err);
            }
            Err(_) => {
                last = Some(BridgeError::timeout("outer 200s timeout"));
            }
        }
        if attempt < 4 {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }
    Err(last.unwrap_or_else(|| BridgeError::upstream("generation failed")))
}

async fn run_images(
    config: BridgeConfig,
    out_dir: &Path,
) -> Result<bool, Box<dyn std::error::Error>> {
    let backend = ImageBackend::new(config);
    let mut all_ok = true;

    let body_11 = image_body(
        "A single vivid red circle centered on a clean white background, flat minimalist vector icon, no text, no shadow",
        "1:1",
        &[],
    );
    let one = generate_with_retry(&backend, &body_11, "t2i-1:1").await;
    let mut reference: Option<(String, String)> = None;
    match one {
        Ok(value) => {
            let (mime, bytes, b64) = inline_parts(&value).unwrap();
            let dims = image_dimensions(&bytes);
            println!(
                "[t2i-1:1] mime={mime} bytes={} dimensions={dims:?} finish={}",
                bytes.len(),
                value["response"]["candidates"][0]["finishReason"]
            );
            save_image(out_dir, "t2i_1_1", &mime, &bytes);
            let ratio_ok = dims.is_some_and(|(w, h)| {
                let r = f64::from(w) / f64::from(h);
                (r - 1.0).abs() < 0.05
            });
            println!("[t2i-1:1] 1:1 aspect verified: {ratio_ok}");
            all_ok &= ratio_ok && mime.starts_with("image/");
            reference = Some((mime, b64));
        }
        Err(err) => {
            eprintln!("[t2i-1:1] FAILED {}: {}", err.status, err.message);
            all_ok = false;
        }
    }

    let body_169 = image_body(
        "A calm blue mountain lake at sunrise, wide landscape composition, no text",
        "16:9",
        &[],
    );
    match generate_with_retry(&backend, &body_169, "t2i-16:9").await {
        Ok(value) => {
            let (mime, bytes, _) = inline_parts(&value).unwrap();
            let dims = image_dimensions(&bytes);
            println!(
                "[t2i-16:9] mime={mime} bytes={} dimensions={dims:?} finish={}",
                bytes.len(),
                value["response"]["candidates"][0]["finishReason"]
            );
            save_image(out_dir, "t2i_16_9", &mime, &bytes);
            let ratio_ok = dims.is_some_and(|(w, h)| {
                let r = f64::from(w) / f64::from(h);
                (r - 16.0 / 9.0).abs() < 0.05
            });
            println!("[t2i-16:9] 16:9 aspect verified: {ratio_ok}");
            all_ok &= ratio_ok;
        }
        Err(err) => {
            eprintln!("[t2i-16:9] FAILED {}: {}", err.status, err.message);
            all_ok = false;
        }
    }

    if let Some((ref_mime, ref_b64)) = reference {
        let prompt =
            "Keep the red circle unchanged and change the background color to solid sky blue";
        let body_edit = image_body(prompt, "16:9", &[(&ref_mime, &ref_b64)]);
        match generate_with_retry(&backend, &body_edit, "edit-ref").await {
            Ok(value) => {
                let (mime, bytes, _) = inline_parts(&value).unwrap();
                let dims = image_dimensions(&bytes);
                println!(
                    "[edit-ref] mime={mime} bytes={} dimensions={dims:?} finish={}",
                    bytes.len(),
                    value["response"]["candidates"][0]["finishReason"]
                );
                save_image(out_dir, "edit_ref", &mime, &bytes);
                all_ok &= mime.starts_with("image/") && bytes.len() > 1024;
            }
            Err(err) => {
                eprintln!("[edit-ref] FAILED {}: {}", err.status, err.message);
                all_ok = false;
            }
        }
    } else {
        println!("[edit-ref] SKIPPED because 1:1 reference generation failed");
        all_ok = false;
    }

    backend.shutdown().await;
    Ok(all_ok)
}

fn extract_inline(response: &Value) -> Option<&Value> {
    response
        .pointer("/response/candidates/0/content/parts")?
        .as_array()?
        .iter()
        .find(|part| part.get("inlineData").is_some())
        .and_then(|part| part.get("inlineData"))
}

fn inline_parts(response: &Value) -> Option<(String, Vec<u8>, String)> {
    let inline = extract_inline(response)?;
    let mime = inline.get("mimeType")?.as_str()?.to_string();
    let b64 = inline.get("data")?.as_str()?.to_string();
    let bytes = BASE64.decode(&b64).ok()?;
    Some((mime, bytes, b64))
}

fn save_image(dir: &Path, stem: &str, mime: &str, bytes: &[u8]) {
    let ext = match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    };
    let path = dir.join(format!("{stem}.{ext}"));
    if let Err(err) = std::fs::write(&path, bytes) {
        println!("save {} failed: {err}", path.display());
    }
}

fn image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.len() >= 24 {
        let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        i += 2;
        if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > data.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > data.len() {
            return None;
        }
        if matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        ) {
            if seg_len >= 7 {
                let h = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
                let w = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
                return Some((w, h));
            }
            return None;
        }
        i += seg_len;
    }
    None
}

async fn synthesize_wav(path: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("System.Speech synthesis in this example requires Windows".into());
    }
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.Rate = -1; \
         $s.SetOutputToWaveFile('{escaped}'); \
         $s.Speak('{SPEECH_TEXT}'); \
         $s.Dispose()"
    );
    let path = path.to_path_buf();
    let result = tokio::time::timeout(
        Duration::from_secs(60),
        tokio::task::spawn_blocking(move || {
            Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
        }),
    )
    .await;
    match result {
        Ok(Ok(Ok(output))) if output.status.success() => {
            let header = std::fs::read(&path).map_err(|e| e.to_string())?;
            if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WAVE") {
                Ok(())
            } else {
                Err("System.Speech did not produce a RIFF/WAVE file".into())
            }
        }
        Ok(Ok(Ok(output))) => Err(format!(
            "powershell exit {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )),
        Ok(Ok(Err(err))) => Err(format!("spawn powershell failed: {err}")),
        Ok(Err(err)) => Err(format!("powershell join error: {err}")),
        Err(_) => Err("System.Speech timed out after 60s".into()),
    }
}

async fn find_ffmpeg() -> Option<String> {
    if let Ok(path) = std::env::var("FFMPEG") {
        if !path.trim().is_empty() {
            return Some(path);
        }
    }
    if let Ok(output) = tokio::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .await
    {
        if output.status.success() {
            return Some("ffmpeg".to_string());
        }
    }
    let output = tokio::process::Command::new("python")
        .args([
            "-c",
            "import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())",
        ])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Path::new(&path).is_file().then_some(path)
}

async fn run_ffmpeg(ffmpeg: &str, args: Vec<String>) -> Result<(), String> {
    let ffmpeg = ffmpeg.to_string();
    let result = tokio::time::timeout(
        Duration::from_secs(60),
        tokio::task::spawn_blocking(move || Command::new(&ffmpeg).args(args).output()),
    )
    .await;
    match result {
        Ok(Ok(Ok(output))) if output.status.success() => Ok(()),
        Ok(Ok(Ok(output))) => Err(String::from_utf8_lossy(&output.stderr)
            .lines()
            .last()
            .unwrap_or("ffmpeg failed")
            .to_string()),
        Ok(Ok(Err(err))) => Err(err.to_string()),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("ffmpeg timed out".into()),
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn word_recall(expected: &str, actual: &str) -> f64 {
    let exp = words(expected);
    let got = words(actual);
    if exp.is_empty() {
        return 0.0;
    }
    let hits = exp.iter().filter(|w| got.contains(w)).count();
    hits as f64 / exp.len() as f64
}

fn response_text(response: &Value) -> String {
    response
        .pointer("/response/candidates/0/content/parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("")
}

async fn run_audio(
    config: BridgeConfig,
    work_root: &Path,
) -> Result<bool, Box<dyn std::error::Error>> {
    let wav_path = work_root.join("speech.wav");
    if let Err(err) = synthesize_wav(&wav_path).await {
        println!("[audio] WAV synthesis FAILED: {err}");
        return Ok(false);
    }
    let wav_bytes = std::fs::read(&wav_path)?;
    println!(
        "[audio] System.Speech synthesized speech.wav: {} bytes, phrase: {SPEECH_TEXT}",
        wav_bytes.len()
    );

    let ffmpeg = find_ffmpeg().await;
    match &ffmpeg {
        Some(bin) => println!("[audio] using local ffmpeg for format conversion: {bin}"),
        None => println!("[audio] no local ffmpeg found; only WAV will be tested"),
    }

    let mut cases: Vec<(String, String, PathBuf)> =
        vec![("wav".into(), "audio/wav".into(), wav_path.clone())];
    if let Some(bin) = &ffmpeg {
        let candidates = [
            (
                "mp3",
                "audio/mpeg",
                vec!["-codec:a", "libmp3lame", "-q:a", "4"],
            ),
            (
                "m4a",
                "audio/mp4",
                vec!["-codec:a", "aac", "-b:a", "128k", "-f", "ipod"],
            ),
            (
                "ogg",
                "audio/ogg",
                vec!["-codec:a", "libvorbis", "-q:a", "4"],
            ),
        ];
        for (ext, mime, codec_args) in candidates {
            let target = work_root.join(format!("speech.{ext}"));
            let mut args = vec![
                "-y".to_string(),
                "-i".to_string(),
                wav_path.to_string_lossy().into_owned(),
            ];
            args.extend(codec_args.iter().map(|s| (*s).to_string()));
            args.push(target.to_string_lossy().into_owned());
            match run_ffmpeg(bin, args).await {
                Ok(()) => cases.push((ext.to_string(), mime.to_string(), target)),
                Err(err) => println!("[audio] cannot encode {ext}, skipped: {err}"),
            }
        }
    }

    let bridge = Bridge::start(config).await?;
    let status = bridge.status().await;
    println!(
        "[audio] bridge status: running={} logged_in={} version={:?} error={:?}",
        status.running, status.logged_in, status.agy_version, status.error
    );
    if !status.logged_in {
        bridge.shutdown().await;
        println!("[audio] agy is NOT logged in via system credentials; stopping.");
        return Ok(false);
    }

    let mut summary = Vec::new();
    for (ext, mime, path) in &cases {
        let bytes = std::fs::read(path)?;
        let body = json!({
            "model": "gemini-4-neon-low",
            "request": {
                "contents": [{
                    "role": "user",
                    "parts": [
                        {"text": "Transcribe the attached audio recording word for word. Reply with only the spoken words, no quotation marks or commentary."},
                        {"inlineData": {"mimeType": mime, "data": BASE64.encode(&bytes)}},
                    ],
                }],
            },
        });
        let started = Instant::now();
        match tokio::time::timeout(Duration::from_secs(180), bridge.generate_once(&body)).await {
            Ok(Ok(response)) => {
                let text = response_text(&response);
                let recall = word_recall(SPEECH_TEXT, &text);
                let supported = recall >= 0.75;
                println!(
                    "[audio] format={ext} mime={mime} supported={supported} word_recall={recall:.2} time={:.1}s transcript={text:?}",
                    started.elapsed().as_secs_f32()
                );
                summary.push(format!(
                    "{ext}({mime})={}",
                    if supported { "yes" } else { "poor/no" }
                ));
            }
            Ok(Err(err)) => {
                println!(
                    "[audio] format={ext} mime={mime} ERROR status={} time={:.1}s: {}",
                    err.status,
                    started.elapsed().as_secs_f32(),
                    err.message
                );
                summary.push(format!("{ext}({mime})=error_{}", err.status));
            }
            Err(_) => {
                println!("[audio] format={ext} mime={mime} TIMEOUT after 180s");
                summary.push(format!("{ext}({mime})=timeout"));
            }
        }
    }
    bridge.shutdown().await;
    println!("[audio] summary: {}", summary.join(", "));

    // 至少 WAV 成功转写才算音频链路可用；其余格式按实测支持情况汇报，不因不支持而判整体失败。
    Ok(summary
        .first()
        .is_some_and(|entry| entry.contains("wav(audio/wav)=yes")))
}
