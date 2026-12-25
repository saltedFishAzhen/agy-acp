//! 模型权限的离线回归：禁用的模型必须在网关内被拒绝，不得到达 agy。
use crate::models::model_access::{ModelAccessMode, ModelAccessRule};
use crate::proxy::{
    pipeline::{budget, terminal},
    server::admin_parity_tests::build_test_app_state,
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::post,
    Router,
};
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
async fn review_regressions_real_protocol_entries_deny_final_model() {
    let guard = crate::modules::config::TestDataDirGuard::new("review_final_acl");
    crate::proxy::update_thinking_budget_config(Default::default());
    let state = build_test_app_state(guard.dir.clone());
    state.security.write().await.auth_mode = crate::proxy::ProxyAuthMode::Strict;
    crate::modules::user_token_db::init_db().unwrap();
    let user = crate::modules::user_token_db::create_token(
        "review".into(),
        "never".into(),
        None,
        0,
        None,
        None,
        None,
        Some(ModelAccessRule {
            mode: ModelAccessMode::Deny,
            patterns: vec![
                "claude-opus-5-5-high".into(),
                "gemini-3.1-flash-image".into(),
            ],
        }),
    )
    .unwrap();
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(crate::proxy::handlers::openai::handle_chat_completions),
        )
        .route(
            "/v1/responses",
            post(crate::proxy::handlers::openai::handle_completions),
        )
        .route(
            "/v1/messages",
            post(crate::proxy::handlers::claude::handle_messages),
        )
        .route(
            "/v1beta/models/:model",
            post(crate::proxy::handlers::gemini::handle_generate),
        )
        .route(
            "/v1/images/generations",
            post(crate::proxy::handlers::openai::handle_images_generations),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.security.clone(),
            crate::proxy::middleware::auth::auth_middleware,
        ))
        .layer(axum::middleware::from_fn(
            crate::proxy::stage_trace::stage_trace_middleware,
        ))
        .with_state(state.clone());
    let cases = [
        (
            "/v1/chat/completions",
            json!({"model":"claude-opus-5-5", "reasoning_effort":"high", "messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            "/v1/responses",
            json!({"model":"claude-opus-5-5", "reasoning":{"effort":"high"}, "input":"hello"}),
        ),
        (
            "/v1/messages",
            json!({"model":"claude-opus-5-5", "max_tokens":128, "thinking":{"type":"adaptive"}, "output_config":{"effort":"high"}, "messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            "/v1beta/models/claude-opus-5-5:generateContent",
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"thinkingConfig":{"thinkingLevel":"HIGH"}}}),
        ),
        (
            "/v1/images/generations",
            json!({"model":"gemini-3.1-flash-image-4k", "prompt":"hello"}),
        ),
    ];
    for (uri, body) in cases {
        let response = tokio::time::timeout(
            Duration::from_secs(5),
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {}", user.token))
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            ),
        )
        .await
        .unwrap_or_else(|_| panic!("{uri}: authorization must finish without network or deadlock"))
        .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{uri}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[tokio::test]
async fn review_regressions_upstream_guard_survives_forks_and_blocks_counting() {
    let ctx = budget::RequestContext::new(budget::deadline_now());
    ctx.set_model_access(
        Some(ModelAccessRule {
            mode: ModelAccessMode::Deny,
            patterns: vec!["*high".into()],
        }),
        "bare-alias",
    );
    // This is the actual transport entry; denied calls must return before reaching agy.
    for (method, body) in [
        (
            "generateContent",
            json!({"model":"claude-opus-5-5-high","request":{}}),
        ),
        (
            "streamGenerateContent",
            json!({"model":"claude-opus-5-5-high","request":{}}),
        ),
        (
            "countTokens",
            json!({"request":{"model":"models/claude-opus-5-5-high"}}),
        ),
    ] {
        let child = ctx.fork();
        let error = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::spawn(async move {
                budget::scope(child, crate::proxy::upstream::client::call(method, &body))
                    .await
                    .err()
                    .unwrap()
            }),
        )
        .await
        .unwrap()
        .unwrap();
        let terminal = terminal::classify(&error).unwrap();
        assert_eq!(terminal, terminal::UpstreamTerminal::ModelAccess);
        assert_eq!(terminal.status(), StatusCode::FORBIDDEN);
    }
}
