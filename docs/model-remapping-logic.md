# 模型重映射逻辑（当前实现）

最后更新：2026-12-25

本文描述当前网关（ACP 唯一上游）中的模型重映射链路。

## 1）整体流程

OpenAI Responses / Chat、Anthropic Messages 与 Gemini 原生协议的适配器在请求入口对模型名做归一化后，统一进入静态模型路由：

- 代码：`src-tauri/src/proxy/common/model_mapping.rs`
  - `resolve_model_route`
  - `resolve_model_route_with_effort` / `resolve_model_route_with_effort_and_pool`

模型路由确定目标模型后，请求由共享 pipeline 完成参数清洗与思考配置处理，再交给 ACP 桥接层通过 `agy acp` 执行。ACP 桥接层按 ACP 协议选择 agy 当前登录账号可用的模型。

## 2）映射优先级

自定义映射解析 `resolve_custom_model_route(original_model, custom_mapping)` 的优先级从高到低为：

1. 官方淘汰转发规则：`DYNAMIC_MODEL_FORWARDING_RULES`。
2. 用户自定义精确映射：`custom_mapping[original_model]`（含大小写与规范化匹配）。
3. 用户自定义通配符映射：按“非 `*` 字符数”比较，越具体优先级越高。

命中自定义映射后：

- 若目标值以 `auto:` 开头，交由 `resolve_adaptive_target` 按规则解析自适应目标模型。
- 若客户端显式指定了非默认思考等级（如 `effort=low` / `high`），且未开启 `override_suffixed_models` 覆盖保护冲突时，按显式思考档位调整目标模型的档位后缀。
- 最终经 `map_claude_model_to_gemini` 做内置 Claude → Gemini 模型名归一化。

未命中自定义映射时：

- 带 `-online` 后缀的模型名会先剥离该后缀（保留联网开关），再对基础模型名递归走模型路由。
- 按内置默认规则（`map_claude_model_to_gemini`、泛别名归一化、思考档位后缀路由）解析目标模型。

## 3）可用模型目录与展示

- 上游可用模型来自 agy 通过 ACP 上报的模型列表（`get_acp_status` 的 `models` 字段，REST 对应 `GET /api/proxy/acp/status`）。
- 前端模型选择器（`useProxyModels`）以该列表为数据源，保留模型家族分组与排序，并合入自定义映射中的非通配符别名；网关支持图片生成模型（如 `gemini-3.1-flash-image`），即使 agy 目录未单独列出也会保留展示。
- 被 `blocked_models` 配置禁用的模型会在网关侧拦截。

## 4）日志观测点

模型路由决策会输出 `[Router]` 前缀的日志（如自定义映射命中、通配符命中或按显式思考档位调整后缀），可在日志监控与运行日志中检索确认最终上游模型。
