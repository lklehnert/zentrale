# Outgoing VPN and private short chats

## Configure WireGuard

Use the [single-container deployment](getting-started.md#docker) and the
[standard Compose file](../ghcr-compose.yaml). The Docker host must support
Linux network namespaces, WireGuard, nftables and policy routing. The container
needs its own network namespace. The host's routes stay unchanged. Local KVM
needs `/dev/kvm` and its numeric group in `KVM_GID`.

1. Open **Admin settings → VPN → Import profile** over HTTPS. Upload a `.conf`
   file or paste its text (up to 16 KiB). Supply one `[Interface]` with
   `PrivateKey`, `Address` and `DNS`, and one `[Peer]` with `PublicKey`, a
   numeric `Endpoint` including port, and `AllowedIPs = 0.0.0.0/0` for IPv4.
   For dual stack include an IPv6 address and `::/0`. Use comma-separated
   lists and reachable tunnel DNS servers. Provider-supplied `PresharedKey`,
   `ListenPort`, `MTU` and `PersistentKeepalive` are supported. Hostname
   endpoints, scripts, split routes and DNS search domains are rejected.
2. **Test connection** checks for an authenticated handshake. It leaves the
   existing routes and DNS in place. A handshake cannot establish whether
   private OIDC, SSH, DNS or provider endpoints will be reachable. Verify
   this before enabling the tunnel, especially for OIDC-only deployments.
   For an internal sign-in service, see [Direct OIDC](#direct-oidc).
   **Save only** stores an inactive profile. Outbound traffic stays direct
   until you explicitly enable the VPN.
3. **Enable VPN** verifies the peer and installs a kill switch before switching
   routes and DNS. **Replace profile** tests a new profile before cutover. A
   failed handshake preserves the existing settings. If setup fails after
   cutover starts, Zentrale tries to restore the previous tunnel and keeps the
   firewall in place. **Refresh status** shows the last observed handshake.
   A configured interface alone does not demonstrate current connectivity.
4. **Disable VPN** explicitly restores normal routes and DNS, then removes the
   kill switch. You can delete the stored profile once disabled.

The backend encrypts the saved profile using the credential store. Protect the
entire data volume including its adjacent key file. The API returns endpoint,
addresses, DNS and status only. The controller receives configuration on an
inherited Unix socket, passes keys to `wg` on stdin and accepts no hooks.
On restart Zentrale applies an enabled policy before OIDC discovery or agent
recovery. Failure to restore that policy stops startup. A down peer can block
OIDC startup. Recover by restoring the peer or a known-good volume backup.

**Upgrading an existing VPN deployment.** Keep the original root-owned mode
`0600` profile mounted read-only at `/run/secrets/wg.conf` if the old policy
must apply from the first packet. Use the new image entrypoint and remove old
sidecars. A mounted profile takes precedence and locks the UI. Removing that
mount without an active stored profile permits direct egress on restart.
Migrate during a maintenance window with an upstream egress restriction if
continuous protection is required. Fresh installs need no profile mount.

The firewall accepts loopback, the tunnel, marked WireGuard packets, IPv6
neighbor discovery, replies to inbound web connections and the dedicated share
dialer's sockets. It blocks Docker's embedded DNS for ordinary processes and
drops other outbound traffic if the tunnel fails. Routes cover LAN destinations.
Select **Connect to this share directly without the VPN** on an individual
DomainShare, WebDAV, SFTP or SMB share to opt out. The dialer runs as UID 10002
in its own filesystem with the original Docker resolver. It opens TCP sockets
for those requests through the main routing table. An unavailable dialer fails
the request. Keep the dialer socket private to Zentrale.

### Direct OIDC

If the VPN cannot reach an internal identity provider, set
`ZENTRALE_OIDC_DIRECT=true` on the Zentrale service and recreate the container
before enabling the tunnel. Verify sign-in and restart with the VPN active.
The default is `false`.

This setting sends discovery, authorization code exchange and signing key
requests through the isolated dialer using the original DNS and route. The
issuer must use HTTPS. The token and JWKS endpoints must use the same host
and port as the issuer. Certificate and issuer checks still apply. The
browser handles the authorization URL separately. A failed direct connection
stops the request without switching routes. Model requests, VM traffic and
other destinations retain their existing routing policies.

### VM routing and the isolated worker

The Codex App Server has only loopback in its worker. Zentrale connects to the
configured model and search providers. VM commands can use the network for
`curl`, `pip`, `uv`, `cargo` and similar tasks. This also applies to projects
without Git sources. The guest `exec-server` uses stdio with analytics, feedback
and telemetry exporters disabled. Commands can transmit data themselves. Local
short-chat VMs use the backend's network through QEMU user networking. Remote
VMs use their own host's egress. Zentrale never proxies their internet traffic
back through the local VPN. The SSH connection to the remote host still originates
from Zentrale and follows its tunnel.

## Require VPN for a conversation

The GPUI `/vpn` checkbox makes an active WireGuard tunnel a prerequisite for
a regular turn. Protected turns and private sockets hold the kill-switch
policy until they finish. During this time the controller rejects changes
that would disable or replace the tunnel. Unchecked conversations inherit
the server route. This control does not set up an independent tunnel or
reroute a remote machine. Explicit direct OIDC and share routes still apply.

## Enable private chats

Enable WireGuard and verify its status before starting a private session.
In **Admin settings → Short chats → Configure private chats**, explicitly choose
a shared model. Select search off, Tinfoil or Parallel and supply a separate key
for enabled search. There is no automatic provider fallback. Choose a verified
TEE model if required. The private mode itself makes no claim about provider
retention. Accounts with monthly cost or token limits cannot use an unmetered
session. Only the administrator's configuration and credentials persist.

Open **Private short chat** in a new chat. The browser keeps messages in memory
and uses a dedicated authenticated WebSocket. Closing it, navigating away,
losing the connection, stopping the backend or 30 minutes without user input
discards the session. Model output, retry waits and heartbeats do not renew it.
Temporary failures use the regular backoff within the live session. Stopping
a turn cancels its retry, and losing the private thread ends the session.
Only regular conversations can recover after a restart. A private socket keeps
tool activity and steering acknowledgements only until the session ends.
The GPUI client can adjust thinking and request a session-specific SSH public
key. When local VM execution is enabled it can also add and remove repositories.
The key, learned host keys and grants are held in memory. Revoke the public
key at the external service separately. Private sessions have no recovery
record, saved draft, stored transcript, usage history or persistent attachments.

Private chats require disabled swap or a cgroup v2 `memory.swap.max` of zero.
Compose sets equal memory and swap limits (`ZENTRALE_RAM_LIMIT`, default 12 GiB
for the whole container) and disables core dumps. Size this for your workload.
The IPC directory and the worker's private `/tmp` use tmpfs. Code runs on demand
when short-chat execution is enabled. Each private session uses a fresh **local**
KVM guest, even when regular chats use a pool. Its workspace, scratch directory,
mailboxes and overlay live on `/zentrale-private` (4 GiB shared tmpfs ceiling).
Only clean installation assets are cached on disk. Missing prerequisites cause
the private operation to fail without falling back to durable storage.

RAM-only storage is scoped to Zentrale. Providers, shell destinations, VPN and
DNS operators, browser extensions, downloads, system snapshots and infrastructure
logs can retain data or metadata. Disable request and frame capture at proxies.
The application cannot guarantee forensic erasure outside its control.

See [WireGuard routing](https://www.wireguard.com/netns/),
[Compose networking](https://docs.docker.com/reference/compose-file/services/#network_mode)
and [Docker tmpfs limitations](https://docs.docker.com/engine/storage/tmpfs/).
