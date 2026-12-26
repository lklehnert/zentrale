# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS office-assets
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl python3 \
    && rm -rf /var/lib/apt/lists/*
COPY frontend/scripts/prepare-office.py frontend/scripts/office-* /src/
RUN --mount=type=cache,target=/var/cache/office \
    python3 /src/prepare-office.py /out/office /var/cache/office --compact

FROM --platform=$BUILDPLATFORM python:3.13-slim-bookworm AS vscode
COPY backend/vscode/install-web.py backend/vscode/release.json /src/
RUN python3 -B /src/install-web.py /src/release.json /out

FROM --platform=$BUILDPLATFORM rust:1.100.1-slim-bookworm AS wasm
WORKDIR /src
COPY crates/web/install-tools.sh crates/web/
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates openssl && sh crates/web/install-tools.sh
COPY Cargo.lock Cargo.toml ./
COPY crates/ crates/

FROM wasm AS viewer
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wasm-registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=wasm-target,sharing=locked \
    sh crates/transcript/build.sh > /viewer.html

FROM --platform=$BUILDPLATFORM node:26-bookworm-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
COPY crates/web/src/syntax.json /src/crates/web/src/syntax.json
COPY --from=viewer /viewer.html /viewer.html
RUN ZENTRALE_VIEWER=/viewer.html npm run build

FROM viewer AS gpui
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wasm-registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=wasm-target,sharing=locked \
    sh crates/web/build.sh /out

FROM rust:1.100.1-slim-bookworm AS engine
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    mkdir -p /out && cargo build --locked --release -p zentrale && cp target/release/zentrale /out/

FROM engine AS worker-build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    set -eu; \
    target=$(rustc -vV | sed -n 's/^host: \(.*\)-gnu$/\1-musl/p'); \
    rustup target add "$target"; \
    cargo build --locked --release --target "$target" -p zentrale-worker; \
    cp "target/$target/release/share-dialer" /out/

FROM debian:bookworm-slim AS keygen
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev libssl-dev make
COPY crates/server/build-keygen.sh /build-keygen.sh
RUN sh /build-keygen.sh /ssh-keygen
COPY crates/worker/install-goose.sh /install-goose.sh
RUN sh /install-goose.sh /goose

FROM node:26-bookworm-slim AS inference
WORKDIR /opt/zentrale-inference
COPY deploy/inference/package*.json ./
RUN npm ci --omit=dev --ignore-scripts --no-audit --no-fund
COPY deploy/inference/worker.mjs deploy/inference/route*.mjs deploy/inference/clients*.mjs deploy/inference/tinfoil-web*.mjs ./
RUN node --test && rm clients.test.mjs tinfoil-web.test.mjs route.test.mjs

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git iproute2 tor libatomic1 libstdc++6 python3 wireguard-tools \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
         apt-get install -y --no-install-recommends qemu-system-x86 qemu-utils e2fsprogs kmod file; \
       fi \
    && rm -rf /var/lib/apt/lists/* && install -d -o 10001 -g 10001 -m 0700 /data
RUN printf 'zentrale:x:10001:10001:Zentrale:/data:/usr/sbin/nologin\n' >> /etc/passwd
COPY --from=keygen /ssh-keygen /usr/bin/ssh-keygen
COPY --from=keygen /ssh-keygen.client /usr/bin/ssh
COPY --from=keygen /ssh-keygen.LICENCE /usr/share/doc/openssh/LICENCE
WORKDIR /app
COPY --from=inference /usr/local/bin/node /usr/local/bin/node
COPY --from=inference /opt/zentrale-inference/ /opt/zentrale-inference/
COPY --from=engine /out/zentrale /usr/local/bin/zentrale
COPY --from=worker-build /out/share-dialer /opt/zentrale/direct/share-dialer
COPY --from=keygen /goose /opt/zentrale/worker/goose
COPY backend/remote/microvm/chat.py backend/remote/microvm/check_cuda.py \
     backend/remote/microvm/image.sh backend/remote/microvm/init.py \
     backend/remote/microvm/guest.py backend/remote/microvm/memory.py \
     backend/remote/microvm/project_scratch.py backend/remote/microvm/nvidia.py \
     backend/remote/microvm/network.py backend/remote/microvm/editor_bridge.py \
     backend/remote/microvm/vfio.py backend/remote/microvm/streams.py \
     backend/remote/microvm/runner.py backend/remote/microvm/release.json \
     backend/remote/scripts/terminal.py /opt/zentrale/worker/microvm/
COPY backend/vscode/release.json /opt/zentrale/worker/microvm/editor.json
COPY backend/remote/scripts/editor.py /opt/zentrale/worker/microvm/editor_install.py
RUN ln -s /usr/local/bin/zentrale /opt/zentrale/worker/zentrale
COPY scripts/install-worker /usr/local/share/zentrale/install-worker
COPY deploy/wireguard/entrypoint.py deploy/wireguard/profile.py /opt/zentrale/wireguard/
COPY --from=keygen /goose.LICENSE /usr/share/doc/goose/LICENSE
COPY --from=frontend /src/frontend/dist/ ./frontend/
COPY --from=gpui /out/ ./frontend/app/
COPY --from=office-assets /out/office/ ./frontend/office/
COPY --from=vscode /out/ ./frontend/vscode/
COPY backend/vscode/workbench.html backend/vscode/workbench.js ./frontend/vscode/
ENV ZENTRALE_ORIGIN=http://127.0.0.1:8080
VOLUME ["/data"]
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/bin/python3", "-I", "/opt/zentrale/wireguard/entrypoint.py"]
CMD ["/usr/local/bin/zentrale", "-addr", "0.0.0.0:8080", "-db", "/data/zentrale.sqlite", "-frontend", "/app/frontend"]
