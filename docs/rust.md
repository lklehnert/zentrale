# Rust and GPUI migration

The existing service hosts both frontends on one origin. Sign in at `/` and
open `/app/` in a browser with WebGPU or WebGL2. Use **Alle Funktionen** for
the full interface. Both views use the same session, access checks, GraphQL
mutations, event subscriptions, workspace and database. No data migration is
necessary.

## What has moved

- `crates/engine` decides when a conversation can take work from the queue,
  whether recovery needs a continuation and how long to wait between attempts.
  The native library uses the Rust standard library alone. The Go adapter
  links it into the existing process and owns persistence, authorization,
  cancellation and timers.
- A persistent short chat and a project agent share a worker retry loop.
  A failed attempt waits 1, 5, 10, 30, 90 or 300 seconds. A completed turn
  resets the schedule. A new steering message can interrupt a wait.
  Exhaustion leaves a resumable input. Retries can incur provider charges.
  Stop requests, trust decisions, policy rejections and enforced limits
  require intervention. The worker resumes the conversation with saved
  context. It never directly replays a shell command or background job.
- `crates/web` renders projects, short chats and their conversations with
  GPUI. It uses a browser text area for keyboard and IME input. Enter sends,
  Shift+Enter inserts a newline and Ctrl+Enter or Cmd+Enter queues the text.
  Live text is transient and discarded on verification failure or disconnect.

The GPUI view is a German-language preview. Use the full UI for account setup,
advanced model selection, questions, file previews, full tool details, history,
project administration, terminal, editor, private chats and other settings.
The Go host still runs HTTP, GraphQL, storage, providers, worker supervision
and remote execution. Replacing the default UI requires matching the existing
workflows, including keyboard use, mobile layout and English localization.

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
The WebAssembly build uses [single-threaded GPUI](https://github.com/zed-industries/gpui/blob/main/docs/src/platforms/web.md)
on stable Rust. Cargo.lock pins the dependency graph. The Docker build verifies
the wasm-bindgen CLI archive before extracting it.

The embedded [Ubuntu Regular](https://github.com/google/fonts/blob/main/ufl/ubuntu/Ubuntu-Regular.ttf)
font is distributed under the [Ubuntu Font Licence](../frontend/public/licenses/fonts/Ubuntu.txt).
