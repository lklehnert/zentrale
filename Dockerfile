# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS office-assets
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl python3 \
    && rm -rf /var/lib/apt/lists/*
COPY frontend/scripts/prepare-office.py frontend/scripts/office-* /src/
RUN --mount=type=cache,target=/var/cache/office \
    python3 /src/prepare-office.py /out/office /var/cache/office

FROM ghcr.io/astral-sh/uv:0.13.10 AS uv
FROM node:26-bookworm-slim AS inference
WORKDIR /opt/zentrale-inference
COPY deploy/inference/package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --omit=dev --ignore-scripts
# CPython standalone ships OpenSSL 3.5 with hybrid TLS key exchange.
COPY --from=uv /uv /usr/local/bin/uv
ENV UV_PYTHON_INSTALL_DIR=/opt/zentrale-inference/python
COPY deploy/inference/requirements.txt ./
RUN uv python install --no-bin 3.13.18 \
    && uv venv --managed-python --python 3.13.18 venv \
    && uv pip install --python venv/bin/python --only-binary=:all: -r requirements.txt \
    && venv/bin/python -I -c 'import ssl; assert ssl.OPENSSL_VERSION_INFO >= (3, 5); from lebrel_encrypted import Lebrel, MODEL_ID'
COPY deploy/inference/clients.mjs deploy/inference/tinfoil-web.mjs deploy/inference/worker.mjs deploy/inference/lebrel.py ./

FROM inference AS inference-test
COPY deploy/inference/clients.test.mjs deploy/inference/tinfoil-web.test.mjs deploy/inference/test_lebrel.py ./
RUN --network=none node --test && venv/bin/python -B -m unittest

FROM node:26-bookworm-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
RUN npm run build

FROM --platform=$BUILDPLATFORM node:26-bookworm-slim AS codex
ARG TARGETARCH
WORKDIR /codex
COPY backend/codexproxy/version .
RUN --mount=type=cache,target=/root/.npm \
    set -eu; \
    version=$(cat version); \
    case "$TARGETARCH" in \
        amd64) arch=x64; target=x86_64 ;; \
        arm64) arch=arm64; target=aarch64 ;; \
        *) exit 1 ;; \
    esac; \
    mkdir /out; \
    package=$(npm pack --silent "@openai/codex@${version}-linux-$arch"); \
    native=package/vendor/$target-unknown-linux-musl/bin; \
    tar -xzf "$package" -C /out --strip-components=4 "$native/codex" "$native/codex-code-mode-host"; \
    test -x /out/codex; \
    test -x /out/codex-code-mode-host; \
    guest=/out/codex; \
    if [ "$arch" != x64 ]; then \
        package=$(npm pack --silent "@openai/codex@${version}-linux-x64"); \
        guest=package/vendor/x86_64-unknown-linux-musl/bin/codex; \
        tar -xzf "$package" "$guest"; \
    fi; \
    gzip -1c "$guest" > /out/codex-guest.gz

FROM golang:1.27.5-bookworm AS backend-source
RUN apt-get update \
    && apt-get install -y --no-install-recommends g++ \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src/backend
COPY backend/go.mod backend/go.sum ./
RUN --mount=type=cache,target=/go/pkg/mod go mod download
COPY backend/ ./
FROM backend-source AS worker-build
RUN --mount=type=cache,target=/root/.cache/go-build \
    CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/codex-worker ./cmd/codex-worker

# No shell, package manager, provider SDK, application database or API server.
FROM scratch AS codex-worker
COPY --from=worker-build /out/codex-worker /usr/local/bin/codex-worker
COPY --from=codex /out/codex /usr/local/bin/codex
COPY --from=codex /out/codex-code-mode-host /usr/local/bin/codex-code-mode-host
ENV PATH=/usr/local/bin ZENTRALE_CODEX_SOCKET=/data/zentrale.sqlite.codex/.worker.sock
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/codex-worker"]

FROM backend-source AS backend
# SQLite uses CGO; DuckDB is only linked into the separate import command.
RUN --mount=type=cache,target=/go/pkg/mod \
    --mount=type=cache,target=/root/.cache/go-build \
    CGO_ENABLED=1 go build -trimpath -ldflags="-s -w" -o /out/zentrale . \
    && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/share-dialer ./cmd/share-dialer \
    && CGO_ENABLED=1 go build -tags duckdb_import -trimpath -ldflags="-s -w" -o /out/import-duckdb ./cmd/import-duckdb

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libstdc++6 libatomic1 python3-venv \
        wireguard-tools iproute2 nftables util-linux qemu-system-x86 qemu-utils e2fsprogs kmod mount file binutils poppler-utils \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 zentrale \
    && useradd --uid 10001 --gid zentrale --home-dir /data \
        --no-create-home --shell /usr/sbin/nologin zentrale \
    && install -d -o zentrale -g zentrale -m 0700 /data /run/share-dialer
WORKDIR /app
COPY --from=inference /usr/local/bin/node /usr/local/bin/node
COPY --from=inference /opt/zentrale-inference /opt/zentrale-inference
RUN node --version && /opt/zentrale-inference/venv/bin/python -I -c 'from lebrel_encrypted import Lebrel, MODEL_ID'
COPY deploy/humanizer/modal-requirements.txt /opt/zentrale-modal-requirements.txt
RUN python3 -m venv /opt/zentrale-modal \
    && /opt/zentrale-modal/bin/pip install --no-cache-dir -r /opt/zentrale-modal-requirements.txt
RUN python3 -m venv /opt/zentrale-search \
    && /opt/zentrale-search/bin/pip install --no-cache-dir 'ddgs==9.16.1' 'primp==2.0.1' \
    && /opt/zentrale-search/bin/python -I -c 'from ddgs import DDGS'
RUN python3 -m venv /opt/zentrale-huggingface \
    && /opt/zentrale-huggingface/bin/pip install --no-cache-dir 'huggingface_hub==1.27.0' \
    && /opt/zentrale-huggingface/bin/python -I -c 'from huggingface_hub import HfApi'
COPY deploy/humanizer/modal_app.py deploy/humanizer/batch_runtime.py /opt/zentrale-modal-app/
COPY deploy/wireguard/start.py /opt/zentrale/wireguard.py
COPY --from=backend /out/share-dialer /usr/local/bin/share-dialer
COPY --from=backend /out/zentrale /usr/local/bin/zentrale
COPY --from=backend /out/import-duckdb /usr/local/bin/import-duckdb
COPY --from=codex /out/codex-guest.gz /opt/zentrale/codex-guest.gz
COPY --from=frontend /src/frontend/dist/ ./frontend/
COPY --from=office-assets /out/office/ ./frontend/office/
ENV ZENTRALE_VSCODE_CACHE=/data/cache/vscode
ENV ZENTRALE_MODAL_PYTHON=/opt/zentrale-modal/bin/python ZENTRALE_MODAL_ASSETS=/opt/zentrale-modal-app
ENV ZENTRALE_HF_PYTHON=/opt/zentrale-huggingface/bin/python
ENV ZENTRALE_DDGS_PYTHON=/opt/zentrale-search/bin/python
ENV ZENTRALE_SHORT_CHAT_VM_DIR=/data/short-chat-vms
ENV ZENTRALE_CODEX_SOCKET=/data/zentrale.sqlite.codex/.worker.sock
ENV ZENTRALE_CODEX_GUEST_ASSET=/opt/zentrale/codex-guest.gz
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/zentrale", "-addr", ":8080", "-db", "/data/zentrale.sqlite", "-frontend", "/app/frontend"]
