# ACP 上游模式（`agy acp`）

## 这是什么

ACP 模式不再由网关自己拿 OAuth token 请求 Google，而是启动官方 Antigravity CLI 的 `agy acp` 子进程（实测版本 **1.6.4**），通过 ACP 协议（stdio 上的 JSON-RPC）与它通信，把网关请求交给 agy 的 Agent 执行。

- **一个实例只用一个账号**：账号在 agy 自己的配置目录里登录，启用后账号池、轮换和配额调度不参与。
- **默认不变**：原有 OAuth 模式保留且默认不变；ACP 模式默认关闭，需显式开启。
- **后台任务不参与**：ACP 模式下网关不会用本地账号做后台额度刷新和定时预热，登录与额度完全由 agy 自己管理。

## 官方安装事实

官方来源：

- 官网 CLI 快速入门：<https://antigravity.google/docs/cli>
- 官网认证文档：<https://antigravity.google/docs/install/?tab=cli>
- 官网 ACP 文档（`agy acp` 参数、`--login`、模型/思考级别）：<https://antigravity.google/docs/ide/extensions/acp>
- 官网故障排查（自更新开关、keyring 说明）：<https://antigravity.google/docs/cli/troubleshooting>
- 官方安装脚本：<https://antigravity.google/cli/install.sh>
- 官方 GitHub 仓库：<https://github.com/google-antigravity/antigravity-cli>
- 官方 Releases（1.6.4）：<https://github.com/google-antigravity/antigravity-cli/releases/tag/1.6.4>

结论：

1. **Linux 安装方式**：官方一键脚本 `curl -fsSL https://antigravity.google/cli/install.sh | bash`，默认装到 `~/.local/bin/agy`，支持 `-d/--dir <path>` 指定安装目录。
2. **支持架构**：Linux **amd64**（x86_64）和 **arm64**（aarch64），要求 **glibc** 系统（官方脚本不支持 musl/Alpine）；本项目镜像 `debian:bookworm-slim`（glibc 2.36）满足要求。
3. **版本固定**：官方 `install.sh` 只安装最新版，不能固定版本。镜像改为直接下载官方 GitHub Releases 对应 tag 的资产并校验 SHA256：
   - amd64：`agy_cli_linux_x64.tar.gz`
   - arm64：`agy_cli_linux_arm64.tar.gz`
   （URL 形如 `https://github.com/google-antigravity/antigravity-cli/releases/download/<版本>/agy_cli_linux_<x64|arm64>.tar.gz`。）
4. **自动更新**：官方支持 `AGY_CLI_DISABLE_AUTO_UPDATE=true` 关闭自更新（见官网故障排查文档），镜像与 compose 均已默认开启。
5. **无桌面登录**：运行 `agy acp --login --gemini-dir <目录>`（官方 ACP 文档支持，兼容 SSH）。终端会打印 Google 授权链接，在你自己电脑的浏览器打开完成授权后，把授权码**或落地页完整 URL** 粘回终端回车即可，登录完成后命令自动退出，服务端不需要浏览器或桌面。
6. **凭据存放**：默认优先写系统密钥环（Linux Secret Service / D-Bus）；没有 D-Bus 会话（无头主机、容器）时回退文件存储，位置为 `<gemini-dir>/antigravity-cli/antigravity-oauth-token`。设 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`（1.6.4 二进制支持）可强制使用文件凭据，Docker compose 已默认开启，确保凭据落在持久卷里。

## 怎么启用

### 1. 桌面端（GUI）

1. 先安装 agy（Linux/macOS 用官方 `install.sh`；Windows 用官方 `irm https://antigravity.google/cli/install.ps1 | iex`），并用 `agy --version` 确认。
2. 打开管理界面的 **API 反代** 页面，展开并开启 **ACP 上游 (agy acp)** 卡片。
3. 可选填写 **agy 可执行文件路径**（留空从 `PATH` 查找 `agy`）和 **agy 独立配置目录**（留空默认 `<数据目录>/acp/gemini`）。
4. 卡片会显示状态徽标（未启用 / 运行中 / 未登录 / 出错）、agy 版本与模型数；未登录时界面会直接显示可执行的登录命令。把该命令复制到本机终端执行并完成授权后，重启反代服务使 ACP 设置生效（可点卡片上的刷新按钮确认状态变为运行中）。

### 2. 无界面 / Headless / CLI

用环境变量（优先级高于配置文件）：

