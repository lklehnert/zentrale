# Getting started

> This guide describes the [reference release](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c). For this checkout use the [Rust guide](rust.md).

## Docker

Run the [single-service Compose file](../ghcr-compose.yaml) on a Linux Docker
host with KVM. The `deploy` branch publishes `ghcr.io/lklehnert/zentrale:latest`.
You can pin a release by replacing `latest` with the ten-character commit ID.
The same image includes the web server, isolated Codex worker, WireGuard
controller and direct share connections. See [WireGuard and private chats](vpn-and-private-chats.md)
for setup, host requirements and the migration of an existing VPN.

For a local build without KVM or private sessions, run these commands from the
repository root. The release image also works in place of `zentrale:local`.

```sh
docker build -t zentrale:local .
docker run -d --name zentrale --restart unless-stopped \
  --cap-drop ALL --cap-add SYS_ADMIN --cap-add NET_ADMIN --cap-add SYS_CHROOT \
  --cap-add SETPCAP --cap-add SETUID --cap-add SETGID --cap-add DAC_OVERRIDE \
  --security-opt no-new-privileges --security-opt apparmor:unconfined \
  --sysctl net.ipv4.conf.all.rp_filter=2 --ulimit core=0 \
  -p 127.0.0.1:8080:8080 -v zentrale-data:/data zentrale:local
```

The launcher uses `SYS_ADMIN` for the worker's private Linux namespaces and
mounts. Docker's default AppArmor profile denies these mounts. The example
removes that profile for this container. A site-specific profile permitting
the required mounts can replace `apparmor:unconfined`. Keep Docker's seccomp
profile and use an isolated container network. **Never use host networking**
with the VPN helper. The backend, supervisor, Codex worker and share dialer drop
all capabilities. Only the private routing helper retains `NET_ADMIN`. Protect
Docker access since `docker exec` defaults to the image's root account.

The worker unpacks its two binaries into a private tmpfs during startup, then
mounts it read-only. Allow about 335 MiB of RAM for these files on amd64.
The worker and local VMs reuse a single Codex archive on this architecture.
Office assets are stored compressed, and the optional DuckDB importer unpacks
only while a migration is running. Container CI reports the image size in its
job summary.

