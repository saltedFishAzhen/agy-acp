/// 上游响应与错误在统一流水线中的唯一判定分类
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamClassification {
    /// 真正的上游配额耗尽/速率限制（仅限 429）
    RateLimited { retry_after: Option<u64> },
    /// 模型不存在或不支持（404 或 模型不存在文本错误）
    ModelNotFound,
    /// 瞬时服务器故障（500 / 503 / 529，稍等片刻就可能恢复）
    TransientServerError,
    /// 思考签名失效或跨模型异构签名污染错误（400 Invalid signature in thinking block）
    ThoughtSignatureError,
    /// 上游多模态图像解码或处理失败错误（400 Unable to process input image 等）
    ImageProcessingError,
    /// 其他普通客户端错误
    OtherClientError(u16),
}

impl UpstreamClassification {
    /// 统一分类器：协议无关，全局唯一真理
    pub fn classify(status: u16, body: &str, retry_after_header: Option<&str>) -> Self {
        let lower = body.to_lowercase();
        // 1. 判定模型不存在 (广义模式匹配：无论 status 是 404, 400 还是上游服务端抛出的 500/503)
        let has_model_not_found_cue = lower.contains("model not found")
            || lower.contains("unknown model")
            || lower.contains("does not exist")
            || lower.contains("is not found")
            || lower.contains("unsupported model")
            || lower.contains("not found for api version")
            || lower.contains("publisher model")
            || lower.contains("model_not_found")
            || lower.contains("no such model")
            || lower.contains("invalid model")
            || lower.contains("model is not available");

        if status == 404 || has_model_not_found_cue {
            return UpstreamClassification::ModelNotFound;
        }

        // 2. 判定 Thinking 签名失效或跨模型异构签名污染
        //
        // cue 集合是四协议的并集（Claude 适配器历史上维护了最宽的一份，
        // 包含字段缺失 / 反序列化失败 / 块顺序错误等上游原始措辞）。
        // 任何新增方言都应补到这里，而不是在各适配器里再写一份 contains。
        let has_signature_error_cue = lower.contains("invalid thought signature")
            || lower.contains("invalid `signature`")
            || lower.contains("invalid signature")
            || lower.contains("thought_signature")
            || lower.contains("thoughtsignature")
            || lower.contains("thinking.signature")
            || lower.contains("thinking.thinking")
            || lower.contains("corrupted thought signature")
            || lower.contains("failed to deserialise")
            || lower.contains("thinking block")
            || lower.contains("found `text`")
            || lower.contains("found 'text'")
            || lower.contains("must be `thinking`")
            || lower.contains("must be 'thinking'");

        if status == 400 && has_signature_error_cue {
            return UpstreamClassification::ThoughtSignatureError;
        }

        // 3. 判定上游图像解码/处理失败 (400 Unable to process input image)
        if Self::is_image_processing_error_str(status, body) {
            return UpstreamClassification::ImageProcessingError;
        }

        // 4. 判定真正的限流
        if status == 429 {
            let delay = crate::proxy::upstream::retry::parse_retry_delay(body, retry_after_header)
                .map(|ms| ms.saturating_add(999) / 1000);
            return UpstreamClassification::RateLimited { retry_after: delay };
        }

        // 5. 瞬时故障
        if matches!(status, 500 | 503 | 529) {
            return UpstreamClassification::TransientServerError;
        }

        UpstreamClassification::OtherClientError(status)
    }

    /// 该分类是否为模型不存在
    pub fn is_model_not_found(&self) -> bool {
        matches!(self, UpstreamClassification::ModelNotFound)
    }

    /// 该分类是否为思考签名失效/异构签名污染
    pub fn is_thought_signature_error(&self) -> bool {
        matches!(self, UpstreamClassification::ThoughtSignatureError)
    }

    /// 该分类是否为上游图像解码/处理失败
    pub fn is_image_processing_error(&self) -> bool {
        matches!(self, UpstreamClassification::ImageProcessingError)
    }

