# Agy ACP 🚀
> 基于官方 `agy acp` 的本地 AI API 网关桌面应用。

<div align="center">
  <img src="public/icon.png" width="100" height="100" alt="Agy ACP Logo">
  <h3>Agy ACP</h3>
  <p>连接官方 Antigravity CLI（ACP），通过统一本地网关服务各类 AI 客户端。</p>

  <p>
    <a href="https://github.com/saltedFishAzhen/agy-acp/releases">
      <img src="https://img.shields.io/github/v/release/saltedFishAzhen/agy-acp?color=blue&style=flat-square" alt="GitHub release">
    </a>
    <a href="https://github.com/saltedFishAzhen/agy-acp">
      <img src="https://img.shields.io/github/v/tag/saltedFishAzhen/agy-acp?style=flat-square" alt="Version">
    </a>
    <img src="https://img.shields.io/badge/Tauri-v2-orange?style=flat-square" alt="Tauri">
    <img src="https://img.shields.io/badge/Backend-Rust-red?style=flat-square" alt="Rust">
    <img src="https://img.shields.io/badge/Frontend-React-61DAFB?style=flat-square" alt="React">
    <img src="https://img.shields.io/badge/License-CC--BY--NC--SA--4.0-lightgrey?style=flat-square" alt="License">
  </p>

  <p>
    <a href="#功能简介">功能简介</a> •
    <a href="#界面截图">界面截图</a> •
    <a href="#技术架构">技术架构</a> •
    <a href="#安装指南">安装指南</a> •
    <a href="#快速接入示例">快速接入</a>
  </p>

  <p>
    <strong>简体中文</strong> | 
    <a href="./README.md">English</a>
  </p>
</div>

---

Agy ACP 是一款基于官方 Antigravity CLI（`agy acp`）的本地 AI 网关与桌面管理应用。网关通过 ACP 协议驱动已登录的官方 `agy` 子进程，让各类 AI 客户端通过标准 API 使用你的 Antigravity 账号能力。上游连接状态、模型目录、协议兼容、访问控制和请求监控都可以在一个界面中管理；你可以桌面使用，也可以把网关部署到服务器。

网关接收兼容的 OpenAI、Anthropic、Gemini 和智能体客户端请求，在协议入口完成参数归一化与载荷转换，经由共享请求流水线（模型映射、思考档位处理、提示词处理与安全清洗）后交由 `agy acp` 执行。

