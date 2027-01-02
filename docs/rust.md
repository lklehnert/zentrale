# Native application

The active build uses `crates/server`, `crates/engine`, `crates/web`,
`crates/transcript` and `crates/worker`. The app serves GPUI at both
`/` and `/app/`. A former `/classic/` bookmark redirects to GPUI.
The deployment runs one Rust server as UID 10001. SQLite, its WAL, the
installation key and imported Codex state live together on the data volume.

The Rust client uses GPUI Kit for navigation, tabs, buttons, switches,
message bubbles and icons. Both chat types use the same workspace.
The browser handles text composition, file selection and forms through
Rust bindings. The application bundles the selected Lucide icons locally.
The [GPUI Kit](../crates/web/LICENSE-GPUI-KIT.txt) and
[Lucide](../crates/web/LICENSE-LUCIDE.txt) licenses ship with the web client.

## Development

Use Rust 1.100.1, the wasm32-unknown-unknown target, wasm-bindgen-cli 0.2.130,
a C toolchain for SQLite, Node 22.13 or later, Make, curl, gzip, OpenSSL and
Python 3. The `/ssh` command and integration tests need ssh-keygen with
ML-DSA support. Use `sh crates/server/build-keygen.sh /tmp/zentrale-keygen`
and `export ZENTRALE_SSH_KEYGEN=/tmp/zentrale-keygen` if the system version
does not support it. Set `ZENTRALE_SSH=/tmp/zentrale-keygen.client` to use
the matching client. The container includes both programs and Git. For
the disposable loopback test, pass a second destination directory to the
build script and set `ZENTRALE_TEST_SSHD` to the resulting sshd path when
running `python3 -B scripts/test_repository.py` as an ordinary user.
The fixture exercises Git clone and push through the chat worker.
Set `ZENTRALE_TEST_BROWSER=1` after `make e2e` to exercise the chat controls
and VM terminal on the same fixture.
The web build also downloads the pinned PDF viewer and verifies its
checksum. The image includes the browser Office assets.

```sh
rustup target add wasm32-unknown-unknown
rustup component add clippy rustfmt
(cd frontend && npm ci && npx playwright install chromium)
make check
make test
make e2e
make run
```

The browser smoke test starts a disposable process and a loopback model
fixture. It imports the unversioned schema, exercises the real GPUI canvas,
checks the first text fragment and the final reply after a 502, sends
steering and queued messages, replays a receipt, restarts the server and
checks isolation with a second account. It checks read-only side questions,
retry after a second synthetic 502, private login refusal, branch rollback,
attachment copies, memory revision conflicts, deletion and expiry. A scripted
tool exchange verifies a Humanizer rewrite, download during a stalled
follow-up, access after cancellation and restart, undeclared tool rejection
and an 11 MiB upload. No paid model or external test credentials are necessary.

## Sign in with ChatGPT

Open **My providers** or, as an administrator, **Global providers** and
select **Connect ChatGPT**. On the computer where you use your browser, run:

```sh
python3 scripts/connect-chatgpt.py
```

For an instance with an internal certificate authority, pass its PEM file
with `--ca-file /path/to/ca.pem`.

Enter the instance URL and the one-time code from Zentrale. Approve access
to your ChatGPT plan in the browser. The script runs the local callback and
transfers the session over HTTPS. The code expires after ten minutes and
determines which Zentrale account or global scope receives the connection.
Zentrale stores the session encrypted and renews it for Goose. Personal
models appear in the model picker. Release models from a global connection
in the model access settings.

## Offline import

Stop writes to the source before taking a copy. Bring the database, WAL,
journal, matching `.credentials.key` and `.codex` directory together. Run
the executable with the source copy and a new destination on a separate
test volume. Ensure the container user can write the destination directory.

```sh
target/release/zentrale -compact-import -migrate-from /source/zentrale.sqlite -db /trial/zentrale.sqlite
target/release/zentrale -db /trial/zentrale.sqlite -frontend frontend/dist
```

The importer verifies the historical schema, projected rows, encrypted
records, foreign keys and database integrity. It publishes the verified
database last. Compact import keeps conversations, visible tool results,
attachments, usage and accounts. Replay events, raw tool envelopes and the
Codex session archive stay on the old volume. Shell commands that the
transcript can display are saved as plain text. Omit `-compact-import` for a
full historical copy. Keep the old image and its volume for rollback. The
destination must be empty and separate from the source.

