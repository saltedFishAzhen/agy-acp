# Agy ACP
> A local AI API gateway and desktop manager powered by the official `agy acp` CLI.

<div align="center">
  <img src="public/icon.png" width="100" height="100" alt="Agy ACP Logo">
  <h3>Agy ACP</h3>
  <p>Drive the official Antigravity CLI (ACP) and serve AI clients through one local gateway.</p>

  <p>
    <a href="https://github.com/saltedFishAzhen/agy-acp/releases">
      <img src="https://img.shields.io/github/v/release/saltedFishAzhen/agy-acp?color=blue&style=flat-square" alt="GitHub release">
    </a>
    <a href="https://github.com/saltedFishAzhen/agy-acp">
      <img src="https://img.shields.io/github/v/tag/saltedFishAzhen/agy-acp?style=flat-square" alt="Latest version tag">
    </a>
    <img src="https://img.shields.io/badge/Tauri-v2-orange?style=flat-square" alt="Tauri">
    <img src="https://img.shields.io/badge/Backend-Rust-red?style=flat-square" alt="Rust">
    <img src="https://img.shields.io/badge/Frontend-React-61DAFB?style=flat-square" alt="React">
    <img src="https://img.shields.io/badge/License-CC--BY--NC--SA--4.0-lightgrey?style=flat-square" alt="License">
  </p>

  <p>
    <a href="#what-it-does">What it does</a> •
    <a href="#screenshots">Screenshots</a> •
    <a href="#architecture">Architecture</a> •
    <a href="#installation">Installation</a> •
    <a href="#quick-integration-examples">Integration</a>
  </p>

  <p>
    <strong>English</strong> | 
    <a href="./README_ZH.md">简体中文</a>
  </p>
</div>

---

Agy ACP is a local AI gateway and desktop app powered by the official Antigravity CLI (`agy acp`). The gateway drives an authenticated `agy` subprocess over ACP so OpenAI-, Anthropic-, and Gemini-compatible clients can use your Antigravity subscription through standard APIs. Upstream status, the available model catalog, protocol compatibility, access control, and request monitoring live in one interface, on your desktop or on a headless server.

At the protocol boundary, adapters normalize OpenAI, Anthropic, and Gemini requests. A shared pipeline handles model mapping, thinking budgets, prompt processing, and safety rules before forwarding work to `agy acp`.

