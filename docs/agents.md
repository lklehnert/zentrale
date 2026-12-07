# Agents and tools

[← Documentation](README.md)

## Keep the conversation going

Projects can have several conversations and subagents. Enter sends a message,
Shift+Enter adds a line, and Tab queues the next message. Steering can cancel
model sampling. Started tools keep their receipts and a job or subagent wait
can return early to deliver new input. Queued messages wait until the current
request finishes.

Inputs are persisted before SSH setup or model execution. The UI shows connecting,
sandbox preparation, running, and interruption states. Closing the browser after
acceptance does not cancel work. A service restart reconnects to existing daemon-owned processes; unfinished
agent turns resume automatically on startup. Explicit stops, paused or
blocked goals, and completed work are not reopened. Running jobs reattach to their original resource and host. Missing resources or
changed daemon generations are reported without replaying commands. See
[Remote daemon](remote-daemon.md) for the 15-minute lease and restart limits.

Main agents can send independently reviewed guidance to their own direct children
using `steer_agent {agentId,id,text}`. A stable `id` makes retries idempotent.
Running children receive guidance at a safe tool-batch boundary; errored children
can resume. Parent guidance never grants permissions beyond the user's task.

Main agents can start a focused child with `spawn_agent` and use `wait_agent`
to wait for results. `explorer` and `reviewer` children have read-only tools.
When a parent needs several results together, `waitFor: "all"` can collect
them in one wait. `resume_agent` can continue an existing assignment after
the parent stopped it. A user pause waits for a user resume. See
[harness design](harness-design.md) for the API contracts.

Only main conversations accept user prompts. Subagent histories are read-only
for the user, with pause/resume controls; user API calls cannot submit/queue
prompts, answer a child's questions, or edit its delegated input/goal.
`question_ask` from a subagent notifies its main agent. The main agent's
`question_list` includes open questions from its direct children, and the reviewed
`question_answer {id,answer}` tool answers only those children in the same project.
Answers and their history events are saved atomically and retried idempotently.
They do not override a user pause or grant new authorization. When a decision
needs the user's approval, the main agent asks the user in its own conversation.

Responses stream alongside tool activity, file diffs, and jobs. The conversation
menu opens the independent approver's read-only history. **Stop** interrupts the
agent and its running jobs and MCP processes. Jobs can also be stopped separately.

Context is compacted automatically near the model's context limit. Empty or
oversized text summaries are regenerated with validation feedback, with at most
three attempts per fragment. Original history and the previous checkpoint stay
intact until every fragment succeeds. Summary requests count toward usage without
replacing the active conversation's token estimate.

Providers can decline a request under their own cyber policy, including
authorized work that merely looks like security research. Zentrale keeps the
conversation state in that case. A second model then condenses the history into a
handover — original task, user clarifications, verified results, open steps and
the authorized scope — and the worker continues the same task from it in a new
request. The provider checks that request again under its regular policy and may
decline it again, so a handover never overrides the provider's decision and is
limited to two attempts per user task. Afterwards the conversation waits for a new
message that clarifies goal and scope; any new message starts a fresh budget.

Administrators choose the handover model in the global settings. Without a
selection, the conversation's auto-approver model writes the handover; a configured
model that became unavailable falls back to it, so a removed provider does not
disable recovery. Pick a model from another provider than the worker's when that
provider is likely to decline such work. The inference diagnostics label these
requests as `policy_handover`.

## Goals and review

Each conversation has at most one unfinished goal. An agent can create it from
the user's task; the harness creates one if the agent proposes finishing without
one. Goals keep their scope across continuations and compaction. They never
authorize work beyond original user instructions.

Completed goals remain at their completion point in the conversation history.
Older messages load automatically when scrolling upward. Off-screen transcript
content is virtualized to keep long conversations responsive.

