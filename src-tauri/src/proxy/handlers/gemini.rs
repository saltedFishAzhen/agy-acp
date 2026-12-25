// Gemini Handler
use axum::{
    body::Body,
    extract::State,
    extract::{Json, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{json, Value};
use tracing::{debug, error, info, warn};

use crate::proxy::common::client_adapter::CLIENT_ADAPTERS;
use crate::proxy::debug_logger;
use crate::proxy::handlers::common::{build_error_headers, FailureStatusTracker};
use crate::proxy::mappers::gemini::{unwrap_response, wrap_request_v2};
use crate::proxy::pipeline::retry::{wait_before_retry, MAX_ATTEMPTS};
use crate::proxy::pipeline::timing::{TimingBuilderExt, TimingHeaders};
use crate::proxy::server::AppState;
use crate::proxy::session_manager::SessionManager;
use axum::http::HeaderMap;

/// 处理 generateContent 和 streamGenerateContent
/// 路径参数: model_name, method (e.g. "gemini-pro", "generateContent")
pub async fn handle_generate(
    State(state): State<AppState>,
    Path(model_action): Path<String>,
    headers: HeaderMap, // [NEW] Extract headers for adapter detection
    upstream_recorder: Option<
        axum::extract::Extension<crate::proxy::monitor::UpstreamRequestBodyHolder>,
    >,
    user_identity: Option<
        axum::extract::Extension<crate::proxy::middleware::auth::UserTokenIdentity>,
    >,
    Json(mut body): Json<Value>, // 改为 mut 以支持修复提示词注入
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let clean_start = std::time::Instant::now();

    // 解析 model:method
    let (model_name, method) = if let Some((m, action)) = model_action.rsplit_once(':') {
        (m.to_string(), action.to_string())
    } else {
        (model_action, "generateContent".to_string())
    };

    crate::modules::logger::log_info(&format!(
        "Received Gemini request: {}/{}",
        model_name, method
    ));
    let trace_id = format!("req_{}", chrono::Utc::now().timestamp_subsec_millis());
    let debug_cfg = state.debug_logging.read().await.clone();

    // [NEW] Detect Client Adapter
    let client_adapter = CLIENT_ADAPTERS
        .iter()
        .find(|a| a.matches(&headers))
        .cloned();
    if client_adapter.is_some() {
        debug!("[{}] Client Adapter detected", trace_id);
    }

    // [DEFENSE] 净化 Gemini 原生请求体中的所有 inlineData (过滤或降级空数据/损坏图片)
    crate::proxy::mappers::common_utils::sanitize_gemini_payload_inline_data(&mut body);

    let message_count = body
        .get("contents")
        .and_then(|c| c.as_array())
        .map(|a| a.len())
        .unwrap_or(1)
        .max(1);

    // [Stage Timing] 阶段耗时度量变量 (毫秒)
    let clean_micros = clean_start.elapsed().as_micros() as u64;
    let clean_ms: f64 = clean_micros as f64 / 1000.0;
    // TTFT 单源口径：仅记录“首个上游数据块”；流式发头时写 -1。
    let mut ttft_ms: f64 = crate::proxy::pipeline::stream_peek::TTFT_UNKNOWN_MS;
    let mut headers_ms: f64 = 0.0;

    // 1. 验证方法
    // [NEW] :countTokens 冒号语法，直接代理到上游 v1internal:countTokens
    if method == "countTokens" {
        // [MODEL GATE] 探测端点同样接入门禁（POST 也需要，不能只靠 GET 拦截）
        let gated = match crate::proxy::handlers::common::enforce_model_gate(
            &state,
            Some(model_name.as_str()),
            "gemini",
            upstream_recorder.as_ref().map(|recorder| &recorder.0),
        )
        .await
        {
            Ok(gated) => gated,
            Err(rejection) => return Ok(rejection),
        };
        if let Err(rejection) = crate::proxy::handlers::common::enforce_token_model_access(
            user_identity.as_ref().map(|e| &e.0),
            model_name.as_str(),
            Some(&gated),
            "gemini",
            upstream_recorder.as_ref().map(|recorder| &recorder.0),
        ) {
            return Ok(rejection);
        }
        return Ok(count_tokens_locally(&model_name, &gated, body));
    }

    if method != "generateContent" && method != "streamGenerateContent" {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("Unsupported method: {}", method),
        ));
    }
    if debug_logger::is_enabled(&debug_cfg) {
        let original_payload = json!({
            "kind": "original_request",
            "protocol": "gemini",
            "trace_id": trace_id,
            "original_model": model_name,
            "method": method,
            "request": body.clone(),
        });
        debug_logger::write_debug_payload(
            &debug_cfg,
            Some(&trace_id),
            "original_request",
            &original_payload,
        )
        .await;
    }
    let client_wants_stream = method == "streamGenerateContent";
    // [AUTO-CONVERSION] 强制内部流式化
    let force_stream_internally = !client_wants_stream;
    let is_stream = client_wants_stream || force_stream_internally;

    if force_stream_internally {
        // debug!("[AutoConverter] Converting non-stream request to stream");
    }

    // [MODEL GATE] 入站模型闸门：缺失/不存在 → 404 model not exist
    // 必须放在任何 `state.*` 字段被 move 之前，避免 borrow-after-partial-move。
    // 门禁产出的 `gated` 直接供下方出站路由复用，单次请求只解析一次，同时保留 `model_name` 中的 `-online` 修饰符。
    let gated = match crate::proxy::handlers::common::enforce_model_gate(
        &state,
        Some(model_name.as_str()),
        "gemini",
        upstream_recorder.as_ref().map(|recorder| &recorder.0),
    )
    .await
    {
        Ok(gated) => gated,
        Err(rejection) => return Ok(rejection),
    };
    if let Err(rejection) = crate::proxy::handlers::common::enforce_token_model_access(
        user_identity.as_ref().map(|e| &e.0),
        model_name.as_str(),
        Some(&gated),
        "gemini",
        upstream_recorder.as_ref().map(|recorder| &recorder.0),
    ) {
        return Ok(rejection);
    }

    let mut last_error = String::new();
    let mut failure_statuses = FailureStatusTracker::default();
    let mut used_attempts = 0;
    let mut retried_without_thinking = false;
    let mut heal_flags = crate::proxy::pipeline::AutoHealFlags::default();
    let mut degraded_wrapped_body: Option<Value> = None;

    let (_gemini_thinking_fields, thinking_intent) =
        crate::proxy::pipeline::extract_gemini_thinking_intent(&body);
    let route_effort = thinking_intent.routing_effort.as_deref();

    let initial_mapped_model = crate::proxy::acp::route_model(&gated, route_effort);

    while used_attempts < MAX_ATTEMPTS {
        let attempt = used_attempts;
        used_attempts += 1;

        // [Pipeline Terminal] 全局预算耗尽：统一记终态、补 last_error、直接退出
        if crate::proxy::pipeline::terminal::gate_exhausted(
            "gemini",
            attempt + 1,
            &mut failure_statuses,
            &mut last_error,
        ) {
            break;
        }

        // [Stage Timing] 中转归一计时起点
        let norm_start = std::time::Instant::now();

        // 3. 模型路由解析
        let mapped_model = initial_mapped_model.clone();
        // 提取 tools 列表以进行联网探测 (Gemini 风格可能是嵌套的，支持已带 request 包装的客户端)
        let effective_req = body.get("request").unwrap_or(&body);
        let tools_val: Option<Vec<Value>> = effective_req
            .get("tools")
            .and_then(|t| t.as_array())
            .map(|arr| {
                let mut flattened = Vec::new();
                for tool_entry in arr {
                    if let Some(decls) = tool_entry
                        .get("functionDeclarations")
                        .or_else(|| tool_entry.get("function_declarations"))
                        .and_then(|v| v.as_array())
                    {
                        flattened.extend(decls.iter().cloned());
                    } else {
                        flattened.push(tool_entry.clone());
                    }
                }
                flattened
            });

        let config = crate::proxy::mappers::common_utils::resolve_request_config(
            &model_name,
            &mapped_model,
            &tools_val,
            None,                // size (not applicable for Gemini native protocol)
            None,                // quality
            None,                // [NEW] image_size
            Some(effective_req), // [NEW] Pass request body for imageConfig parsing
        );

        let anchor = SessionManager::gemini_content_anchor(&body);
        let session_scope = crate::proxy::thinking_store::SessionScope::resolve(
            &headers,
            Some(&body),
            None,
            anchor,
            user_identity
                .as_ref()
                .map(|identity| identity.token_id.as_str()),
        );
        let session_id = session_scope.store_key.clone();
        let client_session_id = session_scope.client_id.clone();

        let mut permit = match crate::proxy::handlers::common::acquire_upstream_permit(
            &state,
            &config.request_type,
            &config.final_model,
        )
        .await
        {
            Ok(permit) => permit,
            Err(retry_after) => {
                return Ok(
                    crate::proxy::handlers::common::build_scheduler_saturated_response(
                        "gemini",
                        mapped_model.as_str(),
                        retry_after,
                    ),
                );
            }
        };

        let tf_start = std::time::Instant::now();
        let mut wrapped_body = if let Some(body) = degraded_wrapped_body.take() {
            body
        } else {
            let mut wb = wrap_request_v2(
                &body,
                &mapped_model,
                Some(&session_id),
                retried_without_thinking,
            );
            if heal_flags.retried_with_capacity_promoted {
                crate::proxy::pipeline::InboundThinkingPipeline::try_promote_to_high_capacity(
                    &mut wb,
                );
            } else if heal_flags.retried_with_budget_degraded {
                crate::proxy::pipeline::InboundThinkingPipeline::try_degrade_thinking_budget(
                    &mut wb,
                );
            }
            if heal_flags.retried_with_thinking_level_clamped {
                crate::proxy::pipeline::InboundThinkingPipeline::try_clamp_thinking_level(&mut wb);
            }
            wb
        };
        // [Signature-Retry] 400 签名错误后的重试：由流水线统一清除签名（包含客户端自带的 thoughtSignature）
        if retried_without_thinking {
            crate::proxy::pipeline::InboundThinkingPipeline::strip_signatures_for_retry(
                &mut wrapped_body,
                Some(session_id.as_str()),
                &mapped_model,
            );
        }
        let tf_micros = tf_start.elapsed().as_micros() as u64;
        let norm_total_micros = norm_start.elapsed().as_micros() as u64;
        let norm_ms = norm_total_micros.saturating_sub(tf_micros) as f64 / 1000.0;
        let think_fill_ms = tf_micros as f64 / 1000.0;

        crate::proxy::mappers::prompt_sanitizer::PromptSanitizer::sanitize_gemini_payload(
            &mut wrapped_body,
        );
        crate::proxy::mappers::common_utils::ensure_gemini_payload_ends_with_user(
            &mut wrapped_body,
        );

        if let Some(ref recorder) = upstream_recorder {
            recorder.set_value(&wrapped_body);
        }

        if debug_logger::is_enabled(&debug_cfg) {
            let payload = json!({
                "kind": "v1internal_request",
                "protocol": "gemini",
                "trace_id": trace_id,
                "original_model": model_name,
                "mapped_model": mapped_model,
                "request_type": config.request_type,
                "attempt": attempt,
                "v1internal_request": wrapped_body.clone(),
            });
            debug_logger::write_debug_payload(
                &debug_cfg,
                Some(&trace_id),
                "v1internal_request",
                &payload,
            )
            .await;
        }

        // 5. 上游调用
        let upstream_method = if is_stream {
            "streamGenerateContent"
        } else {
            "generateContent"
        };

        let preceding_turn_anchor = wrapped_body
            .get("request")
            .and_then(|r| r.get("contents"))
            .or_else(|| wrapped_body.get("contents"))
            .and_then(|c| c.as_array())
            .and_then(|a| a.last())
            .cloned();
        let causal_anchor =
            crate::proxy::thinking_store::compute_causal_anchor(preceding_turn_anchor.as_ref());

        let upstream_req_start = std::time::Instant::now();
        permit.mark_dispatched();
        let call_result =
            match crate::proxy::upstream::client::call(upstream_method, &wrapped_body).await {
                Ok(r) => r,
                Err(e) => {
                    crate::proxy::pipeline::terminal::record_call_error(
                        &e,
                        &mut failure_statuses,
                        "gemini",
                        upstream_req_start.elapsed().as_secs_f64(),
                    );
                    last_error = e;
                    break;
                }
            };

        let effective_attempt_start = call_result.effective_attempt_start;
        let response = call_result.response;
        let status = response.status();

        // [NEW] 提取官方 TraceID
        let cloud_code_trace_id = response
            .headers()
            .get("x-cloudaicompanion-trace-id")
            .and_then(|h| h.to_str().ok())
            .map(|s| s.to_string());

        if status.is_success() {
            // 6. 响应处理
            if is_stream {
                use axum::body::Body;
                use axum::response::Response;
                use futures::StreamExt;

                let meta = json!({
                    "protocol": "gemini",
                    "trace_id": trace_id,
                    "original_model": model_name,
                    "mapped_model": mapped_model,
                    "request_type": config.request_type,
                    "attempt": attempt,
                    "status": status.as_u16(),
                });
                let response_stream = debug_logger::wrap_stream_with_debug(
                    Box::pin(response.bytes_stream()),
                    debug_cfg.clone(),
                    trace_id.clone(),
                    "upstream_response",
                    meta,
                );

                // [Auto-Heal] 纯思考空回复流式自愈门禁 (Pipeline First)
                let auto_heal_ctx = crate::proxy::pipeline::auto_heal::ThinkingAutoHealContext {
                    method: upstream_method,
                    original_body: wrapped_body.clone(),
                    trace_id: trace_id.clone(),
                    budget: crate::proxy::pipeline::budget::current(),
                };
                let response_stream =
                    crate::proxy::pipeline::auto_heal::wrap_stream_with_empty_thinking_auto_heal(
                        Box::pin(response_stream),
                        auto_heal_ctx,
                    );
                let s_id = session_id.clone(); // Clone for stream closure

                // [对齐其他协议] 上游已返回 200：立即向客户端返回响应头，
                // 由流生命周期的 InitialTtft 负责首字宽限；不再阻塞式 peek 首包，
                // 避免响应头被推迟、peek 期间无心跳。
                // [TTFT 单源] 响应头耗时单独记录；流式发头时 TTFT 未知。
                headers_ms = effective_attempt_start.elapsed().as_micros() as f64 / 1000.0;
                ttft_ms = crate::proxy::pipeline::stream_peek::TTFT_UNKNOWN_MS;
                let lifecycle_cfg = crate::proxy::pipeline::StreamLifecycleConfig::new(
                    "gemini",
                    "handle_generate",
                    format!(
                        "model={} session={} messages={}",
                        mapped_model, session_id, message_count
                    ),
                );
                let handler = crate::proxy::mappers::gemini::streaming::GeminiStreamHandler::new(
                    cloud_code_trace_id.clone(),
                    s_id.clone(),
                    mapped_model.clone(),
                    message_count,
                    causal_anchor.clone(),
                );
                let upstream_stream = response_stream.map(|r| r.map_err(|e| e.to_string()));
                let lifecycle_stream = crate::proxy::pipeline::run_stream_lifecycle(
                    Box::pin(upstream_stream),
                    handler,
                    lifecycle_cfg,
                );
                // 许可随流一起释放，流未结束前始终占用并发名额
                let stream = async_stream::stream! {
                    let _permit = permit;
                    let mut inner = lifecycle_stream;
                    while let Some(item) = inner.next().await {
                        yield item;
                    }
                };
                let ttft_seen = std::sync::Arc::new(std::sync::OnceLock::<f64>::new());
                let ttft_seen_cb = ttft_seen.clone();
                let ttft_start = effective_attempt_start;
                let stream = crate::proxy::pipeline::stream_peek::wrap_stream_with_ttft_probe(
                    stream,
                    ttft_start,
                    |bytes: &[u8]| {
                        crate::proxy::pipeline::stream_peek::is_heartbeat(
                            bytes,
                            crate::proxy::pipeline::stream_peek::StreamDialect::Gemini,
                        )
                    },
                    move |ttft| {
                        let _ = ttft_seen_cb.set(ttft);
                    },
                );

                if client_wants_stream {
                    let body = Body::from_stream(stream);
                    return Ok(Response::builder()
                        .header("Content-Type", "text/event-stream")
                        .header("Cache-Control", "no-cache")
                        .header("Connection", "keep-alive")
                        .header("X-Accel-Buffering", "no")
                        .header("X-Mapped-Model", &mapped_model)
                        .header("X-Upstream-Model", config.final_model.as_str())
                        .header("X-Session-Id", &client_session_id)
                        .header("X-Antigravity-Session-Id", &client_session_id)
                        .timing_stream(
                            &TimingHeaders::new(
                                clean_ms,
                                norm_ms,
                                think_fill_ms,
                                ttft_ms,
                                headers_ms,
                            ),
                            crate::proxy::pipeline::timing::StreamTtftCapture(ttft_seen.clone()),
                        )
                        .body(body)
                        .unwrap()
                        .into_response());
                } else {
                    // Collect to JSON
                    use crate::proxy::mappers::gemini::collector::collect_stream_to_json_with_anchor_and_count;
                    match collect_stream_to_json_with_anchor_and_count(
                        Box::pin(stream),
                        &s_id,
                        Some(&causal_anchor),
                        message_count,
                    )
                    .await
                    {
                        Ok(gemini_resp) => {
                            // 非流式：首块探针已产生唯一 TTFT 值
                            ttft_ms = ttft_seen
                                .get()
                                .copied()
                                .unwrap_or(crate::proxy::pipeline::stream_peek::TTFT_UNKNOWN_MS);
                            let unwrapped = unwrap_response(&gemini_resp);
                            if let Some(error_obj) = unwrapped.get("error") {
                                let code = error_obj
                                    .get("code")
                                    .and_then(|c| c.as_u64())
                                    .unwrap_or(500)
                                    as u16;
                                let status_code = StatusCode::from_u16(code)
                                    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                                warn!(
                                    "[{}] Stream collection received error in stream (status {}): {:?}",
                                    session_id, status_code, error_obj
                                );
                                return Ok(Response::builder()
                                    .status(status_code)
                                    .header("Content-Type", "application/json")
                                    .header("X-Mapped-Model", &mapped_model)
                                    .header("X-Upstream-Model", config.final_model.as_str())
                                    .header("X-Session-Id", &client_session_id)
                                    .header("X-Antigravity-Session-Id", &client_session_id)
                                    .timing(&TimingHeaders::new(
                                        clean_ms,
                                        norm_ms,
                                        think_fill_ms,
                                        ttft_ms,
                                        headers_ms,
                                    ))
                                    .body(Body::from(serde_json::to_string(&unwrapped).unwrap()))
                                    .unwrap()
                                    .into_response());
                            }

                            info!(
                                "[{}] ✓ Stream collected and converted to JSON (Gemini)",
                                session_id
                            );
                            return Ok(Response::builder()
                                .status(StatusCode::OK)
                                .header("Content-Type", "application/json")
                                .header("X-Mapped-Model", &mapped_model)
                                .header("X-Upstream-Model", config.final_model.as_str())
                                .header("X-Session-Id", &client_session_id)
                                .header("X-Antigravity-Session-Id", &client_session_id)
                                .timing(&TimingHeaders::new(
                                    clean_ms,
                                    norm_ms,
                                    think_fill_ms,
                                    ttft_ms,
                                    headers_ms,
                                ))
                                .body(Body::from(serde_json::to_string(&unwrapped).unwrap()))
                                .unwrap()
                                .into_response());
                        }
                        Err(e) => {
                            error!("Stream collection error: {}", e);
                            let error_json = serde_json::json!({
                                "error": {
                                    "code": 500,
                                    "message": format!("Stream collection error: {}", e),
                                    "status": "INTERNAL"
                                }
                            });
                            return Ok(Response::builder()
                                .status(StatusCode::INTERNAL_SERVER_ERROR)
                                .header("Content-Type", "application/json")
                                .header("X-Mapped-Model", &mapped_model)
                                .header("X-Upstream-Model", config.final_model.as_str())
                                .header("X-Session-Id", &client_session_id)
                                .header("X-Antigravity-Session-Id", &client_session_id)
                                .body(Body::from(serde_json::to_string(&error_json).unwrap()))
                                .unwrap()
                                .into_response());
                        }
                    }
                }
            }

            let mut gemini_resp: Value = response
                .json()
                .await
                .map_err(|e| (StatusCode::BAD_GATEWAY, format!("Parse error: {}", e)))?;

            // [FIX #1522] Inject Tool ID into Non-streaming Response
            crate::proxy::mappers::gemini::wrapper::inject_ids_to_response(
                &mut gemini_resp,
                &mapped_model,
            );

            // [FIX #765] Extract thoughtSignature from non-streaming response
            let inner_val = if gemini_resp.get("response").is_some() {
                gemini_resp.get("response")
            } else {
                Some(&gemini_resp)
            };

            if let Some(resp) = inner_val {
                if let Some(candidates) = resp.get("candidates").and_then(|c| c.as_array()) {
                    for cand in candidates {
                        if let Some(parts) = cand
                            .get("content")
                            .and_then(|c| c.get("parts"))
                            .and_then(|p| p.as_array())
                        {
                            for part in parts {
                                if let Some(sig) =
                                    part.get("thoughtSignature").and_then(|s| s.as_str())
                                {
                                    crate::proxy::SignatureCache::global().cache_session_signature(
                                        &session_id,
                                        sig.to_string(),
                                        message_count,
                                    );
                                    debug!("[Gemini-Response] Cached session signature (len: {}) for session: {} at count {}", sig.len(), session_id, message_count);
                                }
                            }
                        }
                    }
                }
            }

            let preceding_turn = preceding_turn_anchor.as_ref();
            crate::proxy::thinking_store::capture_gemini_response_with_preceding(
                &session_id,
                &gemini_resp,
                preceding_turn,
            );
            let unwrapped = unwrap_response(&gemini_resp);
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", "application/json")
                .header("X-Mapped-Model", &mapped_model)
                .header("X-Upstream-Model", config.final_model.as_str())
                .header("X-Session-Id", &client_session_id)
                .header("X-Antigravity-Session-Id", &client_session_id)
                .timing(&TimingHeaders::new(
                    clean_ms,
                    norm_ms,
                    think_fill_ms,
                    ttft_ms,
                    headers_ms,
                ))
                .body(Body::from(serde_json::to_string(&unwrapped).unwrap()))
                .unwrap()
                .into_response());
        }

        // 处理错误并重试
        failure_statuses.record(status);
        let status_code = status.as_u16();
        let retry_after = response
            .headers()
            .get("Retry-After")
            .and_then(|header| header.to_str().ok())
            .map(str::to_string);
        let error_text = response
            .text()
            .await
            .unwrap_or_else(|_| format!("HTTP {}", status_code));
        last_error = format!("HTTP {}: {}", status_code, error_text);
        if debug_logger::is_enabled(&debug_cfg) {
            let payload = json!({
                "kind": "upstream_response_error",
                "protocol": "gemini",
                "trace_id": trace_id,
                "original_model": model_name,
                "mapped_model": mapped_model,
                "request_type": config.request_type,
                "attempt": attempt,
                "status": status_code,
                "error_text": error_text,
            });
            debug_logger::write_debug_payload(
                &debug_cfg,
                Some(&trace_id),
                "upstream_response_error",
                &payload,
            )
            .await;
        }

        // 统一流水线决策判定：协议无关的限流与错误判定
        let classification = crate::proxy::pipeline::UpstreamClassification::classify(
            status_code,
            &error_text,
            retry_after.as_deref(),
        );

        // [Pipeline Auto-Heal] 503 过载 / 400 tool_choice 冲突 / 400 思考档位不支持 / 400 损坏图片：
        // 都是对已转出的 Gemini 报文的原地修复，修复后立即重发，不占用重试次数。
        if let Some(heal) = crate::proxy::pipeline::try_auto_heal(
            &classification,
            status_code,
            &error_text,
            &mut wrapped_body,
            &mut degraded_wrapped_body,
            &mut heal_flags,
        ) {
            used_attempts -= 1;
            crate::proxy::stage_trace::StageTrace::alert_current(
                "self_heal",
                format!("protocol=gemini kind={} status={}", heal.kind, status_code),
            );
            tokio::time::sleep(std::time::Duration::from_millis(heal.delay_ms)).await;
            continue;
        }

        if classification.is_model_not_found() {
            tracing::warn!(
                "[Gemini] Target model [{}] not found on upstream (HTTP {})",
                mapped_model,
                status_code
            );
            let dual_err = crate::proxy::handlers::common::build_dual_track_error(
                "gemini",
                status_code,
                &mapped_model,
                &error_text,
            );
            return Ok((
                StatusCode::from_u16(status_code).unwrap_or(StatusCode::NOT_FOUND),
                [
                    ("X-Mapped-Model", mapped_model.as_str()),
                    ("X-Upstream-Model", config.final_model.as_str()),
                ],
                Json(dual_err),
            )
                .into_response());
        }

        if classification.is_thought_signature_error() {
            if !retried_without_thinking {
                retried_without_thinking = true;
                tracing::warn!(
                    "[Gemini] Pipeline: Thinking signature error detected on upstream (HTTP {}). Purging corrupted signatures and retrying.",
                    status_code
                );
                // 精准定向净化 ThinkingStore 中的异构污染签名
                session_scope.purge_signatures(&mapped_model);
                used_attempts -= 1;
                continue;
            } else {
                tracing::warn!(
                    "[Gemini] Pipeline: Thinking signature error persisted after retry without thinking. Terminating retry loop."
                );
            }
        }

        // [NEW] Apply Client Adapter "let_it_crash" strategy
        let give_up = attempt > 0 && client_adapter.as_ref().is_some_and(|a| a.let_it_crash());
        if !give_up && wait_before_retry(status_code, &error_text, attempt, &trace_id).await {
            continue;
        }
        error!("Gemini upstream error {}: {}", status_code, error_text);
        break;
    }

    // 所有尝试均失败
    let final_status = failure_statuses.final_status();
    let headers = build_error_headers("gemini", Some(initial_mapped_model.as_str()), &last_error);

    let dual_err = crate::proxy::handlers::common::build_dual_track_error(
        "gemini",
        final_status.as_u16(),
        initial_mapped_model.as_str(),
        &last_error,
    );

    Ok((final_status, headers, Json(dual_err)).into_response())
}

