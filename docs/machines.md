# Machines and pools

[← Documentation](README.md)

## Set up a machine

Open **Settings → Personal → Machines** for your own targets. Administrators
can switch to **Administration** to manage shared targets. Each scope has
one YAML document for all standalone machines and jump hosts. Each pool
has its own document under **Pools**. The editor preserves YAML comments
and rejects stale revisions.

1. Open the machine YAML editor. Replace the sample hostnames and users below.
   Replace each placeholder with a verified host public key from the server
   operator. You can omit `known_hosts` while preparing a new entry. Connections
   require a trusted host key or certificate authority.
2. Save the document. Copy **one** public login key per machine into that
   account's `~/.ssh/authorized_keys`. Use the hybrid ML-DSA-44 + Ed25519
   key where supported or the compatible ECDSA key. Private keys are stored
   encrypted on the server. Keep private keys out of the YAML.
3. Use **Check connection** on the machine row. Check the gateway separately
   if a route fails. The connection check runs a short SSH command and
   checks the worker on execution hosts.

```yaml
machines:
  - id: gateway
    name: Bastion
    host: gateway.example.org
    port: 2222
    user: jump
    jump_host_only: true
    known_hosts: |
      [gateway.example.org]:2222 ssh-ed25519 REPLACE_WITH_VERIFIED_KEY
  - id: worker
    host: worker.internal
    user: developer
    jumps: [gateway]
    known_hosts: |
      worker.internal ssh-ed25519 REPLACE_WITH_VERIFIED_KEY
```

The default port is 22 and the default name is the ID. List jumps in
connection order, e.g. `jumps: [edge, bastion]`. Each hop must be a direct
machine in the same scope and uses its own login and host keys. Set
`jump_host_only: true` to exclude a gateway from execution targets and pools.
Execution targets use the [MicroVM worker](vm-hosts.md).

## Set up a pool

A pool gets its own two login keys. Install one on every member, even if
you already use a member as a standalone machine. A connection through
a gateway still uses the gateway's own login. The pool check displays
each member's result as it arrives.

Reference existing machines with `member_ids`. Without a pool policy
each member uses its own host trust. A pool-level `known_hosts` block takes
precedence over the separate machine documents.

```yaml
id: training
name: Training
member_ids: [worker]
known_hosts: |
  @cert-authority *.internal ssh-ed25519 REPLACE_WITH_VERIFIED_CA_KEY
```

Alternatively, declare members inline with `machines`. The following pool
trusts a CA for one domain and pins an individual host outside that domain.
Inline members can reference jump hosts from the machine document.

```yaml
id: build
name: Build workers
known_hosts: |
  @cert-authority *.internal ssh-ed25519 REPLACE_WITH_VERIFIED_CA_KEY
machines:
  - id: first
    host: build.internal
    user: runner
    jumps: [gateway]
  - id: second
    host: build.example.org
    user: runner
    known_hosts: |
      build.example.org ssh-ed25519 REPLACE_WITH_VERIFIED_KEY
```

Each document accepts up to 128 entries and 96 KiB of YAML. Use OpenSSH
`known_hosts` records with the actual hostname, or `[host]:port` for a
nonstandard port. You can include multiple keys, `@cert-authority` and
`@revoked` records. Zentrale enables strict host key checking for each hop.

## Edit or remove targets

Keep IDs stable. Renaming a display name preserves both keys. When you
open an existing configuration, Zentrale reuses the previous login where
available and creates the missing key variant. An existing pool that used
individual logins can still try those logins for its original members.
Removing a member ends that fallback for it.

Saving a machine document replaces the list in that scope. If IDs disappear,
review the list of affected machines and save again to confirm. Removal
deletes the managed keys and detaches affected chats. Remote files and
`authorized_keys` entries remain on the host. Remove obsolete entries there.
Adding a deleted ID again creates new keys. Remove references in pools and
jump routes before deleting a machine. Reassign chats before changing an
endpoint they use.

## Storage and quota

Machines and pools can expose extra storage through the integrated VM runner:

```yaml
storage:
  - id: scratch
    path: /srv/scratch/developer
    shared: true
    description: Temporary data; keep important results elsewhere.
quota_command: [/usr/local/bin/user-quota]
```

Only this project's subdirectory is mounted at `/mnt/zentrale-storage/scratch`.
Other user files are not exported. Shared storage uses project marker checks;
changing a default path does not move an established directory. VM reset and
project removal do not automatically delete these files.

Agents can check the mounted volumes and their available space from the VM.
The host-side quota command is available to the managed-VM integration check.
For FAU CIP, use `/proj/ciptmp/<user>` and `quota_command: [/usr/bin/cip-quota]`.

## Move a project

Choose **Move project** from the project actions and select a machine or a pool. Finish running jobs and close editors and terminals before starting. The move transfers Zentrale-managed workspaces, full Git state and managed storage. Each used storage volume must have a matching ID at the destination. Volumes on the destination pool must be shared. Resolve independent copies of the same volume before starting a move.

Zentrale tries a direct encrypted transfer between the two machines. It relays the stream over the existing SSH connections if the machines cannot connect to each other. It verifies the copy before switching the project's assignment and removing the old files and environments. If both assignments reach the same storage, Zentrale keeps that directory in place. The destination starts fresh MicroVMs on demand. The destination needs space to stage the project data. Keep both routes connected until cleanup finishes. Use **Resume move** to retry after a failure.

Projects that use manually assigned workspace paths need their storage managed by Zentrale before they can be moved through this action.

## Parallel work and failover

### Discovering machines without a large inventory response

`machine_list {search?, limit?, offset?}` searches the project's assigned machines
and pool members. Search is case-insensitive across ID, name, host and properties
(tags); all whitespace-separated terms must match. Results are sorted by ID and
paginated after filtering, with `total` and `hasMore`. The default page size is
20, with an explicit limit of 1-100. Duplicate assignments are returned once.

The separate `machine_properties {}` tool lists all existing properties/tags
within that same project scope, sorted and deduplicated with machine counts.
It does not return every machine or invent a second tagging system. Use it to
discover useful search terms before fetching machine details.

`exec_command {cmd, gpu:true, background:true}` can reserve separate prepared GPU
hosts for independent jobs. Optional `machineId` pins a job without changing the
default machine. The harness allows at most one requested GPU job per host and
honors pool limits. GPU labels alone are insufficient: configure
[rootless NVIDIA and VFIO](vm-hosts.md#gpu-passthrough).

The agent decides how to split the task and is instructed to use parallelism when
it helps. Use separate output and checkpoint directories. Failover preserves
shared project files, but does not move guest disks or processes. Started
commands are never automatically replayed; agents resume from logs and checkpoints.
