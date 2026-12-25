# --- Frontend Build Stage ---
FROM node:20-slim AS frontend-builder
ARG USE_MIRROR=auto
WORKDIR /app

# Use npm mirror if needed
RUN if [ "$USE_MIRROR" = "true" ] || ( [ "$USE_MIRROR" = "auto" ] && ! timeout 3 bash -c "</dev/tcp/www.google.com/80" 2>/dev/null ); then \
    echo "Using npm mirror..."; \
    npm config set registry https://registry.npmmirror.com; \
    else \
    echo "Using default npm registry..."; \
    fi

COPY package*.json ./
RUN --mount=type=cache,target=/root/.npm \
    npm ci --legacy-peer-deps --prefer-offline --no-audit --no-fund
COPY tsconfig.json tsconfig.node.json vite.config.ts tailwind.config.js postcss.config.cjs index.html ./
COPY public ./public
COPY src ./src
COPY src-tauri/icons ./src-tauri/icons
RUN npm run build

# --- Backend Build Stage ---
FROM rust:1-slim-bookworm AS backend-builder
ARG USE_MIRROR=auto

# Conditionally use Aliyun mirror for APT
RUN if [ "$USE_MIRROR" = "true" ] || ( [ "$USE_MIRROR" = "auto" ] && ! timeout 3 bash -c "</dev/tcp/www.google.com/80" 2>/dev/null ); then \
    echo "Using Aliyun mirror for APT..."; \
    sed -i 's/deb.debian.org/mirrors.aliyun.com/g' /etc/apt/sources.list.d/debian.sources || \
    sed -i 's/deb.debian.org/mirrors.aliyun.com/g' /etc/apt/sources.list; \
    else \
    echo "Using default APT sources..."; \
    fi

