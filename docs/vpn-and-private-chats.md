# Chat network and private workspaces

Choose **Kein VPN**, **VPN** or **Tor** for a chat. Zentrale uses the
chosen route for model calls, tools and the VM's network. Its own login
and control connections use the server's ordinary route.

## WireGuard

Import or replace the profile under **Administration → VPN**. It needs one
peer with a numeric endpoint, a DNS resolver and a default route for each
tunnel address family. Zentrale encrypts the saved profile and restores it
when the Compose network helper is ready. Managed WireGuard requires the
Compose start hook. Start the deployment through Compose so the hook runs.

An externally managed `wg0` can also be used. Set `ZENTRALE_VPN_DNS`
to a numeric resolver reachable through the tunnel. A protected chat's DNS
and data sockets bind to WireGuard and use its own routing table.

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
