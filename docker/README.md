# 🐋 Antigravity Manager 原生 Docker 部署手冊

本目錄包含 Antigravity Manager 的原生 Headless Docker 部署方案。該方案支持完整的 Web 管理界面、API 反代以及數據持久化，無需複雜的 VNC 或桌面環境。

## 🆕 本版本部署方案（本地前端構建復用）
適用於「前端近期不改、後端經常調整」的場景。思路是先在本地生成 `dist/`，Docker 只編譯後端並直接拷貝 `dist/`，大幅縮短構建時間並降低前端構建風險。

**步驟**
1. 本地生成前端靜態資源：
```bash
npm ci --legacy-peer-deps
npm run build
```
2. 使用本方案構建與啟動（後端-only + 復用 `dist/`）：
```bash
docker compose -f docker/docker-compose.yml -f docker/docker-compose.localdist.yml build
docker compose -f docker/docker-compose.yml -f docker/docker-compose.localdist.yml up -d
```
或合併為單條命令：
```bash
docker compose -f docker/docker-compose.yml -f docker/docker-compose.localdist.yml up -d --build
```

啟動後動態查看日誌：
```bash
docker compose -f docker/docker-compose.yml -f docker/docker-compose.localdist.yml logs -f --tail=200
```

**更新方式**
- 後端有改動：重跑上面的 `build` + `up -d`
- 前端有改動：先在本地重新 `npm run build`，再重跑 `build` + `up -d`

**Git 部署提醒**
- 若服務器不在本地構建前端，請確保 `dist/` 已提交到倉庫（本版本已從 `.gitignore` 移除）。

## 🚀 快速開始

### 1. 直接拉取鏡像 (推薦)
您可以直接從 Docker Hub 拉取已構建好的鏡像並啟动，無需獲取源碼：

> [!IMPORTANT]
> **安全警告**：從 v4.0.3 開始，Docker 版支持 **管理密碼與 API Key 分離**：
> *   **API Key**：通過 `-e API_KEY=xxx` 設置，用於所有 AI 協議的 API 調用鑒權。
> *   **Web 管理密碼**：通過 `-e WEB_PASSWORD=xxx` 設置，僅用於 Web UI 登錄。
> *   **默認行為**：若未設置 `WEB_PASSWORD`，系統會自動回退使用 `API_KEY` 作為登錄密碼。若兩者皆未設置，則生成隨機 Key。
> *   **查看方式**：執行 `docker logs antigravity-manager` 尋找 `Current API Key` 或 `Web UI Password`，或執行 `grep -E '"api_key"|"admin_password"' ~/.antigravity_tools/gui_config.json` 查看。

```bash
# 啟動容器 (請替换 your-secret-key 為強密鑰)
docker run -d \
  --name antigravity-manager \
  --init \
  -p 8045:8045 \
  -e API_KEY=your-api-key \
  -e WEB_PASSWORD=your-login-password \
  -e ABV_MAX_BODY_SIZE=104857600 \
  -v ~/.antigravity_tools:/root/.antigravity_tools \
  lbjlaq/antigravity-manager:latest
```

> [!TIP]
> **提示**：鏡像 ENTRYPOINT 已內置 `tini`；`docker run --init` 與 compose 的 `init: true` 屬於額外保險，可同時保留，不會衝突。

