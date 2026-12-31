# Roadmap — Apuama vs virt-manager

✅ done · 🟡 partial · ❌ not done. Updated as features land.

| Area | virt-manager feature | Apuama |
|---|---|---|
| **Connections** | Local (`qemu:///system`, `session`) and SSH | ✅ |
| | SSH key, agent or password | ✅ |
| | Saved connections, auto-reconnect; hosts that are down are listed with reconnect and remove | ✅ |
| | TLS and TCP transports | ✅ (type the URI in "custom"; add `?pkipath=DIR` for client certificates). Checked against a real host with test certificates: VM list, overview and the VNC console. Display traffic itself is not encrypted; no SASL or other auth tried |
| | Other hypervisors (Xen, LXC, VMware…) | ❌ (QEMU/KVM only) |
| **Lifecycle** | Start, shut down, reboot, pause/resume, reset, force off | ✅ |
| | Autostart | ✅ |
| | Save state to disk (managed save), resume, discard | ✅ |
| | Remove VM (with NVRAM) | ✅ |
| **Console** | Embedded SPICE and VNC, scaling, Ctrl+Alt+Del, fullscreen | ✅ |
| | Guest audio over SPICE | ✅ |
| | Serial console (terminal) | ✅ |
| | USB redirection over SPICE | ✅ |
| | VM screenshot | ✅ |
| | Shared clipboard (text, SPICE with spice-vdagent in the guest) | ✅ (not over VNC) |
| **New VM wizard** | Install from ISO, import existing disk | ✅ |
| | Per-OS defaults (Windows 11 TPM + Secure Boot, VirtIO) | ✅ |
| | ISO download with SHA-256 check | ✅ (virt-manager lacks it) |
| | Network boot (PXE) | ✅ |
| | Download an ISO from any https address (optional SHA-256) | ✅ |
| | Install from a URL (kernel + initrd downloaded from a mirror, direct kernel boot) | ✅ (no tree auto-detection like virt-install --location) |
| | Container creation | ❌ |
| | Choose display protocol (SPICE/VNC) | ✅ |
| **Hardware** | CPU and memory, CPU mode | ✅ |
| | CPU topology (threads per core) | ✅ |
| | CPU pinning (all vCPUs to a host CPU set) | ✅ |
| | Per-vCPU pinning | ✅ |
| | NUMA topology | ✅ (even split of vCPUs and memory into guest nodes; no host-node binding) |
| | Live memory (balloon) | ✅ |
| | vCPU hot-plug (online vCPU count) | ✅ |
| | Memory hot-plug (DIMMs) | ✅ (removing one live needs the guest to release it; refused when the guest is short of memory) |
| | Boot order and boot menu | ✅ |
| | UEFI/BIOS (at creation) | ✅ |
| | Change firmware after creation (BIOS ↔ UEFI) | ✅ |
| | Disks: add, grow, remove | ✅ |
| | Per-disk TRIM | ✅ |
| | Disk cache mode | ✅ |
| | Disk I/O mode | ✅ |
| | Network disks (NBD, iSCSI) | ✅ (checked against real NBD and iSCSI servers; no authentication) |
| | NICs: add, remove, plug/unplug cable | ✅ |
| | Change the network or model of an existing NIC | ✅ |
| | Removable media | ✅ |
| | Video, sound, TPM | ✅ |
| | Shared folders (virtiofs) | ✅ |
| | USB and PCI passthrough (IOMMU groups) | ✅ |
| | Watchdog, RNG, USB tablet | ✅ |
| | USB controller model (USB 3 / USB 2 / none) | ✅ |
| | virtio-scsi controller for SCSI disks | ✅ (added automatically; checked with libvirt, not through the app) |
| | Crash notifier (pvpanic) and what to do on a crash | ✅ |
| | Keyboard and mouse devices | ✅ (USB) |
| | Channels: guest agent, SPICE agent | ✅ |
| | Smartcard | ❌ (this QEMU lacks support, so not offered) |
| | Guest clock (UTC / local time) | ✅ |
| | Hyper-V enlightenments toggle | ✅ |
| | SMBIOS machine identity (manufacturer, product, version, serial) | ✅ |
| | Individual Hyper-V flags | ✅ (11 flags, with their dependencies) |
| | Full XML editor | ✅ |
| **Snapshots** | Create, revert, delete (external, work with UEFI) | ✅ |
| | Internal snapshots | ❌ (on purpose) |
| | Snapshot tree | ✅ |
| **Storage** | Directory pools: list, create, start/stop, autostart, remove | ✅ |
| | Volumes: create, delete | ✅ |
| | NFS pools | ✅ (checked against a real server) |
| | LVM (existing volume group) and iSCSI pools | ✅ (checked against a real volume group and target; iSCSI without CHAP) |
| | ZFS pool (existing zpool) | 🟡 (XML only unit-tested: this libvirt build has no ZFS backend, so it was never defined or run) |
| | Disk, multipath pools | ❌ |
| | Clone volumes | ✅ |
| | Upload / download volumes | ✅ (core tested round-trip against libvirt; file dialog not driven in the GUI) |
| **Networks** | Virtual networks: list, create, start/stop, autostart, remove | ✅ |
| | DHCP range and reservations | ✅ |
| | NAT, routed, isolated and host-bridge networks (create) | ✅ |
| | IPv6 prefix on NAT/routed/isolated networks | ✅ (static prefix; no DHCPv6 range) |
| **VM management** | Clone | ✅ |
| | Move to another host | 🟡 (shut-off only; no live migration) |
| | Rename (VM off) | ✅ |
| | Notes / description | ✅ |
| | Guest info (qemu-guest-agent) | ✅ |
| **Monitoring** | CPU, memory, disk, network graphs | ✅ |
| | Overview of all hosts and VMs | ✅ |
| | Host details (CPU, memory, QEMU and libvirt versions) | ✅ |
| **Apuama extras** | Ctrl+K quick switcher, dark/light themes, EN/PT-BR/ES UI, friendly libvirt errors | ✅ |
| | deb, rpm, AppImage, pacman packages | ✅ |
| | macOS build (client of remote hosts) | ❌ (planned) |