> 本项目基于 [lbjlaq/Antigravity-Manager](https://github.com/lbjlaq/Antigravity-Manager)（作者 Ctrler 及[贡献者](CHANGELOG.md)）修改，新增了通过官方 `agy acp` 调用的 [ACP 上游模式](docs/acp_upstream.md)，沿用 [CC BY-NC-SA 4.0](LICENSE) 许可。

**快速开始：**[下载最新正式版](https://github.com/saltedFishAzhen/agy-acp/releases/latest) · [查看安装方式](#安装指南)

## 功能简介

| 模块 | 能做什么 |
| :--- | :--- |
| **ACP 上游** | 直接驱动官方 `agy acp` 子进程，展示登录状态、agy 版本与可用模型目录，并提供一键复制的登录命令。 |
| **API 网关** | 为兼容的客户端提供 OpenAI Chat Completions、OpenAI Responses、Anthropic Messages 和 Gemini API 路由。 |
| **模型与请求处理** | 自定义模型映射与通配符规则、思考预算/档位转换、多模态支持、提示词处理与全局系统提示词。 |
| **运行监控** | 查看请求日志、Token 用量统计与趋势、检查上游与网关健康状态，并配置用户 Token 与访问控制。 |
| **部署方式** | 使用桌面应用，或在 Docker、无界面 Linux/Windows 环境中运行网关。 |

网关在协议入口处进行适配，并由共享请求流水线负责路由、提示词处理和上游请求。支持情况会因端点与功能而异，请参考 [API 参考](docs/API_REFERENCE.md) 和下方接入示例。

## 界面截图

### 仪表盘

![Agy ACP 仪表盘：上游状态与网关概览](docs/images/readme/dashboard-zh.jpg)


### 💡 使用案例 (Usage Examples)

| | |
| :---: | :---: |
| ![Claude Code 联网搜索 - 结构化来源与引文显示](docs/images/usage/claude-code-search.png) <br> Claude Code 联网搜索 | ![Cherry Studio 深度集成 - 原生回显搜索引文与来源链接](docs/images/usage/cherry-studio-citations.png) <br> Cherry Studio 深度集成 |
| ![Imagen 3 高级绘图 - 完美还原 Prompt 意境与细节](docs/images/usage/image-gen-nebula.png) <br> Imagen 3 高级绘图 | ![Kilo Code 接入 - 模型穿透与协议适配](docs/images/usage/kilo-code-integration.png) <br> Kilo Code 接入 |

## 技术架构

```mermaid
graph TD
    Client([AI 客户端]) --> Adapters[OpenAI Responses / Chat、Anthropic、Gemini 适配器]
    Adapters --> Pipeline[共享请求流水线]
    Pipeline --> Routing[模型映射与请求路由]
    Routing --> Upstream[官方 agy acp 上游]
    Upstream --> Pipeline
    Pipeline --> Adapters
    Adapters --> Client
```

## 安装指南

### 选项 A: 终端安装 (推荐)

#### 跨平台一键安装脚本

自动检测操作系统、架构和包管理器，一条命令完成下载与安装。

**Linux / macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.ps1 | iex
```

> **支持的格式**: Linux (`.deb` / `.rpm` / `.AppImage`) | macOS (`.dmg`) | Windows (NSIS `.exe`)
>
> **高级用法**: 安装指定版本 `curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash -s -- --version 4.6.8`，预览模式 `curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash -s -- --dry-run`

#### macOS - Homebrew
如果您已安装 [Homebrew](https://brew.sh/)，也可以通过以下命令安装：

```bash
# 1. 订阅本仓库的 Tap
brew tap saltedfishazhen/agy-acp https://github.com/saltedFishAzhen/agy-acp

# 2. 安装应用
brew install --cask agy-acp
```

#### Arch Linux
您可以选择通过一键安装脚本或 Homebrew 进行安装：

**方式 1：一键安装脚本 (推荐)**
```bash
curl -sSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/deploy/arch/install.sh | bash
```

**方式 2：通过 Homebrew** (如果您已安装 [Linuxbrew](https://sh.brew.sh/))
```bash
brew tap saltedfishazhen/agy-acp https://github.com/saltedFishAzhen/agy-acp
brew install --cask agy-acp
```

#### 其他 Linux 发行版
安装后会自动将 AppImage 添加到二进制路径并配置可执行权限。

### 选项 B: 手动下载
前往 [GitHub Releases](https://github.com/saltedFishAzhen/agy-acp/releases) 下载对应系统的包：
*   **macOS**: `.dmg` (支持 Apple Silicon & Intel)
*   **Windows**: `.msi` 或 便携版 `.zip`
*   **Linux**: `.deb` 或 `AppImage`

### 选项 C: Docker 部署 (推荐用于 NAS/服务器)
如果您希望在容器化环境中运行，我们提供了原生的 Docker 镜像。该镜像内置了对 v4.0.2 原生 Headless 架构的支持，可自动托管前端静态资源，并通过浏览器直接进行管理。

#### 方式 1: 直接运行 (推荐)
- **API_KEY**: 必填。用于所有协议的 AI 请求鉴权。
- **WEB_PASSWORD**: 可选。用于管理后台登录。若不设置则默认使用 API_KEY。

```bash
docker run -d --name agy-acp \
  -p 8045:8045 \
  -e API_KEY=sk-your-api-key \
  -e WEB_PASSWORD=your-login-password \
  -e ABV_MAX_BODY_SIZE=104857600 \
  -v ~/.agy_acp:/root/.agy_acp \
  ghcr.io/saltedfishazhen/agy-acp:latest

# 忘记密钥？执行 docker logs agy-acp 或 grep -E '"api_key"|"admin_password"' ~/.agy_acp/gui_config.json
```

镜像已内置官方 `agy` CLI。网关的唯一上游是 `agy acp`，首次启动后需要先在容器内完成一次 Google 登录，再开始调用 API：

```bash
# 1. 启动容器（同上 docker run -d ...）
# 2. 在容器内执行登录命令（--gemini-dir 使用默认持久化路径）
docker exec -it agy-acp   agy acp --login --gemini-dir /root/.agy_acp/acp/gemini

# 按终端提示在本机浏览器完成授权，把授权码（或落地页完整 URL）粘回终端后重启容器：
docker restart agy-acp
```

也可以使用仓库的 ACP 专用 Compose 配置（先登录再启动，详见 [ACP 上游文档](docs/acp_upstream.md) 与 [Docker 部署手册](docker/README.md)）：

```bash
docker compose -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  agy-acp acp --login --gemini-dir /root/.agy_acp/acp/gemini
docker compose -f docker/docker-compose.acp.yml up -d
```

### 选项 D: Android Termux 原生无容器部署 (ARM64 纯后端)
针对 Android 用户与轻量部署场景（例如搭配 SillyTavern / Lumiverse 作为本地 API 代理），我们提供了原生的 `aarch64-linux-android` (Bionic libc) 无界面构建，无需安装 Debian PRoot 或 Docker：

```bash
# 一键安装至 Termux ($PREFIX/bin/agy-acp-server)
curl -sSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-termux.sh | bash

# 运行方式 1: 标准启动（支持手机浏览器访问 Web UI 进行可视化管理）
agy-acp-server

# 运行方式 2: 纯代理极简模式（完全关闭 Web 界面以极致省电 / 防局域网扫描）
agy-acp-server --no-web
```

### 选项 E: Linux / Windows 服务器原生 Headless 部署
针对专用服务器，每个版本都会发布独立的 Headless 安装包，内含对应平台的原生 `agy-acp-server` 二进制与 Web UI 资源（`dist/`）。一键安装脚本仅下载并解压，不会安装桌面 GUI：

```bash
# Linux（自动识别 x86_64 / aarch64）
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.sh | bash
```

```powershell
# Windows x64 (PowerShell)
irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.ps1 | iex
```

#### 安装脚本参数

**Linux（`install-headless.sh`）**——在命令前以环境变量设置：

| 变量 | 说明 | 默认值 |
|---|---|---|
| `INSTALL_DIR` | **安装目录**，`agy-acp-server` 与 `dist/` 放置于此 | `$HOME/.local/agy-acp-server` |
| `VERSION` | 要安装的版本（如 `5.0.4`，带不带 `v` 均可） | 最新 release |
| `DRY_RUN` | 设为 `1` 时只打印操作、不实际执行 | `0` |
| `REPO` | 源仓库（fork 时可覆盖） | `saltedFishAzhen/agy-acp` |
| `GITHUB_MIRROR` | 下载代理前缀，如 `https://gh-proxy.org/` | 直连 GitHub |
| `ASSET_DIR` | 本地资产目录（离线测试用，跳过下载） | 空 |

> 镜像仅作用于归档下载，不代理 GitHub API。若因 API 限流导致版本探测失败，请显式传入 `VERSION=x.y.z`。

示例——自定义安装路径与指定版本：

```bash
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.sh \
  | INSTALL_DIR=/opt/agy-acp-server VERSION=5.0.4 bash
```

**Windows（`install-headless.ps1`）**——以 PowerShell 参数传入：

| 参数 | 说明 | 默认值 |
|---|---|---|
| `-InstallDir` | **安装目录**，`agy-acp-server.exe` 与 `dist\` 放置于此 | `$env:LOCALAPPDATA\AgyAcpServer` |
| `-Version` | 要安装的版本（如 `5.0.4`） | 最新 release |
| `-DryRun` | 只打印操作、不实际执行 | 关 |
| `-Repo` | 源仓库（fork 时可覆盖） | `saltedFishAzhen/agy-acp` |
| `-GithubMirror` | 下载代理前缀，如 `https://gh-proxy.org/` | 直连 GitHub |
| `-AssetDir` | 本地资产目录（离线测试用） | 空 |

`irm ... | iex` 管道形式无法传参。若需指定版本或安装路径，请以 scriptblock 方式调用：

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.ps1))) -InstallDir "$env:LOCALAPPDATA\AgyAcpServer" -Version 5.0.4
```

两个安装脚本都会把二进制与 `dist/` 同级放在安装目录下，布局如下：

```
<INSTALL_DIR>/
  agy-acp-server(.exe)
  dist/
  VERSION