> Modified from [lbjlaq/Antigravity-Manager](https://github.com/lbjlaq/Antigravity-Manager) by Ctrler and [contributors](CHANGELOG_EN.md). This fork adds an [ACP upstream mode](docs/acp_upstream.md) that uses the official `agy acp`. Licensed under the same [CC BY-NC-SA 4.0](LICENSE).

**Get started:** [Download the latest stable release](https://github.com/saltedFishAzhen/agy-acp/releases/latest) · [Installation options](#installation)

## What it does

| Area | What you can do |
| :--- | :--- |
| **ACP Upstream** | Drive the official `agy acp` subprocess, inspect login state, agy version, and available models, and copy the login command in one click. |
| **Gateway** | Expose local OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, and Gemini-compatible API routes for supported clients. |
| **Models & Pipeline** | Custom and wildcard model mappings, thinking budget/level conversion, multimodal inputs, prompt handling, and global system prompts. |
| **Operations** | View request logs, Token usage statistics and trends, inspect upstream health, and manage user tokens and access control. |
| **Deployment** | Run the desktop app or deploy the gateway in Docker and headless Linux/Windows environments. |

The gateway uses protocol adapters at the boundary and a shared request pipeline for routing, prompt handling, and upstream calls. Compatibility depends on the endpoint and feature; see the [API reference](docs/API_REFERENCE.md) and integration examples before choosing a client.

## Screenshots

### Dashboard

![Agy ACP dashboard showing upstream status and gateway overview](docs/images/readme/dashboard-en.jpg)


### 💡 Usage Examples

| | |
| :---: | :---: |
| ![Claude Code Web Search - Structured source and citation display](docs/images/usage/claude-code-search.png) <br> Claude Code Web Search | ![Cherry Studio Deep Integration - Native echo of search citations and source links](docs/images/usage/cherry-studio-citations.png) <br> Cherry Studio Integration |
| ![Imagen 3 Advanced Drawing - Perfect restoration of Prompt artistic conception and details](docs/images/usage/image-gen-nebula.png) <br> Imagen 3 Advanced Drawing | ![Kilo Code Integration - Model passthrough and protocol adaptation](docs/images/usage/kilo-code-integration.png) <br> Kilo Code Integration |

## Architecture

```mermaid
graph TD
    Client([AI clients]) --> Adapters[OpenAI Responses / Chat, Anthropic, Gemini adapters]
    Adapters --> Pipeline[Shared request pipeline]
    Pipeline --> Routing[Model Mapping & Request Routing]
    Routing --> Upstream[Official agy acp Upstream]
    Upstream --> Pipeline
    Pipeline --> Adapters
    Adapters --> Client
```

## Installation

### Option A: Terminal Installation (Recommended)

#### Cross-Platform One-Line Install Scripts

Automatically detects your OS, architecture, and package manager — one command to download and install.

**Linux / macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.ps1 | iex
```

> **Supported formats**: Linux (`.deb` / `.rpm` / `.AppImage`) | macOS (`.dmg`) | Windows (NSIS `.exe`)
>
> **Advanced usage**: Install a specific version `curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash -s -- --version 4.6.8`, dry-run mode `curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/install.sh | bash -s -- --dry-run`

#### macOS - Homebrew
If you have [Homebrew](https://brew.sh/) installed, you can also install via:

```bash
# 1. Tap the repository
brew tap saltedfishazhen/agy-acp https://github.com/saltedFishAzhen/agy-acp

# 2. Install the app
brew install --cask agy-acp
```

#### Arch Linux
You can choose to install via the one-click script or Homebrew:

**Option 1: One-click script (Recommended)**
```bash
curl -sSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/deploy/arch/install.sh | bash
```

**Option 2: via Homebrew** (If you have [Linuxbrew](https://sh.brew.sh/) installed)
```bash
brew tap saltedfishazhen/agy-acp https://github.com/saltedFishAzhen/agy-acp
brew install --cask agy-acp
```

#### Other Linux Distributions
The AppImage will be automatically symlinked to your binary path with executable permissions.

### Option B: Manual Download
Download from [GitHub Releases](https://github.com/saltedFishAzhen/agy-acp/releases):
*   **macOS**: `.dmg` (Universal, Apple Silicon & Intel)
*   **Windows**: `.msi` or portable `.zip`
*   **Linux**: `.deb` or `AppImage`

### Option C: Docker Deployment (Recommended for NAS/Servers)
If you prefer running in a containerized environment, we provide a native Docker image. This image supports the v4.0.3 Native Headless architecture, automatically hosts frontend static resources, and allows for direct browser-based management.

#### Option 1: Direct Run (Recommended)
- **API_KEY**: Required. Used for AI request authentication.
- **WEB_PASSWORD**: Optional. Used for Web UI login. Defaults to API_KEY if NOT set.

```bash
docker run -d --name agy-acp \
  -p 8045:8045 \
  -e API_KEY=sk-your-api-key \
  -e WEB_PASSWORD=your-login-password \
  -e ABV_MAX_BODY_SIZE=104857600 \
  -v ~/.agy_acp:/root/.agy_acp \
  ghcr.io/saltedfishazhen/agy-acp:latest

# Forgot keys? Run `docker logs agy-acp` or `grep -E '"api_key"|"admin_password"' ~/.agy_acp/gui_config.json`
```

The image bundles the official `agy` CLI. Since the gateway's sole upstream is `agy acp`, complete a one-time Google login inside the container before calling the API:

```bash
# 1. Start the container (docker run -d ... above)
# 2. Run the login command inside the container (default persistent gemini dir)
docker exec -it agy-acp \
  agy acp --login --gemini-dir /root/.agy_acp/acp/gemini

# Open the printed URL in your local browser, paste the auth code (or full landing URL) back, then restart:
docker restart agy-acp
```

Or use the dedicated ACP Compose file (log in first, then start; see the [ACP upstream guide](docs/acp_upstream.md) and [Docker guide](docker/README.md)):

```bash
docker compose -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  agy-acp acp --login --gemini-dir /root/.agy_acp/acp/gemini
docker compose -f docker/docker-compose.acp.yml up -d
```

### Option D: Android Termux Native Deployment (ARM64 Headless)
For Android users and lightweight self-hosting (e.g. running alongside SillyTavern / Lumiverse as a local API gateway on phone), we provide native `aarch64-linux-android` (Bionic libc) headless binaries without requiring Debian PRoot or Docker:

```bash
# One-line installer for Termux ($PREFIX/bin/agy-acp-server)
curl -sSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-termux.sh | bash

# Run mode 1: Standard server (allows browser access to Web UI for dashboard management)
agy-acp-server

# Run mode 2: Pure proxy mode (completely disables Web UI to save battery & eliminate LAN attack surface)
agy-acp-server --no-web
```

### Option E: Linux / Windows Server Headless (Native, no GUI)

For dedicated servers, each release publishes standalone headless archives containing the native `agy-acp-server` binary plus the Web UI assets (`dist/`). One-line installers download and unpack them without installing the desktop GUI:

```bash
# Linux (x86_64 / aarch64 auto-detected)
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.sh | bash
```

```powershell
# Windows x64 (PowerShell)
irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.ps1 | iex
```

#### Installer parameters

**Linux (`install-headless.sh`)** — set as environment variables before the command:

| Variable | Description | Default |
|---|---|---|
| `INSTALL_DIR` | **Installation directory** where `agy-acp-server` and `dist/` are placed | `$HOME/.local/agy-acp-server` |
| `VERSION` | Release version to install (e.g. `5.0.4`, with or without `v`) | latest release |
| `DRY_RUN` | Set to `1` to print actions without executing | `0` |
| `REPO` | Source repository (override for forks) | `saltedFishAzhen/agy-acp` |
| `GITHUB_MIRROR` | Download proxy prefix, e.g. `https://gh-proxy.org/` | direct GitHub |
| `ASSET_DIR` | Local asset directory for offline testing (skips download) | unset |

> The mirror only applies to archive downloads; it does not proxy the GitHub API. If version detection fails due to API rate limits, pass `VERSION=x.y.z` explicitly.

Example — custom install path and a specific version:

```bash
curl -fsSL https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.sh \
  | INSTALL_DIR=/opt/agy-acp-server VERSION=5.0.4 bash
```

**Windows (`install-headless.ps1`)** — pass as PowerShell parameters:

| Parameter | Description | Default |
|---|---|---|
| `-InstallDir` | **Installation directory** where `agy-acp-server.exe` and `dist\` are placed | `$env:LOCALAPPDATA\AgyAcpServer` |
| `-Version` | Release version to install (e.g. `5.0.4`) | latest release |
| `-DryRun` | Print actions without executing | off |
| `-Repo` | Source repository (override for forks) | `saltedFishAzhen/agy-acp` |
| `-GithubMirror` | Download proxy prefix, e.g. `https://gh-proxy.org/` | direct GitHub |
| `-AssetDir` | Local asset directory for offline testing | unset |

The `irm ... | iex` pipe form cannot pass parameters. To specify a version or install path, invoke the script as a scriptblock:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/saltedFishAzhen/agy-acp/main/scripts/install-headless.ps1))) -InstallDir "$env:LOCALAPPDATA\AgyAcpServer" -Version 5.0.4
```

Both installers place the binary and `dist/` as siblings under the install directory. The layout is:

```
<INSTALL_DIR>/
  agy-acp-server(.exe)
  dist/
  VERSION