```bash
export ABV_ACP_ENABLED=1
# 可选，默认从 PATH 找 agy：
# export ABV_AGY_PATH=/path/to/agy
# 可选，默认 <数据目录>/acp/gemini（容器内数据目录默认 /root/.antigravity_tools，受 ABV_DATA_DIR 影响）：
# export ABV_ACP_GEMINI_DIR=/data/acp/gemini
# 无头 Linux 建议固定使用 gemini_dir 下的文件凭据，并关闭自更新：
export AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1
export AGY_CLI_DISABLE_AUTO_UPDATE=true
```

或在 `<数据目录>/gui_config.json` 的 `proxy.acp` 下配置（与 GUI 读写同一字段）：

```json
{
  "proxy": {
    "acp": {
      "enabled": true,
      "agy_path": null,
      "gemini_dir": null
    }
  }
}
```

保存后重启网关 / 反代服务。随后在运行网关的同一环境执行登录（**`--gemini-dir` 必须与网关实际生效目录完全一致**）：

```bash
agy acp --login --gemini-dir "/path/to/acp/gemini"
```

把终端打印的链接放到本机浏览器完成 Google 授权，再把授权码（或落地页完整 URL）粘回该终端回车，命令即退出。

### 3. Docker（GHCR 预构建镜像）

镜像由 `.github/workflows/docker.yml`（**Docker Image** 工作流）在 GitHub CI 原生构建（amd64 用 `ubuntu-latest`、arm64 用 `ubuntu-24.04-arm`，不用 QEMU，`USE_MIRROR=false`），每个架构先 `load` 到本地做冒烟测试（`agy --version` 输出 1.6.4；`ABV_ACP_ENABLED=1` 和随机 `API_KEY` 启动未登录容器，限时 `/health` 返回 200，且带 `API_KEY` 请求 `/api/proxy/acp/status` 返回 `enabled=true`、`logged_in=false`、非空 `login_command`），两个架构都通过后才推送并合并多架构清单。镜像地址为 `ghcr.io/<仓库所有者小写>/<仓库名小写>`，本仓库默认 `ghcr.io/saltedfishazhen/agy-acp`。

**镜像标签规则**：

- push 到 `main`：`latest` 和 `sha-<短哈希>`
- push `v*` 标签：版本号标签（如 `v4.8.2`）；带 `-` 的预发布标签（如 `v4.8.2-beta.1`）**不更新 `latest`**，正式 `v*` 标签同时更新 `latest`。注意 `v*` 标签还会触发 `release.yml` 发布桌面端
- push `docker-v*` 标签：**只构建镜像**，不发布桌面端；镜像标签去掉 `docker-` 前缀（如 `docker-v5.0.8-acp.1` 得到 `v5.0.8-acp.1`），是否更新 `latest` 的规则同上
- 手动触发（`workflow_dispatch`）：`sha-<短哈希>`；在 `main` 分支上手动触发时同时更新 `latest`
- 每次构建另推送架构标签 `sha-<短哈希>-amd64` 和 `sha-<短哈希>-arm64`，多架构清单从这两个标签合并（同时便于单独排障）

**注意 GHCR 可见性**：包首次发布后可能是私有的。公开拉取前请到 GitHub 仓库的 **Packages → 包设置（Package settings → Change visibility）** 把包改为 Public，否则先在宿主机执行 `docker login ghcr.io` 再拉取。

日常部署与升级直接拉预构建镜像（在仓库根目录执行）：

```bash
export API_KEY='换成强随机密钥'

# 首次拉取
docker compose -f docker/docker-compose.acp.yml pull

# 首次登录：用 run 不依赖服务已启动，也不占用宿主端口映射；必须加 --entrypoint agy 覆盖网关 ENTRYPOINT
docker compose -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  antigravity-manager acp --login --gemini-dir /root/.antigravity_tools/acp/gemini

# 在本地浏览器完成授权、把授权码（或落地页完整 URL）粘回终端后启动
docker compose -f docker/docker-compose.acp.yml up -d

# 以后日常升级
docker compose -f docker/docker-compose.acp.yml pull
docker compose -f docker/docker-compose.acp.yml up -d
```

想换固定标签可在环境或 `.env` 里设 `ACP_IMAGE`（如 `ACP_IMAGE=ghcr.io/saltedfishazhen/agy-acp:sha-<短哈希>`）。若容器已在运行，也可用 `exec` 登录（`exec` 直接执行命令，不需要 `--entrypoint`）：