Agents request `complete`, `blocked`, or `paused` through `update_goal`. The
approver checks original requirements against tool evidence, jobs, subagents,
and the proposed answer. Missing work produces a next step and the agent
continues. Action approvals alone are not completion evidence.

An agent can supply a stable blocker identifier and its evidence. Work stops
when the independent audit confirms that same external dependency. Other
blockers require three consecutive matching audits. Resuming resets that audit.
Technical errors leave goals open. Pausing requires a user request; paused and
blocked work does not automatically resume after restart.

Environmental actions also receive independent review. The main agent does not
directly receive remote credentials or local filesystem access. Network access
is requested per action. Repeated file-read grants require a technical sandbox
and are bound to the complete file digest. Repository content, MCP output, and
assistant notes are evidence, not new permission. See
[technical sandbox boundaries](sandbox-and-editor.md).

## Working tools

Main agents and workers have `exec_command` and `harness`. Use `tool_search`
through `harness` to find actions such as `inspect_workspace`, `read_file`,
`apply_patch`, and `update_plan`. `inspect_workspace` batches up to eight
independent file ranges, searches or file listings in the sandbox. One review
covers the new results. An exact
observation already shared with the same agent can be reused during the turn
when the machine, sandbox and user instructions still match. File reads through
`read_file` default to 200 lines.
Use `apply_patch` to create, edit or remove files with a reviewed diff. To run
Python in the project, use `exec_command` with `python3` or the interpreter of
a virtual environment. `venv_create` and `venv_cleanup` still manage temporary
environments. The `container` action still checks runtime availability and
container cleanup options. Long model
outputs have bounded previews; `tool_output` retrieves exact omitted sections.
With `activity`, it also reads the agent's own saved inner Code Mode results.
`recordingTruncated` marks a stored preview whose omitted original data cannot
be recovered from that activity record.

`tool_search` discovers less common actions. `code_mode` combines tool calls in
JavaScript and returns selected findings in one model round. It has no direct
filesystem, network, or process API. Calls execute in invocation order, including
calls inside `Promise.all`; environmental calls remain independently reviewed.
The batch allows two minutes of JavaScript execution excluding tool waits, with
a ten-minute overall limit. Each tool retains its own deadline. Stopping the
agent cancels the batch and its inner calls; completed actions are never replayed.

## Background and interactive jobs

`exec_command` normally yields a job after ten seconds; `yield_time_ms` can adjust
that up to 30 seconds. `background:true` returns immediately. Commands continue
after the tool returns. `interactive:true` keeps stdin open; `tty:true` adds a
controlling terminal.

`write_stdin` sends input or polls that same job. Input, Ctrl+C, and EOF are
reviewed with the original privileges and recent state. Launch approval does
not grant blanket permission for later input. Empty polls only read output.

`job_poll` checks status immediately by default. Set `wait_time_ms` to wait
briefly, or use `ids` and `waitFor` to wait for any or all of up to eight jobs.
For a single job, set `output:true` to retrieve unread output (8,000 bytes by
default). Pass `nextCursor` as `cursor` to continue or use `tail:true` for
recent diagnostics. `write_stdin` can also return output from the interactive
job. Completed jobs appear on the next model turn without waking an idle agent.
Interrupted commands are not silently rerun. See
[multi-host jobs](machines.md#parallel-work-and-failover) for GPU placement.

## MCP servers

Agents can start MCP servers inside their remote sandbox or connect to loopback
HTTP/SSE endpoints there. Discover tools with `mcp_tools`, then use `mcp_call`.
Each actual call is reviewed with its schema and arguments. A server's
`readOnlyHint` does not grant permission.

Connections are agent-owned, limited to eight, and survive ordinary model rounds.
They close on disconnect, agent removal, stop, relevant failover, VM reset, or
service shutdown. HTTP/SSE servers need network permission for startup and
subsequent actions. Sampling, automatic model calls, elicitation, and access to
Zentrale's local files are not offered. Exact contracts are in
[tool help](../backend/agent/tool_help.go).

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