# Install build dependencies
RUN apt-get update && apt-get install -y \
    pkg-config \
    build-essential \
    curl \
    wget \
    file \
    libssl-dev \
    libgtk-3-dev \
    libwebkit2gtk-4.1-dev \
    libayatana-appindicator3-dev \
    librsvg2-dev \
    libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev \
    perl \
    cmake \
    golang-go \
    clang \
    libclang-dev \
    git \
    && rm -rf /var/lib/apt/lists/*

# Use Aliyun mirror for Cargo if needed (Sparse Index)
ENV CARGO_HTTP_MULTIPLEXING=false
RUN if [ "$USE_MIRROR" = "true" ] || ( [ "$USE_MIRROR" = "auto" ] && ! timeout 3 bash -c "</dev/tcp/www.google.com/80" 2>/dev/null ); then \
    echo "Using Aliyun mirror for Cargo..."; \
    mkdir -p /root/.cargo && \
    echo "[source.crates-io]\nreplace-with = 'aliyun'\n\n[source.aliyun]\nregistry = \"sparse+https://mirrors.aliyun.com/crates.io-index/\"" > /root/.cargo/config.toml; \
    else \
    echo "Using default Cargo registry..."; \
    fi

# Verify Go installation for BoringSSL build
RUN which go && go version || (echo "ERROR: Go compiler not found" && exit 1)

WORKDIR /app
# Copy only backend sources to keep frontend cache intact on backend-only changes
COPY src-tauri ./src-tauri

# [FIX] Copy locales for Rust compilation (needed by i18n.rs include_str!)
COPY src/locales ./src/locales

# Copy frontend dist from builder so Tauri can embed it
COPY --from=frontend-builder /app/dist ./dist

# Build the Rust backend in release mode (with BuildKit cache)
WORKDIR /app/src-tauri
RUN --mount=type=cache,target=/root/.cargo/registry \
    --mount=type=cache,target=/root/.cargo/git \
    --mount=type=cache,target=/app/src-tauri/target \
    cargo build --release --bin antigravity-tools && \
    cp target/release/antigravity-tools /tmp/antigravity-tools

# --- Final Runtime Stage ---
FROM debian:bookworm-slim
ARG USE_MIRROR=auto
WORKDIR /app

# Conditionally use Aliyun mirror for APT
RUN if [ "$USE_MIRROR" = "true" ] || ( [ "$USE_MIRROR" = "auto" ] && ! timeout 3 bash -c "</dev/tcp/www.google.com/80" 2>/dev/null ); then \
    echo "Using Aliyun mirror for APT..."; \
    sed -i 's/deb.debian.org/mirrors.aliyun.com/g' /etc/apt/sources.list.d/debian.sources || \
    sed -i 's/deb.debian.org/mirrors.aliyun.com/g' /etc/apt/sources.list; \
    else \
    echo "Using default APT sources..."; \
    fi

# Install runtime dependencies
RUN apt-get update && apt-get install -y \
    tini \
    curl \
    libssl3 \
    libsqlite3-0 \
    ca-certificates \
    libgtk-3-0 \
    libwebkit2gtk-4.1-0 \
    libayatana-appindicator3-1 \
    librsvg2-2 \
    && rm -rf /var/lib/apt/lists/*

# Copy binary from builder
COPY --from=backend-builder /tmp/antigravity-tools /app/antigravity-tools

# Copy frontend dist from builder
COPY --from=frontend-builder /app/dist /app/dist

# Set environment variables
ENV ABV_DIST_PATH=/app/dist
ENV RUST_LOG=info
ENV PORT=8045
# Bound glibc malloc arenas to prevent multi-thread heap fragmentation (Issue #4054)
ENV MALLOC_ARENA_MAX=2

# 关闭 agy 自更新，避免运行期后台改写二进制导致版本漂移
ENV AGY_CLI_DISABLE_AUTO_UPDATE=true
# 官方 install.sh 只装最新版且不接受版本参数，固定版本改用官方 GitHub Release 标签资产
# 构建期不请求 api.github.com 以免触发未认证限流；改 AGY_VERSION 时必须同步传对应 AGY_SHA256_*
ARG INSTALL_AGY=1
ARG AGY_VERSION=1.6.4
ARG AGY_SHA256_AMD64=67034c90fbd89a50bf474a1031c2aef8a4af9233ee9bab085a103636cd417ff0
ARG AGY_SHA256_ARM64=eeade1b2b4f13bb950c1eceea202ba3ed3476ddc09a356ee442c711293361564
ARG TARGETARCH
RUN if [ "$INSTALL_AGY" = "1" ]; then \
    set -eu; \
    arch="${TARGETARCH:-}"; \
    if [ -z "$arch" ]; then \
        case "$(uname -m)" in \
            x86_64|amd64) arch=amd64 ;; \
            arm64|aarch64) arch=arm64 ;; \
        esac; \
    fi; \
    case "$arch" in \
        amd64) asset_arch=x64; expected_sha256="$AGY_SHA256_AMD64" ;; \
        arm64) asset_arch=arm64; expected_sha256="$AGY_SHA256_ARM64" ;; \
        *) echo "agy supports only amd64 and arm64 Linux, got: $arch" >&2; exit 1 ;; \
    esac; \
    if ! printf '%s' "$expected_sha256" | grep -Eq '^[0-9a-f]{64}$'; then \
        echo "ERROR: AGY_SHA256 for ${arch} must be 64 hex chars (pass AGY_SHA256_AMD64 / AGY_SHA256_ARM64 matching AGY_VERSION=${AGY_VERSION})" >&2; \
        exit 1; \
    fi; \
    asset="agy_cli_linux_${asset_arch}.tar.gz"; \
    tmp_dir="$(mktemp -d)"; \
    url="https://github.com/google-antigravity/antigravity-cli/releases/download/${AGY_VERSION}/${asset}"; \
    curl -fsSL --retry 5 --retry-all-errors -o "$tmp_dir/$asset" "$url"; \
    echo "$expected_sha256  $tmp_dir/$asset" | sha256sum -c -; \
    tar -xzf "$tmp_dir/$asset" -C "$tmp_dir" antigravity; \
    install -m 0755 "$tmp_dir/antigravity" /usr/local/bin/agy; \
    rm -rf "$tmp_dir"; \
    agy --version | grep -Fx "$AGY_VERSION"; \
    fi

# Expose the proxy/admin port
EXPOSE 8045

# Healthcheck for container orchestration
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
    CMD curl -f --max-time 3 http://127.0.0.1:8045/health || exit 1

# Run the application in headless mode
ENTRYPOINT ["/usr/bin/tini", "--", "/app/antigravity-tools", "--headless"]