```

Then start the server (headless mode binds `0.0.0.0:8045` by default — set `ABV_API_KEY` for production and `ABV_BIND_LOCAL_ONLY=1` for localhost-only):

```bash
# Prerequisite: install the official agy CLI
# curl -fsSL https://antigravity.google/cli/install.sh | bash
# 1. Log in to agy (uses default ~/.gemini, or pass an explicit --gemini-dir)
agy acp --login
# If using a custom dir, keep --gemini-dir / ABV_ACP_GEMINI_DIR identical for login and gateway runtime.

# 2. Start the gateway (finds agy on PATH by default; override with ABV_AGY_PATH)
ABV_API_KEY='your-key' ./agy-acp-server -p 8045
```

> [!NOTE]
> The headless binary links against GTK/WebKit. On Debian/Ubuntu install the runtime libs first:
> `sudo apt-get install -y libgtk-3-0 libwebkit2gtk-4.1-0 libjavascriptcoregtk-4.1-0 libsoup-3.0-0 libgdk-pixbuf-2.0-0`
> (verify with `ldd agy-acp-server | grep 'not found'` — it should print nothing).

> [!NOTE]
> These installers only download and unpack files; they do **not** register any system service. Use systemd / NSSM / Task Scheduler for process management.

> [!TIP]
> `latest` moves with each new tag. To pin a version, use its tag, for example `docker pull ghcr.io/saltedfishazhen/agy-acp:v5.0.8-acp.1`.

#### 🔐 Authentication Scenarios
*   **Scenario A: Only `API_KEY` is set**
    - **Web Login**: Use `API_KEY` to access the dashboard.
    - **API Calls**: Use `API_KEY` for AI request authentication.
*   **Scenario B: Both `API_KEY` and `WEB_PASSWORD` are set (Recommended)**
    - **Web Login**: **Must** use `WEB_PASSWORD`. Using API Key will be rejected (more secure).
    - **API Calls**: Continue to use `API_KEY`. This allows you to share the API Key with team members while keeping the password for administrative access only.

#### 🆙 Upgrade Guide for Older Versions
If you are upgrading from v4.0.1 or earlier, your installation won't have a `WEB_PASSWORD` set by default. You can add one using any of these methods:
1.  **Web UI (Recommended)**: Log in using your existing `API_KEY`, go to the **API Proxy Settings** page, find the **Web UI Management Password** section below the API Key, set your new password, and save.
2.  **Environment Variable (Docker)**: Stop the old container and start the new one with the added parameter `-e WEB_PASSWORD=your_new_password`. **Note: Environment variables have the highest priority and will override any changes in the UI.**
3.  **Config File (Persistent)**: Directly edit `~/.agy_acp/gui_config.json` and add/modify `"admin_password": "your_new_password"` inside the `proxy` object.
    - *Note: `WEB_PASSWORD` is the environment variable name, while `admin_password` is the JSON key in the config file.*

> [!TIP]
> **Priority Logic**:
> - **Environment Variable** (`WEB_PASSWORD`) has the highest priority. If set, the application will always use it and ignore values in the configuration file.
> - **Configuration File** (`gui_config.json`) is used for persistent storage. When you change the password via Web UI and save, it is written here.
> - **Fallback**: If neither is set, it falls back to `API_KEY`; if even `API_KEY` is missing, a random one is generated.

#### Option 2: Use Docker Compose
1. Enter the `docker` directory and start the service:
```bash
cd docker
docker compose up -d
```
> **Log rotation**: Compose limits JSON logs to `100m` per file and keeps `3` files by default to prevent unbounded growth.
> **Access URL**: `http://localhost:8045` (Admin Console) | `http://localhost:8045/v1` (API Base)
> **System Requirements**:
> - **RAM**: **1GB** recommended (minimum 256MB).
> - **Persistence**: Mount `/root/.agy_acp` to keep the configuration and the agy login. If only the former directory `~/.antigravity_tools` exists, it is still used, so an old mount keeps working.
> - **Architecture**: Supports x86_64 and ARM64.
> **See**: [Docker Deployment Guide (docker)](./docker/README.md)