```

启动服务（headless 默认绑定 `0.0.0.0:8045`，生产环境请设置 `ABV_API_KEY`，仅本机访问可加 `ABV_BIND_LOCAL_ONLY=1`）：

```bash
# 前置条件：本机已安装官方 agy CLI（curl -fsSL https://antigravity.google/cli/install.sh | bash）
# 1. 登录 agy（凭据保存在默认的 ~/.gemini，或指定独立目录）
agy acp --login
# 若使用独立目录，请确保登录与运行网关时 --gemini-dir / ABV_ACP_GEMINI_DIR 完全一致：
# agy acp --login --gemini-dir "$HOME/.gemini"

# 2. 启动网关（默认从 PATH 查找 agy，可用 ABV_AGY_PATH 指定绝对路径）
ABV_API_KEY='your-key' ./agy-acp-server -p 8045
```

> [!NOTE]
> headless 二进制链接了 GTK/WebKit，Debian/Ubuntu 需先安装运行库：
> `sudo apt-get install -y libgtk-3-0 libwebkit2gtk-4.1-0 libjavascriptcoregtk-4.1-0 libsoup-3.0-0 libgdk-pixbuf-2.0-0`
> （用 `ldd agy-acp-server | grep 'not found'` 校验，应无输出）。

> [!NOTE]
> 安装脚本仅下载与解压文件，**不会**注册任何系统服务。进程管理请使用 systemd / NSSM / 任务计划程序。

> [!TIP]
> `latest` 会随新标签更新。需要固定版本时，指定版本标签，例如 `docker pull ghcr.io/saltedfishazhen/agy-acp:v5.0.8-acp.1`。

#### 🔐 鉴权逻辑说明
*   **场景 A：仅设置了 `API_KEY`**
    - **Web 登录**：使用 `API_KEY` 进入后台。
    - **API 调用**：使用 `API_KEY` 进行 AI 请求鉴权。
*   **场景 B：同时设置了 `API_KEY` 和 `WEB_PASSWORD` (推荐)**
    - **Web 登录**：**必须**使用 `WEB_PASSWORD`，使用 API Key 将被拒绝（更安全）。
    - **API 调用**：统一使用 `API_KEY`。这样您可以将 API Key 分发给成员，而保留密码仅供管理员使用。

#### 🆙 旧版本升级指引
如果您是从 v4.0.1 及更早版本升级，系统默认未设置 `WEB_PASSWORD`。您可以通过以下任一方式设置：
1.  **Web UI 界面 (推荐)**：使用原有 `API_KEY` 登录后，在 **API 反代设置** 页面手动设置并保存。新密码将持久化存储在 `gui_config.json` 中。
2.  **环境变量 (Docker)**：在启动容器时增加 `-e WEB_PASSWORD=您的新密码`。**注意：环境变量具有最高优先级，将覆盖 UI 中的任何修改。**
3.  **配置文件 (持久化)**：直接修改 `~/.agy_acp/gui_config.json`，在 `proxy` 对象中修改或添加 `"admin_password": "您的新密码"` 字段。
    - *注：`WEB_PASSWORD` 是环境变量名，`admin_password` 是配置文件中的 JSON 键名。*

> [!TIP]
> **密码优先级逻辑 (Priority)**:
> - **第一优先级 (环境变量)**: `ABV_WEB_PASSWORD` 或 `WEB_PASSWORD`。只要设置了环境变量，系统将始终使用它。
> - **第二优先级 (配置文件)**: `gui_config.json` 中的 `admin_password` 字段。UI 的“保存”操作会更新此值。
> - **保底回退 (向后兼容)**: 若上述均未设置，则回退使用 `API_KEY` 作为登录密码。

#### 方式 2: 使用 Docker Compose
1. 进入项目的 `docker` 目录并启动服务：
```bash
cd docker
docker compose up -d
```
> **日志轮转**: Compose 默认将 JSON 日志限制为单文件 `100m`、保留 `3` 个文件，避免日志无限增长。
> **访问地址**: `http://localhost:8045` (管理后台) | `http://localhost:8045/v1` (API Base)
> **系统要求**:
> - **内存**: 建议 **1GB** (最小 256MB)。
> - **持久化**: 需挂载 `/root/.agy_acp` 以保存配置与 agy 登录凭据。如果只存在旧目录 `~/.antigravity_tools`，程序会继续使用它，旧的挂载方式仍然有效。
> - **架构**: 支持 x86_64 和 ARM64。
> **详情见**: [Docker 部署指南 (docker)](./docker/README.md)