```bash
docker compose -f docker/docker-compose.acp.yml exec antigravity-manager \
  agy acp --login --gemini-dir /root/.antigravity_tools/acp/gemini
```

**自行构建镜像**（例如改了本地代码）才使用 `build`：

```bash
docker compose -f docker/docker-compose.acp.yml build
docker compose -f docker/docker-compose.acp.yml up -d
```

**再开第二个实例**：每个实例用不同的 compose 项目名 `-p`、不同宿主端口 `PORT` 和不同 `API_KEY`；命名卷 `acp_data` 会按项目名隔离成 `<项目名>_acp_data`，数据和登录态互不共享：

```bash
# 第二个账号（端口 8046，项目名 agy-acp-2）
API_KEY='第二个强密钥' PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml pull
API_KEY='第二个强密钥' PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  antigravity-manager acp --login --gemini-dir /root/.antigravity_tools/acp/gemini
API_KEY='第二个强密钥' PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml up -d
```

镜像构建参数（三个 `docker/Dockerfile*` 均支持）：

| 构建参数 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `AGY_VERSION` | `1.6.4` | 安装的 agy 版本，取自官方 GitHub Release 同名 tag 资产 |
| `AGY_SHA256_AMD64` | `67034c90fbd89a50bf474a1031c2aef8a4af9233ee9bab085a103636cd417ff0` | `agy_cli_linux_x64.tar.gz` 的官方 SHA256（来自 Release API `digest` 并实下载核对） |
| `AGY_SHA256_ARM64` | `eeade1b2b4f13bb950c1eceea202ba3ed3476ddc09a356ee442c711293361564` | `agy_cli_linux_arm64.tar.gz` 的官方 SHA256（同上） |
| `INSTALL_AGY` | `1` | 设为 `0` 时最终镜像不装 agy（需自行提供 agy 并配置路径才能用 ACP） |
| `USE_MIRROR` | `auto` | 原有 apt / npm / cargo 镜像逻辑不变；agy 包只走官方 GitHub 源，不受 `USE_MIRROR` 影响 |

构建阶段**不请求 `api.github.com`**（避免 CI 共享出口 IP 未认证限流）。下载后先用对应 `AGY_SHA256_*` 做 SHA256 校验，解压安装到 `/usr/local/bin/agy` 后再核对 `agy --version`。

**修改版本**：改 `AGY_VERSION` 时必须同时传对应的 `AGY_SHA256_AMD64` 和 `AGY_SHA256_ARM64`（值从该版本 GitHub Release API 的 `digest` 获取），否则格式检查或 `sha256sum -c` 校验失败、构建直接失败：

```bash
docker build \
  --build-arg AGY_VERSION=1.6.5 \
  --build-arg AGY_SHA256_AMD64=<1.6.5_x64_digest> \
  --build-arg AGY_SHA256_ARM64=<1.6.5_arm64_digest> \
  -f docker/Dockerfile .
```

## 支持的能力

- **模型选择**：通过 ACP 的 `model` 配置项选择模型，可选列表来自 agy 当前账号可用的模型（GUI 卡片也会显示模型数）。
- **思考档位**：映射到 ACP `thought_level`；官方 ACP 支持 `None` / `Low` / `Medium` / `High` / `Extra` / `Max`，具体可选档位取决于当前模型与账号套餐。
- **工具调用**：通过桥接内置的本地 MCP 服务把客户端工具暴露给 agy，支持工具调用请求、客户端执行结果回传与多轮工具往返。
- **图片生成**：支持图片生成请求（使用独立的 agent 进程处理）。
- **音频转写**：支持音频输入（`audio/*` 媒体块）交给模型做转写与理解。
- **token 计数**：`countTokens` 接口在 ACP 模式下是**本地估算**，不请求 agy；只有生成响应里的 token 用量才来自 agy 上报（`turnUsage` / `usage`）并回填。
- **预热**：检查 agy 进程、登录状态与目标模型是否可用；只有显式测活（`probe` / `probe_intent`）才真正发起一次低档位生成请求，避免定时预热白白消耗额度。

## 明确不支持

以下能力 ACP 上游**不支持或不保证生效**，调用方不要依赖：

- `temperature`
- `maxOutputTokens`（输出长度上限不受它精确控制）
- 停止词（`stopSequences` / `stop`）
- 强制工具选择（如 `tool_choice` / `toolConfig` 指定必须调某个工具；是否调工具由 agy 自行决定）
- 精确思考预算（`thinkingBudget` 只映射到离散的思考档位，不保证按精确 token 数控制思考开销）
- 多账号轮换（单实例只用一个 agy 登录账号；要多账号只能开多个独立实例）

