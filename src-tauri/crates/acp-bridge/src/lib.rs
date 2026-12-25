//! 把官方 `agy acp` 当作网关上游，支持对话、图片生成与多模态媒体输入。
//!
//! 分层（每层只依赖它下面的层）：
//! - [`rpc`]：`agy acp` 子进程与 JSON-RPC 收发，不懂 ACP 语义；
//! - [`mcp`]：仅监听回环地址的 MCP 服务，把客户端工具暴露给 agy，并挂起调用等待结果；
//! - [`translate`]：Gemini 报文与 ACP prompt / SSE 之间的纯函数转换；
//! - [`bridge`]：会话引擎，负责会话复用、工具往返与流式输出；
//! - [`media`]：图片生成，使用独立的 agent 进程与只含 `generate_image` 的代理。

pub mod bridge;
pub mod error;
pub mod mcp;
pub mod media;
pub mod rpc;
pub mod translate;

pub use bridge::{Bridge, BridgeConfig, BridgeStatus};
pub use error::BridgeError;
pub use media::ImageBackend;