<details>
<summary><b>🛠️ 常见问题排查 (Troubleshooting) - 点击展开</b></summary>

#### macOS 提示“应用已损坏，无法打开”？
由于 macOS 的安全机制，非 App Store 下载的应用可能会触发此提示。您可以按照以下步骤快速修复：

1.  **命令行修复** (推荐):
    打开终端，执行以下命令：
    ```bash
    sudo xattr -rd com.apple.quarantine "/Applications/Agy ACP.app"
    ```
2.  **Homebrew 安装优势**:
    现在通过 Homebrew (`brew install --cask agy-acp`) 安装时，系统会在安装末尾自动执行清理属性的操作，**真正实现开箱即用**。

#### Linux 窗口全黑 / 透明框？
在 niri、Hyprland、Sway 等合成器上，旧版本会因为会话里总有 `DISPLAY` 而强制走 X11，WebKit 主界面可能全黑。请更新到包含该修复的版本；或临时：

```bash
env WEBKIT_DISABLE_DMABUF_RENDERER=1 ANTIGRAVITY_FORCE_WAYLAND=1 agy-acp
```

- `ANTIGRAVITY_FORCE_WAYLAND=1`: 保持原生 Wayland（不强制切 X11）
- `ANTIGRAVITY_FORCE_X11=1`: 仍需走 X11 时强制启用
- `WEBKIT_DISABLE_DMABUF_RENDERER=1`: 禁用 WebKit DMA-BUF 渲染器

