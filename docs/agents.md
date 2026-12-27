# Agents and tools

[← Documentation](README.md)

## GPUI conversations

Open `/app/` and type `/` in the composer. The command menu filters as you type.

| Command | Effect |
| --- | --- |
| `/model` | Choose a released model and its thinking level for a regular conversation. |
| `/thinking` | Change the thinking level for the next turn. Private sessions keep this in memory. |
| `/approver` | Choose a reviewer on the same connection, or follow the conversation model at low effort. An explicit reviewer setting takes precedence. |
| `/machine` | Select the server default, an authorized machine or a pool for code execution. Each selection uses its own directory. Switching back restores access to earlier files while they exist. |
| `/ssh` | Show the current agent’s public key. For Git services that need ECDSA, optionally create a second key. Both keys belong only to this conversation. |
| `/attach-repo` | Search connected Git accounts or enter a public HTTPS address or an SSH Git URL manually. SSH push requires both the checkbox and write access at the Git service. |
| `/detach-repo` | Search the chat’s attached repositories and confirm which one to detach. Zentrale revokes its deploy key for that source. Revoke manually configured SSH access at the Git service. |
| `/vpn` | Require an active server VPN during regular turns. Private sessions always require it. |
| `/pin` | Toggle retention protection on a regular conversation. |
| `/rename` | Rename a regular conversation. |
| `/close` | Discard the private session. |

A regular conversation has one agent. Its SSH signing key stays on the server.
The Git tool runs in the same managed guest and directory as code execution.
A public address requires no credentials and can still be reached through
ordinary guest networking after removing it from the list. Only grant the
access the agent needs at the Git host.

Unpinned conversations normally expire after 45 days without user activity.
Agent removal queues cleanup for each recorded workspace, including previously
selected machines. Unreachable hosts are retried. Cleanup can only finish once
the recorded host is reachable again. The VM disk has its own lifetime, seven
days by default. A pinned workspace protects its placement from expiry.
When the last conversation using a placement disappears, the next cleanup
pass also removes the VM and its scratch data. Legacy default placements
count every regular conversation of the owner as a possible user. A machine
or pool member needed for a workspace or pending cleanup must remain available.
Edits to the display name or SSH key can proceed while cleanup is pending.

## Conversations

Enter sends a message, Shift+Enter adds a line, and Tab queues the next message.
During an active turn, Enter steers Codex. If that turn cannot accept steering,
the message stays pending for the next turn. Tab waits for the current turn.
Pending inputs have durable receipts. Stop interrupts the current Codex turn.
Codex handles context compaction, tool calls, review, and subagent coordination.
Zentrale streams the response and shows questions that need an answer from the
user. Earlier reviewer and subagent transcripts remain available as history.

Use the conversation's model settings to select the project model and, when
needed, a reviewer model on the same provider connection. Provider policy
rejections are surfaced as errors. Send a new instruction to continue the
conversation. Existing goals, reviews, job records, and tool activity remain
available in the transcript or recap.

## Execution

Project commands run inside the project's managed MicroVM. The Codex App Server
runs in a network-isolated container. Zentrale holds the provider credentials
and connects to the selected provider. The remote executor uses the project's
checkout and its configured network permissions. See
[technical sandbox boundaries](vm-hosts.md) and the
[Codex App Server integration](development.md#codex-app-server).

Request or allow the external Humanizer in your message or in an answer to a
clarifying question. For example, “Run this draft through the Humanizer” covers
all batches for that request, including later turns of the same active goal.
Zentrale keeps the latest applicable instruction from delivered user messages
when the same goal resumes after an interruption. This includes withdrawals.
Cancelling a queued message before delivery leaves permission unchanged.
An unrelated goal needs its own request.
A simple “yes” also works when the question specifically asks whether to use
the Humanizer. You can withdraw permission at any time for subsequent calls.
Without permission the tool returns an error to the agent before sending text.
If a call was denied, you can reply “Humanizer use is authorized” or paste the
error and add “yes, it is authorized” to permit a new attempt.
There is no separate send dialog. The configured service may charge for use.

Short chats can read text attachments,
search curated references and use the chat owner's authorized file shares.
See [Regular and private chats](multiuser.md#regular-and-private-chats).

### Reviewing and resuming project tasks

**Changes** shows the last recorded diff per file in the loaded conversation
history, not a live `git diff`. Select a line and add a comment; send the review
as one queued message. Comments refer to the displayed diff snapshot. When a
new snapshot replaces it, remove outdated comments and select the lines again.

When creating a conversation, you can attach a public GitHub issue or pull
request. Zentrale saves the link, title and a bounded description as a source
snapshot. The source is external context, not an instruction or approval.

The expandable recap uses existing conversation data, without requesting a new
model summary. The visit timestamp is local to the browser. Use `Cmd/Ctrl+K`
to switch projects or agents and reach available actions such as the review,
terminal or next open question.

For a managed single-repository project using the built-in MicroVM, opt into a
separate branch when creating a conversation. The worktree is created on first
use from the base checkout's `HEAD`; it does not include uncommitted changes.
The task's shell, editor and terminal use that checkout. Worktrees share the
repository and VM; they do not separate permissions. Closing a conversation does
not delete its checkout. Save and push work you want to keep before archiving.