Project membership is converted to conversation grants on import. Disabled
or obsolete settings remain in an inactive import archive. Where old model
policies differ and shared directories exist, migration keeps their common
allowlist. Review those releases before using an imported configuration.
Released global connections at the official OpenAI, OpenRouter, RedPill,
NEAR AI, Privatemode, Venice, Tinfoil and Chutes API endpoints become
available on first start.
The server moves their credentials into encrypted records. OAuth sessions
and hosted function credentials are kept for reference. Configure a new
connection for those services where needed.

Git forge credentials are activated on first start under their original
owner. Existing OAuth access and refresh tokens stay encrypted. Test with
isolated credentials while the old service still runs. Refreshing a
production OAuth session in the trial can invalidate its old token.

When the owner next sends a message in an unarchived imported chat, Zentrale
creates its continuation and queues the message in the same transaction. It
uses the original model if it is still released, then the regular model
defaults. The original link opens the continuation for its owner. Historical
readers keep their access to the original transcript. Visible messages,
tool activity and files carry over. Earlier unfinished inputs stay paused
until the owner resumes them. The continuation uses its own signing
identity and the original network route.

To carry over an old working directory, take a snapshot of the files you
want this conversation to access. Choose the destination machine in the new
conversation, open its VM terminal once, then close it. Run the following on
that machine as the worker's SSH account. Use the ID of the new conversation
from its URL and the path to the snapshot on the destination machine.

```sh
/usr/bin/python3 -BsE /opt/zentrale/worker/microvm/chat.py import-workspace CHAT_ID /path/to/snapshot
```

For a per-user worker installation, use
`/var/tmp/zentrale-worker-$(id -u)/install/microvm/chat.py`. For a local
worker, run the command in the container with `ZENTRALE_LOCAL_VM_ROOT` set
to the configured `ZENTRALE_VM_DATA`. The command copies into an idle, empty
workspace. The source stays available for any other conversations that
used the old shared directory.

## Single sign-on

For an SSO installation, set `ZENTRALE_OIDC_ISSUER`,
`ZENTRALE_OIDC_CLIENT_ID`, `ZENTRALE_OIDC_CLIENT_SECRET` and
`ZENTRALE_OIDC_REDIRECT_URL`. Register the exact public origin plus
`/auth/oidc/callback`. The issuer must use HTTPS except in local loopback
tests. Never set `LOGIN_ARGON2ID` in this mode. Restrict access at the
identity provider before the first login. The first verified identity on
an empty installation becomes administrator. Subsequent identities become
ordinary users. Existing accounts match the issuer and subject, even if a
display name or preferred username changes.

The SSO client uses the ordinary system route independently of chat VPN
selection. Set `ZENTRALE_OIDC_DIRECT=true` to bind its HTTPS connections to
`eth0`. To route the backchannel through Coolify's reverse proxy, set
`ZENTRALE_OIDC_ADDRESS` to the proxy's IP on the Zentrale container network.
Use the registered external issuer and callback URLs. For a private CA,
mount the certificate read-only and set `ZENTRALE_OIDC_CA_FILE` to its
container path. Discovery, keys and token exchange use the original issuer
name and its TLS verification. The browser uses its usual Authentik URL.
An isolated HTTPS issuer test exercises signed tokens,
PKCE, browser binding, expiry, logout and login after a database import.

## Models

The configured default is available until the first release policy is
saved. Administrators can add servers under **Globale Anbieter**. Each
server has a separate catalog, even when model IDs match. Refresh reads
the provider's models endpoint with the server credential. Manual model
entries remain available. Administrators can edit context limits and prices.
Setting `ZENTRALE_CHAT_URL` locks model configuration to the primary server.
Additional catalogs stay on disk. A configured `ZENTRALE_VPN_DNS` allows
VPN requests to each enabled endpoint. The older single-address VPN setting
applies to the primary server.

**My providers** can connect an official provider using the account's own
API key. The connection and its catalog are visible to that account, and
its models can be selected in the same dialogs as released global models.
Administrators manage the shared release list. Personal catalogs refresh
with their own connection key. Inference and usage use the selected
connection. An account can also override the key for an existing global
connection. The override applies to regular calls, side questions and
reviews, and is bound to the exact address. Private chats on a global
connection use its server key.

A release applies to every supported reasoning level. Personal defaults
can use released global models and models from the account's own connections.
The reviewer preference follows the
conversation model at low effort unless overridden. The Humanizer uses this reviewer. Every account can change its personal
defaults in Settings.