</details>

## 快速接入示例

### 🔐 上游登录（`agy acp --login`）
网关通过官方 `agy acp` 子进程调用 Antigravity，上游登录完全由 agy CLI 自身完成：
1. 安装官方 agy CLI（Linux/macOS：`curl -fsSL https://antigravity.google/cli/install.sh | bash`；Windows PowerShell：`irm https://antigravity.google/cli/install.ps1 | iex`）。
2. 在与网关相同的环境中执行登录命令（若配置了 `ABV_ACP_GEMINI_DIR` 或独立配置目录，`--gemini-dir` 必须保持一致）：
   ```bash
   agy acp --login
   # 指定独立目录示例：
   # agy acp --login --gemini-dir "/path/to/acp/gemini"
   ```
3. 打开终端打印的 Google 授权链接完成授权，把授权码（或落地页完整 URL）粘回终端回车，命令自动退出。
4. 重启反代服务（Docker 部署可重启容器），在管理界面的 ACP 上游状态卡片确认状态为“运行中”且已登录。

> 提示：无头 Linux 或容器环境建议设置 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` 强制使用文件凭据，避免密钥环（D-Bus）缺失导致凭据无法持久化。详见 [ACP 上游文档](docs/acp_upstream.md)。

### 如何接入 JeikCode? (推荐)
[JeikCode](https://github.com/jeikl/JeikCode) 是由本项目核心维护者深度打造的现代终端 AI Coding Agent 工具，原生深度兼容本网关，实现 **95%+ 的超高 KV-Cache 缓存命中率**与深度思维链支持。
1. **界面一键同步（最推荐）**：
   - 打开 Agy ACP 并开启 **API 反代** 服务。
   - 切换至 **`>_ Agent工具一键配置`** 标签页。
   - 在首个 **JeikCode** 卡片选择默认模型（如 `gemini-3.8-flash-high`），点击 **`🔄 立即同步配置`**。
   - 终端直接运行 `jeikcode` 即可运行 TUI，**强烈推荐在终端输入 `/webui` 即可打开精美的网页端，开箱即用，享受更棒的可视化编程体验！**
2. **环境变量临时接入**：
```bash
export ANTHROPIC_BASE_URL="http://127.0.0.1:8045"
export ANTHROPIC_API_KEY="sk-antigravity"
jeikcode --model claude-sonnet-4-6
```
> 更多高级配置与排查指南参见：[JeikCode 接入 Agy ACP 指南](./docs/jeikcode_integration.md)

### 如何接入 Claude Code CLI?
> **客户端推荐版本说明**：
> - **稳定生产推荐**：`Claude Code v2.1.28x`（流完成校验相对宽松，网络抖动下鲁棒性最高）；
> - **最新版本支持**：`Claude Code v2.1.293 ~ v2.1.295`（须配合部署包含断流防挂起与保活优化的网关版本，详见 [排查诊断文档](./docs/CLAUDE_CODE_STREAM_DIAGNOSIS.md)）。
> 
> 安装指定稳定版本示例：`npm install -g @anthropic-ai/claude-code@2.1.284`

1.  启动 Antigravity，并在“API 反代”页面开启服务。
2.  在终端执行：
```bash
export ANTHROPIC_API_KEY="sk-antigravity"
export ANTHROPIC_BASE_URL="http://127.0.0.1:8045"
claude
```

### 如何接入 OpenCode?
1.  进入 **API 反代**页面 → **外部 Providers** → 点击 **OpenCode Sync** 卡片。
2.  点击 **Sync** 按钮，将自动生成 `~/.config/opencode/opencode.json` 配置文件：
    - 创建独立 provider `agy-acp`（不覆盖 google/anthropic 原生配置）
3.  点击 **Clear Config** 可一键清除 Manager 配置；点击 **Restore** 可从备份恢复。
4.  Windows 用户路径为 `C:\Users\<用户名>\.config\opencode\`（与 `~/.config/opencode` 规则一致）。

**快速验证命令：**
```bash
# 测试 agy-acp provider（支持 --variant）
opencode run "test" --model agy-acp/claude-sonnet-4-5-thinking --variant high

# 若已安装 opencode-antigravity-auth 插件，验证 google provider 仍可独立工作
opencode run "test" --model google/antigravity-claude-sonnet-4-5-thinking --variant max
```

### 如何接入 Kilo Code?
1.  **协议选择**: 建议优先使用 **Gemini 协议**。
2.  **Base URL**: 填写 `http://127.0.0.1:8045`。
3.  **注意**: 
    - **OpenAI 协议限制**: Kilo Code 在使用 OpenAI 模式时，其请求路径会叠加产生 `/v1/chat/completions/responses` 这种非标准路径，导致 Antigravity 返回 404。因此请务必填入 Base URL 后选择 Gemini 模式。
    - **模型映射**: Kilo Code 中的模型名称可能与 Antigravity 默认设置不一致，如遇到无法连接，请在“模型映射”页面设置自定义映射，并查看**日志文件**进行调试。

