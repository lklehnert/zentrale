# Chat network and private workspaces

Choose **Kein VPN**, **VPN** or **Tor** for a chat. Zentrale uses the
chosen route for model calls, tools and the VM's network. Its own login
and control connections use the server's ordinary route.

## WireGuard

Configure an existing `wg0` interface and set `ZENTRALE_VPN_DNS` to a
numeric DNS address reachable through it. The interface needs routes for
the destination address families. In the single-container deployment,
you can also mount a root-owned, root-readable WireGuard profile at
`/run/secrets/wg.conf` and set `user: "0:0"` for the entrypoint. The
Compose capabilities allow it to configure the interface before dropping
privileges. The profile must declare a numeric endpoint and a tunnel DNS
server. A profile loaded this way gives `wg0` its own routing table.
Requests bound to the tunnel and replies from its addresses use that table.

Each protected VM has an isolated network adapter connected to its relay.
Remote machines need SSH stream-local forwarding enabled for the worker
account. Host keys are checked before the relay or the agent connects.

## Tor

Zentrale starts Tor on demand. A protected guest forwards TCP connections
by hostname to its Tor circuit. DNS for those destinations is resolved by
Tor. Other UDP protocols are unavailable. WireGuard and Tor both require
their configured route to be reachable.

## Private chats

Release a model and select it under **Private Chats**. A private chat uses
VPN or Tor. The browser connection owns its transcript, tool activity,
SSH identity and workspace. Closing the chat or reaching 30 minutes
without input discards them. Steering and cancellation apply immediately
to the active request.
Use `/web` to enable the same configured web search for this session. Its
queries use the selected route. A new private session starts with search off.
A message explicitly requesting the Humanizer enables it for that turn.
The requested passages go to the configured Humanizer over the chat route.
Use `/add-repo` to give the agent a Git URL for the session. For an SSH
repository, manage access using the temporary public key shown by `/ssh`.

The standard Compose deployment sets a RAM-only workspace mount at
`/zentrale-private`. Local guests need an x86-64 Linux host with `/dev/kvm`
and memory swapping disabled for the service and its children. The clean
Fedora image is reused across chats, while files in private workspaces
live only for that browser session. Select a machine or pool when one is
available. For a remote machine, an SSH lease owns the workspace in
`/dev/shm`. The worker refuses private sessions when swap is enabled.
Standalone local workers also use `/dev/shm` when the dedicated mount is
absent.

The selected model provider receives the inputs needed for inference.
Provider retention and activity visible at external services are governed
by those services.