    /// 判断是否为上游多模态图像解码或处理错误 (400 "Unable to process input image")
    pub fn is_image_processing_error_str(status: u16, body: &str) -> bool {
        if status != 400 {
            return false;
        }
        let lower = body.to_lowercase();
        lower.contains("unable to process input image")
            || lower.contains("failed to process input image")
            || lower.contains("cannot process input image")
            || lower.contains("could not process image")
            || lower.contains("error processing input image")
            || lower.contains("invalid input image")
            || lower.contains("unable to decode image")
            || lower.contains("unsupported image format")
            || lower.contains("image decoding failed")
            || (lower.contains("process input image")
                && lower.contains("developers.generativeai.google"))
    }

    /// 判定上游错误是否为模型算力/集群容量耗尽 (MODEL_CAPACITY_EXHAUSTED / 503 / 504)
    pub fn is_model_capacity_exhausted(status: u16, body: &str) -> bool {
        matches!(status, 503 | 504)
            && (body.contains("MODEL_CAPACITY_EXHAUSTED")
                || body.contains("No capacity available for model"))
    }

    /// 判断是否为上游服务过载（HTTP 503 / 529，或 500/504 等返回 "model is overloaded"）
    pub fn is_server_overloaded(status: u16, body: &str) -> bool {
        status == 503
            || status == 529
            || ((status >= 500 || status == 408) && body.to_lowercase().contains("overloaded"))
    }

    /// 是否为强制工具调用与思考冲突错误 (400 "Thinking may not be enabled when tool_choice forces tool use", Fixes #3721)
    pub fn is_thinking_tool_choice_conflict(status: u16, body: &str) -> bool {
        if status != 400 {
            return false;
        }
        let lower = body.to_lowercase();
        lower.contains("thinking may not be enabled when tool_choice forces tool use")
            || (lower.contains("thinking")
                && lower.contains("tool_choice")
                && lower.contains("forces tool use"))
    }

    /// 是否为上游拒绝 forced tool_choice 错误 (400 "tool_choice: type ... not supported for this model", Ref #4033, PR #4042)
    pub fn is_unsupported_forced_tool_choice(status: u16, body: &str) -> bool {
        if status != 400 {
            return false;
        }
        let lower = body.to_lowercase();
        lower.contains("tool_choice") && lower.contains("not supported for this model")
    }

    /// 是否为账号不支持所请求的思考档位
    /// (400 "Thinking level is unsupported: THINKING_LEVEL_XHIGH")。
    ///
    /// `fetchAvailableModels` 对所有账号都把 `-xhigh` 声明为扩展档 `thinkingLevel: 100`，
    /// 但部分账号在生成时拒绝该档位，目录本身无法区分哪些账号会拒绝。
    pub fn is_unsupported_thinking_level(status: u16, body: &str) -> bool {
        status == 400
            && body
                .to_lowercase()
                .contains("thinking level is unsupported")
    }