### 如何在 Python 中使用?
```python
import openai

client = openai.OpenAI(
    api_key="sk-antigravity",
    base_url="http://127.0.0.1:8045/v1"
)

response = client.chat.completions.create(
    model="gemini-3-flash",
    messages=[{"role": "user", "content": "你好，请自我介绍"}]
)
print(response.choices[0].message.content)
```

### 如何使用图片生成 (Imagen 3)?

#### 方式一：OpenAI Images API (推荐)
```python
import openai

client = openai.OpenAI(
    api_key="sk-antigravity",
    base_url="http://127.0.0.1:8045/v1"
)

# 生成图片
response = client.images.generate(
    model="gemini-3-pro-image",
    prompt="一座未来主义风格的城市，赛博朋克，霓虹灯",
    size="1920x1080",      # 支持任意 WIDTHxHEIGHT 格式，自动计算宽高比
    quality="hd",          # "standard" | "hd" | "medium"
    n=1,
    response_format="b64_json"
)

# 保存图片
import base64
image_data = base64.b64decode(response.data[0].b64_json)
with open("output.png", "wb") as f:
    f.write(image_data)
```

**支持的参数**：
- **`size`**: 任意 `WIDTHxHEIGHT` 格式（如 `1280x720`, `1024x1024`, `1920x1080`），自动计算并映射到标准宽高比（21:9, 16:9, 9:16, 4:3, 3:4, 1:1）
- **`quality`**: 
  - `"hd"` → 4K 分辨率（高质量）
  - `"medium"` → 2K 分辨率（中等质量）
  - `"standard"` → 默认分辨率（标准质量）
- **`n`**: 生成图片数量（1-10）
- **`response_format`**: `"b64_json"` 或 `"url"`（Data URI）

<details>
<summary><b>🎨 展开查看更多图片调用方式与参数映射规则 (Chat API / 模型后缀 / Cherry Studio)</b></summary>

#### 方式二：Chat API + 参数设置 (✨ 新增)

**所有协议**（OpenAI、Claude）的 Chat API 现在都支持直接传递 `size` 和 `quality` 参数：

```python
# OpenAI Chat API
response = client.chat.completions.create(
    model="gemini-3-pro-image",
    size="1920x1080",      # ✅ 支持任意 WIDTHxHEIGHT 格式
    quality="hd",          # ✅ "standard" | "hd" | "medium"
    messages=[{"role": "user", "content": "一座未来主义风格的城市"}]
)
```

```bash
# Claude Messages API
curl -X POST http://127.0.0.1:8045/v1/messages \
  -H "Content-Type: application/json" \
  -H "x-api-key: sk-antigravity" \
  -d '{
    "model": "gemini-3-pro-image",
    "size": "1280x720",
    "quality": "hd",
    "messages": [{"role": "user", "content": "一只可爱的猫咪"}]
  }'
```

**参数优先级**: `imageSize` 参数 > `quality` 参数 > 模型后缀

**✨ 新增 `imageSize` 参数支持**:

除了 `quality` 参数外，现在还支持直接使用 Gemini 原生的 `imageSize` 参数:

```python
# 使用 imageSize 参数(最高优先级)
response = client.chat.completions.create(
    model="gemini-3-pro-image",
    size="16:9",           # 宽高比
    imageSize="4K",        # ✨ 直接指定分辨率: "1K" | "2K" | "4K"
    messages=[{"role": "user", "content": "一座未来主义风格的城市"}]
)
```

```bash
# Claude Messages API 也支持 imageSize
curl -X POST http://127.0.0.1:8045/v1/messages \
  -H "Content-Type: application/json" \
  -H "x-api-key: sk-antigravity" \
  -d '{
    "model": "gemini-3-pro-image",
    "size": "1280x720",
    "imageSize": "4K",
    "messages": [{"role": "user", "content": "一只可爱的猫咪"}]
  }'
```

**参数说明**:
- **`imageSize`**: 直接指定分辨率 (`"1K"` / `"2K"` / `"4K"`)
- **`quality`**: 通过质量等级推断分辨率 (`"standard"` → 1K, `"medium"` → 2K, `"hd"` → 4K)
- **优先级**: 如果同时指定 `imageSize` 和 `quality`，系统会优先使用 `imageSize`