pub async fn handle_list_models(
    State(state): State<AppState>,
    user_identity: Option<
        axum::extract::Extension<crate::proxy::middleware::auth::UserTokenIdentity>,
    >,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let entries = crate::proxy::handlers::common::collect_model_list_entries(
        &state,
        user_identity.as_ref().map(|e| &e.0),
    )
    .await;
    let models: Vec<_> = entries
        .into_iter()
        .map(|entry| {
            let display_name = entry.display_name.unwrap_or_else(|| entry.id.clone());
            json!({
                "name": format!("models/{}", entry.id),
                "version": "001",
                "displayName": display_name,
                "description": "",
                "inputTokenLimit": entry.context_limit,
                "outputTokenLimit": entry.output_limit,
                "maxTokens": entry.context_limit,
                "maxOutputTokens": entry.output_limit,
                "supportedGenerationMethods": ["generateContent", "countTokens"],
                "temperature": 1.0,
                "topP": 0.95,
                "topK": 64
            })
        })
        .collect();

    Ok(Json(json!({ "models": models })))
}

pub async fn handle_get_model(
    State(state): State<AppState>,
    Path(model_name): Path<String>,
    user_identity: Option<
        axum::extract::Extension<crate::proxy::middleware::auth::UserTokenIdentity>,
    >,
) -> impl IntoResponse {
    // [MODEL GATE] GET /v1beta/models/:model 探测端点同样接入门禁（含已下线模型族 404）
    let gated_model = match crate::proxy::handlers::common::enforce_model_gate(
        &state,
        Some(model_name.as_str()),
        "gemini",
        None,
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(rejection) => return rejection,
    };
    if let Err(rejection) = crate::proxy::handlers::common::enforce_token_model_access(
        user_identity.as_ref().map(|e| &e.0),
        model_name.as_str(),
        Some(&gated_model),
        "gemini",
        None,
    ) {
        return rejection;
    }

    if let Some(entry) =
        crate::proxy::handlers::common::find_model_list_entry(&state, &model_name).await
    {
        (
            StatusCode::OK,
            Json(json!({
                "name": format!("models/{}", entry.id),
                "version": "001",
                "displayName": entry.display_name.as_ref().unwrap_or(&entry.id),
                "description": "",
                "inputTokenLimit": entry.context_limit,
                "outputTokenLimit": entry.output_limit,
                "maxTokens": entry.context_limit,
                "maxOutputTokens": entry.output_limit,
                "supportedGenerationMethods": ["generateContent", "countTokens"],
                "temperature": 1.0,
                "topP": 0.95,
                "topK": 64
            })),
        )
            .into_response()
    } else {
        let clean_name = model_name.strip_prefix("models/").unwrap_or(&model_name);
        (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": {
                    "code": 404,
                    "message": format!(
                        "models/{} is not found for API version v1beta, or is not supported for generateContent. Call ListModels to see the list of available models and their supported methods.",
                        clean_name
                    ),
                    "status": "NOT_FOUND"
                }
            })),
        )
            .into_response()
    }
}