<details>
<summary><b>🛠️ Troubleshooting - Click to expand</b></summary>

#### macOS says "App is damaged"?
Due to macOS security gatekeeper, non-App Store apps might show this. You can fix it with:

1. **Terminal Command** (Recommended):
   ```bash
   sudo xattr -rd com.apple.quarantine "/Applications/Agy ACP.app"
   ```
2. **Homebrew Installation Advantage**:
   When installing via Homebrew (`brew install --cask agy-acp`), quarantine attributes are automatically cleared upon installation for an out-of-the-box experience.

#### Linux window is black or empty?
On niri, Hyprland, Sway, and similar compositors, older builds forced `GDK_BACKEND=x11` whenever `DISPLAY` was set, and WebKit then drew a black window. Update to a build that includes this fix, or launch once with:

```bash
env WEBKIT_DISABLE_DMABUF_RENDERER=1 ANTIGRAVITY_FORCE_WAYLAND=1 agy-acp
```

- `ANTIGRAVITY_FORCE_WAYLAND=1`: keep native Wayland (do not force X11)
- `ANTIGRAVITY_FORCE_X11=1`: force X11 if you still need it
- `WEBKIT_DISABLE_DMABUF_RENDERER=1`: disable the WebKit DMA-BUF renderer

</details>

## Quick Integration Examples