#### 方式三：Chat 接口 + 模型后缀
```python
response = client.chat.completions.create(
    model="gemini-3-pro-image-16-9-4k",  # 格式：gemini-3-pro-image-[比例]-[质量]
    messages=[{"role": "user", "content": "一座未来主义风格的城市"}]
)
```

**模型后缀说明**：
- **宽高比**: `-16-9`, `-9-16`, `-4-3`, `-3-4`, `-21-9`, `-1-1`
- **质量**: `-4k` (4K), `-2k` (2K), 不加后缀（标准）
- **示例**: `gemini-3-pro-image-16-9-4k` → 16:9 比例 + 4K 分辨率

#### 方式四：Cherry Studio 等客户端设置
在支持 OpenAI 协议的客户端（如 Cherry Studio）中，可以通过**模型设置**页面配置图片生成参数：

1. **进入模型设置**：选择 `gemini-3-pro-image` 模型
2. **配置参数**：
   - **Size (尺寸)**: 输入任意 `WIDTHxHEIGHT` 格式（如 `1920x1080`, `1024x1024`）
   - **Quality (质量)**: 选择 `standard` / `hd` / `medium`
   - **Number (数量)**: 设置生成图片数量（1-10）
3. **发送请求**：直接在对话框中输入图片描述即可

**参数映射规则**：
- `size: "1920x1080"` → 自动计算为 `16:9` 宽高比
- `quality: "hd"` → 映射为 `4K` 分辨率
- `quality: "medium"` → 映射为 `2K` 分辨率

</details>

## 📝 更新日志

