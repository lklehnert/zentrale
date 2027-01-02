# VM host requirements

[Setup and operation](rust.md#remote-workers), [Chat networking](vpn-and-private-chats.md)

CPU workers need x86-64 or ARM64 Linux, accessible `/dev/kvm`, QEMU
with the `microvm` machine on x86-64 or `virt` on ARM64, `qemu-img`, Python
3.10+ with LZMA support, `mkfs.ext4`, `tar`, `mount`, `bash`, `modprobe` and
either `file` or `strings` on x86-64. ARM64 always needs `strings`.
Remote workers need an SSH account
with stream-local forwarding enabled for VPN and Tor.

Install the [worker bundle from the Zentrale container](rust.md#remote-workers).
It includes a matching guest kernel and read-only Fedora base. The
worker chooses the guest on the host running QEMU, independently of
the architecture of the Zentrale server. Each lease
boots its own VM. An idle chat can open a terminal in its existing workspace.

## GPU passthrough

GPU passthrough requires an x86-64 worker.

Enable GPU in the machine settings to use a device already assigned to
VFIO or an accessible NVIDIA host driver through
[NVKVM](https://github.com/reindertpelsma/nvkvm-pv/tree/v0.2.5).

For NVKVM, the host needs the matching NVIDIA userspace libraries,
`/dev/nvidiactl`, the device node, `/dev/nvidia-uvm`, GCC, Make, binutils,
glibc 2.38+ and libslirp 4.7+. The worker forwards the existing driver
and mounts matching userspace libraries read-only. Use this mode for
trusted workloads. The devices and their memory are shared with the host.

For exclusive VFIO, configure the PCI addresses on the worker. Include
the required companion functions and IOMMU groups. An administrator
prepares the `vfio-pci` bindings, device permissions and lockable memory.
The guest needs a compatible driver. The lease reserves the groups until
the VM exits.

**Verbindung testen** boots the guest and checks the tools. For NVIDIA,
it also runs and verifies a CUDA kernel. **Pool testen** checks each
member's prerequisites before preparing any images.