    /// 是否为上游输入 token 数量超过上下文硬上限的 400 错误
    /// (例如 "The input token count exceeds the maximum number of tokens allowed (1048576); input token count: 1050377")。
    pub fn is_input_token_limit_exceeded(status: u16, body: &str) -> bool {
        status == 400
            && body
                .to_ascii_lowercase()
                .contains("exceeds the maximum number of tokens")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_server_overloaded() {
        assert!(UpstreamClassification::is_server_overloaded(503, ""));
        assert!(UpstreamClassification::is_server_overloaded(529, ""));
        assert!(UpstreamClassification::is_server_overloaded(
            500,
            r#"{"error":{"message":"The model is overloaded."}}"#
        ));
        assert!(UpstreamClassification::is_server_overloaded(
            504,
            "Gateway Timeout: upstream overloaded"
        ));
        assert!(!UpstreamClassification::is_server_overloaded(
            429,
            "quota exhausted"
        ));
        assert!(!UpstreamClassification::is_server_overloaded(200, "OK"));
        assert!(!UpstreamClassification::is_server_overloaded(
            404,
            "Not Found"
        ));
    }

    #[test]
    fn test_is_thinking_tool_choice_conflict() {
        let err_body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"Thinking may not be enabled when tool_choice forces tool use."}}"#;
        assert!(UpstreamClassification::is_thinking_tool_choice_conflict(
            400, err_body
        ));
        let err_body_opus = r#"{"error":{"code":400,"message":"tool_choice: type \"tool\" and \"any\" are not supported for this model.","status":"INVALID_ARGUMENT"}}"#;
        assert!(!UpstreamClassification::is_thinking_tool_choice_conflict(
            400,
            err_body_opus
        ));
        assert!(!UpstreamClassification::is_thinking_tool_choice_conflict(
            200, err_body
        ));
        assert!(!UpstreamClassification::is_thinking_tool_choice_conflict(
            400,
            "Normal 400 bad request"
        ));
    }

    #[test]
    fn test_is_unsupported_forced_tool_choice_classifier() {
        let err_plural = r#"{"error":{"code":400,"message":"tool_choice: type \"tool\" and \"any\" are not supported for this model.","status":"INVALID_ARGUMENT"}}"#;
        let err_singular = r#"{"error":{"code":400,"message":"tool_choice: type \"any\" is not supported for this model.","status":"INVALID_ARGUMENT"}}"#;
        assert!(UpstreamClassification::is_unsupported_forced_tool_choice(
            400, err_plural
        ));
        assert!(UpstreamClassification::is_unsupported_forced_tool_choice(
            400,
            err_singular
        ));
        assert!(!UpstreamClassification::is_unsupported_forced_tool_choice(
            500, err_plural
        ));
        assert!(!UpstreamClassification::is_unsupported_forced_tool_choice(
            400,
            "Normal 400 bad request"
        ));
    }

    #[test]
    fn test_is_unsupported_thinking_level() {
        let err_body = r#"{"error":{"code":400,"message":"Thinking level is unsupported: THINKING_LEVEL_XHIGH","status":"INVALID_ARGUMENT"}}"#;
        assert!(UpstreamClassification::is_unsupported_thinking_level(
            400, err_body
        ));
        // 非 400 不触发（避免与 503 过载降级重叠）
        assert!(!UpstreamClassification::is_unsupported_thinking_level(
            503, err_body
        ));
        assert!(!UpstreamClassification::is_unsupported_thinking_level(
            400,
            "Normal 400 bad request"
        ));
        // 分类本身不变：仍是普通客户端错误，不会被当成模型不存在
        assert_eq!(
            UpstreamClassification::classify(400, err_body, None),
            UpstreamClassification::OtherClientError(400)
        );
    }

    #[test]
    fn test_image_processing_error_classification() {
        let err_body = r#"API Error: 400 Unable to process input image. Please retry or report in https://developers.generativeai.google/guide/troubleshooting"#;
        let classification = UpstreamClassification::classify(400, err_body, None);
        assert_eq!(classification, UpstreamClassification::ImageProcessingError);
        assert!(classification.is_image_processing_error());

        assert!(UpstreamClassification::is_image_processing_error_str(
            400, err_body
        ));
        assert!(UpstreamClassification::is_image_processing_error_str(
            400,
            r#"{"error":{"message":"Failed to process input image due to decoding error"}}"#
        ));
        assert!(!UpstreamClassification::is_image_processing_error_str(
            200, err_body
        ));
        assert!(!UpstreamClassification::is_image_processing_error_str(
            400,
            "Invalid signature in thinking block"
        ));
    }

    #[test]
    fn test_is_input_token_limit_exceeded() {
        let with_parens = r#"{"error":{"code":400,"message":"The input token count exceeds the maximum number of tokens allowed (1048576); input token count: 1050377.","status":"INVALID_ARGUMENT"}}"#;
        let without_parens =
            "The input token count exceeds the maximum number of tokens allowed 1048576";
        assert!(UpstreamClassification::is_input_token_limit_exceeded(
            400,
            with_parens
        ));
        assert!(UpstreamClassification::is_input_token_limit_exceeded(
            400,
            without_parens
        ));
        assert!(!UpstreamClassification::is_input_token_limit_exceeded(
            500,
            with_parens
        ));
        assert!(!UpstreamClassification::is_input_token_limit_exceeded(
            400,
            "Invalid signature in thinking block"
        ));
    }
}