> 最新版本 **v5.0.8**（2026-12-21）：双通道授权、系统代理继承与 Hub `2.42.0` 对齐——支持旧版个人与 2.40+ Unified 双通道授权并存、独立刷新及消费级轨道头补传 (Fixes #4351, #4357; PR #4359, Thanks to @koeria)；加固 2.40+ 统一凭据写入与 Workspace 团队配额判定 (Fixes #4354)；新增官方未展示模型统一过滤开关与单模型回退预热 (Fixes #4358)；支持跨平台自动继承系统代理（默认开启，无需 TUN 模式）；内置 Antigravity Hub 指纹更新至 `2.42.0` (`cl=1047352452`)；优化账号 Token 混合聚合查询行读取逻辑 (Ref #4342; PR #4353, Thanks to @cubelikeplayDaniel)。

👉 **[查看完整更新日志 CHANGELOG.md →](CHANGELOG.md)**

<details>
<summary><b>👥 核心贡献者 (Contributors) - 点击展开</b></summary>

<a href="https://github.com/lbjlaq"><img src="https://github.com/lbjlaq.png" width="50px" style="border-radius: 50%;" alt="lbjlaq"/></a>
<a href="https://github.com/jeikl"><img src="https://github.com/jeikl.png" width="50px" style="border-radius: 50%;" alt="jeikl"/></a>
<a href="https://github.com/cubelikeplayDaniel"><img src="https://github.com/cubelikeplayDaniel.png" width="50px" style="border-radius: 50%;" alt="cubelikeplayDaniel"/></a>
<a href="https://github.com/diannaaav"><img src="https://github.com/diannaaav.png" width="50px" style="border-radius: 50%;" alt="diannaaav"/></a>
<a href="https://github.com/XinXin622"><img src="https://github.com/XinXin622.png" width="50px" style="border-radius: 50%;" alt="XinXin622"/></a>
<a href="https://github.com/llsenyue"><img src="https://github.com/llsenyue.png" width="50px" style="border-radius: 50%;" alt="llsenyue"/></a>
<a href="https://github.com/salacoste"><img src="https://github.com/salacoste.png" width="50px" style="border-radius: 50%;" alt="salacoste"/></a>
<a href="https://github.com/84hero"><img src="https://github.com/84hero.png" width="50px" style="border-radius: 50%;" alt="84hero"/></a>
<a href="https://github.com/karasungur"><img src="https://github.com/karasungur.png" width="50px" style="border-radius: 50%;" alt="karasungur"/></a>
<a href="https://github.com/marovole"><img src="https://github.com/marovole.png" width="50px" style="border-radius: 50%;" alt="marovole"/></a>
<a href="https://github.com/wanglei8888"><img src="https://github.com/wanglei8888.png" width="50px" style="border-radius: 50%;" alt="wanglei8888"/></a>
<a href="https://github.com/yinjianhong22-design"><img src="https://github.com/yinjianhong22-design.png" width="50px" style="border-radius: 50%;" alt="yinjianhong22-design"/></a>
<a href="https://github.com/Mag1cFall"><img src="https://github.com/Mag1cFall.png" width="50px" style="border-radius: 50%;" alt="Mag1cFall"/></a>
<a href="https://github.com/AmbitionsXXXV"><img src="https://github.com/AmbitionsXXXV.png" width="50px" style="border-radius: 50%;" alt="AmbitionsXXXV"/></a>
<a href="https://github.com/fishheadwithchili"><img src="https://github.com/fishheadwithchili.png" width="50px" style="border-radius: 50%;" alt="fishheadwithchili"/></a>
<a href="https://github.com/ThanhNguyxn"><img src="https://github.com/ThanhNguyxn.png" width="50px" style="border-radius: 50%;" alt="ThanhNguyxn"/></a>
<a href="https://github.com/Stranmor"><img src="https://github.com/Stranmor.png" width="50px" style="border-radius: 50%;" alt="Stranmor"/></a>
<a href="https://github.com/Jint8888"><img src="https://github.com/Jint8888.png" width="50px" style="border-radius: 50%;" alt="Jint8888"/></a>
<a href="https://github.com/0-don"><img src="https://github.com/0-don.png" width="50px" style="border-radius: 50%;" alt="0-don"/></a>
<a href="https://github.com/dlukt"><img src="https://github.com/dlukt.png" width="50px" style="border-radius: 50%;" alt="dlukt"/></a>
<a href="https://github.com/Silviovespoli"><img src="https://github.com/Silviovespoli.png" width="50px" style="border-radius: 50%;" alt="Silviovespoli"/></a>
<a href="https://github.com/i-smile"><img src="https://github.com/i-smile.png" width="50px" style="border-radius: 50%;" alt="i-smile"/></a>
<a href="https://github.com/jalen0x"><img src="https://github.com/jalen0x.png" width="50px" style="border-radius: 50%;" alt="jalen0x"/></a>
<a href="https://linux.do/u/wendavid"><img src="https://linux.do/user_avatar/linux.do/wendavid/48/122218_2.png" width="50px" style="border-radius: 50%;" alt="wendavid"/></a>
<a href="https://github.com/byte-sunlight"><img src="https://github.com/byte-sunlight.png" width="50px" style="border-radius: 50%;" alt="byte-sunlight"/></a>
<a href="https://github.com/jlcodes99"><img src="https://github.com/jlcodes99.png" width="50px" style="border-radius: 50%;" alt="jlcodes99"/></a>
<a href="https://github.com/Vucius"><img src="https://github.com/Vucius.png" width="50px" style="border-radius: 50%;" alt="Vucius"/></a>
<a href="https://github.com/Koshikai"><img src="https://github.com/Koshikai.png" width="50px" style="border-radius: 50%;" alt="Koshikai"/></a>
<a href="https://github.com/hakanyalitekin"><img src="https://github.com/hakanyalitekin.png" width="50px" style="border-radius: 50%;" alt="hakanyalitekin"/></a>
<a href="https://github.com/Gok-tug"><img src="https://github.com/Gok-tug.png" width="50px" style="border-radius: 50%;" alt="Gok-tug"/></a>
<a href="https://github.com/johngbl"><img src="https://github.com/johngbl.png" width="50px" style="border-radius: 50%;" alt="johngbl"/></a>

感谢所有为本项目付出汗水与智慧的开发者。

</details>

<details>
<summary><b>🤝 鸣谢项目 (Special Thanks) - 点击展开</b></summary>

本项目在开发过程中参考或借鉴了以下优秀开源项目的思路或代码，排名不分先后：

*   [learn-claude-code](https://github.com/shareAI-lab/learn-claude-code)
*   [Practical-Guide-to-Context-Engineering](https://github.com/WakeUp-Jin/Practical-Guide-to-Context-Engineering)
*   [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI)
*   [OmniRoute](https://github.com/diegosouzapw/OmniRoute)
*   [antigravity-claude-proxy](https://github.com/badrisnarayanan/antigravity-claude-proxy)
*   [aistudio-gemini-proxy](https://github.com/zhongruichen/aistudio-gemini-proxy)
*   [gcli2api](https://github.com/su-kaka/gcli2api)
*   [agent-vibes](https://github.com/funny-vibes/agent-vibes)

</details>

*   **版权许可**: 基于 **CC BY-NC-SA 4.0** 许可，**严禁任何形式的商业行为**。
*   **安全声明**: 登录凭据由官方 `agy` CLI 生成并保存在本地数据目录（`~/.agy_acp/acp/gemini`），请求由该 CLI 发送给 Google。

---

<div align="center">
  <p>如果您觉得这个工具有所帮助，欢迎在 GitHub 上点一个 ⭐️</p>
  <p>Copyright © 2024-2026 Antigravity Team.</p>
</div>
