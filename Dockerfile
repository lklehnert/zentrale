# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS office-assets
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl python3 \
    && rm -rf /var/lib/apt/lists/*
COPY frontend/scripts/prepare-office.py frontend/scripts/office-* /src/
RUN --mount=type=cache,target=/var/cache/office \
    python3 /src/prepare-office.py /out/office /var/cache/office --compact

FROM ghcr.io/astral-sh/uv:0.13.10 AS uv
FROM node:26-bookworm-slim AS inference
WORKDIR /opt/zentrale-inference
COPY deploy/inference/package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --omit=dev --ignore-scripts \
    && find node_modules -type f \( -name '*.map' -o -name '*.ts' -o -name '*.cts' -o -name '*.mts' \) -delete
# Strip debug information in the build stage, before copying Node to the runtime.
RUN apt-get update && apt-get install -y --no-install-recommends binutils \
    && strip --strip-unneeded /usr/local/bin/node
# CPython standalone ships OpenSSL 3.5 with hybrid TLS key exchange.
COPY --from=uv /uv /usr/local/bin/uv
ENV UV_PYTHON_INSTALL_DIR=/opt/zentrale-inference/python
COPY deploy/inference/requirements.txt deploy/humanizer/modal-requirements.txt ./
RUN uv python install --no-bin 3.13.18 \
    && uv venv --managed-python --python 3.13.18 venv \
    && uv pip install --python venv/bin/python --only-binary=:all: -r requirements.txt -r modal-requirements.txt \
        'ddgs==9.16.1' 'primp==2.0.1' 'huggingface_hub==1.27.0' \
    && uv pip check --python venv/bin/python \
    && rm -rf python/cpython-3.13.18-*/include python/cpython-3.13.18-*/lib/*tk* python/cpython-3.13.18-*/lib/*tcl* \
    && find python venv -type d -name __pycache__ -prune -exec rm -rf {} + \
    && venv/bin/python -IB -c 'import ssl; assert ssl.OPENSSL_VERSION_INFO >= (3, 5); from lebrel_encrypted import Lebrel, MODEL_ID'
COPY deploy/inference/clients.mjs deploy/inference/tinfoil-web.mjs deploy/inference/worker.mjs deploy/inference/lebrel.py ./

FROM inference AS inference-test
COPY deploy/inference/clients.test.mjs deploy/inference/tinfoil-web.test.mjs deploy/inference/test_lebrel.py ./
RUN --network=none node --test && venv/bin/python -B -m unittest

FROM --platform=$BUILDPLATFORM rust:1.100.1-slim-bookworm AS wasm
WORKDIR /src
COPY crates/web/install-tools.sh crates/web/
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates openssl && sh crates/web/install-tools.sh
COPY Cargo.lock Cargo.toml ./
COPY crates/ crates/
COPY backend/codexproxy/version backend/codexproxy/version

FROM wasm AS viewer
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wasm-registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=wasm-target,sharing=locked \
    sh crates/transcript/build.sh > /viewer.html

FROM node:26-bookworm-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
COPY crates/transcript/src/activity/tools.json /src/crates/transcript/src/activity/tools.json
COPY crates/web/src/syntax.json /src/crates/web/src/syntax.json
COPY crates/web/src/locale/ /src/crates/web/src/locale/
COPY --from=viewer /viewer.html /viewer.html
RUN ZENTRALE_VIEWER=/viewer.html npm run build

FROM viewer AS gpui
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wasm-registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=wasm-target,sharing=locked \
    cargo test --locked && sh crates/web/build.sh /out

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
    mkdir /archives; \
    gzip -n -6c /out/codex > /archives/codex.gz; \
    gzip -n -6c /out/codex-code-mode-host > /archives/codex-code-mode-host.gz; \
    if [ "$arch" = x64 ]; then \
        ln -s codex.gz /archives/codex-guest.gz; \
    else \
        package=$(npm pack --silent "@openai/codex@${version}-linux-x64"); \
        guest=package/vendor/x86_64-unknown-linux-musl/bin/codex; \
        tar -xzf "$package" "$guest"; \
        gzip -n -6c "$guest" > /archives/codex-guest.gz; \
    fi

FROM golang:1.27.5-bookworm AS backend-source
RUN apt-get update \
    && apt-get install -y --no-install-recommends g++ \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src/backend
COPY backend/go.mod backend/go.sum ./
RUN --mount=type=cache,target=/go/pkg/mod go mod download
COPY backend/ ./

FROM rust:1.100.1-slim-bookworm AS engine
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY backend/codexproxy/version backend/codexproxy/version
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    sh crates/engine/build.sh /out

FROM engine AS worker-build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    set -eu; \
    target=$(rustc -vV | sed -n 's/^host: \(.*\)-gnu$/\1-musl/p'); \
    rustup target add "$target"; \
    cargo build --locked --release --target "$target" -p zentrale-worker; \
    cp "target/$target/release/codex-worker" "target/$target/release/share-dialer" /out/

FROM backend-source AS backend
COPY --from=engine /out/ ./agent/
# SQLite uses CGO; DuckDB is only linked into the separate import command.
RUN --mount=type=cache,target=/go/pkg/mod \
    --mount=type=cache,target=/root/.cache/go-build \
    CGO_ENABLED=1 go build -trimpath -ldflags="-s -w" -o /out/zentrale . \
    && CGO_ENABLED=1 go build -C cmd/import-duckdb -mod=readonly -tags duckdb_import -trimpath -ldflags="-s -w" -o /out/import-duckdb . \
    && gzip -n -6 /out/import-duckdb

# Compile the integration tests with the same native bridge and libc as the
# server. The isolated production worker remains a static Rust binary.
FROM backend AS worker-test
RUN --mount=type=cache,target=/go/pkg/mod \
    --mount=type=cache,target=/root/.cache/go-build \
    mkdir -p /tests && CGO_ENABLED=1 go test -c -o /tests/ ./codexproxy ./remote ./agent
# CI only. Boot a disposable guest so the real namespace tests do not depend
# on the host's user namespace policy or need privileged Docker access.
FROM debian:bookworm-slim AS guest-test
RUN apt-get update && apt-get install -y --no-install-recommends \
    linux-image-cloud-amd64 bubblewrap busybox cpio iproute2 python3 mount util-linux \
    && mkdir /guest && cp /boot/vmlinuz-* /guest/linux && chmod 644 /guest/linux
COPY --from=worker-test /tests/agent.test /tests/remote.test /tests/
COPY --chmod=755 backend/remote/microvm/test-init.sh /init
RUN find init tests bin sbin lib lib64 etc usr \
    '(' -path usr/lib/modules -o -path usr/share -o -path usr/src ')' -prune -o -print > /files \
    && cpio --quiet -o -H newc < /files > /guest/initrd && gzip -1 /guest/initrd

FROM scratch AS worker-test-export
COPY --from=worker-test /tests/codexproxy.test /
COPY --from=guest-test /guest/ /guest/

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libstdc++6 libatomic1 gzip \
        wireguard-tools iproute2 nftables util-linux tini qemu-system-x86 qemu-utils e2fsprogs kmod mount file binutils poppler-utils \
    && rm -rf /var/lib/apt/lists/* /usr/share/man/* /usr/share/locale/* /usr/share/info/* \
    && groupadd --gid 10001 zentrale \
    && useradd --uid 10001 --gid zentrale --home-dir /data \
        --no-create-home --shell /usr/sbin/nologin zentrale \
    && install -d -o zentrale -g zentrale -m 0700 /data /private-ipc \
    && install -d -o 10002 -g 10001 -m 0750 /opt/zentrale/direct/run/share-dialer \
    && mkdir -p /opt/zentrale/direct/etc /opt/zentrale/worker \
    && cd /opt/zentrale/worker \
    && mkdir -p dev proc sys/fs/cgroup tmp data/zentrale.sqlite.codex private-ipc usr/local/bin \
    && touch dev/null dev/zero dev/random dev/urandom sys/fs/cgroup/memory.swap.max \
    && cp /usr/bin/tini-static tini
WORKDIR /app
COPY --from=inference /usr/local/bin/node /usr/local/bin/node
COPY --from=inference /opt/zentrale-inference /opt/zentrale-inference
# One CPython distribution. Privileged launcher code runs with -I, outside the SDK venv.
RUN ln -sf /opt/zentrale-inference/python/cpython-3.13.18-*/bin/python3.13 /usr/bin/python3 \
    && python3 -IB -c 'import ctypes, gzip, ssl; assert ssl.OPENSSL_VERSION_INFO >= (3, 5)' \
    && node --version \
    && /opt/zentrale-inference/venv/bin/python -IB -c 'import modal; from lebrel_encrypted import Lebrel, MODEL_ID; from ddgs import DDGS; from huggingface_hub import HfApi'