## 已知行为

- **429 立即返回**：单账号限流时无号可换，网关和 agy 都不重试，由客户端决定何时再试。
- **多个工具调用会逐个执行**：同一轮里模型发出多个工具调用时按串行往返处理，不并行执行，整体耗时随工具调用次数累加。
- **历史被改写时会新建会话重放**：桥接层按历史前缀指纹复用 ACP 会话；当客户端压缩、编辑或截断历史（或原会话已过期淘汰）导致无法续用时，会新建一个 ACP 会话并重放完整历史。结果正确性不受影响，但首字延迟和上下文开销会上升。
- **单次工具调用有 180 秒硬超时**：agy 1.6.4 对单次工具调用设了 180 秒硬超时，保活与进度通知都无法延长。网关在 170 秒时主动放弃旧会话，客户端结果晚到时用完整历史新建会话重放，结果不受影响，但要多花一次上下文。
- **不做本地账号的后台额度刷新与定时预热**：ACP 模式下后台额度刷新和定时预热不会拿本地账号去跑。

## 排障

- **拉取镜像失败（`denied` / `unauthorized` / `not found`）**
  - 确认镜像名与标签拼写正确；该仓库镜像为 `ghcr.io/saltedfishazhen/agy-acp`。
  - 首次发布的 GHCR 包默认可能是私有的：去 GitHub Packages 设置改为 Public，或先 `docker login ghcr.io`。

- **容器里提示找不到 `agy` / 启动失败**
  - 自行构建时确认 `INSTALL_AGY` 不是 `0`，且目标架构是 `amd64` 或 `arm64`。
  - 非容器部署确认 `agy` 在 `PATH` 中，或把 `ABV_AGY_PATH`（或 GUI 的路径项）设为 `which agy` 的绝对路径。
  - 运行 `agy --version` 和 `agy acp --help` 确认安装的是带 ACP 的版本（本文按 1.6.4 验证）。

- **报 401 / `Authentication required`（ACP 错误码 `-32000`）/ `agy is not logged in`**
  - 最常见原因是登录时和网关运行时的 `--gemini-dir` 不一致。核对 `ABV_ACP_GEMINI_DIR`、GUI 配置项和登录命令三处路径完全相同。
  - 非容器若同时设了 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE`：登录和运行网关的环境都要带上同一个值，否则可能一个写文件、另一个读密钥环。
  - 登录成功后重启反代服务或容器再重试。

- **容器重启后掉登录**
  - 确认持久卷挂到了 `/root/.antigravity_tools`，且 `ABV_ACP_GEMINI_DIR` 没有指到卷外路径。
  - 确认容器内 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` 生效（compose 已默认设置），避免凭据落进容器临时密钥环。

- **Linux 无头环境 keyring 报错或挂起（`secret keyring is locked`、D-Bus 警告）**
  - 官方文档建议在无头/SSH 下配置活动的 D-Bus 会话和密钥环守护进程（`dbus-launch`）；若不想维护密钥环，使用 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` 走 `gemini_dir` 下的文件凭据（Docker 模式已默认启用）。

- **自行构建时 agy 下载失败或 SHA256 校验失败**
  - agy 安装包只从 `github.com` / `release-assets.githubusercontent.com` 下载，`USE_MIRROR` 不代理它；构建机需能访问 GitHub Releases。
  - 若改过 `AGY_VERSION`，确认 `AGY_SHA256_AMD64` / `AGY_SHA256_ARM64` 已同步改为该版本的官方 `digest`，且写的是 64 位十六进制 SHA256，不是 SHA512。默认 `1.6.4` 直接沿用 Dockerfile 默认值即可。

- **工具调用迟迟不返回**
  - 工具由客户端（而非 agy 内部）执行，检查客户端是否收到工具调用并回传了结果、是否有工具等待人工确认；注意单次工具调用 180 秒的 agy 硬超时。
  - 查看网关日志（Docker：`docker compose -f docker/docker-compose.acp.yml logs -f --tail=200`）和 agy 日志；官方 ACP 文档给出的默认日志位置为 `~/.gemini/antigravity-cli/log/acp-*.log`，自定义 `--gemini-dir` 时在对应 `gemini_dir` 目录下查找。