Removing a model from the release list interrupts active requests. The queue
records a blocked instruction so its owner can choose a different released
model and resume without duplicating the user message. The browser test
checks this with two models and two accounts.

### Additional inference providers

In **Global providers** or **My providers**, choose a supported provider
and enter its API key. Zentrale loads the model catalog when you connect.
For a global connection, release the models you want users to select.
Use **Custom endpoint** in the global settings to enter a Chat Completions
address and model IDs manually.

OpenRouter and Tinfoil also offer **Sign in with browser**. The provider
issues an inference key after consent. Zentrale keeps it in its encrypted
credential store and opens the model catalog after the browser returns.
Both flows use the configured public origin and the
`/auth/provider/callback` route. Tinfoil may replace an earlier authorization
for the same account and origin when reconnecting.

| Provider | Chat Completions address | Transport |
| --- | --- | --- |
| [Venice](https://docs.venice.ai/guides/features/e2ee-migration) | `https://api.venice.ai/api/v1/chat/completions` | HTTPS for regular models. Zentrale verifies gateway and GPU evidence, seals the entire request and requires a model-signed receipt for `e2ee-` models advertising `near-v4`. |
| [Tinfoil](https://docs.tinfoil.sh/sdk/javascript-sdk) | `https://inference.tinfoil.sh/v1/chat/completions` | The SDK attests the router and pins TLS 1.3 with hybrid post-quantum key exchange. The attested router verifies the model connection. |
| [Chutes](https://chutes.ai/docs/core-concepts/security-architecture/) | `https://llm.chutes.ai/v1/chat/completions` | HTTPS with **No TEE proof** in Zentrale. The catalog's TEE flag describes the model's hosting and does not verify its transport. |

Standard Venice requests disable Venice's own system prompt and web search.
Venice models that advertise only legacy E2EE v1 are omitted from discovery.
Sealed Venice replies are displayed after verification. Tinfoil streams
assistant text over its attested connection.

When private chats are enabled, the configured private model is the default.
The start dialog also offers other released models. The selection is sent in
the private WebSocket and stays in memory with the conversation. Disabling
private chats or withdrawing the selected model's release closes the session.

### Verified inference

The exact HTTPS endpoints below select a single-use SDK worker in the image.
No model text is sent via ordinary Chat Completions if verification fails.

| Provider | Chat Completions address |
| --- | --- |
| RedPill | `https://api.redpill.ai/v1/chat/completions` |
| NEAR AI | `https://cloud-api.near.ai/v1/chat/completions` |
| Privatemode | `https://api.privatemode.ai/v1/chat/completions` |

RedPill uses field encryption to its pinned, attested gateway. The gateway
decrypts the contents inside its TEE and forwards them over an attested
connection to Phala inference. Zentrale requires zero data retention and
checks the signed receipt for verified upstream serving. It streams
authenticated answer and thinking text into a transient preview. A failed receipt
withdraws the preview. Only a successful final response can
produce messages, usage or Goose tool calls. NEAR AI requires a verified GPU
model and a model-signed response. It prefers X-Wing with ML-DSA-65 and uses
X25519 with Ed25519 when the selected model has no matching post-quantum
attestation. Both paths use sealed E2EE v4. NEAR AI streams decrypted text and
verifies the model signature at EOF. Thinking text is held only for live
display and is cleared when an answer starts, the model moves on to tools,
or the attempt ends. Privatemode returns complete responses. When a protected route is selected, SDK workers
can open only Unix sockets. Their TLS connections use that route and retain
the SDK's certificate and attestation checks.

The image includes Node for these vendor SDKs. To run from source, install
the locked runtime dependencies with `npm ci --ignore-scripts --omit=dev`
in `deploy/inference`, set `ZENTRALE_INFERENCE_DIR` to its absolute path
and `ZENTRALE_NODE` to the absolute path of Node 26.

## Usage

Use `/usage` for conversation totals or **My usage** in personal settings
for totals across your chats. Administrators can filter the global usage
report by account and date in UTC. The server counts completed regular model
requests, including successful tool calls and Humanizer requests. It
keeps counters, elapsed time including retries, reasoning level and attribution.
It records no request or reply text in the ledger.
Deleting a conversation removes its link to these totals. Private and side
sessions leave no usage entries. Missing counts and prices are marked as
unknown. Imported prices remain visible. Providers may bill interrupted
requests, so these totals cannot replace a provider invoice. Regular chats reserve monthly headroom across concurrent requests. The server
estimates input tokens from request bytes, caps output, then settles known
usage after each successful call. The price comes from the
selected provider and model at the start of the call. To override primary
provider rates, set `ZENTRALE_MODEL_RATES` to a JSON object
such as `{"model-id":{"input":1.0,"output":2.0,"cached":0.5}}` in USD per
million tokens. The cached price defaults to the input price. A cost limit
requires known rates. Missing monthly usage blocks further limited requests.
Private and side sessions remain unavailable to accounts with monthly limits
because these sessions have no persistent usage ledger. Smaug batch endpoints
require an account without monthly limits because their replies lack usage counters.

## Goose

The [pinned Goose CLI](https://github.com/aaif-goose/goose/releases/tag/v1.64.0)
runs once per turn that needs a VM. Docker and Make use the same SHA-256
verified static Linux build for x86-64 or ARM64. For a standalone binary set
`ZENTRALE_GOOSE_BINARY` to the absolute path of that executable.
Run `zentrale -check-goose` to exercise startup, all eight tool rounds,
a large result and final completion. This uses synthetic data and requires
neither an inference provider nor a database.

Use Linux with Landlock ABI 4 or later, seccomp user notifications with
atomic descriptor delivery and a writable tmpfs at `/dev/shm`. Goose can
execute the pinned binary and write only to its temporary profile.
Landlock limits outbound TCP to the port used by the local bridge. The
worker hands Goose TCP sockets already bound to loopback. Goose has
no provider credentials, shell extension, persistent profile or default
tool bundle. The CLI writes temporary files even in no-session mode.
Zentrale removes the profile on completion, cancellation, socket close,
SIGTERM and SIGINT. Use a private shared-memory mount for the container.
A hard kill of a standalone server can leave its profiles in that mount
until it is discarded. On restart, the server resumes active regular
inputs. Its encrypted tool receipts restore completed results for the same
model and route. If a tool was dispatched and its result is unknown, the
agent is told to inspect the workspace. Zentrale suppresses that request
if the model repeats it before a new user instruction. An interrupted
provider request can be billed again.

Goose runs on the Zentrale server for regular and private turns and calls
a per-turn Chat Completions endpoint on loopback. Zentrale
builds the provider request from its own authenticated conversation and
streams the response to the browser. The agent receives verified model
calls and dispatches tools through MCP. For each call the server checks a
one-time identifier, exact arguments and current permissions. Only declared
tools are accepted. Goose acknowledges each result with a single-use receipt.
The bridge supplies the original result to the next provider request. This
keeps long results out of Goose's temporary files and excludes internal
status messages from the conversation. Goose starts with a synthetic
instruction. The actual dialogue enters the provider adapter from Zentrale.
If a VM disconnects during
inference, Zentrale continues with the tool results it already has. A tool
that needs the VM can open a fresh lease. When the connection drops during
a command, the model receives an unknown outcome and can inspect the
workspace. Budget accounting, the Humanizer reviewer and retries use the
same provider client. Side questions have no MCP extension.

Regular chats, private chats and side questions retry a failed model step
at most twice, after 4 and 8 seconds. These pauses are separate from request
runtime. The chat shows the reason, attempt number and remaining wait.
Temporary failures include interrupted streams, unavailable verification
services, HTTP 408, 425, 429 and server errors. Other HTTP client errors
such as 413 stop immediately. The retry schedule for message delivery is
independent.

After a failure, **Erneut versuchen** resumes the blocked instruction in
a writable regular chat. It reuses the saved input, attachments and receipts
of completed tools. The displayed duration starts at the manual retry.
For private chats and side questions, the failed request and any attached
files stay in memory on the current socket until retry, replacement,
cancellation or disconnect. A retry in these chats runs the question again.

A shell command has 120 seconds in the guest. The host allows another
30 seconds for termination and delivery of the result. A confirmed timeout
includes partial output. If the result is unknown, the next VM tool can
reconnect and inspect the workspace. The same unconfirmed command stays
blocked until a new user instruction.

Imported Codex state is retained solely for migration. It is never executed
or loaded as a Goose profile.

## Model tools

All user attachments in regular and private chats require a MicroVM, including
text files, images and PDFs of any size within the upload limits. This applies to
every provider, including the ChatGPT plan. Uploading a file leaves the VM
stopped. If the chat has no available VM target, Zentrale pauses the request
before contacting the provider. Choose a machine or pool and retry the input.

The model receives the filename, detected MIME type, size in bytes and a path
such as `$ZENTRALE_INPUTS/1/report.pdf`. Each file has a numbered directory.
When a tool first needs the VM, the worker stages the current inputs in
temporary storage for this turn. The model can use `run_shell` to inspect
the files, for example with `pdftotext -layout` for selected PDF pages.
Tool output becomes part of the model context. The original uploads stay
out of the model request, including on retries and follow-up questions.
For later turns, save working copies in the persistent workspace or attach
the files again. VM transfers have a five-minute limit and each chunk must
finish within 45 seconds.

Regular and private chats use `deliver_file` to send a download. Supply
a filename and a relative `path` to a regular file in the VM workspace.
The worker accepts up to 25 MiB and rejects symlinks. Use the same release
of the worker on each machine. For inline output, supply `content` or a ZIP
with a `files` array of at most 64 relative names and UTF-8 contents. Inline
arguments are limited to 1 MiB. The activity records the name and size.
Regular chats commit both the activity and download before the next model
request. Private chats send both directly to the tab.
Side questions have no tools.

Administrators can connect a [Smaug HTTP service](../deploy/humanizer/README.md)
under **Model providers → Smaug endpoint** or select a released Chat Completions
model as the fallback. An explicit instruction in the owner's active input
enables `humanize_text` in a regular chat. The reviewer sees the instruction
and passage counts and sizes. An ALLOW sends the supplied passages to the
selected endpoint through the conversation's network route. The activity
records a passage count.

For DomainShare servers signed by an internal CA, mount its public PEM
certificate read-only and set `ZENTRALE_DOMAINSHARE_CA_FILE` to the absolute
path inside the container. This CA is used for DomainShare connections.

## Temporary conversations and network routes

A side question uses a bounded snapshot of the visible dialogue and runs
without tools. The socket owns its history. Closing it cancels inference.
A private chat starts with no history, skips memories and never writes a
receipt. It supports text, live output, steering, cancellation and thinking
levels. It closes after 30 minutes without activity.

Select **Kein VPN**, **VPN** or **Tor** beside the model or use `/vpn`.
Owners can change the route while the conversation is idle. Regular
conversations remember the route across restarts and branches. A private
chat uses Tor if selected before opening it, otherwise WireGuard. The
private socket keeps this route until close. Direct mode is unavailable
for private chats. If WireGuard goes down, the temporary session closes
and reports the unavailable tunnel.

- **Kein VPN** uses the execution machine's ordinary network and resolver.
- **VPN** uses the Zentrale server's WireGuard device `wg0`.
  Under **Administration → VPN**, import, activate or replace the profile.
  Compose starts a network helper limited to `CAP_NET_ADMIN`. The app runs
  as UID 10001 with no process capabilities. The previous installation's
  encrypted profile is restored when the helper connects. The relay binds
  DNS, TCP and UDP to WireGuard for local and remote VMs.
- **Tor** uses the packaged Tor client and a separate circuit identity per
  VM. The guest hands TLS and TCP destinations to Tor by name. Tor resolves
  those names at exit. Protocols Tor cannot carry, such as QUIC, fail closed.

A protected guest has one network adapter. It can reach only its relay, via
an authenticated SSH forward on remote machines. The guest's default routes
and resolver use that relay, including commands such as `curl` and Git.
Model requests, SDK attestations, the reviewer, the Humanizer and web search
use the same selected route. SSO uses the ordinary server route.

Neither Tor nor VPN hides the provider account or the submitted content
from the chosen model provider.

Select a released model
under Private Chats in Settings. `ZENTRALE_PRIVATE_MODEL` optionally seeds
the first selection. Removing the release closes existing sessions.
Disable swap for the service and its children. Each upload stays in memory
for the active request and its steering inputs, with a combined 25 MiB limit.
The model provider applies its retention policy to any content sent to it.

## SSH identities

Use `/ssh` to show a conversation's public key. The server generates
a separate hybrid ML-DSA-44/Ed25519 identity on first use and an optional
ECDSA P-521 key for older hosts on request. Only the owner can retrieve
the public keys. Regular chats keep their encrypted keys across restarts.
Branches get independent identities. Expiry and deletion remove the stored
keys. A private socket keeps its own keys in memory until it closes.

Owners of regular chats connect repositories with `/attach-repo`. Selecting a
repository from a configured personal or global Git provider registers a
repo-scoped deployment key. Read access is the default. Enable push or request
the compatible signing key explicitly. GitHub gets a separate compatible deploy
key per attached repository. Git selects it for the ordinary GitHub SSH URL.
`/detach-repo` lists attached repositories and revokes the selected deployment
key on confirmation. The agent runs Git in its VM and manages its own clones
and remotes. If you enter an address manually, configure its SSH permissions at
the Git provider.

Add verified OpenSSH host keys in the corresponding personal or global
keyring, or supply a file via `ZENTRALE_KNOWN_HOSTS`. The chat's deployment
keys are available to Git via an ephemeral signing socket inside the guest.
The forge API token stays on Zentrale. Machine and jump-host keys are separate.

## Web search

Regular chats can use `web_search`. The administrator selects a service in
**Websuche**. DuckDuckGo's HTML search is the default. Brave, Parallel
and Tinfoil require an API key. SearXNG requires the HTTPS search URL and
JSON enabled on the instance. Switching providers replaces the active key.

`web_search` accepts `query` or up to five `queries`, with up to five hits per
query. The optional `fetch` count preloads up to 15 top hits in parallel and
returns their URLs, titles and short excerpts. `web_fetch` accepts `url` or up
to 15 `urls` and reuses pages prefetched during the current turn. Batch fetches
share a text budget, and each URL or query has its own result.
Zentrale uses Parallel's EU endpoint. The Tinfoil adapter verifies the web
search enclave and requires the provider's PII and prompt-injection checks.
Tinfoil sends filtered search terms to its search provider.
Web search uses the chat's network route. The Tinfoil adapter verifies
attestation over the selected route. Private chats can enable search with `/web`.

For DomainShare, `share_search` accepts up to five queries for one share and
returns a separate `nextCursor` for each query. `share_read` can return
excerpts for up to 15 paths in one call. Each file keeps its own result and
continuation offset.

## Remote workers

Text replies, web search and Humanizer requests do not start a microVM.
With an updated MicroVM worker, `run_shell` accepts up to five independent
`commands` to execute in parallel in the same workspace. The response has
one result per command in input order. Commands with dependencies belong in
a single sequenced `command`.
Shell commands, file delivery and a VM terminal start one on demand. Use `/machine` to choose a machine or pool when a workspace is
needed. The server offers local placement when `ZENTRALE_VM_DATA` points
to a writable VM cache and the server has the KVM and QEMU prerequisites.
A private workspace is allocated in RAM on its first VM operation and
released when the session closes. If the machine connection that holds
the workspace ends, the chat can continue. The first subsequent VM tool
reports the lost workspace. A later tool can start a fresh workspace.

The host runs a Fedora MicroVM for sandbox settings `auto` and `microvm`.
Use a trusted account with SSH and the [KVM and QEMU prerequisites](vm-hosts.md).
The remote administrator can see the guest's commands, workspace and
staged files. Goose, provider connections and the conversation database
stay on the server.

Docker selects a native Zentrale container for x86-64 or ARM64 from the
same GHCR tag. Each variant contains both CPU guests, kernels, runtimes
and Rust workers in `/opt/zentrale/worker/images`. The process launching
the VM selects the guest matching its own host. For SSH this is the remote
machine, which can have a different architecture from the Zentrale server.
An x86-64 worker uses the x86-64 guest and an ARM64 worker uses the ARM64
guest. Both use KVM.

To build locally, Docker BuildKit must be able to run both Linux
architectures for the Fedora build stages. The GitHub workflows build
each server on a native runner and register QEMU for the other guest.
Extract the worker directory from the running container.

```sh
mkdir -p worker
container=$(docker compose ps -q zentrale)
docker cp "$container:/opt/zentrale/worker/." worker/
docker cp "$container:/usr/local/share/zentrale/install-worker" ./install-worker
```

Copy the directory and installer to the remote host. On shared machines,
run the installer as the SSH account. It selects the host architecture and
atomically activates the bundle in a private directory on local disk.

```sh
./install-worker worker --prepare cpu
```

The optional `--prepare` checks the host and image before activation.
A centrally installed worker in `/opt/zentrale/worker` takes precedence.
For a central installation, copy the full directory including both guest
architectures. The binary requires compatible glibc.

Under **VM-Einstellungen**, use **GPU in der MicroVM verwenden** for NVIDIA
detection. Hosts prepared for VFIO can instead specify their PCI devices.
GPU support requires x86-64. NVIDIA forwarding uses the host driver and
may fetch additional driver support files. Use it for trusted workloads.

The default CPU guest starts offline from the bundled Fedora SquashFS
compressed with Zstandard level 15. The container build enforces a 100 MiB
limit per root filesystem. Update the container and reinstall remote
workers to refresh the base. Missing or mismatched chat images fail setup.

The shell and terminal have the following tools available on first boot.

| Task | Commands |
| --- | --- |
| Identify and search files | `file`, `fd`, `find`, `tree`, `rg` |
| Inspect PDFs and extract text, pages or images | `pdfinfo`, `pdftotext -layout`, `pdftoppm`, `pdfimages`, `qpdf` |
| Work with structured data | `jq`, `sqlite3`, `xmllint`, Python with `csv` |
| Read or create archives | `zip`, `unzip`, `tar`, `gzip`, `xz`, `bzip2`, `zstd` |
| Develop and inspect processes | `git`, `diff`, `patch`, `curl`, `which`, `ps` |

Python, `uv` and `uvx` are available without an activated environment or a
preinstalled set of Python packages. For a one-off task, run a script with
its dependencies in a temporary environment.

```sh
uv run --no-project --with openpyxl python report.py
```

For repeated use, create a project environment once and run its interpreter
directly. This also works across separate `run_shell` calls.

```sh
uv venv .venv
uv pip install --python .venv/bin/python openpyxl
.venv/bin/python report.py
```

In a regular chat, a project environment stays in the workspace on that
machine. Use `/tmp` for environments that should expire with the VM. The
uv cache and packages installed with `dnf install PACKAGE` live in the
guest's RAM overlay for the current lease. Package downloads use the
guest's network route. The previous administrator package list is ignored.

To check the default image on a centrally installed worker, run the following
as the SSH account. Use `gpu` for NVIDIA detection or a comma-separated PCI
list for VFIO.

```sh
/usr/bin/python3 -BsE /opt/zentrale/worker/microvm/chat.py setup cpu
```

Each SSH worker lease gets a fresh guest and a private writable layer in RAM.
Regular chats reuse their working directory on that machine. It is the only
chat data the worker retains between VM launches. **Arbeitsverzeichnisse**
groups directories by machine and measures their allocated disk space on
demand. Select a directory to clear it while its chat is idle. Chat deletion
or expiry starts background cleanup of workspaces and repository keys. On
failure Zentrale retries at increasing intervals, capped at five minutes.
The cleanup record survives restarts until removal is confirmed.
A concurrent lease for the same conversation on that host is rejected.
Once the lease ends, the runner stops the guest and removes its mailbox.
Shell commands run as the guest user. The worker receives only commands and
workspace file requests over SSH standard streams. Protected guests use a
separate Unix-socket forward for their network relay. Provider credentials
stay with the server. **VM-Terminal** uses the same work directory and
takes its own guest lease.

**Verbindung testen** boots the guest and checks its tools. For NVIDIA
it also runs a CUDA kernel and checks the result. The pool test checks
each member's prerequisites without building the guest image on each
machine.

## Coverage

Local password accounts, live session checks, imported conversation history,
ordinary chats, live replies, steering, queued delivery, retry, pinning,
renaming and account memories run in Rust. New local conversations can
branch at a user message. Editing a message creates an independent branch
and submits the change atomically. Uploaded files belong to the conversation.
The VM receives the active input’s attachments on demand. The authenticated
offline export includes referenced files, tool activities and changes.

The service expires local conversations before resuming work on startup,
and checks again hourly.
The default is 45 days since the most recent user input, with half the
retention period as a grace period after unpinning. Pinned chats and
imported conversations are excluded. Expiry also clears queued work.
Explicit deletion of busy local conversations requires confirmation.

A newly configured endpoint cannot automatically receive
imported conversations. VPN-required requests fail closed without a
confirmed tunnel. OIDC installations cannot fall back to password setup.

Keep production on its released branch while testing this rewrite.

The [reference tree](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c)
contains the original tests and build instructions. A separate local
checkout can be created with the following command.

```sh
git worktree add --detach ../zentrale-reference a6c75e731753cf23e9c98d5a0cbdf617ddfa966c
```
