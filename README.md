# Zentrale

This development branch runs a Rust service with SQLite and a [GPUI Kit](https://github.com/longbridge/gpui-kit)
browser client compiled to WebAssembly. One container serves the whole application.
[Goose](https://github.com/aaif-goose/goose/releases/tag/v1.64.0) runs the agent
loop on the server. A chat starts a MicroVM when it needs to work with files,
run commands or open a terminal. Side questions use the existing conversation
as read-only context. Zentrale handles model connections, billing limits,
retries and tool permissions.
The server uses a single account-scoped API and a live WebSocket. The browser
uses small JavaScript adapters for the terminal and Office previews. The application builds without Go, React or a GraphQL server.

**Use a separate test volume.** The Rust application is under development.
The [reference revision](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c)
preserves the previous application, its behavior tests and the DuckDB importer.
Production remains on its existing release.

## Disposable development server

Run `scripts/dev` with rootless Podman on Linux 6.7+ with Landlock ABI 4,
seccomp user notifications and Python 3.11+ with SQLite. The container includes Goose. Run
`zentrale -check-goose` inside it for an offline test of the agent and MCP.
Open [localhost](http://localhost:8080) or [127.0.0.1](http://127.0.0.1:8080)
and sign in as `john.doe` with password `123456`.
The default database contains only this test administrator and no provider
credentials. Use `--port 18080` to run alongside another instance.

To start with your own offline Zentrale SQLite snapshot, use one of these forms.

```sh
scripts/dev --db ~/.local/share/zentrale/dev/seed.sqlite
ZENTRALE_DEV_DB=/path/to/example.sqlite scripts/dev
```

The command-line path takes precedence. An override preserves its own accounts
and passwords. Keep the snapshot and any matching `<database>.credentials.key`
(mode 0600) outside the checkout. Close the source database first so all writes
are checkpointed. The script sends the snapshot and keys to container tmpfs over stdin.
The server migrates legacy snapshots there. No SSH access is needed.
Use a private machine for snapshots with real credentials.

Administrators can use **Server einrichten** on the empty chat screen.
To supply the connection from the environment, set `ZENTRALE_CHAT_URL`, `ZENTRALE_MODEL`, and optionally
`ZENTRALE_MODELS` and `ZENTRALE_API_KEY_FILE` before running the script.
With no explicit endpoint, the server reconnects supported legacy API
providers using the releases in the snapshot. Real model requests can incur
costs. Connection changes in the development container are discarded on exit.

Each checkout reuses base images, build layers and dependency caches under
`${XDG_CACHE_HOME:-$HOME/.cache}/zentrale/dev/`. The script prints the cache path.
Use `scripts/dev --no-cache` for a build in disposable storage.
To reclaim the cache space, stop all runs from the checkout and remove the
printed directory with `podman unshare rm -rf -- PATH`.

Press **Ctrl+C** to discard all changes. The script removes the container,
runtime image and per-run storage on normal exit, errors, INT, TERM and HUP.
The build cache contains only build inputs and artifacts. The database and keys
live in container tmpfs. A power loss or SIGKILL can prevent cleanup.

## Local trial

```sh
docker compose up --build
```

The [trial Compose file](compose.yaml) builds this checkout and listens
only on loopback. Its data volume is separate from the published deployment.
Optional environment settings go in the ignored `.zentrale-trial.env` file.
Stop the trial with `docker compose down`. The data volume is retained.

Open [Zentrale](http://127.0.0.1:8080). Set up an account or configure
[single sign-on](docs/rust.md#single-sign-on) before first use. Press
**Ctrl+K** or **⌘K** to find conversations and actions. Set
`ZENTRALE_ORIGIN` to the exact public HTTPS origin behind a reverse proxy.
Preserve the Host and Origin headers and WebSocket upgrades.

Under **Globale Anbieter**, administrators can add multiple HTTPS Chat
Completions endpoints, refresh each model catalog and configure prices and
reasoning defaults. Release models per provider. Existing conversations stay
bound to their original endpoint until the owner confirms a switch. Changing
a URL requires a fresh key or explicit removal of the old one.
Under **Meine Anbieter**, users can supply a personal key for a released
provider. The server encrypts keys in SQLite and binds each personal key
to its account, provider and exact destination.

For configuration through the environment, set `ZENTRALE_CHAT_URL` to the complete HTTPS Chat
Completions endpoint and `ZENTRALE_MODEL` to its model ID before creating a
chat. Additional model IDs from the same endpoint can be made available
for administrator review in the comma-separated `ZENTRALE_MODELS` list. Users
can select released models and adjust reasoning per conversation. Use
`ZENTRALE_API_KEY_FILE` for the path to a mounted, read-only key.
Use `/ssh` to display the active chat's public SSH key. In regular chats, attach
repositories with `/attach-repo`. The agent manages Git inside its VM.
Use `/machine` to choose a machine or pool for VM work.
[Install the worker](docs/rust.md#remote-workers) on
remote machines before selecting them. Generated text
files become available for download as soon as the tool completes. Admins
can select a released model for the Humanizer or private chats in Settings.
Select **Kein VPN**, **VPN** or **Tor** next to the model. The same
control appears in the chat header. Private chats require disabled swap
and a protected route. Select VPN or Tor when opening a private chat. Set `ZENTRALE_VPN_DNS` on
the server to the numeric address of the DNS resolver inside the tunnel.
See [network setup](docs/rust.md#temporary-conversations-and-network-routes).
The local test fixture also accepts a loopback HTTP endpoint. This connection
is ordinary provider inference. It offers no TEE assurance.

See [development and migration](docs/rust.md) for executable tests, current
coverage and import instructions. The other guides and the published Compose
file document the reference deployment. [Design principles](PHILOSOPHY.md)
apply to the rewrite.
