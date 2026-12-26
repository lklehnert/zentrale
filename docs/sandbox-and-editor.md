# VM host requirements

[Setup and operation](rust.md#remote-goose) · [Chat networking](vpn-and-private-chats.md)

Workers need x86-64 Linux, accessible `/dev/kvm`, QEMU with the `microvm`
machine, `qemu-img`, Python 3.10+ with LZMA support, `mkfs.ext4`, `tar`,
`modprobe` and `depmod`. Make the host kernel readable by the worker
or allow it to download the verified guest kernel on first use. Remote
workers need an SSH account with stream-local forwarding enabled for
VPN, Tor and VS Code.

Zentrale builds and caches the Fedora runtime per machine. Each lease boots
its own VM from the read-only base. An idle chat can start a terminal or
VS Code with its existing workspace. The editor runtime has its own cache.

## GPU passthrough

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
