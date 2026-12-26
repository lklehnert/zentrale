# Documentation

[← Zentrale](../README.md)

For this branch use the [local trial](../README.md#local-trial) and
[the Rust development and migration guide](rust.md). These cover the
one-container build, single sign-on, model selection, tools and current limits.
See [VM host requirements](sandbox-and-editor.md) for KVM and GPU setup and
[chat networking](vpn-and-private-chats.md) for WireGuard, Tor and private workspaces.

## Reference release

The following guides describe the previous deployment. For its build files,
screenshots and tests, use the [reference tree](https://github.com/lklehnert/zentrale/tree/a6c75e731753cf23e9c98d5a0cbdf617ddfa966c).

| Guide                                                | What you'll find                                               |
| ---------------------------------------------------- | -------------------------------------------------------------- |
| [Getting started](getting-started.md)                | Build, first project, authentication, and server configuration |
| [Machines and pools](machines.md)                    | SSH identities, YAML, shared workspaces, storage, and quota    |
| [Web app previews](preview.md)                       | Same-host HTTPS previews, localhost APIs, and hot reload       |
| [Agents and tools](agents.md)                        | Steering, queues, goals, approvals, jobs, and MCP              |
| [Model and Git connections](integrations.md)         | Provider accounts, repository access, and commits              |
| [Development](development.md)                        | Local workflow, architecture, tests, and live checks           |

## Engineering notes

- [Database operation and concurrency](database-latency.md): SQLite WAL, the
  shared connection pool, independent live queries and remote cleanup.
- [Remote daemon](remote-daemon.md): reconnecting processes, service restarts,
  installation identity, and project VMs on pool members.
- [Token and cache audit, November 2026](token-cache-audit.md) (German): recorded
  usage, comparison with Codex, changes, and remaining measurement gaps.
- [Codex efficiency follow-up, November 16](codex-efficiency.md#nachprüfung-vom-16-november-2026)
  (German): a real agent's consumption, bounded reviewer history, runtime state
  updates, checkpoint estimates and Code Mode deadlines.