COPY deploy/humanizer/modal_app.py deploy/humanizer/batch_runtime.py /opt/zentrale-modal-app/
COPY deploy/wireguard/start.py /opt/zentrale/wireguard.py
COPY deploy/wireguard/runtime.py /opt/zentrale/runtime.py
COPY --from=worker-build /out/share-dialer /opt/zentrale/direct/share-dialer
COPY --from=worker-build /out/codex-worker /opt/zentrale/worker/codex-worker
COPY --from=codex /archives/ /opt/zentrale/
COPY --from=backend /out/zentrale /usr/local/bin/zentrale
COPY --from=backend /out/import-duckdb.gz /opt/zentrale/import-duckdb.gz
COPY --chmod=755 deploy/import-duckdb.sh /usr/local/bin/import-duckdb
COPY --from=frontend /src/frontend/dist/ ./frontend/
COPY --from=gpui /out/ ./frontend/app/
COPY --from=office-assets /out/office/ ./frontend/office/
ENV ZENTRALE_VSCODE_CACHE=/data/cache/vscode
ENV ZENTRALE_MODAL_PYTHON=/opt/zentrale-inference/venv/bin/python ZENTRALE_MODAL_ASSETS=/opt/zentrale-modal-app
ENV ZENTRALE_HF_PYTHON=/opt/zentrale-inference/venv/bin/python
ENV ZENTRALE_DDGS_PYTHON=/opt/zentrale-inference/venv/bin/python
ENV ZENTRALE_SHORT_CHAT_VM_DIR=/data/short-chat-vms
ENV ZENTRALE_CODEX_SOCKET=/data/zentrale.sqlite.codex/.worker.sock
ENV ZENTRALE_CODEX_GUEST_ASSET=/opt/zentrale/codex-guest.gz
VOLUME ["/data"]
EXPOSE 8080
ENTRYPOINT ["/usr/bin/python3", "-I", "/opt/zentrale/runtime.py", "-addr", ":8080", "-db", "/data/zentrale.sqlite", "-frontend", "/app/frontend"]
