# Zentrale

**AI agents, working on your machines.**

Connect a machine over SSH, choose a model, and give it something to do.
Follow the work in your browser, steer when plans change, or queue the next task
and come back later. Zentrale keeps the conversation, tools, and working environment together.

![A Zentrale conversation with tool output and a completed goal](docs/images/workspace.png)

_Example workspace with demo data._

## Give it some work

- **Hand over a task.** Agents can edit files, run tests, use MCP tools, and start background jobs. Persistent goals keep unfinished work in view.
- **Bring your own models.** Use OpenAI, Anthropic, Gemini, OpenRouter, and other supported providers. Pick separate models for the worker and its reviewer.
- **Use your own compute.** Connect SSH hosts or shared machine pools. Independent jobs can run across multiple machines; prepared hosts can expose GPUs through managed VMs.
- **Jump into the workspace.** Open VS Code or the terminal beside it in the header, sharing the agent's files, Git identity and environment. The fullscreen terminal uses [wterm](https://github.com/vercel-labs/wterm), starts the VM when needed, and keeps it active while connected. Close the terminal to end that shell session and return to the normal VM idle-stop policy. Escape stays in the shell; use **Alt+Shift+T** or **Close** to leave the terminal.
- **See what happened.** Follow commands, diffs, logs, and costs. A separate agent reviews environmental actions and checks proposed goal completion.

## Try it locally

You'll need **Rust 1.100.1**, **Go 1.27.3+**, a **C/C++ toolchain**, **Node.js 22.12+**, and **Make**.
Have an SSH machine and a supported model account ready for your first task.

Follow the [Docker setup](docs/getting-started.md#docker) or the
[native development guide](docs/getting-started.md#build-and-run).
The release runs in one `zentrale` container. The Codex worker has its own loopback-only network. Only the backend connects to model providers.
See [WireGuard and private short chats](docs/vpn-and-private-chats.md) for deployment, VM routing and retention limits.

The container includes a read-only Euro-Office preview for Word, Excel and
PowerPoint files. Conversion and viewing happen in the browser, not on a
document server. For a native build, run `python3 frontend/scripts/prepare-office.py`
once before `make run` (downloads the pinned CryptPad browser bundle). An HTML
chat export includes referenced attachments; Office files in an offline export
are downloadable rather than rendered by the Office bundle.

Open GAEB 90, GAEB 2000 and GAEB DA XML files (for example `.d81`, `.p83`
or `.x86`) directly from drafts, messages and project links. The read-only
preview runs in the browser for files up to 20 MiB. It shows addresses,
quantities and prices as supplied in the file. You can search by item number
or description and download the unchanged original. The reader adapts parts
of [Sortsys GAEB](https://github.com/stuck-lehnert/sortsys/tree/916c90de73c3fc8438720a6af8b88246efc26206/sortsys-gaeb)
under AGPL-3.0-only.

Open **[localhost:8080](http://localhost:8080)**. Set up your login, connect a model
provider and an SSH machine, then start a conversation. Use /machine to choose an execution target and /add-repo to connect a repository.

Zentrale is in early development. See the [setup guide](docs/getting-started.md)
for remote prerequisites and server configuration.

## Make it yours

Running Zentrale for more than one person? See [accounts, short chats, and project archives](docs/multiuser.md).

[Machines & pools](docs/machines.md) ·
[Sandboxes, GPUs & editor](docs/sandbox-and-editor.md) ·
[Agents & tools](docs/agents.md) ·
[Model & Git connections](docs/integrations.md) ·
[Development](docs/development.md) ·
[Design principles](PHILOSOPHY.md)

The [GPUI workspace](docs/rust.md) opens at the root URL. Use **Alle Funktionen** or [/classic/](http://localhost:8080/classic/) for workflows that still require the original interface.
