use serde_json::{json, Value};

/// 桥接层错误。`status` 直接作为合成上游响应的 HTTP 状态码。
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct BridgeError {
    pub status: u16,
    pub message: String,
}

impl BridgeError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    /// agy 进程不可用（未安装、启动失败、已退出）。
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(503, message)
    }

    /// agy 返回了无法使用的结果。
    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(502, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(504, message)
    }

    /// Google API 风格的错误体，供现有的上游错误分类逻辑直接解析。
    pub fn to_google_error(&self) -> Value {
        let status = match self.status {
            400 => "INVALID_ARGUMENT",
            401 => "UNAUTHENTICATED",
            403 => "PERMISSION_DENIED",
            404 => "NOT_FOUND",
            429 => "RESOURCE_EXHAUSTED",
            501 => "NOT_IMPLEMENTED",
            503 => "UNAVAILABLE",
            504 => "DEADLINE_EXCEEDED",
            _ => "INTERNAL",
        };
        json!({"error": {"code": self.status, "message": self.message, "status": status}})
    }
}
