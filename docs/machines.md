# Machines and pools

[← Documentation](README.md)

## Start with SSH

Add a host, SSH user, and key under Machines. Jump hosts can reference configured
machines. **Check connection** tests authentication and reports the detected
sandbox. Unknown host keys require an explicit trust decision.

Managed projects get a stable `project-<project-id>` directory below
`workspace_root`, which defaults to `~/.local/share/zentrale/projects` in the SSH
user's home. Renaming a project does not move its files. Explicit project paths
are also supported. Standalone machines have independent workspaces; switching
machines does not copy files.

## Jump hosts and key names

Enable **Use as jump host only** in a standalone machine's setup when it is an
SSH gateway. Its connection check verifies authentication and host-key trust
without running commands or installing a daemon. It needs no Python, VM runtime,
or project workspace. Select it in a destination machine's ordered **Jump hosts**
list. The destination remains the machine that executes work.

Jump-only machines are excluded from project targets and agent machine catalogs.
Direct command execution, terminals and editor tunnels to them are rejected by
the backend, including retained connections. Reassign projects and finish active
jobs, editors and terminals before converting a working machine to this role.
Pool members reference standalone gateways through `jumps`.

Unnamed SSH keys use two words and two digits derived from their public
fingerprint, matching `add-private-ssh-key`. Under **Keys → Own keys → Actions →
Rename**, you can set your own name.
The name appears in machine and repository key selectors and pool access details.
Renaming preserves the public/private key, its identifier and all existing uses.

## Import a pool

A project selects exactly one standalone machine or one pool. Pools group
machines that share persistent project storage. Each actual host has its own
project VM; selecting a pool does not pin all conversations to one member. Open
**Machines → Pools → Import / update YAML**:

```yaml
id: training
name: Training pool
max_machines: 2
shared_home: true
workspace_root: "~/.local/share/zentrale/projects"
single_user: true
sandbox: auto
machines:
  - id: worker-a
    name: Worker A
    host: worker-a.example.org
    user: developer
  - id: worker-b
    name: Worker B
    host: worker-b.example.org
    user: developer
```

YAML accepts one document and rejects unknown fields. Zentrale generates one
dedicated SSH identity for a new pool; key IDs cannot be supplied. Copy its public
key from the pool card into the members' `authorized_keys`. Updating the same
pool keeps its identity.

Zentrale starts pool jobs and their child processes with a Linux nice value
of at least +10. An inherited value above +10 is preserved. Standalone
machines keep their usual scheduling priority, even when the same host also
belongs to a pool. Changes take effect when new processes start.

For integrated MicroVMs, set `vm_cpu_minutes` next to `max_machines` if the
site specifies a per-process CPU time budget. For example, `vm_cpu_minutes: 1440`
means 1,440 CPU minutes per QEMU process. Eight busy vCPUs can consume this in
roughly three hours. Idle time contributes only the CPU time actually used.
Omitting the field or setting it to `0` leaves only the host's inherited
`RLIMIT_CPU` in effect. Zentrale uses the smallest applicable limit. Check with
the site administrator for limits enforced by a separate monitoring service.

The supervisor reserves time for shutdown and stops the guest before it
reaches the budget. The project disk is retained, but unsaved work can be
lost. Save checkpoints during long jobs. A CPU stop is reported to the caller
and does not trigger an automatic retry. The stopped session remains blocked
until cleanup. Existing guests keep their original settings until they stop.

New machine and pool keys use the hybrid SSH signature algorithm
`ssh-mldsa44-ed25519` (ML-DSA-44 + Ed25519). The SSH server on each target and
jump host that uses one of these keys needs OpenSSH 10.6 or another implementation
that accepts this algorithm. For direct Git over SSH, the workspace's SSH client
must also understand the key format. The SSH clients negotiate the session's
key exchange separately.

The **Keys** page can issue an ECDSA compatibility key for an older SSH server.
GitHub and GitLab bindings use ECDSA deploy keys for provider compatibility.
On startup, Zentrale rotates legacy machine and pool keys in the background.
It adds the hybrid key alongside the legacy entry in `~/.ssh/authorized_keys`,
preserving the entry's restrictions. After a fresh login with the hybrid key
on every target that uses the identity, it switches the stored key under the
same ID and removes the old entries. An interrupted rotation resumes on the
next startup. Unreachable or incompatible targets keep their previous login.
This requires a writable, user-owned `~/.ssh/authorized_keys` file and Python 3
on each target. Keys for jump-only hosts, repositories, and unassigned keys
require rotation at their authorization source. Explicit ECDSA compatibility
keys are kept.

**Check connection** on a pool tests a fresh random sample: 10% of its members,
rounded up, with a minimum of 3 and a maximum of 8. Pools with fewer than 3 members
are checked in full. Each selected member gets its own SSH and sandbox result.
Retrying a failed member or confirming its host key checks that same machine;
checking the whole pool draws a new sample.

The workspace root must identify the same shared filesystem on every member.
Zentrale checks a project marker on failover and rejects a missing share rather
than creating an empty replacement. Pool limits count concurrent host use across
agents and background jobs. `single_user` checks for other logged-in users before
and during execution. Verified SSH sessions that only carry transport do not
count as occupancy. It takes two consecutive occupancy checks to interrupt a
running job. If a pool search reaches its timeout, the next attempt can resume
with the first unchecked member.

## Host keys and certificate authorities

The optional `known_hosts` block accepts verified OpenSSH records, including
multiple keys, host patterns, hashed names, `@cert-authority`, and `@revoked`:

```yaml
known_hosts: |
  # Paste verified OpenSSH host-key or CA records here.
```

This block governs the pool's connections; global trust does not override it.
Certificate checks include hostname, signature, validity, and revocation. Without
the block, use the normal explicit host-key trust flow.

The [FAU CIP example](../fau-cip-pool.yaml) includes its CA. Adapt the SSH user and
user-specific storage path before importing it elsewhere.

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
