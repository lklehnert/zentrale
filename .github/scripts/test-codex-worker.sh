#!/bin/bash
set -euo pipefail

# Run the actual single-service Compose layout without KVM on the CI runner.
export KVM_GID=0
export COMPOSE_PROJECT_NAME="zentrale-ci-$$"
override="$RUNNER_TEMP/compose-ci.yaml"
cat > "$override" <<'YAML'
services:
  zentrale:
    image: zentrale:ci
    pull_policy: never
    devices: !reset []
    group_add: !reset []
    environment:
      ZENTRALE_SECURE_COOKIE: "false"
      ISOLATION_MARKER: backend-only
YAML
compose=(docker compose -f ghcr-compose.yaml -f "$override")
cleanup() {
  "${compose[@]}" logs || true
  "${compose[@]}" down --volumes
}
trap cleanup EXIT
test "$("${compose[@]}" config --services)" = zentrale
docker buildx build --target worker-test-export --output "type=local,dest=$RUNNER_TEMP" .
# The ordinary Go suite runs inside a container without user namespaces.
# Exercise the guest mount boundary and a real PTY on the hosted Linux runner.
command -v bwrap >/dev/null || sh .github/scripts/install-test-deps.sh bubblewrap
check_isolation() {
  local package=$1 name=$2
  ZENTRALE_CODEX_INTEGRATION=1 "$RUNNER_TEMP/$package.test" \
    -test.v -test.timeout=60s -test.run="^$name$" | tee "$RUNNER_TEMP/$package-isolation.log"
  grep -Fq -- "--- PASS: $name " "$RUNNER_TEMP/$package-isolation.log"
}
check_isolation remote TestShortChatShellIsolatesWorkspacesAndRestoresAttachments
check_isolation agent TestSideExecutorMountsProjectReadOnly
"${compose[@]}" up -d
app=$("${compose[@]}" ps -q zentrale)
docker exec -i --user 10001:10001 "$app" python3 -I - <<'PY'
import os, time, urllib.request
from pathlib import Path
for _ in range(60):
    try:
        urllib.request.urlopen('http://127.0.0.1:8080/', timeout=1).close()
        break
    except OSError:
        time.sleep(1)
else:
    raise SystemExit('server not ready')
procs = {p.read_text().strip(): p.parent for p in Path('/proc').glob('[0-9]*/comm')}
worker = procs['codex-worker']
for name in ('zentrale', 'codex-worker', 'share-dialer'):
    status = (procs[name] / 'status').read_text()
    assert 'CapEff:\t0000000000000000' in status and 'NoNewPrivs:\t1' in status, name
    assert 'Uid:\t' + ('10002' if name == 'share-dialer' else '10001') + '\t' in status
assert os.readlink(worker / 'ns/net') != os.readlink(procs['zentrale'] / 'ns/net')
assert [l.split(':')[0].strip() for l in (worker / 'net/dev').read_text().splitlines()[2:]] == ['lo']
assert b'ISOLATION_MARKER=' not in (worker / 'environ').read_bytes()
assert b'ISOLATION_MARKER=backend-only' in (procs['zentrale'] / 'environ').read_bytes()
assert (worker / 'root/data/zentrale.sqlite.codex/.worker.sock').is_socket()
for path in ('data/zentrale.sqlite', 'dev/kvm', 'etc/resolv.conf', 'bin/sh', 'opt/zentrale/direct', 'run/secrets'):
    assert not (worker / 'root' / path).exists(), path
PY
# A launch in the application's ordinary network must be rejected.
if docker exec --user 10001:10001 "$app" /opt/zentrale/worker/codex-worker >"$RUNNER_TEMP/rejected.log" 2>&1; then
  exit 1
fi
grep -q 'only loopback' "$RUNNER_TEMP/rejected.log"
docker cp "$RUNNER_TEMP/codexproxy.test" "$app:/tmp/codexproxy.test"
docker exec --user 10001:10001 -e ZENTRALE_CODEX_INTEGRATION=1 "$app" /tmp/codexproxy.test \
  -test.v -test.timeout=90s -test.run '^(TestWorker.*|TestChatProviderCodexToolTurn|TestGitHubWriteUsesCodexApproval)$'