> **🧪 體驗 Beta / 預覽版鏡像**：
> 若需使用最新的 Beta 預發布特性，請拉取對應的 Beta 版本 Tag（預發布版本獨立構建發布，不會覆蓋 `latest` 穩定版標籤）：
> ```bash
> # 拉取指定 Beta 預發布版本
> docker pull lbjlaq/antigravity-manager:v4.8.2-beta.0
> 
> # 運行 Beta 容器 (推薦加 --init)
> docker run -d --name antigravity-manager-beta \
>   --init \
>   -p 8045:8045 \
>   -e API_KEY=your-api-key \
>   -e WEB_PASSWORD=your-login-password \
>   -e ABV_MAX_BODY_SIZE=104857600 \
>   -v ~/.antigravity_tools:/root/.antigravity_tools \
>   lbjlaq/antigravity-manager:v4.8.2-beta.0
> ```
> 完整版本標籤請查看 [Docker Hub Tags](https://hub.docker.com/r/lbjlaq/antigravity-manager/tags)。若需直接運行未發版 Tag 的當前最新 `beta` 分支源碼，可在本地構建：`docker build -t lbjlaq/antigravity-manager:beta -f docker/Dockerfile .`。

#### 🔐 鑒權邏輯 (Security Scenarios)
*   **場景 A：僅設置了 `API_KEY`**
    - **Web 登錄**：使用 `API_KEY` 即可進入後台。
    - **API 調用**：使用 `API_KEY` 進行 AI 請求鑒權。
*   **場景 B：同時設置了 `API_KEY` 和 `WEB_PASSWORD` (推薦)**
    - **Web 登錄**：**必須**使用 `WEB_PASSWORD`。此時輸入 API Key 將被拒絕，確保管理權限與調用權限隔離。
    - **API 調用**：繼續使用 `API_KEY`。您可以放心地將 API Key 分發給團隊成員，而保留密碼僅供管理員使用。

#### 🆙 舊版本升級指引
如果您是從舊版本升級，默認沒有設置 `WEB_PASSWORD`。您可以通過以下方式添加：
1.  **Web UI (推薦)**：使用原有的 `API_KEY` 登錄，在 **API 反代** 設置頁面中設置新的管理密碼。
2.  **環境變量**：停止舊容器，啟動新容器時增加 `-e WEB_PASSWORD=您的新密碼`。

> [!TIP]
> **優先級邏輯 (Priority)**:
> - **環境變量** (`ABV_WEB_PASSWORD` / `WEB_PASSWORD`) 具有最高優先級。如果設置了環境變量，程序將始終使用它，忽略配置文件中的值。
> - **配置文件** (`gui_config.json`) 用於持久化存儲。當您通過 Web UI 修改密碼並保存時，新密碼會寫入此文件（JSON 字段名為 `admin_password`）。
> - **回退機制**: 如果上述兩者皆未設置，則回退使用 `API_KEY`；若連 `API_KEY` 也未設置，則隨機生成。

### 2. 使用 Docker Compose
在 `docker` 目錄下執行：
```bash
docker compose up -d
```

### 3. 手動構建鏡像 (開發者 / 二改版)
如果您需要修改代碼或自定義構建，請在項目根目錄下執行：

**Windows PowerShell（推薦）**
```powershell
# 一鍵構建二改版鏡像（標籤 antigravity-manager:local + 版本-fix）
.\docker\build.ps1

# 国内網絡加速
.\docker\build.ps1 -UseMirror

# 構建並推送到你自己的倉庫
.\docker\build.ps1 -UseMirror -Push -Registry "yourname/antigravity-manager"
```

**手動 docker build**
```bash
# 默認構建最新標籤
docker build -t antigravity-manager:local -f docker/Dockerfile .

# 二改版 Compose 啟動（Windows 可用端口映射，不用 host 網絡）
docker compose -f docker/docker-compose.yml -f docker/docker-compose.fork.yml up -d --build
```

#### 💡 構建參數
本鏡像支持自動鏡像源切換，以提升国内構建速度：
*   `USE_MIRROR`: 
    *   `auto` (默認): 自動檢測網絡環境，若無法訪問 Google 則切換至国内镜像（阿里云/NPM Mirror）。
    *   `true`: 強制使用国内镜像源。
    *   `false`: 強制使用官方默認源。

示例：
```bash
# 強制使用国内镜像加速構建
docker build --build-arg USE_MIRROR=true -t antigravity-manager:latest -f docker/Dockerfile .
```

## ⚙️ 環境變量配置

| 變量名 | 默認值 | 說明 |
| :--- | :--- | :--- |
| `PORT` | `8045` | 容器內服務監聽端口 |
| `ABV_API_KEY` | - | **[重要]** 代理 API 密鑰。客戶端（如 Claude Code）訪問時需提供的 Key |
| `ABV_WEB_PASSWORD` | - | **[安全]** Web 管理後台登錄密碼。若不設置則回退使用 API Key |
| `ABV_MAX_BODY_SIZE` | `104857600` | **[性能]** 最大請求體限制 (Byte)。默認 100MB，用於解決大圖傳輸 413 錯誤 |
| `LOG_LEVEL` | `info` | 日志等級 (debug, info, warn, error) |
| `ABV_DIST_PATH` | `/app/dist` | 前端靜態資源託管路徑 (Dockerfile 已內置) |
| `ABV_PUBLIC_URL` | - | 用於遠程 OAuth 回調的公網 URL (可選) |
| `ABV_LOCAL_USAGE_HOME` | 未設定 | 啟用 Web 本地歷史用量；設為容器內專用歷史目錄的絕對路徑 |
| `ABV_LOCAL_USAGE_GEMINI_HOME` | 同上 | 可另設 Gemini CLI 歷史根目錄的絕對路徑；僅在主目錄已明確設定時生效 |

### 可選：唯讀本地歷史用量

Web 預設停用本地歷史掃描，不會改用程序的 Home。只在需要時啟用：準備一個專用目錄，按客戶端原有的 Home 相對路徑放置歷史檔案（例如 `.gemini/tmp/<project>/chats`）。不要掛載整個 Home、憑證或網關資料目錄。若另設 Gemini 根目錄，`.gemini` 須位於該根目錄之下。

從 `docker/` 執行下列指令。先在 `.env` 設定 `ABV_LOCAL_USAGE_HISTORY_DIR` 為**專用宿主機目錄的絕對路徑**；[範例 override](docker-compose.local-usage.example.yml) 會將它唯讀掛載到 `/local-history`，並將容器內路徑傳給應用。若需要獨立的 Gemini 根目錄，可取消範例中的對應設定註解。

```bash
docker compose -f docker-compose.yml -f docker-compose.local-usage.example.yml up -d
```

登入管理介面後，在 **Token 統計 → 本地記錄用量** 查看。`GET /api/stats/token/local` 使用原有的嚴格管理鑑權；可傳 `startTsMs`、`endTsMs` 兩個包含邊界的 Unix 毫秒時間戳，不能透過請求指定目錄。每日分組使用執行掃描的主機（容器）時區。本地歷史不影響網關流量、費用、帳單或配額。要停用，移除此 Compose override（或取消設定 `ABV_LOCAL_USAGE_HOME`）並重建容器。

## 📂 數據持久化
請務必將宿主機目錄掛載至容器內的 `/root/.antigravity_tools`，否則賬號和配置在容器重啟後會丟失。

## 🌐 訪問位址
*   **管理界面**: [http://localhost:8045](http://localhost:8045)
*   **API Base**: [http://localhost:8045/v1](http://localhost:8045/v1)

## 📦 Docker Hub 分發 (推薦)
若要推送至你的倉庫：
```bash
# 打上版本標籤並推送
docker tag antigravity-manager:latest lbjlaq/antigravity-manager:latest
docker tag antigravity-manager:latest lbjlaq/antigravity-manager:4.3.0
docker push lbjlaq/antigravity-manager:latest
docker push lbjlaq/antigravity-manager:4.3.0
```

## 🤖 ACP 上游模式（agy acp，單賬號）

ACP 模式啟動官方 `agy acp` 子進程作為上游，一個容器實例只使用一個在 agy 中登錄的 Google 賬號，不使用賬號池輪換、後台額度刷新或定時預熱；原有 OAuth 模式與默認配置不變。

鏡像由 GitHub CI（`.github/workflows/docker.yml`，名稱 **Docker Image**）原生構建（amd64 / arm64，不用 QEMU），每個架構先本地冒煙測試（`agy --version` 為 1.6.4；`ABV_ACP_ENABLED=1` + 隨機 `API_KEY` 啟動未登錄容器，`/health` 返回 200 且 `/api/proxy/acp/status` 返回 `enabled=true`、`logged_in=false` 及非空 `login_command`）通過後才推送並合併多架構清單。`docker-compose.acp.yml` 的 `image` 默認為 `${ACP_IMAGE:-ghcr.io/saltedfishazhen/agy-acp:latest}`（通用地址為 `ghcr.io/<倉庫所有者小寫>/<倉庫名小寫>`），並保留 `build` 段供自行構建。

**標籤規則**：

- push 到 `main`：**不構建鏡像**，只有打標籤或手動觸發才構建
- push `v*` 標籤：版本號標籤（如 `v4.8.2`）；帶 `-` 的預發布標籤不更新 `latest`，正式 `v*` 標籤同時更新 `latest`
- push `docker-v*` 標籤：**只構建鏡像**，不發布桌面端；鏡像標籤去掉 `docker-` 前綴，並更新 `latest`
- 手動觸發（`workflow_dispatch`）：`sha-<短哈希>`，在 `main` 分支上同時更新 `latest`
- 每次構建另保留架構標籤 `sha-<短哈希>-amd64` / `sha-<短哈希>-arm64`，供多架構清單合併與排障使用

> [!IMPORTANT]
> GHCR 包首次發布後可能是私有的。日常拉取前請在 GitHub 倉庫的 **Packages → 包設置（Package settings → Change visibility）** 把包改為 Public；未公開前請先在宿主机執行 `docker login ghcr.io`（用有讀包權限的 GitHub 賬號與 PAT），否則 `docker compose pull` 會報 `denied` 或 `unauthorized`。

三個 Dockerfile（`Dockerfile`、`Dockerfile.backend`、`Dockerfile.backend.localdist`）都支持以下構建參數：

| 構建參數 | 默認值 | 說明 |
| :--- | :--- | :--- |
| `AGY_VERSION` | `1.6.4` | 安裝的 agy 版本，從官方 GitHub Release 同名 tag 下載 |
| `AGY_SHA256_AMD64` | `67034c90fbd89a50bf474a1031c2aef8a4af9233ee9bab085a103636cd417ff0` | `agy_cli_linux_x64.tar.gz` 的官方 SHA256（取自 Release API `digest` 並實下載核對） |
| `AGY_SHA256_ARM64` | `eeade1b2b4f13bb950c1eceea202ba3ed3476ddc09a356ee442c711293361564` | `agy_cli_linux_arm64.tar.gz` 的官方 SHA256（同上） |
| `INSTALL_AGY` | `1` | 設為 `0`（如 `--build-arg INSTALL_AGY=0`）時最終鏡像不安裝 agy |
| `USE_MIRROR` | `auto` | 原有 apt / npm / cargo 鏡像邏輯不變；agy 安裝包只走官方 GitHub 源，不經過 `USE_MIRROR` 鏡像 |

構建階段**不請求 `api.github.com`**（避免共享出口 IP 未認證限流），下載後用對應 `AGY_SHA256_*` 校驗並核對 `agy --version`。**改 `AGY_VERSION` 時必須同時傳對應的 `AGY_SHA256_AMD64` 和 `AGY_SHA256_ARM64`**（compose 自行構建可用同名環境變量傳入），否則校驗失敗即構建失敗。鏡像已內置 `AGY_CLI_DISABLE_AUTO_UPDATE=true` 關閉 agy 自更新。詳細能力邊界與排障見 [docs/acp_upstream.md](../docs/acp_upstream.md)。

### 1. 首次登錄並啟動（日常拉取，在項目根目錄執行）

`API_KEY` 必須由用戶提供；未設置或設為空時 `docker compose` 會直接報錯。端口默認只綁定到宿主機 `127.0.0.1`（可用 `PORT` 改宿主端口，容器內仍為 8045）。

```bash
export API_KEY='換成強隨機密鑰'

# 日常拉取 GHCR 預構建鏡像
docker compose -f docker/docker-compose.acp.yml pull

# 首次登錄：用 run 不需要服務已啟動，也不會占用宿主端口映射。
# 必須加 --entrypoint agy 覆蓋鏡像默認的 tini + 網關 ENTRYPOINT。
docker compose -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  antigravity-manager acp --login --gemini-dir /root/.antigravity_tools/acp/gemini

# 在本地電腦瀏覽器打開終端給出的鏈接完成授權，把授權碼（或落地頁完整 URL）粘回終端回車後，再啟動：
docker compose -f docker/docker-compose.acp.yml up -d

# 以後日常升級
docker compose -f docker/docker-compose.acp.yml pull
docker compose -f docker/docker-compose.acp.yml up -d
```

想固定某個版本或 `sha-` 標籤，可設 `ACP_IMAGE`（如 `ACP_IMAGE=ghcr.io/saltedfishazhen/agy-acp:sha-<短哈希>`）。也可以把 `API_KEY=...`、`ACP_IMAGE=...` 寫進執行命令所在目錄的 `.env` 文件（或用 `--env-file <路徑>` 指定），免去每次 `export`。Windows PowerShell 設環境變量用 `$env:API_KEY = "..."`，後續 `docker compose` 命令相同。

**自行構建才用 `build`**：

```bash
docker compose -f docker/docker-compose.acp.yml build
docker compose -f docker/docker-compose.acp.yml up -d
# 或一條命令重建並啟動：
docker compose -f docker/docker-compose.acp.yml up -d --build
```

若容器已經在運行，也可以用 `exec` 登錄（`exec` 不需要 `--entrypoint`）：

```bash
docker compose -f docker/docker-compose.acp.yml exec antigravity-manager \
  agy acp --login --gemini-dir /root/.antigravity_tools/acp/gemini
```

登錄後可在 Web 管理後台的 **API 反代 → ACP 上游 (agy acp)** 查看狀態徽標，或直接用客戶端調用 `http://127.0.0.1:8045/v1`（請求帶 `API_KEY`）。

### 2. 數據持久化與憑證位置

- 命名卷 `acp_data` 掛載到容器內 `/root/.antigravity_tools`，Compose 實際創建的卷名為 `<項目名>_acp_data`（默認項目名 `agy-acp`，即 `agy-acp_acp_data`）。
- `ABV_ACP_GEMINI_DIR` 默認為 `/root/.antigravity_tools/acp/gemini`，就在該卷內。不要把它改到卷外路徑，否則容器重建後會掉登錄。
- Compose 已設置 `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`，強制 agy 使用 `gemini_dir` 下的文件憑證而不是容器臨時密鑰環，保證 `run` 登錄和網關運行讀寫同一份憑證。

### 3. 再開第二個實例（另一個賬號）

每個實例使用**不同的 compose 項目名 `-p`**、**不同的宿主端口 `PORT`** 和各自的 `API_KEY`；命名卷會自動按項目名隔離成 `<項目名>_acp_data`，不要讓兩個實例共用同一卷。

```bash
# 第二個賬號：項目名 agy-acp-2、宿主端口 8046
export API_KEY2='第二個賬號用的強密鑰'
API_KEY="$API_KEY2" PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml pull
API_KEY="$API_KEY2" PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml run --rm --entrypoint agy \
  antigravity-manager acp --login --gemini-dir /root/.antigravity_tools/acp/gemini
API_KEY="$API_KEY2" PORT=8046 docker compose -p agy-acp-2 -f docker/docker-compose.acp.yml up -d
```

第二個實例訪問地址為 `http://127.0.0.1:8046/v1`。停止某個實例時只對對應 `-p` 項目執行 `down`（加 `-v` 才會刪除該項目的數據卷，慎用）。
