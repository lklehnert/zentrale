# Hugging Face connection

## Design and official references

The integration supports both **browser OAuth** and a validated **user access
token**. Neither method sets an implicit global `HF_TOKEN` in VM commands.
Token login requires no OAuth app and supports repository-specific fine-grained
read or write scopes. Browser login uses an explicitly configured Hugging Face OAuth app:

- [User access tokens](https://huggingface.co/docs/hub/security-tokens)
- [Gated datasets](https://huggingface.co/docs/hub/datasets-gated)
- [OAuth and device flow](https://huggingface.co/docs/hub/oauth)
- [Downloading files](https://huggingface.co/docs/huggingface_hub/guides/download)

## Browser OAuth

1. Open **Settings → Hugging Face → Actions → Configure OAuth app**. The
   configuration opens in a modal;
   register an app at <https://huggingface.co/settings/applications/new>.
2. Register the exact callback URL displayed by Zentrale, including any preview
   or reverse-proxy prefix. See `integrations.md` for public-origin setup.
3. Enter the client ID. Public apps use PKCE without a secret; for a confidential
   app, disable **Public OAuth app without a client secret** and enter its secret.
   An empty secret retains the saved secret only for the same client ID. Save.
4. Select **Sign in with Hugging Face**, open the consent link and approve at
   Hugging Face. The callback submits the grant using the initiating Zentrale
   session. Return to the original settings page after confirmation.

By default Zentrale requests `openid profile read-repos gated-repos`: profile identity,
read access to personal private repositories, and public gated repositories
which the user has already been permitted to access. Select organization access
explicitly on Hugging Face's consent screen. OAuth is not repository-specific;
use a fine-grained token below when narrower access is needed. For OAuth uploads,
enable **Allow dataset uploads**, allow `write-repos` and `contribute-repos` in
the Hugging Face app, and sign in again. Gated datasets require accepting the
dataset terms or requesting access on Hugging Face.

Authorization Code + PKCE S256 uses the shared same-origin, session-bound
callback. The one-time verifier is consumed before exchange and codes are never
retried after a lost response. App credentials, tokens and pending state share
one encrypted record. Identity comes from the fixed `/oauth/userinfo` endpoint,
not an unverified ID-token payload. Token/userinfo requests never follow redirects.

Before an authenticated Hub or Space request, expiring OAuth access is refreshed if Hugging Face
issued a refresh token; omitted rotated refresh tokens retain the previous one.
An expired grant without refresh capability or an `invalid_grant` requires a new
sign-in. Temporary network errors preserve the connection for retry. No
undocumented `offline_access` scope or ambient CLI/SDK credential is assumed.

Restarting or cancelling a pending sign-in does not disconnect the currently
connected account. Switching OAuth apps disconnects an OAuth account and cancels
its active transfers, but preserves an existing personal-token connection.
Clearing the client ID disables OAuth. Replacing either login method invalidates
older pending callbacks, so a late response cannot restore the previous account.

## Personal access token

1. Open **Settings → Hugging Face → Connect → Access Token** and follow the
   token-settings link in the dialog.
2. Scope the token to the dataset or Space you intend to use and the required read or write access.
3. Enter the token in the password field, **not in agent chat**. Zentrale checks
   the account with `whoami-v2`, stores the credential, then clears the input.
   Connected status records that validation, not a perpetual permission grant.

Choose **Manage → Access Token** to replace a token or switch from OAuth.
Closing the dialog discards unsaved token input.
**Actions → Disconnect** deletes the local account tokens and pending login and cancels
active Hub requests, but retains downloaded data and the OAuth app configuration.
It does not revoke a personal token or OAuth grant at Hugging Face; revoke these
there when appropriate.
An old pending login cannot reconnect the account after disconnect/replacement.

## Codex dataset tools

- `huggingface_dataset_files` lists files in a dataset revision, with optional
  directory, recursive traversal and cursor.
- `huggingface_dataset_download` downloads one dataset file. In projects the
  destination is a new path in the active MicroVM workspace (up to 2 GiB).
  In short chats it is an attachment name (up to 25 MiB).
- `huggingface_dataset_publish` commits one file to a dataset branch. Provide a
  workspace path or a short-chat attachment ID as the source, plus the dataset
  ID and file path. Set `create_private` to create a new private dataset. The
  tool uses the [official Hub client](https://huggingface.co/docs/huggingface_hub/guides/upload)
  for uploads and returns the Hub commit URL.

Codex loads the tools over a local MCP connection when the project or chat
owner has connected a Hugging Face account, including in resumed chats. That
owner approves each request. The upload confirmation shows the exact destination, byte count and SHA-256 of the staged source. A commit to an
existing repository can replace a file and is visible according to that
repository's settings. If private creation succeeds but the upload fails,
the empty repository remains available for a subsequent upload.

Downloads flow through Zentrale. The project MicroVM receives only the data
stream and verifies it before creating the destination file. Uploads stage
the file on Zentrale and remove the temporary copy when the request finishes.

## Credential storage and backups

HF credentials use the separate `credential_records` table, **not JSON
resources/settings**. AES-256-GCM with independent random nonces encrypts each
record and authenticates its name. No resource/GraphQL/model query returns that
table or its key. Public API fields contain only connection metadata.

For a persistent database the key is a private, non-symlink 32-byte file named
`<resolved-database-path>.credentials.key`, created atomically with mode `0600`.
**Back up and restore this file together with an application-consistent database
backup**, keeping both private. Do not arbitrarily copy a live database/WAL or
commit the key to Git. If encrypted records exist and their key cannot be loaded
after restart, reads fail closed instead of generating a replacement key and
silently losing credentials. An in-memory test database uses an in-memory key.

Encryption protects a database copy without its separate key and prevents
generic resource access to credentials. It is not an HSM and does not protect
against someone controlling the application process or stealing both files.
Existing unrelated credential implementations are not silently migrated by
this integration.
