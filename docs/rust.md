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
Set `ZENTRALE_TEST_BROWSER=1` after `make e2e` to exercise the Git reader
and publish the reviewed branch from Chromium on the same local fixture.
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

## Offline import

Stop writes to the source before taking a copy. Bring the database, WAL,
journal, matching `.credentials.key` and `.codex` directory together. Run
the executable with the source copy and a new destination on a separate
test volume. Ensure the container user can write the destination directory.

```sh
target/release/zentrale -migrate-from /source/zentrale.sqlite -db /trial/zentrale.sqlite
target/release/zentrale -db /trial/zentrale.sqlite -frontend frontend/dist
```

The importer verifies the historical schema, table and row counts, encrypted
records, foreign keys and database integrity in a staging directory. It
copies sessions and publishes the database last. Existing destinations
are refused. Keep the entire old volume unchanged for rollback. Never open
the new destination with the old release. Earlier development SQLite
versions upgrade in place on first open, so use a separate copy for those too.

Project membership is converted to conversation grants on import. Disabled
or obsolete settings remain in an inactive import archive. Where old model
policies differ and shared directories exist, migration keeps their common
allowlist. Review those releases before using an imported configuration.

An imported transcript stays on its original conversation. Its owner can
continue an unarchived chat by choosing a released model and creating a
separate conversation. Only visible user and assistant text from the last
100 entries is copied. A protected route follows the copy. Files, tool
results, permissions, SSH identities and pending work stay on the original.
The model receives no history until the owner sends a message in the copy.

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
`eth0`. In that mode discovery, keys and token exchange must stay on the
issuer origin. DNS still uses the system resolver. No provider redirects are
followed on the server. An isolated issuer test exercises signed tokens,
PKCE, browser binding, expiry, logout and login after a database import.

## Models

The configured default is available until the first release policy is
saved. Administrators can add servers under **Globale Anbieter**. Each
server has a separate catalog, even when model IDs match. Refresh reads
the provider's models endpoint with the server credential. Manual model
entries remain available. Administrators can edit context limits and prices.
Setting `ZENTRALE_CHAT_URL`, `ZENTRALE_VPN_DNS` or `ZENTRALE_VPN_IP`
locks the configuration to the primary server. Additional catalogs stay on
disk. VPN requests require that primary endpoint.

A personal key takes precedence for regular calls, side questions and
reviews for that account and destination. Private sessions and catalog
refreshes use the server credential. After an address change, remove and
re-enter a personal key to authorize the new destination.

A release applies to every supported reasoning level. A personal
default may only use a released model. The reviewer preference follows the
conversation model at low effort unless overridden. The Humanizer uses this reviewer. Every account can change its personal
defaults in Settings.

Removing a model from the release list interrupts active requests. The queue
records a blocked instruction so its owner can choose a different released
model and resume without duplicating the user message. The browser test
checks this with two models and two accounts.

### Verified inference

The exact HTTPS endpoints below select a single-use SDK worker in the image.
No model text is sent via ordinary Chat Completions if verification fails.

| Provider | Chat Completions address |
| --- | --- |
| RedPill | `https://api.redpill.ai/v1/chat/completions` |
| NEAR AI | `https://cloud-api.near.ai/v1/chat/completions` |
| Privatemode | `https://api.privatemode.ai/v1/chat/completions` |

RedPill requires the pinned gateway, Phala and zero data retention. It
streams authenticated text into a transient preview. A failed receipt
withdraws the preview before retry. Only a successful final response can
produce messages, usage or Goose tool calls. NEAR AI and Privatemode
return complete responses. The SDK workers cannot use WireGuard or Tor. No ordinary HTTP adapter is available for Lebrel.

The image includes Node for these vendor SDKs. To run from source, install
the locked runtime dependencies with `npm ci --ignore-scripts --omit=dev`
in `deploy/inference`, set `ZENTRALE_INFERENCE_DIR` to its absolute path
and `ZENTRALE_NODE` to the absolute path of Node 26.

