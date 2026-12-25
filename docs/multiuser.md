# Multi-user operation

## Settings and permissions

Personal settings contain Git/platform connections and the account's commit
identity. A project's override takes precedence over its owner's identity. The
legacy installation identity belongs to the initial account; other users set
their own, even when editing projects that already exist.

Administrators release provider/model pairs. Each model has a default thinking
level. Users can choose another supported level in the conversation. Unless
configured separately, the auto-approver uses the conversation model with low
effort. Provider-level restrictions apply to all selections. A revoked model
can still appear in old messages but cannot be used for new inference.

A regular conversation can use a personal machine or pool, or a global one
granted under **Admin settings → Users → Machine access**. Choose the target
with `/machine`. A machine grant never grants access to someone else's conversation.
Removing a grant prevents new assignments to that machine.

New work starts in a conversation. Shared workspaces come only from an import.
Their owners can manage them and move them to eligible targets. The API
requires an existing workspace even for administrators.
Access to a shared disk requires permission on every conversation on that disk.
The old per-account creation flag is retained only in migration history.

Make a backup of the database and its credential key before upgrading an existing installation. Existing projects, Git connections, and commit identity remain with the initial administrator. Existing single-user passwords still work; sign in again as `admin`. Old session cookies are not reused.

Zentrale issues its own revocable session JWTs. They expire after seven days in password mode and after four hours in OIDC mode. The signing key is generated once per installation and encrypted in the database with the existing credential key. Restarts preserve active sessions. The first upgrade from earlier opaque session tokens requires a new login; accounts and credentials are unchanged.

## Sign-in and administration

Use either password login or OpenID Connect, not both. On a fresh password installation, the account created during setup is the administrator. `LOGIN_ARGON2ID` can seed that account as `admin` instead.

For a fresh OIDC installation, configure these environment variables and register the callback with the identity provider:

```sh
ZENTRALE_OIDC_ISSUER=https://login.example.org/realms/team
ZENTRALE_OIDC_CLIENT_ID=zentrale
ZENTRALE_OIDC_CLIENT_SECRET=…
ZENTRALE_OIDC_REDIRECT_URL=https://zentrale.example.org/auth/oidc/callback
```

