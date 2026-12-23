#!/bin/bash
set -euo pipefail

# Exercise the release Compose volume layout on Docker. Use only locally built
# images and a disposable project. The CI runner has no KVM device.
export KVM_GID=0
export COMPOSE_PROJECT_NAME="zentrale-ci-$$"
override="$RUNNER_TEMP/compose-ci.yaml"
cat > "$override" <<'YAML'
services:
  codex-init:
    image: zentrale:ci
    pull_policy: never
  codex:
    image: zentrale:codex-ci
    pull_policy: never
  zentrale:
    image: zentrale:ci
    pull_policy: never
    devices: !reset []
    group_add: !reset []
YAML
compose=(docker compose -f ghcr-compose.yaml -f "$override")
cleanup() {
  "${compose[@]}" logs codex || true
  "${compose[@]}" down --volumes
}
trap cleanup EXIT
"${compose[@]}" up --wait --wait-timeout 60 codex
worker=$("${compose[@]}" ps -q codex)
test "$(docker inspect -f '{{.HostConfig.NetworkMode}}' "$worker")" = none
test "$(docker inspect -f '{{.Config.User}}' "$worker")" = 10001:10001
docker exec "$worker" /usr/local/bin/codex-worker health

# A misconfigured deployment must refuse to start before launching Codex.
if timeout 10 docker run --rm --network bridge zentrale:codex-ci >"$RUNNER_TEMP/rejected.log" 2>&1; then
  exit 1
fi
grep -q 'only loopback' "$RUNNER_TEMP/rejected.log"

(cd backend && CGO_ENABLED=0 go test -c -o "$RUNNER_TEMP/codexproxy.test" ./codexproxy)
"${compose[@]}" run --rm --no-deps --entrypoint /bin/sh zentrale \
  -ec 'test "$ZENTRALE_CODEX_SOCKET" = /data/zentrale.sqlite.codex/.worker.sock && test -S "$ZENTRALE_CODEX_SOCKET"'
"${compose[@]}" run --rm --no-deps --entrypoint /codexproxy.test \
  -e ZENTRALE_CODEX_INTEGRATION=1 \
  -v "$RUNNER_TEMP/codexproxy.test:/codexproxy.test:ro" zentrale \
  -test.v -test.timeout=90s -test.run '^(TestWorker.*|TestChatProviderCodexToolTurn|TestGitHubWriteUsesCodexApproval)$'
