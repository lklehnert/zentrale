# Development

> This guide describes the [reference release](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c). For this checkout use the [Rust guide](rust.md).

## Local workflow

Install the [build prerequisites](getting-started.md#build-and-run) and frontend
dependencies. Build once, then start the backend:

```sh
make build
make dev
```

In another terminal:

```sh
cd frontend
npm run dev
```

Vite proxies GraphQL, events, and editor routes to the backend. `make generate`
regenerates the classic client's TypeScript types directly from the backend.
Only the type declarations are checked in. To inspect the raw GraphQL schema
run `go run -C backend ./cmd/schema` after building the native engine.

## Encrypted inference SDKs

The application image includes the SDKs for [confidential inference](integrations.md#confidential-inference-and-billing)
and [Tinfoil web search](integrations.md#web-search-and-page-retrieval).
Run `docker build --target inference-test .` to test their verification paths
offline after dependency installation. For local backend development with
these providers, use Node 26.12.1 or later in the 26.x series and uv from the
repository root. For Tinfoil alone, run the Node setup and tests below with
an OpenSSL 3.5 or newer build that supports the hybrid TLS groups.

```sh
export ZENTRALE_INFERENCE_DIR="$PWD/deploy/inference"
(
  cd "$ZENTRALE_INFERENCE_DIR"
  npm ci --omit=dev --ignore-scripts
  uv python install --no-bin 3.13.18
  uv venv --managed-python --python 3.13.18 venv
  uv pip install --python venv/bin/python --only-binary=:all: -r requirements.txt
  npm test
  venv/bin/python -B -m unittest
)
```

Only point the backend at a trusted SDK directory. It executes the workers
there and sends each request and its provider key through a private pipe.
No provider credentials are needed for the tests.

## Find your way around

| Directory            | Responsibility                                            |
| -------------------- | --------------------------------------------------------- |
| `backend/agent`      | Conversations, application tools, and workspace lifecycle |
| `backend/codexproxy` | Codex App Server protocol, provider setup, and VM relay   |
| `backend/remote`     | SSH, workspaces, pools, storage, and VMs                  |
| `backend/providers`  | Direct provider checks, Humanizer inference, and usage    |
| `backend/datastore`  | SQLite resources, key ownership, and current schema       |
| `backend/gitforge`   | Git accounts and repository bindings                      |
| `backend/webapi`     | Authenticated API, events, and editor routes              |
| `backend/vscode`     | Pinned browser workbench distribution                     |
| `frontend/src`       | React interface and generated API types                   |
| `frontend/tests`     | Browser workflows and isolated UI fixtures                |

Configuration and agent state live in SQLite. Codex stores native thread state
beside the database. Project files and commands belong to the managed VM.

The unreleased application uses one transactional
[current schema](../backend/datastore/schema.go). Compatible databases reopen;
incompatible development schemas fail without being rewritten or deleted.
Historical migration and downgrade chains are intentionally absent.
The storage-engine change has an explicit, read-only DuckDB import command;
see [database operation and concurrency](database-latency.md).

## Execution environment

Managed Fedora commands, VS Code and terminals use `/home/zentrale/project`
and the project's shared `/tmp/zentrale` scratch directory on that host. Runtime
context reports this execution view; persisted project/cleanup records describe
host-backed storage. `remote.PathsForExecution` selects paths from the actual
sandbox level. Agent actions cannot request host execution in place of the
configured sandbox. VM commands run in the guest or fail; explicitly configured
non-VM machines retain their documented execution behavior. Never rewrite
arbitrary command strings to translate between views.

Internal file, Git, download, attachment and Python-environment helpers use the
process working directory and `TMPDIR`. Git inventories store project-relative
paths, and existing storage coordinates are validated against the configured
project root before use. Checkout data and Fedora disks are retained. Old host
path mount aliases, receipt-less clone compatibility and worker-owned scratch
fallbacks are not supported. Shared Fedora provisioning owns baseline packages;
starting VS Code must not install a separate environment.

## Shared application flows

- **Tools:** Codex owns command and file execution, approvals, and MCP.
  `backend/agent/codex_tools.go` exposes the application tools that need Zentrale
  data or configuration.
- **Resource mutations:** `resourceMutation` in `backend/webapi/schema.go` derives
  input/output types from the saved Go value and shares authentication, decoding,
  request-context propagation and serialization. Engine methods own validation;
  non-resource operations such as YAML pool import remain explicit.
- **Resource pages:** `frontend/src/resource-page.tsx` shares query/action state
  and initial/loading/error/empty/list rendering across management pages. An
  initial failure is not an empty list; a refresh failure must not hide existing
  data. Page actions use the shared error channel, while editor saves use the raw
  API so a rejected save keeps its dialog open. Pagination state stays with the
  page that owns its lifetime, including tab and responsive-layout changes.

Prefer these existing boundaries over a new helper per action or a universal
registry of page options. Domain-specific editors and authorization rules should
remain visible where their decisions are made.

## Code standards

- **Optimize for the next reader.** Use domain names, early returns and explicit
  control flow. Keep an action's related values together rather than duplicating
  nested conditionals. Comments explain invariants and trade-offs, not syntax.
- **Use whitespace to show semantic groups, in every language.** Keep only
  tightly related statements adjacent. Separate independent guard clauses and
  distinct setup, processing and result-building steps with a blank line.
  Single-line groups are valid; do not merge unrelated statements to avoid
  them. Choose boundaries by meaning, not a fixed line count. Cohesive data
  literals and call/error-check pairs belong together. Split long expressions
  across lines or use well-named intermediate values when that helps. Review
  grouping yourself: formatters do not decide semantic grouping.
- **Share boundaries, not incidental similarities.** Reuse typed request,
  resource and persistence flows where they own a real invariant. Keep domain
  validation visible; avoid one helper per action or a universal registry.
- **Make failure part of the contract.** Propagate storage and decode errors;
  distinguish a missing record from a broken read. Publish success events only
  after a successful save. Collection reads close their result sets and do not
  return partially decoded data alongside an error.
- **Separate authentication from connectivity.** GraphQL authentication errors
  carry `extensions.code: UNAUTHENTICATED`; protected HTTP requests return 401.
  Established event sockets close with application code 4401 when their session
  expires. The API service switches the app to its existing login screen and
  stops reconnecting, preserving the requested hash route for a later sign-in.
  Browsers hide rejected WebSocket handshake statuses, so failed handshakes get
  a bounded session-status check. This is not a resource-data polling fallback.
  Network, permission and ordinary application errors must not log users out.
- **Protect behavior while refactoring.** Test observable success and failure
  paths, including cancellation and recovery when relevant. Keep generated
  schema/types generated. Run the formatters, static checks and affected tests;
  do not replace small verified changes with a cosmetic rewrite.

## Recovery and unattended work

Background agents retry transient SSH, managed-VM startup and recognized VM
interruption failures during harness-owned, idempotent environment/repository
preparation. Immediate attempts are bounded; an active worker then backs off up
to one minute between preparation cycles and publishes `retrying_connection`.
Stopping the agent or shutting down cancels the wait. Unknown host keys,
authentication, permission and ordinary command errors remain explicit failures,
not reasons to guess from error text or bypass approval.

The native runner reports an interrupted invocation with exit 77 and a structured
marker. This identifies a lost supervisor or VM generation. The command may
already have run. Only idempotent preparation can replay an invocation.
Recovery retains the VM disk and invalidates stale connection/readiness receipts.

When the Codex workspace stream ends, Zentrale can reconnect and resume the
same project thread. A private continuation asks Codex to check saved progress
and the effects of interrupted commands. Zentrale never automatically replays
user commands, mutations or terminal input. Unexpected executor and App Server
exits normally allow three retries with delays of 0, 1 and 2 seconds. A
confirmed VM interruption allows six retries with delays of 0, 5, 10, 30,
90 and 300 seconds. Both schedules share the same attempt counter. A completed
turn resets the count, as does a new VM interruption after at least five
minutes of continuous executor uptime. Stopping cancels the wait. After the
last attempt the continuation stays available for a manual retry.
Policy rejections, host key challenges and missing or non-executable binaries
require intervention.

Codex asks the user through the conversation UI. The App Server receives the
answer after Zentrale saves it. Legacy question answers retain their durable
receipt and respect an explicit stop or paused goal.

## Resource references

New opaque resource IDs use 96 cryptographically random bits encoded as 17
URL-safe characters (including a letter prefix for VM scope compatibility),
shared by the Go domain generator and frontend helper.
Saved IDs are never rewritten or truncated: older long IDs remain valid. These
references are not credentials; session tokens, editor secrets, CSP nonces and
integrity/ownership fingerprints retain their separate generators and lengths.

## Context and usage

Codex manages the context window, compaction and cache behavior. Zentrale
routes provider requests for project chats, short chats and side chats. Zentrale imports a bounded window
of older conversation history when it opens a legacy chat for its first Codex
turn. Earlier audit records remain in SQLite. The project `/side` drawer
forks the saved Codex thread into one ephemeral child per open drawer and
injects the same history boundary as the pinned Codex TUI. Legacy chats
without a Codex thread seed the temporary child from the visible dialogue.
When a project workspace is available, the side thread opens a separate Codex
executor in the same project VM. It mounts the current checkout, project
scratch space and configured project storage read-only. The main thread can
continue working while the drawer inspects those files.

Zentrale saves usage reported by Codex. Codex also owns Responses WebSocket
selection and prompt caching for conversations. Direct credential checks and
Humanizer calls send one HTTP request and keep local inference tracing and
usage accounting.

## Checks

```sh
make test         # Rust, Go, Python tool/runner tests, TypeScript
make check        # go vet and frontend formatting
make race         # Go race detector
make e2e          # Chromium browser workflows
make build        # Web frontends and server with the Rust engine
```

Local SSH tests need Python 3. Fish-specific tests run when available. Before the
first browser run, use `cd frontend && npx playwright install chromium`, or set
`CHROMIUM_PATH` to an installed browser. Tests use a separate in-memory server on
port 18080. Provider protocols and login flows use local fixtures.

`cd frontend && npm run test:ui` creates a local screenshot gallery at
`frontend/artifacts/ui/index.html` across languages, themes, and viewport sizes.
Generated test artifacts stay out of source control. Selected public demo images
live in `docs/images`.

## Dependency updates and continuous integration

`.github/dependabot.yml` checks Go modules, npm dependencies/lockfiles, Docker
base images and GitHub Actions every Monday at 06:17 UTC. Minor/patch npm updates
are grouped separately for runtime and development dependencies; major updates
remain separate PRs. Updates are proposed as pull requests, **not auto-merged**.

The `Tests` workflow runs for every PR (including Dependabot and forks), pushes
to `master`, manual dispatches and a weekly scheduled run. It needs no repository
secrets and has only read access to repository contents. Actions are pinned to
commit hashes and are themselves maintained by Dependabot.

CI and the frontend Docker build use Node 26, with matching Node type definitions.
The frontend uses TypeScript 7 and Vite 8; `@vitejs/plugin-react` 6 requires Vite 8,
so update those together rather than bypassing npm's peer-dependency checks.

Three independent checks cover:

- **Backend and Python:** module integrity, Go formatting, `go vet`, all Go tests
  with the race detector, all three Python test directories, and backend builds.
- **Frontend and browser integration:** `npm ci`, formatting, TypeScript,
  generated-type consistency, the production build and the complete Playwright
  suite against an isolated in-memory backend with local SSH/provider fixtures.
  HTML reports, failure screenshots and UI artifacts are retained for seven days.
- **Container build and smoke test:** build the actual Dockerfile without pushing
  an image, start its non-root runtime and check the HTTP UI and GraphQL setup
  status. This also checks updates to the Docker-only Go/Node/runtime images.

For CI, `ZENTRALE_E2E_SERVER_COMMAND` lets Playwright supervise an already-built
backend instead of rebuilding it during server startup. Local `make e2e` keeps
its existing build-and-run behavior. CI rejects accidentally committed
`test.only` calls. Tests requiring real model accounts, external machines, KVM or
GPU passthrough remain explicit live checks, not prerequisites for Dependabot PRs.

To prevent merging failing updates, configure these three job names as required
status checks in the repository's branch protection/ruleset. The workflow itself
does not change repository settings or grant Dependabot merge permissions.

## Live checks and model evaluations

The preview browser check uses isolated SSH, HTTP services and a local TLS
terminating proxy, with no external machines or accounts:

```sh
cd backend
ZENTRALE_PREVIEW_BROWSER=1 go test ./webapi -run '^TestPreview' -count=1
```

It exercises root imports, localhost API requests, POST bodies, XHR, SSE,
WebSockets, cookie isolation, navigation and service-worker scope in Chromium.

Live tests need the actual infrastructure. Use disposable database snapshots and
test directories, and read each test's setup before running it:

- [Managed VM and GPUs](../backend/remote/microvm_live_test.go):
  `ZENTRALE_MICROVM_TEST_SNAPSHOT` and `ZENTRALE_MICROVM_TEST_MACHINE`.
  Optional storage and quota variables exercise extra mounts.
- [Browser editor over SSH](../backend/webapi/editor_live_test.go): matching
  extracted releases via `ZENTRALE_VSCODE_SMOKE_WEB` and
  `ZENTRALE_VSCODE_SMOKE_SERVER`.
- [Browser editor inside a VM](../backend/webapi/editor_microvm_live_test.go):
  a separate `ZENTRALE_VSCODE_MICROVM_TEST_SNAPSHOT`, a test machine, and the
  matching browser release.

Release artifacts are described by the runtime and editor `release.json` files.
Alpine APKs resolve through a cached, signature-verified repository index. The
release file pins the repository and signing key.
GPU passthrough additionally requires [host preparation](sandbox-and-editor.md#gpu-passthrough);
CPU VM tests do not demonstrate working physical GPU passthrough.

### Codex App Server

The [worker](../crates/worker/src/bin/codex-worker.rs) runs the pinned Codex
App Server in the same container as the backend. The [launcher](../deploy/wireguard/runtime.py)
creates private PID, mount and network namespaces and a minimal chroot with
static binaries, private procfs and a tmpfs `/tmp`. Only Codex state and the
private IPC directory are shared with the backend. The worker has no provider
credentials, KVM group, share socket or access to the application database. It checks for a single loopback interface at startup
and before accepting work. The server requires `ZENTRALE_CODEX_SOCKET`,
a Unix socket under that directory. A missing worker or incompatible
version stops the request. This includes history reads.

The backend sends a typed launch request, then speaks the App Server's
stdio protocol over the same Unix connection. The worker starts one
loopback listener for a live session. It forwards bytes exclusively to
the session's Unix socket in the backend. Model and MCP requests use
separate random bearer tokens. Zentrale selects the configured provider,
inserts its credentials and handles the outbound HTTP, WebSocket or
verified SDK connection. The bridge rejects redirects and arbitrary paths.
With ChatGPT web search enabled, Zentrale forwards the search commands
to the same provider and strips the extra copy of chat history that Codex
adds to standalone search requests. Queries themselves can contain user data.
The worker creates temporary side-chat homes and removes them on exit.
Analytics, feedback, telemetry exporters and plugin synchronization are
disabled. The worker has no route to an external telemetry service.

For projects the separate `codex exec-server --listen stdio` runs in the
managed MicroVM. It receives executor protocol traffic over a private Unix
relay. The guest has no provider credentials. Project commands can use the VM network with or without a Git source.
Read-only side sessions keep their read-only mounts. Short chat commands
share the guest network while retaining per-chat filesystem isolation. Tool calls, web search, SSH and external integrations
are separate authorized data flows. Local Codex transcripts and the Zentrale
database can contain chat content. Protect both in backups.

The project chat's Codex reviewer model can use a separate model ID on the
same provider connection. Zentrale writes `auto_review_model_override` in the
selected model's catalog entry and Codex performs the assessment. When a chat
model is newer than the bundle, Codex can use its native model fallback with
`codex-auto-review` directly. For other reviewer overrides on unbundled models,
short chats, and old reviewer selections on a different connection, Zentrale
leaves reviewer selection to Codex.

Build the `runtime` target to ship the App Server, `codex-code-mode-host` and
the compressed guest executor together. On amd64 the worker and guest use the
same archive. The worker unpacks its binaries into a private, read-only tmpfs
at startup (roughly 335 MiB for the current amd64 release). All three use
[`backend/codexproxy/version`](https://github.com/lklehnert/zentrale/blob/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c/backend/codexproxy/version). For a native
backend, follow the [isolated worker setup](getting-started.md#build-and-run)
and set `ZENTRALE_CODEX_GUEST_ASSET` to the compressed guest executable.

The existing database retains chat IDs, transcripts, attachment bytes and
access rules. On the first new turn, Zentrale seeds a Codex thread with a
bounded window of the chat and stores the thread ID after a successful import.
Back up the `.codex` directory alongside the SQLite file to retain native
thread state. During startup Zentrale reattaches recoverable daemon jobs and
resumes interrupted chats in their saved Codex threads. A private continuation
receipt starts a new turn when there is no undelivered user message. Codex
checks existing progress before continuing, and the transcript shows only
the original conversation. Explicitly paused or stopped work stays paused.

The Go relay and bundled binary installation have been checked in a disposable
managed VM. CI runs the pinned App Server with synthetic Responses providers and exercises
chat continuation, questions, and side conversations. The runtime uses
Responses-compatible providers. MOAT needs a compatible endpoint. Short chats expose read-only file shares, uploaded
files and curated references. Short chats run shell commands in an isolated
MicroVM through the workspace MCP tool. Per-account inference limit enforcement
still needs support in the Codex path.

With the pinned Codex binary on `PATH`, run:

```sh
cd backend
ZENTRALE_CODEX_INTEGRATION=1 go test ./codexproxy ./agent -run '^TestCodex'
```

Only Go tests and the `native_test_ssh` browser fixture build can run
a local test worker when no socket is configured. The container CI job
also runs [worker isolation tests](../.github/scripts/test-codex-worker.sh)
using the actual isolated image. The tests use a loopback Responses fixture
and a synthetic provider key. They
exercise history import, restart, the human question round trip, the
separate executor transport and Codex's native reviewer model selection.
The disposable managed-VM smoke driver
[`backend/remote/codex_pilot.py`](../backend/remote/codex_pilot.py) can check
the same upstream App Server and executor binaries against a real VM.
