# Agents and tools

[← Documentation](README.md)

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
[technical sandbox boundaries](sandbox-and-editor.md) and the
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
See [Short chats](multiuser.md#short-chats).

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
