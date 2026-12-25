# Rust and GPUI migration

The target is Rust on both sides. The native application will run the backend.
GPUI compiled to WebAssembly will provide the browser client. Go and React
remain in the build during the transition so existing workflows stay usable.
As each operation moves, keep its behavior tests and remove its old
implementation once both clients use the same Rust code.

Regular chats use the same Rust memory editor and rules in both clients.
An empty profile adds no instructions. Only confirmed entries are recalled.
The tool is bound to the latest delivered user input. An edit checks that
receipt, chat ownership and the account revision in one transaction.
Steering and opting out invalidate outstanding writes. Private sessions
never receive the account profile or memory tool.

The isolated Codex worker and the direct dialer are Rust programs in
`crates/worker`. The image builds both for musl and runs each in its own
filesystem. Only the worker has a loopback-only network namespace. The
worker accepts one restricted launch description and streams JSON-RPC
over the same socket. Private launches require tmpfs and disabled swap.
The native test harness builds a separate fixture with a connected socket.
The image never enables this feature. The worker disables its bundled skill catalog
for both new turns and history sessions. Sandbox instructions remain in effect.

The server opens GPUI at the root URL and at /app/ in a browser with WebGPU or WebGL2. **Alle Funktionen** opens /classic/ on the same origin. The GPUI app supports initial account setup, password
login, OIDC entry and logout. Both views use the same session, access checks, GraphQL
mutations, event subscriptions, workspace and database. Upgrading from an
older release requires a [one-time offline import](getting-started.md#migrate-an-existing-sqlite-installation).

## What has moved

- Local password setup and login use RustCrypto Argon2id. Existing version 19
  hashes keep their own bounded parameters. The setup form and server share
  the byte limits for new passwords. The server still checks imported records
  against their original passwords. OIDC and live session revocation remain
  separate from password verification.
- The native engine issues and verifies the installation’s session cookies.
  It accepts only Zentrale’s fixed HS256 header and claims. Every login,
  browser callback and authenticated request still requires a live SQLite
  receipt for the active account. The same SQLite view verifies browser
  callbacks and signed sessions. Changing a password or identity or disabling
  an account revokes its sessions in the same write. Unbound session hashes
  survive migration only in the inactive import archive.
  The host supplies randomness and loads the
  encrypted installation key. External OIDC tokens are handled separately.

- Under **Verbindungen**, each user can manage Git accounts and connect
  Hugging Face with a token or an OAuth app. Both clients use the same Rust
  form. Switching methods discards unfinished credentials. Dataset uploads
  require a separate opt-in and a fresh sign-in.
  Git and model accounts share the same device, OAuth and code prompt.
  Each open sign-in watches one query on the existing socket. Reconnects
  resume the watch without starting another login. Closing a pending
  attempt cancels it, even if its ID arrives after the dialog closed.

- In both chat types, `/add-repo` accepts an address or searches a linked
  GitHub, GitLab, Gitea or Forgejo account. The same searchable Rust list
  serves models and repositories. Chats can select repositories the user
  can read. A managed deploy key requires a separate permission check
  against the current repository. The native engine plans the paged
  requests and reads provider IDs as exact integers. OAuth tokens remain
  in the HTTP host. Only the address and access mode go to the agent. To grant SSH
  access, register the key from `/ssh` with the host. Push is off by default.
  In a private chat, changes go through the live socket and disappear with
  the session. Keys registered at a Git host must be removed there.

- `crates/engine` uses the same receipt snapshot for queue delivery, worker
  recovery and startup after a service restart. It decides when to continue
  interrupted work and how long to wait between attempts.
  Rust also validates input and question payloads and controls the
  receipt transitions for delivery, steering, rejection, cancellation, pause,
  blocking, resumption and completion. GPUI shares these rules.
  A single Rust write transaction checks the caller’s current grant, the
  receipt and transcript identities, queue capacity and attachment metadata.
  It stores the receipt and clears the stop flag together. Only a fresh
  commit wakes the worker. A retry returns the saved receipt without
  starting work again. The Go host manages cancellation and worker timers.
- Rust builds tool activities and file deliveries from the same events during
  streaming and history restoration. It limits new provider threads and side
  conversations to a bounded dialogue. SQLite reads the boundary and dialogue
  in one snapshot, including only file names and IDs from attachment metadata.
- `crates/engine/src/catalog.rs` filters each provider page, resolves
  context windows, prices, supported efforts and the next cursor. Discovery
  cannot invent model IDs, expose unrelated hidden models or prove a TEE.
  Discovery and inference share account headers. Catalog credentials stay
  in the HTTP host and redirects are refused.
  The catalog queries in `catalog.sql` match the provider and model separately
  even when either ID contains a colon. An allowlist of up to 1,000 IDs
  needs one lookup. Inference, search and details apply the same restrictions.
  Existing selections keep their own labels after revocation.
- The worker gets only the tools registered for its current session.
  Its authenticated MCP endpoints use the same tool definitions as Codex
  dynamic tools. The Rust dispatcher in `crates/engine/src/mcp.rs` serves
  stateless JSON requests from the bundled worker. It accepts a tool call
  only for a declared name with a request ID and the required arguments.
  Approval and capability checks also run before the tool executes.
- The native HTTP module in `crates/engine/src/http.rs` matches request
  methods and paths, including WebSocket upgrades, editor proxy routes,
  OAuth and the application shells, GPUI, Office, PDF and PWA assets.
  The transport uses Go’s standard HTTP interfaces directly. It validates
  access before starting a transfer and rechecks editor and preview
  connections on changes to permissions.
  It selects the file, security policy, caching and compressed representation.
  The existing Go HTTP transport streams the response and handles sign-in.
  The two languages communicate in memory through `transport.rs` and
  `backend/webapi/browser.go`. No additional service or remote API is involved.
- The native server and GPUI use `crates/engine/src/attachments.rs` to validate
  filenames and enforce the same limits of 30 files, 25 MiB per file and
  100 MiB per message. Rust decides which upload, download or preview request
  is valid. Go still authenticates the request, checks conversation access,
  bounds the incoming stream, verifies image signatures and saves the bytes.
- `crates/engine/src/config.rs` checks standalone machines, pool members,
  VM runners, GPU devices, workspace roots, volumes and quotas. The machine
  form calls the same Rust function before submitting. The server validates
  requests again after applying defaults, including strict YAML imports.
  SSH authentication, key ownership checks and remote probes run on the server.
- `crates/engine/src/chat.rs` translates Responses requests and verified
  Chat Completions replies. It checks the session model, advertised tools,
  call IDs and arguments, then emits a JSON response or a complete event
  stream. The host still authenticates requests and provider replies,
  records discarded usage and can request one corrected generation before
  retrying the turn. The isolated production worker has no dependency on
  the provider adapter, the native library or the database package.
- Rust formats inference requests, decodes complete or incremental provider
  responses, filters visible text and calculates cache and token counts.
  The four inference protocols and Gradio Spaces use the same event
  decoder in `stream.rs`. Only a complete event releases a Gradio result.
  The four inference protocols share accounting rules in `inference.rs`. The outbound policy also selects provider
  web tools, limits search to its command envelope and enforces provider
  retention options on both application and Codex calls. It changes review
  effort only for requests identified as guardian reviews. The host supplies bounded HTTP lines
  and handles credentials, cancellation and error diagnostics. Native
  `hosted.rs` checks Space addresses, Modal destinations and the fal and
  Replicate request paths. It redacts echoed credentials in decoded JSON
  strings without reformatting unrelated values. Only the SDK's authenticated
  text fragments reach the live RedPill display. Private previews require
  an active turn on the matching private thread and socket. Every attempt
  discards its preview before Codex receives the verified result. Internal
  reviews and side conversations have no display. Chat Completions tools
  omit the question RPC where the session cannot answer it.
- The native Humanizer policy evaluates user prompts, answers and corrections
  in Rust. It reuses the regex crate already locked for GPUI. The server verifies
  who supplied each instruction. For an active goal one SQLite statement reads
  its receipts in order. A later delivered withdrawal still applies after
  worker recovery. A short reply needs a matching prior question.
- Regular chats, private sessions and older conversations use the same Rust
  retry schedule.
  A failed attempt waits 1, 5, 10, 30, 90 or 300 seconds. A completed turn
  resets the schedule. A new steering message can interrupt a wait.
  Regular chats retain a resumable input after exhaustion. Private retries
  stay in memory, reuse the active thread and end on disconnect or expiry.
  Retries can incur provider charges.
  Stop requests, trust decisions, policy rejections and enforced limits
  require intervention. The worker resumes the conversation with saved
  context. It never directly replays a shell command or background job.
  If a workspace exits while a turn completes, the reader has up to 250 ms
  to collect final notifications from its still-live session. User stop,
  shutdown, new tool calls and a subsequent turn end the drain immediately.
- `crates/engine/src/access.rs` evaluates machine grants and repository edits.
  `choice.sql` reads the account owner, model metadata, current grants
  and login status in one SQLite snapshot. Provider credentials stay out of
  the result. The host checks access again after refreshing a login.
  `models.rs` merges releases by provider and model, with one initial thinking
  level per model. The level is a preference. It does not grant access.
  `effort.rs` resolves reasoning levels for both types of conversations and the reviewer. Explicit catalog capabilities take precedence over inferred levels.
  `instructions.rs` derives the short base prompt and tool guidance from the
  session capabilities. The dispatcher checks grants on each use.
- Imported reviewer transcripts use the same Rust audit log in both clients.
  The log distinguishes model proposals from recorded decisions. Tool names
  and structured arguments must match within the request interval, including
  nanosecond boundaries. Conflicting receipts remain unconfirmed. A goal
  review must refer to the displayed reviewer and request. The server
  checks access to the parent conversation separately.
- `crates/web` renders regular and private chats with the same GPUI components. Rust also manages the WebSocket, subscriptions, HTTP requests, draft
  isolation and message IDs. The browser only needs the Wasm loader and
  generated bindings. It uses a browser text area for keyboard and IME input. Enter sends,
  Shift+Enter inserts a newline and Ctrl+Enter or Cmd+Enter queues a message.
  Selected files stay in the conversation draft until submission. The client
  uploads them before sending the message, which can contain files alone.
  Both clients keep regular text drafts in the tab, scoped to the current
  account and conversation. Up and Down recall earlier instructions. Private
  recall uses only the current socket’s in-memory history. Side questions
  never enter the saved draft.
  The Rust outbox keeps regular submissions in browser storage until the
  server confirms both the conversation and receipt ID. Lost responses use
  the worker retry intervals with the same ID, text, mode and uploaded file
  references. Explicit rejections remain available for manual retry. A
  stale tab cannot replay a submission under a different signed-in account.
  Users can cancel queued messages, download attachments and answer or
  dismiss questions. Free-text answers use a separate draft for each question.
  Regular chats support pinning, rename, branching, edited prompts, model
  selection, native goal display, cancellation and transcript pagination.
  Both views use one Rust catalog for new conversations, presets, service
  models and live model changes. A delayed result can only update the panel
  and filter that requested it. The picker preserves the provider and model
  IDs independently of the chosen effort. The reviewer can use
  a different model from the same connection or follow the main model
  with low effort.
  Both clients use a single conversation query. The server selects a
  default agent by indexed lookup, independently of any sidebar limit.
  A transcript grant alone never returns the shared disk configuration,
  model defaults, sandbox metadata or list of other agents.
  The GPUI route is `#/chats/<agent-id>`. Old project links resolve to the
  same URL after access checks. Access to an imported working directory
  depends on the conversation grants on that disk. Owners can edit or move
  existing directories and connect sources through the Rust dialogs. The
  old creation link and wizard are gone. The server requires an existing
  directory and rechecks ownership under the same lock used for deletion.
  Creating a conversation in GPUI
  creates one independent agent. Private chats have a dedicated socket,
  temporary activity history and no persistent drafts or recovery records.
  GPUI and the classic view use one Rust session for expiry, steering, file
  reads, tool results and cancellation. The native server checks the same
  input limits. A reused response ID only updates its own turn.
  Stream snapshots can arrive before the first GraphQL result. The client
  keeps in-progress text per chat and discards it on verification failure
  or disconnect.
- GPUI renders headings, formatted text, lists, quotations, links, tables
  and code in both chat types. Use /activity to inspect tool calls in the
  loaded history. File changes preserve both line numbers across pages of
  80 lines. Use /diff to inspect an existing checkout in a regular chat.
  The VM exposes only that chat's directory, mounted read-only and offline.
  Both views use the same Rust working-tree review, patch table and file filter.
  You can collect comments from multiple files and send one message to the
  agent. Each comment records the line, its position and the ID of the
  reviewed diff. A retry of the same message reuses the same receipt.
  Older workspaces retain revision-checked commit and push actions for editors.
  Use /editor there to open VS Code, preview the web application on a selected
  port or stop a session. The Rust launcher verifies the returned session URL
  and prompts before trusting a new or rotated SSH host key.
  Use /side followed by a question to ask about the current conversation.
  The Rust client keeps follow-up questions on a single temporary connection.
  Closing it discards the exchange. A regular chat supplies a bounded extract
  of the visible dialogue, without tools, credentials or a VM. The server
  checks access, model availability and the VPN requirement for each request.
  Older shared directories can still use their read-only executor.
  /terminal opens an interactive shell on the selected machine or pool.
  A regular chat uses the same isolated directory and VPN policy as its agent.
  Only its owner can open the shell. Closing the tab or losing the connection
  ends that shell. Opening a new one never replays input. Private chats have
  no terminal endpoint. Shared workspaces retain session recovery on their
  existing relay. Both views use the Rust WebSocket client for heartbeats,
  output position and input acknowledgements with the WTerm renderer.
  /export packages the complete authorized transcript and attachments as
  a single offline HTML file. The Rust client uses browser compression and
  embeds a standalone Rust WebAssembly viewer. Both clients use the same
  packager and viewer. Both clients and the offline viewer share Rust code for
  Markdown, patch coordinates and tool details. The viewer shows passage counts
  for historical Humanizer inputs. The underlying export still contains the
  original records and should be treated as confidential.
  Each thread must have its own access grant. Revoked or unrelated branches
  are excluded.
  Administrators can open /report for daily usage of shared providers. The
  same Rust chart and table appear in both clients. Monthly reservations
  include personal providers and read only two totals for the account.
  The native engine uses the same cache prices for reservations and estimates.
  Long writes are already included in the write count.
  Use /status in regular chats to see the goal, its evidence, the latest
  result, an outstanding question and the last test run. Both interfaces
  read the same conversation snapshot. The Rust goal handler checks the
  selected goal ID under the conversation lock before pausing, resuming
  or discarding it. A restored native thread inherits the ordered input
  references only when it resumes the same active objective.
  Regular chats also offer /jobs and /usage for request costs,
  token accounting, cache coverage and per-attempt diagnostics. Both clients use the Rust Markdown parser in `crates/transcript`.
  A shared Rust document renderer builds headings, tables, footnotes and
  line markers for Markdown files and the classic transcript. HTML remains
  text. The classic adapter mounts code, formula and file controls. Only
  workspace documents can load inline images from their own file route.
  Drafts and attachments lack a workspace directory. Provisional replies
  cannot open links or offer copy controls.

- Sign-in, initial setup and Git identity editing use the same Rust forms in
  both clients. Password confirmation stays in the browser. Incoming account
  updates and late save responses preserve local edits. Both clients and the
  server use Rust to validate login names, limits and account changes.
  The write checks the current administrator and authentication mode. Editing
  a profile with no new password preserves the current credential.
- Both clients use the same Rust forms for accounts, target grants,
  conversation retention, instructions, the knowledge base, private model
  selection, web search, sharing, archiving, memory, mail, WireGuard, file
  shares, Humanizer destinations and provider accounts. The provider editor
  uses the engine's profiles for authentication and fixed endpoints. Switching
  providers, login methods or Modal modes discards unsaved secrets. The server
  checks whether a saved credential may be reused at the selected destination.
  A connection check keeps the same draft
  open without saving it. The VPN editor accepts files or pasted text and
  keeps the profile out of visible fields and browser storage. Changing
  search provider or file share endpoint clears unsaved credentials.
- The server reads SSH key names, usages and ownership in one SQLite snapshot.
  Rotation, deployment and deletion use the same reference query. The two
  clients share key descriptions, host trust forms and conversation key
  management. Creating a compatibility key leaves the original public key intact.
- Settings include SSH keys, machines and pools in both personal and global
  scopes, host key trust, memory review, account administration, model
  releases, personal and global provider accounts, Humanizer destinations, the private model and search provider,
  machine grants, retention, the knowledge base, file shares, mail, web search and WireGuard. OIDC records the original application in the
  server-side login flow and returns to it after sign-in.

GPUI and the classic view share German and English interface preferences.
One Rust file viewer serves workspace links, drafts and delivered files in
both clients. It selects a renderer from the detected type and filename,
checks the preview size and cancels pending requests when the viewer closes.
Both chat types can preview images and text. Regular chats can open PDF,
Markdown and Office files. The PDF viewer waits for a rendered page,
a password prompt or an error. Escape closes an open PDF control first. A Markdown document opened through /file
resolves relative links inside the same workspace. Escape returns to the
parent document and focuses the link. Private text files stay plain text.
Both clients use the Rust Office session controller and a local converter.
Only the sandboxed, read-only editor frame receives the converted document.
Private files stay on the owning socket. HTML and SVG appear as text, and
PDF and Office files are available for download only.
The same Rust viewer opens GAEB 90, 2000 and DA XML files in both interfaces.
GPUI can preview a draft before sending it. Private GAEB previews use only local data.
It parses prices as decimal text and rebuilds a restricted set of text and
image elements. Private sessions never send a file to a viewer service.
Machine and pool setup, model estimates, and renaming conversations use the
same Rust forms in both clients. The optional local Monaco editor handles
pool YAML and source previews. A plain text area remains available during
loading or if the editor cannot start.
Use the full UI for advanced administration.
The Go host still runs the network listener, GraphQL, parts of storage, providers, worker supervision
and remote execution. Removing the classic client requires matching its remaining
workflows, including keyboard use, mobile layout and English localization.

## Storage and deployment

The web server, worker and embedded SQLite database run in one container.
Keep the entire `/data` directory on a persistent volume, including credential
keys and the SQLite WAL. The separate [DuckDB importer](getting-started.md#import-an-existing-duckdb)
has its own dependency manifest. Only the import executable links DuckDB.
The Rust engine defines schema 13 in `storage/database.rs`, `schema.sql` and `indexes.sql`.
It creates or upgrades the schema in one transaction before opening the runtime
pool. Both runtimes link to the same SQLite implementation. Only standalone
Rust tests build a private SQLite library. Rust reads the earlier SQLite
tables directly, compares row counts and values, applies grants and checks
integrity and foreign keys before committing the import. The Rust credential
store also checks every encrypted record with the original adjacent key.
It uses RustCrypto AES-256-GCM with the existing nonce prefix and record name.
The original ciphertext and key remain unchanged. The installation identity,
session signing key and per-agent SSH credentials share the same store. Only
the optional DuckDB importer reads source records through Go.
The schema separates conversations, transcript entries, work, runtime state,
billing, models, targets, placements and integrations. Provider-specific
payloads retain their original JSON. Indexed columns derive from the same
row. The server upgrades schemas 2 through 12 in a transaction. The old account flag for creating projects is archived in `imported_settings` and removed from the live schema. It gives no machine or chat access. Retention and
VM lifetime are bounded in SQLite. An omitted placement keeps the existing
target. Import retains the old record and refuses contradictory placements.
The permission migration derives one grant per
conversation and account, including owners. The same indexed lookup protects direct links,
sidebar, exports and writes. Each client receives its own permission and archive status.
The migration converts legacy member arrays to chat grants once. For databases
that already store individual permissions, only those permissions carry over.
Schema 10 archives all remaining invitations and drops the recipient table.
Empty directories are owner-only. Transferring ownership or deleting the last
chat cannot restore a previous role. The sharing dialog takes a conversation ID.
By default, it grants read access only to that transcript. A subsequent chat
never inherits read access. Editing a shared working directory requires an
explicit choice covering all related chats. Further chats on that disk inherit
only editors common to every existing chat. The server verifies ownership and
applies a grant or revocation in one SQLite statement.
Older links and paginated lists select only conversations visible to the caller.
A terminal, editor, preview or direct file download in a legacy shared filesystem
can expose files from all of its chats. These operations require write access
across the entire group. Reading an individual transcript still uses its own grant.
Schema 11 stores each discovered model and its optional price and context
estimates under separate provider and model IDs. Discovery replaces a full
catalog and its count in a single transaction. Temporary removal preserves
manual estimates. Deleting the provider removes them. Import uses the original
provider ID, model ID and parent together. Records with contradictory keys
remain intact outside the active catalog.
Schema 12 gives regular conversations a single model policy. Each provider
and model pair has one default effort. Both interfaces open the same Rust
form. A revision prevents an older form from reversing a concurrent change.
An empty configured policy still denies access to all shared models after a
restart. With shared workspaces present, the importer intersects the two
previous policies, counting installation defaults for an unconfigured list.
With both lists unconfigured it preserves inheritance. Without shared
workspaces only the chat policy applies. Personal chat defaults continue
to be checked against current grants. Original lists, their latest rewrite
versions and old personal workspace overrides stay in `imported_settings`.
At startup the server checks the application ID and schema version and
compares stored tables against a clean in-memory copy of the Rust schema.
It checks views, triggers and unique indexes before serving a current database.
A missing permission table stops startup without creating an empty replacement.
An ordinary missing index can be rebuilt. SQLite and DuckDB imports use the
same frozen list of historical tables and columns. Rust generates explicit
projections for each format and checks the source catalog before copying
rows. SQLite also compares every inserted row against the snapshot by row ID.
Rust stages recovery files on the destination volume and publishes the
database last, after syncing the native sessions and any credential key.
Opening a conversation resolves access and its header in a single SQLite
snapshot, without listing other agents. The GPUI sidebar asks for
up to 100 pinned and 100 recent conversations after access checks. Search
still sees all authorized entries. The execution picker reads targets and the current account’s grants
in one query. Deleting a target, making it personal or restricting it to use as
a jump host revokes its grants. Imported settings retain the original lists,
including obsolete references that no longer authorize access. A model policy reads catalog metadata for
all labels, levels and limits from one SQLite snapshot. Saving it also takes
one catalog read for up to 1,000 releases and the two defaults. Rust checks
each provider and model together. SQLite rejects an outdated revision before
replacing any rows.
For a reproducible local measurement run
`go test -run '^$' -bench '^BenchmarkConversationGPUI$' -benchmem ./webapi`
from `backend` after building the engine. This includes the authenticated HTTP
request and decoding its response.

## Local build

Use Rust 1.100.1 and the [existing build prerequisites](getting-started.md#build-and-run).
From the repository root with rustup installed, run

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
make build
make dev
```

Run `make engine` before invoking Go commands directly. Rerun it after
editing the Rust engine. `make web` rebuilds GPUI under `frontend/dist/app`.
Run it after a standalone Vite build, which replaces the output directory.
During local UI development, run the Vite server alongside `make dev`.
It forwards the compiled Rust modules and API connections to port 8080.
Vite builds the portable viewer with the same Rust toolchain, wasm-bindgen,
gzip and OpenSSL. Its CSP pins the bootstrap by hash. Offline documents
use the browser's built-in gzip support and make no network requests on open.
The container job starts a synthetic catalog server on the container loopback interface and runs `node frontend/scripts/gpui-smoke.mjs 18082 --migrated --office` against
a disposable instance migrated from the read-only SQLite fixture. This test sets up an account via the Rust UI, creates two
chats and checks draft isolation, navigation, submission and a binary file
round trip using Chromium. It checks invalid GPU addresses locally and verifies
that saving a personal machine leaves the global inventory unchanged.
For a local run, start `node .github/scripts/gpui-catalog.mjs` alongside the test server. The fixture accepts only the synthetic API key and a catalog GET. The browser test configures a provider, changes its label without exposing its key, selects a private model and then disables it.
It also exercises private steering, transient tool activity, thinking, SSH
and repository changes with a synthetic private socket. Separate backend
tests exercise the real socket and Codex process against a local provider.
The server uses the same gzip handling for GPUI and Office. The build stores
one compressed WebAssembly file. The server decodes it for identity requests.
The WebAssembly build uses [single-threaded GPUI](https://github.com/zed-industries/gpui/blob/main/docs/src/platforms/web.md)
on stable Rust. Cargo.lock pins the dependency graph. The Docker build verifies
the wasm-bindgen CLI archive before extracting it.

The embedded [Ubuntu Regular](https://github.com/google/fonts/blob/main/ufl/ubuntu/Ubuntu-Regular.ttf)
and Ubuntu Bold use the [Ubuntu Font Licence](../frontend/public/licenses/fonts/Ubuntu.txt).
[JetBrains Mono](../frontend/public/licenses/fonts/JetBrains-Mono.txt) renders code.
The Bold and Mono TrueType files are decompressed copies of the WOFF2 assets
in `frontend/src/assets/fonts`. No browser request leaves the instance to load fonts.
