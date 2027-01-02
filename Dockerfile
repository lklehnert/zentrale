# syntax=docker/dockerfile:1

ARG FEDORA=registry.fedoraproject.org/fedora-minimal:45@sha256:1edef2df5721a73d203ca39eabbdb3bd1767019a8735a6655a4900bab8e74e6c

FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS office-assets
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl python3 \
    && rm -rf /var/lib/apt/lists/*
COPY frontend/scripts/prepare-office.py frontend/scripts/office-* /src/
RUN --mount=type=cache,target=/var/cache/office,sharing=locked \
    python3 /src/prepare-office.py /out/office /var/cache/office --compact

FROM --platform=$BUILDPLATFORM rust:1.100.1-slim-bookworm AS wasm
WORKDIR /src
COPY crates/web/install-tools.sh crates/web/
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates openssl brotli && sh crates/web/install-tools.sh
COPY Cargo.lock Cargo.toml ./
COPY crates/ crates/

FROM wasm AS gpui
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wasm-registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=wasm-target,sharing=locked \
    sh crates/web/build.sh /out

FROM --platform=$BUILDPLATFORM node:26-bookworm-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
COPY crates/web/src/syntax.json /src/crates/web/src/syntax.json
COPY --from=gpui /out/ /gpui/
RUN ZENTRALE_WEB_ASSETS=/gpui npm run build

FROM rust:1.100.1-slim-bookworm AS engine
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    mkdir -p /out && cargo build --locked --release -p zentrale && cp target/release/zentrale /out/

# Cross-compile the other guest worker. Never run rustc under CPU emulation.
FROM engine AS guest-workers
ARG TARGETARCH
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    set -eu; \
    case "$TARGETARCH" in \
        amd64) host=x86_64; other=aarch64; deb=arm64 ;; \
        arm64) host=aarch64; other=x86_64; deb=amd64 ;; \
        *) exit 1 ;; \
    esac; \
    apt-get update; \
    apt-get install -y --no-install-recommends "crossbuild-essential-$deb"; \
    target="$other-unknown-linux-gnu"; \
    rustup target add "$target"; \
    printf '[target.%s]\nlinker = "%s-linux-gnu-gcc"\n' "$target" "$other" > /tmp/guest.toml; \
    cargo --config /tmp/guest.toml build --locked --release --target "$target" -p zentrale; \
    cp /out/zentrale "/out/$host"; \
    cp "target/$target/release/zentrale" "/out/$other"

# Every server ships both root filesystems. Run the Fedora package scripts
# and build the tunnel in the respective target architectures.
FROM --platform=linux/amd64 ${FEDORA} AS guest-amd64
COPY backend/remote/microvm/image.sh backend/remote/microvm/packages.py /opt/worker/microvm/
RUN sh /opt/worker/microvm/image.sh --prepare

FROM --platform=linux/arm64 ${FEDORA} AS guest-arm64
COPY backend/remote/microvm/image.sh backend/remote/microvm/packages.py /opt/worker/microvm/
RUN sh /opt/worker/microvm/image.sh --prepare

FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS guest-boot
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates kmod python3 squashfs-tools
WORKDIR /src
COPY backend/remote/microvm/ ./
COPY backend/remote/scripts/terminal.py ./
RUN python3 -B bundle.py boot x86_64 aarch64

FROM guest-boot AS guest-images
COPY --from=guest-workers /out/x86_64 /images/x86_64/zentrale
COPY --from=guest-workers /out/aarch64 /images/aarch64/zentrale
RUN --mount=from=guest-amd64,source=/var/tmp/agent,target=/var/tmp/agent,rw \
    python3 -B bundle.py pack x86_64
RUN --mount=from=guest-arm64,source=/var/tmp/agent,target=/var/tmp/agent,rw \
    python3 -B bundle.py pack aarch64
RUN chmod -R a+rX /images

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
COPY deploy/inference/worker.mjs deploy/inference/collateral*.mjs deploy/inference/route*.mjs deploy/inference/clients*.mjs deploy/inference/tinfoil-web*.mjs deploy/inference/venice*.mjs ./
RUN node --test && rm ./*.test.mjs

FROM debian:bookworm-slim AS vm-runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl iproute2 tor libatomic1 libstdc++6 openssl poppler-utils python3 wireguard-tools \
    && case "$(dpkg --print-architecture)" in amd64) qemu=x86 ;; arm64) qemu=arm ;; *) exit 1 ;; esac \
    && apt-get install -y --no-install-recommends "qemu-system-$qemu" qemu-utils e2fsprogs kmod file binutils squashfs-tools \
    && rm -rf /var/lib/apt/lists/* && install -d -o 10001 -g 10001 -m 0700 /data
RUN printf 'zentrale:x:10001:10001:Zentrale:/data:/usr/sbin/nologin\n' >> /etc/passwd
COPY --from=guest-images /images/ /opt/zentrale/worker/images/
ARG TARGETARCH
RUN case "$TARGETARCH" in amd64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) exit 1 ;; esac \
    && ln "/opt/zentrale/worker/images/$arch/zentrale" /opt/zentrale/worker/zentrale
COPY backend/remote/microvm/chat.py backend/remote/microvm/check_cuda.py \
     backend/remote/microvm/image.sh backend/remote/microvm/init.py \
     backend/remote/microvm/guest.py backend/remote/microvm/memory.py \
     backend/remote/microvm/project_scratch.py backend/remote/microvm/nvidia.py \
     backend/remote/microvm/network.py backend/remote/microvm/packages.py \
     backend/remote/microvm/vfio.py backend/remote/microvm/streams.py \
     backend/remote/microvm/runner.py backend/remote/microvm/release.json \
     backend/remote/scripts/terminal.py /opt/zentrale/worker/microvm/
RUN ln -s /opt/zentrale/worker/zentrale /usr/local/bin/zentrale
COPY scripts/install-worker /usr/local/share/zentrale/install-worker

FROM vm-runtime AS runtime
COPY --from=keygen /ssh-keygen /usr/bin/ssh-keygen
COPY --from=keygen /ssh-keygen.client /usr/bin/ssh
COPY --from=keygen /ssh-keygen.LICENCE /usr/share/doc/openssh/LICENCE
WORKDIR /app
COPY --from=inference /usr/local/bin/node /usr/local/bin/node
COPY --from=inference /opt/zentrale-inference/ /opt/zentrale-inference/
COPY --from=worker-build /out/share-dialer /opt/zentrale/direct/share-dialer
COPY --from=keygen /goose /opt/zentrale/goose
COPY --from=keygen /goose.LICENSE /usr/share/doc/goose/LICENSE
COPY --from=frontend /src/frontend/dist/ ./frontend/
COPY --from=gpui /out/ ./frontend/app/
COPY --from=office-assets /out/office/ ./frontend/office/
ENV ZENTRALE_ORIGIN=http://127.0.0.1:8080
VOLUME ["/data"]
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/zentrale", "-container"]
CMD ["/usr/local/bin/zentrale", "-addr", "0.0.0.0:8080", "-db", "/data/zentrale.sqlite", "-frontend", "/app/frontend"]