## Usage

Use `/usage` for conversation totals. Administrators can filter the usage
report by account and date in UTC. The server counts completed regular model
requests, including successful tool calls and each Humanizer passage. It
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
because these sessions have no persistent usage ledger.

## Goose

The [pinned Goose CLI](https://github.com/aaif-goose/goose/releases/tag/v1.64.0)
runs once per turn. Docker and Make use the same SHA-256 verified static
Linux build for x86-64 or ARM64. For a standalone binary set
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
inputs. An interrupted provider request can be billed again.

Goose calls a per-turn Chat Completions endpoint on loopback. Zentrale
builds the provider request from its own authenticated conversation and
streams the response to the browser. The agent receives verified model
calls and dispatches tools through MCP. For each call the server checks a
one-time identifier, exact arguments and current permissions. Only declared
tools are accepted. Goose acknowledges each result with a single-use receipt.
The bridge supplies the original result to the next provider request. This
keeps long results out of Goose's temporary files and excludes internal
status messages from the conversation. Budget accounting, the Humanizer reviewer and retries
stay with the same provider client. Side questions have no MCP extension.

Imported Codex state is retained solely for migration. It is never executed
or loaded as a Goose profile.

## Model tools

Regular and private chats use `deliver_file` for a single UTF-8 file or a
ZIP containing up to 64 UTF-8 files. The model supplies a filename and
either `content` or, for a ZIP, a `files` array of relative names and contents.
The limit is 1 MiB of encoded arguments per call. Zentrale builds the archive
in memory and rejects ambiguous paths, traversal and duplicate entries.
The tool cannot read host files. The activity records the download name and
byte count. Regular chats commit both the activity and the download before
the next model request. Private chats send both directly to the tab.
Side questions have no tools.

Administrators can select a released Chat Completions model for the Humanizer
in Settings. Only an explicit instruction in the owner's active input enables
`humanize_text` in a regular chat. The reviewer checks the active instruction and passage counts and sizes.
Only an explicit ALLOW sends the supplied passages to the rewrite model. Its requests inherit the conversation's network route.
Activities contain a passage count. No model is selected by default.
This integration does not deploy a GPU or invoke a hosted Modal function.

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
for private chats.

- **Kein VPN** uses the server's ordinary network and resolver.
- **VPN** requires a preconfigured WireGuard interface named `wg0` and
  an HTTPS model endpoint. Set `ZENTRALE_VPN_DNS` to the numeric address
  of the DNS server reachable through the tunnel. The local proxy binds
  all DNS and TCP sockets to `wg0` before connecting. It queries A and
  AAAA records over UDP port 53 and retries truncated replies over TCP
  through the same device. The container includes iproute2. The operator
  configures the tunnel and its routes. Catalog refresh uses this binding
  when configured.
  An optional `ZENTRALE_VPN_IP` pins only the model hostname and skips the
  DNS query for it. With only this legacy pin, other hostnames fail closed.
- **Tor** starts the packaged Tor client on demand with a private Unix
  socket in `/dev/shm`. Each command gets a fresh SOCKS identity.
  SOCKS5h passes destination hostnames to Tor for resolution. The operator
  can set `ZENTRALE_TOR_BINARY` for installations outside the container.
  The first connection may take longer while Tor builds its circuits.

Model requests, retries, side questions, reviewer and Humanizer follow
the selected connection. Neither protected mode falls back to direct.
Both disable Git and remote Goose. SSO uses the normal server route.

Both modes set `ALL_PROXY` and `all_proxy` to a local SOCKS5h Unix
socket. A child process such as curl inherits the route for any hostname.
Linux restricts these processes to Unix sockets across fork and exec.
Clients that ignore the proxy cannot open direct internet or DNS sockets.
The WireGuard proxy runs for the lifetime of the operation. The Tor
daemon establishes its own circuits. Key generation runs offline.
The interface check uses netlink only. If a restriction cannot be applied,
startup or the request fails. The application does not grant arbitrary
shell access. A new helper needs an explicit network policy before launch.

Neither Tor nor VPN hides the provider account or the submitted content
from the chosen model provider.

Select a released model
under Private Chats in Settings. `ZENTRALE_PRIVATE_MODEL` optionally seeds
the first selection. Removing the release closes existing sessions.
Disable swap for the service and its children. Each upload stays in memory
for the active request and its steering inputs, with a combined 25 MiB limit.
The model provider receives the text and files and applies its retention policy.

## SSH identities

Use `/ssh` to show a conversation's public key. The server generates
a separate hybrid ML-DSA-44/Ed25519 identity on first use and an optional
ECDSA P-521 key for older hosts on request. Only the owner can retrieve
the public keys. Regular chats keep their encrypted keys across restarts.
Branches get independent identities. Expiry and deletion remove the stored
keys. A private socket keeps its own keys in memory until it closes.
Owners can add and remove sources with `/add-repo` and `/remove-repo`.
Use `/repo` to list, search and read committed UTF-8 files. A regular
chat with sources gets one repository tool. The model sees source numbers
and names. Requested contents reach the model. Git is unavailable with
VPN or Tor. Set `ZENTRALE_GIT_HOSTS` to override the comma-separated
list of public HTTPS origins (github.com, gitlab.com, codeberg.org and
bitbucket.org). HTTPS redirects are disabled.

Before connecting over SSH, verify the host key independently and add
its OpenSSH known_hosts line in the corresponding personal or global
keyring. An operator can also supply a file via `ZENTRALE_KNOWN_HOSTS`.
The host and port must match. The conversation key authenticates Git
operations. Machines use separate encrypted keys from their owner's keyring.

A turn uses a temporary shallow bare clone per requested source. With
`/machine`, list, read and search send the committed tree to the selected
SSH machine or a stable pool member. An ordered list of Jump-Hosts can relay
the connection. Each hop uses its own key and pinned host identity.
This requires a trusted account
with Git and a POSIX shell. The temporary bare repository is removed on
shell exit. A hard machine crash can leave files in its temporary directory.
SSH keys stay local. The Git tool runs only fixed queries.

The model can propose a unified text diff. Zentrale verifies it against
a temporary Git index and keeps the resulting patch with the activity.
The owner can use `/diff` to review it. Publishing requires an SSH source
with write access, an unchanged base commit, and a commit message. Zentrale
recreates the reviewed tree and pushes to a new `zentrale/` branch with a
lease requiring that the branch does not exist.

## Web search

Regular chats can use `web_search`. The administrator selects a service in
**Websuche**. DuckDuckGo's HTML search is the default. Brave, Parallel
and Tinfoil require an API key. SearXNG requires the HTTPS search URL and
JSON enabled on the instance. Switching providers replaces the active key.

Goose sends one query and receives up to eight titles, links and snippets.
Zentrale uses Parallel's EU endpoint. The Tinfoil adapter verifies the web
search enclave and requires the provider's PII and prompt-injection checks.
Tinfoil sends filtered search terms to its search provider.
The curl-backed services use the chat's VPN or Tor route when selected.
The Tinfoil SDK adapter currently requires a direct route and returns an
error for VPN or Tor. Private chats currently leave web search off.

## Remote Goose

A regular conversation can run Goose on a trusted Linux SSH host. Use
`/machine` to choose the host or pool and enable **Goose auf dieser Maschine
ausführen**. The switch is initially selected for a new remote target.
Existing Git-only selections stay Git-only until explicitly changed. The
Zentrale server remains the default. VPN and Tor chats, private chats
and side questions keep Goose local.

The host runs a Fedora MicroVM for sandbox settings `auto` and `microvm`.
Use a trusted account with SSH, Git and the [KVM and QEMU prerequisites](sandbox-and-editor.md).
The remote administrator can see the current prompt, tool schemas, tool
arguments and final answer. Provider credentials and the conversation
database stay on the server.

Install the x86-64 worker from the same release. The service binary in the
image requires compatible glibc. For example, extract the worker from an
amd64 development container:

```sh
mkdir -p worker
container=$(docker compose ps -q zentrale)
docker cp "$container:/opt/zentrale/worker/." worker/
docker cp "$container:/usr/local/bin/zentrale" worker/zentrale
docker cp "$container:/usr/share/doc/goose/LICENSE" worker/goose.LICENSE
docker cp "$container:/usr/local/share/zentrale/install-worker" ./install-worker
```

A host administrator can install the bundle under `/opt/zentrale/worker/`.
On shared machines, copy the extracted bundle and `scripts/install-worker`
to the host and run the installer as the SSH account:

```sh
./install-worker worker --prepare gpu
```

Omit `--prepare` to build on first use. The installer uses a private
directory on the host's local disk and activates the new bundle atomically.
A centrally installed worker takes precedence.

Under **VM-Einstellungen**, use **GPU in der MicroVM verwenden** for NVIDIA
detection. Hosts prepared for VFIO can instead specify their PCI devices.
NVIDIA forwarding uses the host driver and is intended for trusted workloads.

The first use builds a compressed, read-only Fedora image. It includes
Goose, the Rust worker, curl, ripgrep, find, Git and Python. To prepare a
worker ahead of time, run this command as the SSH account on that host.
Use `gpu` for NVIDIA detection or a comma-separated PCI list for VFIO.

```sh
/usr/bin/python3 -BsE /opt/zentrale/worker/microvm/chat.py setup cpu
```

Run it on each desired pool member to warm the pool. The cache defaults
to `/var/tmp/zentrale-worker-<uid>/runtime` on each machine. The Fedora
base, build recipe and worker binaries identify the cached image.
After 14 days the next startup rebuilds it with current Fedora packages
before starting a new guest. The live image test checks the 100 MiB
target separately from worker startup.

Each SSH worker lease gets a fresh guest and a private writable layer in RAM.
Regular chats reuse their working directory on that machine. It is the only
chat data the worker retains between VM launches. **Arbeitsverzeichnisse**
lists the tracked locations and can measure the allocated disk space and
clear an individual directory while its chat is idle. After chat deletion or
expiry the server retries remote cleanup until the machine confirms removal.
A concurrent lease for the same conversation on that host is rejected.
Once the lease ends, the runner stops the guest and removes its mailbox.
Goose and MCP use loopback. A regular remote chat on the direct route may
run shell commands as its guest user and use the VM's network. Remote
VPN and Tor still need an isolated network gateway.
The worker uses a bounded protocol over standard streams, with no SSH
port forwarding or remote model credentials. Sandbox setting `none`
runs the existing Landlock-confined worker on the host.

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
The service sends attachments with the active input and includes referenced
files, tool activities and changes in the authenticated offline export.

The service checks for expired local conversations on startup and hourly.
The default is 45 days since the most recent user input, with half the
retention period as a grace period after unpinning. Pending work, pinned
chats and imported conversations are excluded. Explicit
deletion of busy local conversations requires confirmation.

A newly configured endpoint cannot automatically receive
imported conversations. VPN-required requests fail closed without a
confirmed tunnel. OIDC installations cannot fall back to password setup.

The GPUI controls cover more operations than the service currently handles.
Private VMs, provider device login, Lebrel, hosted GPU jobs, chat network
gateways, external services and provider billing still need
end-to-end integration. Do not deploy this branch as a production upgrade.

The [reference tree](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c)
contains the original tests and build instructions. A separate local
checkout can be created with the following command.

```sh
git worktree add --detach ../zentrale-reference a6c75e731753cf23e9c98d5a0cbdf617ddfa966c
```