If your internal issuer is unreachable through WireGuard, configure
[direct OIDC](vpn-and-private-chats.md#direct-oidc) before enabling the VPN.

Sign in before opening the installation to other users. The first verified identity becomes the administrator. After bootstrap, the first successful login from each new identity creates a regular account. Zentrale matches sign-ins using the configured issuer and the OIDC subject (`sub`). Automatic enrollment uses a valid, available `preferred_username` from the provider. Zentrale generates a local username when the claim is missing, invalid, or already in use. Administrators can still pre-enroll accounts with a verified username and OIDC subject. An initialized database cannot switch authentication mode or OIDC issuer without an explicit migration.

Administrators manage accounts, machine grants, provider/model availability, and monthly UTC token and USD budgets in **Admin settings**. A limit of zero means unlimited. Usage is recorded separately for uncached input, cached input, cache writes, and output. The admin-only **Usage** page shows shared providers and distinguishes known charges from estimates and missing pricing. Hover a segment or focus it with the keyboard to see its value. Usage from personal providers still counts toward budgets. Project activity counts toward the creator's budget, even when a member ran it. Budget enforcement uses reported or estimated model usage; it does not cap charges that happen outside Zentrale.

## Short chats

A regular chat belongs to one account and can attach multiple repositories with `/add-repo`. The classic interface calls these short chats. They persist until expiry or deletion. Private conversations stay in memory and require a VPN. Persistent goals, subagent delegation, and slash commands such as `/side` are available only in projects. Attachment uploads are accepted on Zentrale itself (up to 30 files per message, 25 MiB each and 100 MiB total). Web lookup and reading text from attachments or shares do not boot a VM. The optional Humanizer uses the global setting.

Short chat memory is enabled by default. Manage it under **Personal settings → Short chat memories**. For example, say “Remember that I prefer short answers with a summary first.” Short chats can save a brief excerpt of a preference you state or suggest a reusable lesson from work they verified. Accept a lesson in settings to make it available to later chats. You can also add, edit or delete entries yourself. The store holds up to 24 entries and 4 KiB of text. It is private to your account and stays separate from project agents and short-chat retention.

Enabled memories are sent as background context to the model selected for the short chat. Switching memory off keeps the entries available in settings and stops including them in future model requests. A deletion removes the entry from future recall. Existing chat transcripts may still contain the original message or the tool call that saved it.

In **Admin settings → Short chats**, administrators can add system instructions for all short chats and maintain a shared knowledge base. Upload PDF files with selectable text, UTF-8 Markdown, or UTF-8 text files up to 25 MiB each. Zentrale stores the originals and indexes their text. Short chats can look up relevant passages without booting a VM and cite PDF page numbers when available. Every signed-in user can use these references. Install `pdftotext` from Poppler for standalone deployments. The container image includes it.

### Short chats by email

Configure a dedicated mailbox in **Admin settings → Chat → Short chats by email**. The mailbox is disabled until an administrator enables it. Zentrale polls the selected folder about every 20 seconds and can pick up existing messages. It leaves the mailbox items in place and keeps a local receipt for each item it has processed or discarded.

| Setting | Configuration |
| --- | --- |
| IMAP | TLS with `host:port` (usually `993`), username and password. Leave the folder blank for `INBOX`. |
| POP3 | TLS with `host:port` (usually `995`), username and password. The server must support `UIDL`. |
| JMAP | HTTPS session URL, such as `https://mail.example.org/.well-known/jmap`. Use a username and password for Basic authentication or leave the username blank and enter a bearer token. The API and download URLs must share the session URL's origin. Leave the folder blank for the primary account's inbox or enter a unique mailbox name or ID. |
| Replies | SMTP with implicit TLS or mandatory STARTTLS, a permitted sender address, and credentials if the relay requires SMTP AUTH PLAIN. |

Set the **Trusted authentication service ID** to the `authserv-id` of the receiving server that performs both checks. Configure that server to strip externally supplied `Authentication-Results` claiming its ID and add its own results before delivery. Only allow the verified delivery path to place messages in this mailbox. Clients or shared users with permission to append or import raw mail could bypass the receiving server's checks. See [RFC 8601, Trust Boundary](https://www.rfc-editor.org/rfc/rfc8601.html#section-1.2).

Zentrale requires `spf=pass` for `smtp.mailfrom` and `dkim=pass` for the signing domain. Both domains must exactly match the `From` domain. DKIM must cover the entire body. A typical result is `Authentication-Results: mx.example.net; spf=pass smtp.mailfrom=alice@example.org; dkim=pass header.d=example.org`. Missing, ambiguous, or failed authentication is discarded without opening a chat or sending a reply. Forwarded mail can fail these checks. Automatic replies and mailing-list mail are also skipped.

Allow only exact sender domains whose mail systems enforce who can use each individual address. SPF and DKIM authenticate domains. By default, `alice@example.org` maps to the active Zentrale account `alice`, and the same local part in another allowed domain maps to that same account. Add `alice.work@example.org = alice` to override the mapping for a full address. Enable **Only allow explicitly mapped addresses** to disable the local-part fallback. Replies go to the authenticated `From` address.

The chat appears in the account's private history. Incoming attachments and files delivered with the reply each have a 25 MiB combined limit. The SMTP relay can impose a lower limit. Uploaded files enter the chat as ordinary attachments. Delivered files that exceed the outgoing limit remain available in the chat. The reply is tied to the original turn. Steering that turn or responding to an interactive request from the web suppresses its email reply. Zentrale retries confirmed temporary SMTP failures. If the service restarts mid-send or loses the relay connection while awaiting acknowledgement, it records the outcome as uncertain and avoids sending a duplicate.

Use the pencil at the top of the sidebar to start a chat. The **Conversations** icon opens private chat history and pins; the **Projects** icon opens the project list, with conversations nested under each expandable project. Personal and admin settings remain in their own pop-up menus at the bottom. The first message supplies the chat title. Short chats use the same provider caching integration as projects, with a separate cache key for each conversation and a smaller system prompt. Cache hits still depend on the provider, the model, and how much context is reused.

Codex manages the context window. The transcript and uploaded attachments remain available in Zentrale.

Admins can select [Parallel or Tinfoil for web search and page retrieval](integrations.md#web-search-and-page-retrieval) under **Admin settings → Chat**. A dedicated service handles both tools exclusively from the next turn.

In the default **Automatic** mode, project chats and short chats prefer web tools offered by the configured provider endpoint. ChatGPT Codex uses `web.run`. The official OpenAI API uses Codex's native search and page opening. On the official OpenRouter endpoint, OpenRouter runs both `openrouter:web_search` and `openrouter:web_fetch` in the model request.

OpenCode, LiteLLM and other custom Responses endpoints use Zentrale's public web tools by default. LiteLLM support depends on its proxy and upstream configuration. Command Code's own web tools belong to its client, and the current Codex integration requires a Responses-compatible model endpoint.

Zentrale's fallback searches Yahoo through the container's DDGS runtime and reads public HTTP(S) pages from the Zentrale server. Set `ZENTRALE_BRAVE_SEARCH_API_KEY` to query Brave when Yahoo fails or returns no relevant results. Outside the container, set `ZENTRALE_DDGS_PYTHON` to the absolute Python executable in a virtual environment with `ddgs` installed. Brave also works on its own.

Start with unquoted keywords, including names. To distinguish namesakes, add a known detail or a domain such as `site:example.org`. The tools send keywords without quotes by default and list results with the preferred phrase first when available. Use `exact: true` and enclose the requested wording in double quotes to require the phrase in the result title or snippet.

Without a Brave key, a keyword search with one `site:` restriction can also surface relevant links from the site's public homepage. For an explicitly exact query, Yahoo can retry once with relaxed provider terms and filter the candidates against the requested phrase. A search uses at most one fallback and keeps its site restrictions. An empty result from a provider leaves the question open. Reading a result is a separate request.

Under **Admin settings → Short chats**, choose how long chats and existing VM workspaces are kept. Unpinned chats are deleted after **45 days** by default, counting from creation or the most recent user message. A new user message restarts the full period. Pins prevent automatic deletion. When a pin is removed, the chat keeps whichever expires later: its existing deadline or half the configured period from unpinning. Deleting a chat removes its transcript, attachments, and temporary working files. Detached usage statistics are retained.

Choose a local or global MicroVM target under **Admin settings → Short chats**.
Codex starts the MicroVM when it first calls `run_code`. Text replies, web
lookup and file-share tools run on Zentrale. Commands can access the VM network and run in an isolated
workspace for the chat. The working directory persists across calls, and
`deliver_file` turns generated files into chat attachments. Existing workspaces
stay pinned to their configured target until their VM lifetime expires.
Files already attached to a chat remain available until the chat is deleted.

Editing a message or branching from it copies the short chat's current working
files into a separate directory before the new chat starts. This includes files
created after the selected message. Changes in either chat leave the other
copy intact. Both copies follow the original VM's expiry date.

For temporary conversations, see [private chat setup and limits](vpn-and-private-chats.md#enable-private-chats).

## File shares

Administrators can configure read-only SMB, SFTP, and WebDAV shares for short chats. Endpoints take the form `smb://host/share`, `sftp://host:22`, or `https://host/dav`; SFTP configuration also requires the expected SHA-256 host key fingerprint. Prefer HTTPS for WebDAV; HTTP sends credentials and data without transport encryption. Use a dedicated service account with the smallest useful permissions.

Under **Admin settings → File shares**, choose **All users** or **Selected users** for each share. Existing shares remain available to all users until restricted. **Check connection** lists the root using the current draft without saving it. For shares with a per-user view, select an eligible account to test. A successful check with no visible entries is different from a connection or permissions error; the check does not verify the contents of individual files or the search index.

Use `users/{username}` as the root to give each user their own view. The placeholder must be an entire path segment and uses the Zentrale username, not the service account. A fixed root gives authorized chat users the same view. WebDAV servers must enforce their own filesystem containment and must not expose symlinks across user roots. Zentrale lists directories and reads UTF-8 text on the server without starting a VM or giving the model the share credentials. Shares are not available in projects.

For [DomainShare](https://github.com/stuck-lehnert/domainshare/blob/master/docs/agent-api.md), choose **DomainShare** in the same settings, enter the instance's HTTPS address and an agent token issued for the intended AD accounts. The Zentrale account name must be the corresponding AD `sAMAccountName`; use this connector only when administrators or your identity provider control and verify that mapping. Leave root and service username unset. Zentrale sends the chat owner's account name on each request and DomainShare enforces the current AD permissions. Directory browsing, UTF-8 file reads, and DomainShare's filename/full-text search with indexed text reads all run without a VM. The token is encrypted at rest, not returned to the UI or agent, and must be re-entered when changing the endpoint.

Short chats use file shares when the current request calls for a particular internal source or the user requests share access. For example, ask: “Search the Team Documents share for the travel policy and summarize it.” The model can discover the shares available to the chat owner by name. `share_download` imports an original file up to 16 MiB as a chat attachment without starting a VM. A later `run_code` call can pass that attachment ID to process the file in the MicroVM. Zentrale checks access on each list, search, read, and download. For DomainShare, both the Zentrale grant and the DomainShare token/AD permissions must allow access. Removing a grant does not remove copies already included in chat history.

## Sharing conversations and managing older workspaces

Open a conversation in an existing shared workspace and use `/share` or
**Share conversation**. **Read only** shares just that transcript. Select
**Read all related chats** to include the other current conversations.
**Edit all related chats** also permits commands in the shared directory and
extends to new chats on that disk while every chat grants this person edit access.
You can revoke one chat or all related chats. Once access to any chat is lost,
the shared terminal and editor are unavailable to that person. Invitations
on empty workspaces expire during migration. Private sessions and personal
standalone chats cannot be shared through this dialog.

Repository selection uses the current user's Git connections. A project's Git and Hugging Face access remains tied to its creator. Setting an emoji makes a project easier to spot in the sidebar; drag the handle to change the active projects' order.

Use managed workspaces and built-in MicroVM targets for projects owned by additional accounts or shared with members. Legacy host and bubblewrap modes do not isolate users from the host filesystem. Such projects remain viewable, but remote execution does not fall back to those modes.

Archiving preserves the conversation history in a separate sidebar list and removes Zentrale-managed remote project workspaces, storage, and VM state. Close editors and terminals first, and save and push the work you intend to keep. Zentrale checks Git worktrees for changes, untracked files and stashes. By default, commits reachable from HEAD, local branches and tags must be reachable from local remote-tracking refs. The check runs offline and cannot verify availability on the Git server.

For an ignored Lake checkout under `.lake/packages`, Zentrale also accepts the exact revision pinned in the enclosing project's committed `lake-manifest.json` when the package name and HTTPS origin match. Local branches still need to be covered by the pin or remote-tracking refs. Clones may include old release tags outside that history. Zentrale treats those as imported only if a HEAD reflog is available and the extra commits are absent from local reflogs. Reflogs can expire, so push any work you want to keep on a branch before archiving.

Ignored files and files outside Git are removed with the managed workspace. Interrupted cleanup can be retried from the archive action. Unmanaged workspaces and unsupported sandbox setups cannot be archived safely by Zentrale.