### 🔐 Upstream Login (`agy acp --login`)
The gateway calls Antigravity through the official `agy acp` subprocess. Upstream login is handled entirely by agy itself:
1. Install the official agy CLI (Linux/macOS: `curl -fsSL https://antigravity.google/cli/install.sh | bash`; Windows PowerShell: `irm https://antigravity.google/cli/install.ps1 | iex`).
2. Run the login command in the same environment where the gateway runs (if `ABV_ACP_GEMINI_DIR` or a custom config dir is set, `--gemini-dir` must match it exactly):
   ```bash
   agy acp --login
   # Custom directory example:
   # agy acp --login --gemini-dir "/path/to/acp/gemini"
   ```
3. Open the Google authorization URL printed in the terminal, complete authorization, and paste the auth code (or full landing URL) back into the terminal. The command exits on completion.
4. Restart the proxy service (or restart the container) and verify the ACP upstream status card shows running and logged in.

> Tip: On headless Linux hosts or containers, set `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` to store credentials in a file instead of a desktop keyring. See the [ACP upstream guide](docs/acp_upstream.md) for details.

### How to use with JeikCode? (Recommended)
[JeikCode](https://github.com/jeikl/JeikCode) is a modern terminal AI Coding Agent crafted by the core maintainer of this project, featuring native deep integration with Agy ACP, delivering **95%+ KV-Cache hit rate** and seamless reasoning level control.
1. **One-Click Sync via GUI (Recommended)**:
   - Launch Agy ACP and ensure the **API Proxy** service is running.
   - Switch to the **`>_ Agent Tools One-Click Configuration`** tab.
   - Locate the **JeikCode** card, choose your desired default model (e.g. `gemini-3.8-flash-high`), and click **`🔄 Sync Now`**.
   - Simply run `jeikcode` in your terminal for the TUI, **and type `/webui` to instantly launch the modern WebUI in your browser for a richer visual coding experience out of the box!**
2. **Temporary Environment Variables**:
```bash
export ANTHROPIC_BASE_URL="http://127.0.0.1:8045"
export ANTHROPIC_API_KEY="sk-antigravity"
jeikcode --model claude-sonnet-4-6
```
> For complete manual configuration and tuning, see the [JeikCode Integration Guide](./docs/jeikcode_integration.md).

### How to use with Claude Code CLI?
> **Recommended Client Versions**:
> - **Stable Production Recommendation**: `Claude Code v2.1.28x` (more permissive stream termination verification, highest resilience under network jitter);
> - **Latest Versions Support**: `Claude Code v2.1.293 ~ v2.1.295` (requires deploying the gateway version with stream hang prevention and keepalive optimizations, see [Diagnosis Guide](./docs/CLAUDE_CODE_STREAM_DIAGNOSIS.md)).
> 
> Install recommended stable version: `npm install -g @anthropic-ai/claude-code@2.1.284`

1. Start Antigravity service in the "API Proxy" tab.
2. In your terminal:
```bash
export ANTHROPIC_API_KEY="sk-antigravity"
export ANTHROPIC_BASE_URL="http://127.0.0.1:8045"
claude
```

### How to use with OpenCode?
1. Go to **API Proxy** → **External Providers** → click the **OpenCode Sync** card.
2. Click **Sync** to generate `~/.config/opencode/opencode.json`:
    - Creates a dedicated provider `agy-acp` (does not overwrite google/anthropic providers)
3. Click **Clear Config** to remove Manager configuration and clean up legacy entries; click **Restore** to revert from backup.
4. On Windows, the path is `C:\Users\<User>\.config\opencode\` (same `~/.config/opencode` rule).

**Quick verification commands:**
```bash
# Test agy-acp provider (supports --variant)
opencode run "test" --model agy-acp/claude-sonnet-4-5-thinking --variant high

# If opencode-antigravity-auth is installed, verify google provider still works independently
opencode run "test" --model google/antigravity-claude-sonnet-4-5-thinking --variant max
```

### How to use in Python?
```python
import openai

client = openai.OpenAI(
    api_key="sk-antigravity",
    base_url="http://127.0.0.1:8045/v1"
)

response = client.chat.completions.create(
    model="gemini-3-flash",
    messages=[{"role": "user", "content": "Hello, please introduce yourself"}]
)
print(response.choices[0].message.content)
```

### How to use with Kilo Code?
1.  **Protocol Selection**: We recommend using the **Gemini protocol**.
2.  **Base URL**: Set it to `http://127.0.0.1:8045`.
3.  **Note**: 
    - **OpenAI Protocol Limitation**: When using OpenAI mode, Kilo Code's request path will append `/v1/chat/completions/responses`, a non-standard path that will return 404 from Antigravity. Make sure to enter the Base URL and select Gemini mode.
    - **Model Mapping**: Model names in Kilo Code may differ from Antigravity's defaults. If you encounter connection issues, set up custom mappings on the "Model Mapping" page and check the **log files** for debugging.

### How to use Image Generation (Imagen 3)?

#### Method 1: OpenAI Images API (Recommended)
```python
import openai

client = openai.OpenAI(
    api_key="sk-antigravity",
    base_url="http://127.0.0.1:8045/v1"
)

# Generate image
response = client.images.generate(
    model="gemini-3-pro-image",
    prompt="A futuristic cyberpunk city with neon lights",
    size="1920x1080",      # Supports any WIDTHxHEIGHT format, auto-calculates aspect ratio
    quality="hd",          # "standard" | "hd" | "medium"
    n=1,
    response_format="b64_json"
)

# Save image
import base64
image_data = base64.b64decode(response.data[0].b64_json)
with open("output.png", "wb") as f:
    f.write(image_data)
```

**Supported parameters**：
- **`size`**: Any `WIDTHxHEIGHT` format (e.g. `1280x720`, `1024x1024`, `1920x1080`), auto-calculates and maps to standard aspect ratios (21:9, 16:9, 9:16, 4:3, 3:4, 1:1)
- **`quality`**: 
  - `"hd"` → 4K resolution (high quality)
  - `"medium"` → 2K resolution (medium quality)
  - `"standard"` → Default resolution (standard quality)
- **`n`**: Number of images to generate (1-10)
- **`response_format`**: `"b64_json"` or `"url"` (Data URI)

<details>
<summary><b>🎨 Expand to view more image generation methods & parameter mapping rules (Chat API / Model Suffix / Cherry Studio)</b></summary>

#### Method 2: Chat API + Parameters (✨ New)

**All protocols** (OpenAI, Claude) Chat APIs now support direct `size` and `quality` parameters:

```python
# OpenAI Chat API
response = client.chat.completions.create(
    model="gemini-3-pro-image",
    size="1920x1080",      # ✅ Supports any WIDTHxHEIGHT format
    quality="hd",          # ✅ "standard" | "hd" | "medium"
    messages=[{"role": "user", "content": "A futuristic city"}]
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
    "messages": [{"role": "user", "content": "A cute cat"}]
  }'
```

**Parameter priority**: `imageSize` parameter > `quality` parameter > model suffix

**✨ New `imageSize` parameter support**:

In addition to the `quality` parameter, you can now also use Gemini's native `imageSize` parameter:

```python
# Using imageSize parameter (highest priority)
response = client.chat.completions.create(
    model="gemini-3-pro-image",
    size="16:9",           # Aspect ratio
    imageSize="4K",        # ✨ Direct resolution: "1K" | "2K" | "4K"
    messages=[{"role": "user", "content": "A futuristic city"}]
)
```

```bash
# Claude Messages API also supports imageSize
curl -X POST http://127.0.0.1:8045/v1/messages \
  -H "Content-Type: application/json" \
  -H "x-api-key: sk-antigravity" \
  -d '{
    "model": "gemini-3-pro-image",
    "size": "1280x720",
    "imageSize": "4K",
    "messages": [{"role": "user", "content": "A cute cat"}]
  }'
```

**Parameter descriptions**:
- **`imageSize`**: Direct resolution specification (`"1K"` / `"2K"` / `"4K"`)
- **`quality`**: Infers resolution from quality level (`"standard"` → 1K, `"medium"` → 2K, `"hd"` → 4K)
- **Priority**: If both `imageSize` and `quality` are specified, the system prioritizes `imageSize`

#### Method 3: Chat API + Model Suffix
```python
response = client.chat.completions.create(
    model="gemini-3-pro-image-16-9-4k",  # Format: gemini-3-pro-image-[ratio]-[quality]
    messages=[{"role": "user", "content": "A futuristic city"}]
)
```

**Model suffix explanation**：
- **Aspect ratio**: `-16-9`, `-9-16`, `-4-3`, `-3-4`, `-21-9`, `-1-1`
- **Quality**: `-4k` (4K), `-2k` (2K), no suffix (standard)
- **Example**: `gemini-3-pro-image-16-9-4k` → 16:9 ratio + 4K resolution

#### Method 4: Cherry Studio & Other Client Settings
In clients that support OpenAI protocol (e.g., Cherry Studio), you can configure image generation parameters via the **Model Settings** page:

1. **Enter Model Settings**: Select the `gemini-3-pro-image` model
2. **Configure Parameters**:
   - **Size**: Enter any `WIDTHxHEIGHT` format (e.g. `1920x1080`, `1024x1024`)
   - **Quality**: Choose `standard` / `hd` / `medium`
   - **Number**: Set the number of images (1-10)
3. **Send Request**: Simply type your image description in the chat dialog

**Parameter mapping rules**:
- `size: "1920x1080"` → Auto-calculated as `16:9` aspect ratio
- `quality: "hd"` → Mapped to `4K` resolution
- `quality: "medium"` → Mapped to `2K` resolution

</details>

## 📝 Changelog

> Latest version **v5.0.8** (2026-12-21): Dual-channel authorization, system proxy inheritance & Hub `2.42.0` alignment — coexisting legacy personal and 2.40+ Unified grants with independent refresh and consumer track header injection (Fixes #4351, #4357; PR #4359, Thanks to @koeria); hardened 2.40+ unified credential writes and Workspace team quota detection (Fixes #4354); unified toggle for hiding unlisted official models and single-model fallback warmup (Fixes #4358); cross-platform system proxy inheritance without TUN mode (`use_system_proxy` enabled by default); built-in Antigravity Hub fingerprint updated to `2.42.0` (`cl=1047352452`); shared account token stats row decoding in hybrid queries (Ref #4342; PR #4353, Thanks to @cubelikeplayDaniel).

👉 **[View Full Changelog → CHANGELOG_EN.md](CHANGELOG_EN.md)**

<details>
<summary><b>👥 Contributors - Click to expand</b></summary>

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

Special thanks to all developers who have contributed to this project.

</details>

<details>
<summary><b>🤝 Special Thanks - Click to expand</b></summary>

This project has referenced or learned from the ideas or code of the following excellent open-source projects during its development (in no particular order):

*   [learn-claude-code](https://github.com/shareAI-lab/learn-claude-code)
*   [Practical-Guide-to-Context-Engineering](https://github.com/WakeUp-Jin/Practical-Guide-to-Context-Engineering)
*   [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI)
*   [OmniRoute](https://github.com/diegosouzapw/OmniRoute)
*   [antigravity-claude-proxy](https://github.com/badrisnarayanan/antigravity-claude-proxy)
*   [aistudio-gemini-proxy](https://github.com/zhongruichen/aistudio-gemini-proxy)
*   [gcli2api](https://github.com/su-kaka/gcli2api)
*   [agent-vibes](https://github.com/funny-vibes/agent-vibes)

</details>

*   **License**: **CC BY-NC-SA 4.0**. Strictly for non-commercial use.
*   **Security**: Login credentials are created and kept by the official `agy` CLI inside the local data directory (`~/.agy_acp/acp/gemini`). Requests are sent to Google by that CLI.

---

<div align="center">
  <p>If you find this tool helpful, please give it a ⭐️ on GitHub!</p>
  <p>Copyright © 2024-2026 Antigravity Team.</p>
</div>