Open [localhost:8080](http://localhost:8080). The image builds both frontend and
backend; you do not need Go or Node installed on the host.

The backend runs as UID/GID `10001`. Its database, WAL and downloaded browser
editor cache live under `/data`. The named volume preserves them when the
container is replaced. For a bind mount, make the directory writable by that UID.
Treat the volume as private: it contains account credentials and SSH keys.

Run **one Zentrale server per data volume**: agents, jobs and event delivery have
one application owner. SQLite itself supports concurrent connections; Zentrale
uses a normal pool with WAL so reads can run alongside writes. Stop the old
server before starting its replacement. In Coolify, select **Consistent name
(no rolling updates)**. Keep the data volume on local storage. Before upgrading, import the
[original SQLite format](#migrate-an-existing-sqlite-installation) or
[DuckDB](#import-an-existing-duckdb) once. A fresh installation starts directly
on schema 13. Databases created by schemas 2 through 12 on the rewrite branch upgrade
automatically in one transaction. Existing conversation grants remain in effect.
Invitations without an associated chat are archived. To share again, open a
conversation and use `/share`. The new defaults store one execution target,
the retention period and the VM lifetime. Import retains the original settings
for comparison and rejects conflicting execution targets.

**Check model releases after import.** Regular conversations share one list.
Installations without shared workspaces retain their chat releases. If old
workspaces exist and either list was configured, the importer keeps the
intersection. An unconfigured list contributes the installation defaults.
A previously blocked model stays blocked. In **Modellfreigaben und Standards**,
review the resulting list and select a default if the old one was excluded.
Saved conversations keep their model IDs. The server checks authorization
before the next request.

Agent commands and VMs still run on your configured SSH machines. The Zentrale
container needs neither privileged mode nor the Docker socket. Additional server
flags can be appended after the image name, for example
`-origin https://zentrale.example -secure-cookie` behind an HTTPS reverse proxy.

On platforms such as Coolify, keep the image entrypoint unchanged and set these
**runtime** environment variables instead (then redeploy):

```dotenv
ZENTRALE_ORIGIN=https://zentrale.example
ZENTRALE_SECURE_COOKIE=true
```

Use your exact public origin, without an application path. Explicit `-origin`
and `-secure-cookie` flags override the environment defaults. Invalid values
fail startup instead of silently disabling the setting. Zentrale does not trust
arbitrary `X-Forwarded-*` request headers to establish the public origin.

Forward `/terminal/` including WebSocket upgrades through the proxy, as well as
the other application routes. A terminal handshake rejected with HTTP 403 can
mean the public HTTPS origin is missing or mismatched: TLS termination leaves
the backend's connection as HTTP. The terminal error dialog distinguishes this
from an expired session and a missing route. Do not disable origin checks.

### Coolify with GHCR and local KVM

Replace the full Compose definition with [`ghcr-compose.yaml`](../ghcr-compose.yaml)
when upgrading. Back up the entire volume and stop the old services, including
any previous standalone Codex worker. Keep the existing Compose project and
`zentrale-data` volume. The launcher creates the existing Codex subdirectory
if needed and waits for the worker before starting the backend. Remove old
entrypoint and user overrides. Expose only `zentrale` on port 8080.

1. The Coolify deployment host needs Linux x86-64 and a working `/dev/kvm`.
   On that host, run `stat -c %g /dev/kvm`. Set `KVM_GID` to the returned
   number in Coolify's **Environment Variables** (for example, `994`).
2. Configure an HTTPS domain for `zentrale`, at the root path.
   [`SERVICE_URL_ZENTRALE_8080`](https://coolify.io/docs/knowledge-base/docker/compose)
   routes the public URL to port `8080` in the container and supplies
   `ZENTRALE_ORIGIN`. Session cookies require HTTPS by default. If you
   intentionally use HTTP for a local test, set `ZENTRALE_SECURE_COOKIE=false`.
3. Select **Consistent name (no rolling updates)** and deploy. If replacing an
   existing installation, keep its current `/data` volume rather than creating
   an empty one. Then enable **Zentrale (local)** under **Admin settings → Short
   chats** if you want to run code locally.

The Compose file requires `/dev/kvm` even if local code execution is disabled in
the app. On hosts without KVM, omit the `devices`, `group_add`, and `KVM_GID`
entries or use the `docker run` example above.

## Build and run

Install Go 1.27.3 or newer with CGO and a C/C++ toolchain, Node.js 22.12 or newer,
Make and the [Rust and WebAssembly build tools](rust.md#local-build). For native development, run the worker in Docker and bind just
the state directory at the same absolute path. Use a short checkout path
to stay within the Linux Unix socket path limit. Run from the repository root.

```sh
state="$PWD/zentrale.sqlite.codex"
mkdir -p -m 0700 "$state"
export ZENTRALE_CODEX_SOCKET="$state/.worker.sock"
docker build -t zentrale:local .
docker run -d --name zentrale-codex-dev --init --network none --read-only \
  --user "$(id -u):$(id -g)" --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:rw,nosuid,nodev,noexec,mode=1777 \
  -v "$state:$state" -e ZENTRALE_CODEX_SOCKET \
  --tmpfs /worker-bin:rw,nosuid,nodev,exec,mode=1777,size=512m \
  --entrypoint /bin/sh zentrale:local -ec '
    for name in codex codex-code-mode-host; do
      gzip -dc "/opt/zentrale/$name.gz" > "/worker-bin/$name"
      chmod 0500 "/worker-bin/$name"
    done
    PATH=/worker-bin exec /opt/zentrale/worker/codex-worker'

npm ci --prefix frontend
make run
```

Open [localhost:8080](http://localhost:8080). The first visit sets up your login
password and default Git commit name and email.

Zentrale stores configuration, conversations, account credentials, and SSH keys
in SQLite (`zentrale.sqlite`). Files and commands live on your SSH machines. The Zentrale server
needs to stay available for agents to keep working; your browser can disconnect
after a task has been accepted.

## Install Zentrale as an app

Open Zentrale over HTTPS (or on `localhost`) and use your browser's **Install**
option. In Safari on iPhone or iPad, choose **Share → Add to Home Screen**.
The installed app runs in its own window and still needs a connection to your
Zentrale server. It shows a connection notice when offline; the service worker
does not cache chats, attachments, workspace files or other private data.

## Your first task

1. **Connect a provider** in Settings and release a model. Choose its default
   thinking level. The auto-approver uses the same model with low effort unless
   you configure another choice.
2. **Start a conversation.** Send a task and add instructions while it runs.
   Use `/model` and `/thinking` to change the model and effort.
3. **For remote work**, configure an SSH host or pool, install its setup key
   and verify the host fingerprint. Use `/machine` in the conversation to select it.
4. **For repository access**, use `/ssh` to get the conversation's public key and
   `/add-repo` to attach repositories. Grant only the access this task requires.

The SSH host needs a POSIX shell and Python 3; Git is needed for repositories.
Managed Fedora VMs have additional [host requirements](sandbox-and-editor.md).
Connection and sandbox preparation are shown before inference starts.

## Run behind HTTPS

Build with `make build`, then run behind your reverse proxy:

```sh
./backend/zentrale \
  -addr 127.0.0.1:8080 \
  -db /var/lib/zentrale/zentrale.sqlite \
  -frontend frontend/dist \
  -origin https://zentrale.example \
  -secure-cookie
```

The database directory must belong to the service user. Database and WAL contain
private keys and provider credentials, so protect them and their backups.
Zentrale uses a private file mask and `0600` database permissions.
`LOGIN_ARGON2ID` can supply an Argon2id PHC password hash without overwriting an
existing password.

## Reconnect

Accepted prompts and queued messages are persisted before remote setup.
Reconnecting reloads their state. Agent input receipt IDs prevent duplicate
delivery when a response is lost and the same submission is retried. Failed
ordinary configuration writes are not automatically replayed.

## Migrate an existing SQLite installation

Stop the old server and its workers. Back up the entire data volume. Keep the
original `zentrale.sqlite`, its WAL and any rollback journal, the adjacent
`.credentials.key` and the `.codex` directory together. Leave the old volume
offline until verification is complete. A running source can change between
file copies.

Mount the old volume read-only. Prepare a separate local destination writable
by UID 10001, with space for the new database, WAL and session files. A pending
WAL or rollback journal also requires room for a temporary source copy.

```sh
docker run --rm --network none --user 10001:10001 \
  -v "$PWD/old:/old:ro" -v "$PWD/new:/data" \
  --entrypoint /usr/local/bin/zentrale zentrale:local \
  -migrate-from /old/zentrale.sqlite -db /data/zentrale.sqlite
```

With a local build the equivalent command is

```sh
./backend/zentrale -migrate-from old/zentrale.sqlite -db new/zentrale.sqlite
```

The command runs offline and exits. It refuses to overwrite a database, key
or session directory. It compares all imported SQLite rows and their IDs,
rebuilds the document search index, verifies foreign keys, checks database
integrity and authenticates each encrypted credential with the original key.
It copies native session files separately, omitting Unix sockets and temporary
Codex command aliases. Unexpected links or devices stop the import.
Unknown record types are preserved
in `extensions`. Unknown tables or columns stop the import for review.

Check the exit status and reported counts. If the import is interrupted, keep
the source intact and retry in a fresh directory. Copy any other persistent
volume contents separately, preserving paths and permissions. Mount the new
volume at `/data` and keep the same database filename so absolute worker paths
remain valid. Check logins, conversations, files and remote targets before
accepting writes. For rollback, stop the new instance and restore the old image
with its original volume. Later writes and remote changes do not flow back.

## Import an existing DuckDB

Stop the old Zentrale server and back up the database and its adjacent
`.credentials.key` file. Keep the original key alongside the source database;
encrypted credentials cannot be recovered without it. The importer never
changes the source or overwrites an existing destination. It refuses to drop
unrecognized tables, views or columns. Use a DuckDB path without `?` or `#`,
since the driver treats those characters as connection option delimiters.

From a checkout, with CGO and the C/C++ toolchain installed:

```sh
sh crates/engine/build.sh
cd backend/cmd/import-duckdb
go run -tags duckdb_import . \
  -source ../../../zentrale.duckdb -target ../../../zentrale.sqlite
```

For Docker, build the new image, stop the old container, then run its included
import tool against the same volume:

```sh
docker stop zentrale
docker run --rm --user 10001:10001 -v zentrale-data:/data \
  --entrypoint /usr/local/bin/import-duckdb zentrale:local \
  -source /data/zentrale.duckdb -target /data/zentrale.sqlite
```

Start Zentrale with `-db` pointing at the new file (the new image already defaults
to `/data/zentrale.sqlite`). The import copies resources, histories, attachments,
settings, sessions, SSH identities, encrypted credentials and sequence counters.
It prints per-table row counts after success. The old DuckDB remains a backup;
subsequent SQLite writes are not copied back to it.

Startup refuses an old DuckDB passed as `-db`, and refuses to create the default
empty SQLite database alongside an existing `zentrale.duckdb`. A DuckDB lock
error during import means its writer must be stopped first. Do not delete a WAL
to work around it. See [database architecture and operation](database-latency.md)
for concurrency and backup details.