pub async fn handle_count_tokens(
    State(state): State<AppState>,
    Path(model_name): Path<String>,
    user_identity: Option<
        axum::extract::Extension<crate::proxy::middleware::auth::UserTokenIdentity>,
    >,
    Json(body): Json<Value>,
) -> Response {
    // [MODEL GATE] POST /v1beta/models/:model/countTokens 探测端点同样接入门禁
    let gated = match crate::proxy::handlers::common::enforce_model_gate(
        &state,
        Some(model_name.as_str()),
        "gemini",
        None,
    )
    .await
    {
        Ok(gated) => gated,
        Err(rejection) => return rejection,
    };
    if let Err(rejection) = crate::proxy::handlers::common::enforce_token_model_access(
        user_identity.as_ref().map(|e| &e.0),
        model_name.as_str(),
        Some(&gated),
        "gemini",
        None,
    ) {
        return rejection;
    }

    count_tokens_locally(&model_name, &gated, body)
}

/// countTokens 的实现。agy 不提供计数接口，用本地估算。
fn count_tokens_locally(model_name: &str, gated: &str, mut body: Value) -> Response {
    // [DEFENSE] 净化 Gemini 原生请求体中的所有 inlineData (过滤或降级空数据/损坏图片)
    crate::proxy::mappers::common_utils::sanitize_gemini_payload_inline_data(&mut body);

    // 1. 模型路由解析
    let (_gemini_thinking_fields, thinking_intent) =
        crate::proxy::pipeline::extract_gemini_thinking_intent(&body);

    let mapped_model =
        crate::proxy::acp::route_model(gated, thinking_intent.routing_effort.as_deref());

    let config = crate::proxy::mappers::common_utils::resolve_request_config(
        model_name,
        &mapped_model,
        &None,
        None,
        None,
        None,
        Some(&body),
    );

    (
        StatusCode::OK,
        [
            ("X-Mapped-Model", mapped_model.as_str()),
            ("X-Upstream-Model", config.final_model.as_str()),
        ],
        Json(json!({ "totalTokens": crate::proxy::pipeline::estimate_tokens(&body) })),
    )
        .into_response()
}
