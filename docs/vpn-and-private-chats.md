# Outgoing VPN and private short chats

## Deploy a full tunnel

Use [ghcr-compose-vpn.yaml](../ghcr-compose-vpn.yaml) in place of the ordinary
[Compose file](../ghcr-compose.yaml). Both files expect matching backend and
worker images, a Linux host with `/dev/kvm`, and `KVM_GID` set to the device's
numeric group. Keep the same Compose project name and data volume on upgrades.
Carry over your origin, OIDC, CA mounts and other site settings. The examples
expect a reverse proxy forwarding HTTP and WebSocket upgrades to port 8080.

1. Enable kernel WireGuard and nftables on the Docker host. Keep the host's
   default route unchanged. Only the backend container needs `NET_ADMIN`
   during bootstrap. The launcher drops capabilities and switches to UID 10001
   before starting Zentrale.
2. Put a WireGuard profile outside the repository on the Docker host, owned by
   root with mode `0600`. Set `WIREGUARD_CONFIG` to the absolute file path.
   Supply one `[Interface]` with `PrivateKey`, `Address` and `DNS`, and one
   `[Peer]` with `PublicKey`, a numeric `Endpoint` including port, and
   `AllowedIPs = 0.0.0.0/0` for IPv4. For dual stack include an IPv6 interface
   address, `::/0` and enable IPv6 on the Docker network. Use comma-separated
   lists and a DNS server reachable through the tunnel. A provider-supplied
   `PresharedKey` is supported. Hostname endpoints, split routes, scripts and
   DNS search domains are rejected. No OpenVPN client is included.
3. Run `docker compose -f ghcr-compose-vpn.yaml up -d`. A malformed profile or
   failed firewall setup prevents the backend from starting. Verify the route
   with `docker compose -f ghcr-compose-vpn.yaml exec zentrale ip route get 192.0.2.1`.
   Expect `wg0`. Check `wg show wg0 latest-handshakes` inside the container
   after a request. A working UI alone does not demonstrate a working tunnel.

The firewall allows loopback, the tunnel, marked WireGuard packets, IPv6
neighbor discovery and replies to incoming web connections. It blocks Docker's
embedded DNS and drops other outbound traffic if the tunnel fails. Routes cover
LAN destinations too, including SSH targets, internal OIDC and provider endpoints.
Ensure these are reachable from the VPN. To access a LAN share directly, select
**Connect to this share directly without the VPN** in that share's settings.
The separate `share-dialer` container resolves and opens only the requested TCP
connection over its normal Docker network. DomainShare, WebDAV, SFTP and SMB
use this option. An unavailable dialer fails the request. The socket grants
outbound TCP access, so keep it private to the two services. The regular Compose
file has no tunnel and no dialer.

The Codex App Server has only loopback in its worker. Zentrale connects to the
configured model and search providers. VM commands can use the network for
`curl`, `pip`, `uv`, `cargo` and similar tasks. This also applies to projects
without Git sources. The guest `exec-server` uses stdio with analytics, feedback
and telemetry exporters disabled. Commands can transmit data themselves. Local
short-chat VMs use the backend's network through QEMU user networking. Remote
VMs use their own host's egress. Zentrale never proxies their internet traffic
back through the local VPN. The SSH connection to the remote host still originates
from Zentrale and follows its tunnel.

## Enable private chats

In **Admin settings → Short chats → Configure private chats**, explicitly choose
a shared model. Select search off, Tinfoil or Parallel and supply a separate key
for enabled search. There is no automatic provider fallback. Choose a verified
TEE model if required. The private mode itself makes no claim about provider
retention. Accounts with monthly cost or token limits cannot use an unmetered
session. Only the administrator's configuration and credentials persist.

Open **Private short chat** in a new chat. The browser keeps messages in memory
and uses a dedicated authenticated WebSocket. Closing it, navigating away,
losing the connection, stopping the backend or 30 minutes without user input
discards the session. Model output and heartbeats do not renew it. Interrupted
regular chats and project conversations can resume. Private chats have no
recovery record, saved draft, transcript, usage history or persistent attachments.

Both containers require disabled swap or a cgroup v2 `memory.swap.max` of zero.
On swap-enabled Docker hosts, set equal `mem_limit` and `memswap_limit` values
for each service, sized for your workload. Keep core dumps disabled. The Compose
files mount shared `/private-ipc` and worker `/tmp` on tmpfs. Code runs on demand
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
