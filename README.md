<p align="center">
  <img src="assets/logo.svg" width="96" alt="Apuama logo">
</p>

<h1 align="center">Apuama</h1>

<p align="center">
  A modern, native-feeling manager for libvirt/KVM virtual machines — a fresh take on virt-manager.<br>
  Linux first, macOS next.
</p>

<p align="center">
  <img src="docs/screenshots/dashboard.png" alt="Apuama dashboard" width="900">
</p>

> **Apuama** is a word from **Tupi-Guarani**, an Indigenous language family of Brazil, meaning *"one who doesn't stay home; swift; that has a current."* — [about the name](#about-the-name)

## About the name

**Apuama** (pronounced *ah-poo-AH-mah*) comes from **Tupi-Guarani**, a family of Indigenous languages spoken in Brazil and neighbouring countries. Old Tupi was once the most widely spoken language along the Brazilian coast, and it lives on in thousands of everyday Brazilian words and place names.

The word means **"one who doesn't stay home; swift; that has a current"** — which felt right for an app whose job is to keep virtual machines moving: starting, migrating and flowing between hosts. The name is also a small tribute to the Indigenous peoples of Brazil and their languages.

## Why

[virt-manager](https://github.com/virt-manager/virt-manager) is powerful and battle-tested, but its GTK3 interface shows its age and it does not feel at home on macOS. Apuama talks to the same libvirt API, so it manages the same VMs — local or remote over SSH — with a modern UI, live charts and an embedded console.

virt-manager is used as a **behavioural reference** (which XML to generate, sensible per-OS defaults, edge cases). Apuama is a new codebase.

## Features

- **Connections** — local (`qemu:///system`, `qemu:///session`) and remote over SSH (`qemu+ssh://user@host/system`), SSH key/agent or password (asked when needed, kept in memory only, via libvirt's libssh transport), saved between sessions, auto-reconnect when libvirtd restarts
- **Dashboard** — every host and VM at a glance, with live CPU sparklines and host memory usage
- **Lifecycle** — start, shut down (ACPI/guest agent), reboot, pause/resume, force reset, force off, autostart
- **Embedded console**
  - **SPICE** (via [spice-html5](https://gitlab.freedesktop.org/spice/spice-html5)), including displays with `listen type='none'` through `virDomainOpenGraphicsFD`
  - **VNC** (via [noVNC](https://github.com/novnc/noVNC))
  - **shared clipboard** with SPICE guests running `spice-vdagent`: text, both ways, can be switched off in the console
  - remote consoles tunnelled through `ssh -W` (or `nc`/`socat` run on the host when it disables SSH forwarding), scale-to-fit, guest resolution follows the window (SPICE agent), Ctrl+Alt+Del, fullscreen, guest audio over SPICE (with a mute toggle)
- **New VM wizard** — install from ISO (or download one: Ubuntu, Debian, Arch, Kali — checked against the official SHA-256) import an existing disk, boot from the network (PXE) or install from a kernel and initrd downloaded from a mirror; OS detection from the file name; per-OS defaults (VirtIO for Linux; SATA/e1000e/QXL + Hyper-V enlightenments for Windows; TPM 2.0 + Secure Boot for Windows 11); UEFI or BIOS; picks the storage pool with the most free space and warns when space is short
- **Storage and networks** — directory, NFS, LVM, iSCSI and ZFS pools (LVM/iSCSI/ZFS use storage that already exists on the host), volume clone / upload / download; NAT, routed, isolated and host-bridge networks with an optional IPv6 prefix
- **Quick switcher** — Ctrl+K (⌘K on macOS) jumps to any VM, storage page, network page or "New VM" on any connected host; VM notes on the Overview tab
- **Hardware editing**
  - CPU count, threads per core, memory (and live memory/balloon on a running VM) and CPU mode (host-passthrough, host-model, maximum)
  - firmware switch (BIOS ↔ UEFI), per-disk cache / I/O mode / TRIM, NIC network and model, tablet / USB keyboard and mouse / RNG / watchdog / crash notifier, SMBIOS machine identity, guest clock, USB controller
  - CPU pinning (the whole VM or each vCPU), online vCPUs (hot-plug), guest NUMA nodes, memory hot-plug with DIMMs, and Hyper-V enlightenments one by one
  - display adapter (virtio, qxl, vga, bochs), sound card, emulated TPM 2.0
  - boot order (disks, CD-ROM, PXE) and boot menu
  - disks: add (pool + bus), grow, remove (optionally deleting the file)
  - network cards: add, remove, plug/unplug the virtual cable
  - removable media: insert, change, eject ISO (live)
  - **USB redirection over SPICE** — plug a USB device of the computer running Apuama into the VM from the console (needs libusbredirhost; your user must be able to open the device, e.g. the `plugdev` group)
  - **USB passthrough** (hot-plug; `startupPolicy='optional'` so the VM still boots when the device is unplugged)
  - **PCI passthrough** with IOMMU groups and warnings for devices the host is using (GPU, USB controller, storage, NIC)
- **Snapshots** — external snapshots, so they work with UEFI VMs (libvirt refuses internal ones there); running VMs keep their memory state and come back exactly where they were
- **Move to another host** — shut-off VMs are moved between connected hosts: disks streamed through libvirt into a pool there (with progress), same UUID, machine type and UEFI firmware adapted to the destination, install media ejected; optionally removed from the source (disk files kept)
- **Clone** — full copy of a shut-off VM (disks copied inside their storage pool, snapshot chains flattened) with new UUID, MAC addresses, UEFI variables and TPM
- **Guest information** (qemu-guest-agent) — OS, hostname, kernel, IP addresses and filesystem usage; IPs fall back to libvirt's DHCP leases when there is no agent
- **XML editor** — the full domain XML for anything the UI does not cover yet
- Friendly explanations for common libvirt errors, dark and light themes, English, Spanish and Portuguese UI

| Console | Hardware | New VM |
|---|---|---|
| ![Console](docs/screenshots/console.png) | ![Hardware](docs/screenshots/hardware.png) | ![Wizard](docs/screenshots/wizard.png) |

> The interface is available in **English**, **Spanish** and **Brazilian Portuguese** (follows your system language; switch at the bottom of the sidebar). Translations are a single file: `src/lib/i18n.svelte.js` — contributions welcome!

## Install / build

Download a `.deb`, `.rpm`, Arch package or AppImage from the [releases page](https://github.com/locossaurorex/apuama-vm/releases), or build from source.

### Dependencies (Debian/Ubuntu)

```sh
sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libvirt-dev build-essential pkg-config
# Rust >= 1.77
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Node.js >= 20
```

Your user needs access to libvirt (usually membership of the `libvirt` group).

### Run

```sh
npm install
npm run tauri dev      # development
npm test                # frontend and interface tests (no libvirt needed)
npm run tauri build    # release bundle (.deb, .rpm, AppImage)
```

### Troubleshooting

- **`cannot execute binary /usr/local/bin/qemu-…: Permission denied`** — libvirtd found a self-built QEMU in `/usr/local/bin` first and AppArmor blocks it. Make libvirtd use the distribution QEMU:
  ```sh
  sudo mkdir -p /etc/systemd/system/libvirtd.service.d
  printf '[Service]\nEnvironment="PATH=/usr/sbin:/usr/bin:/sbin:/bin"\n' | sudo tee /etc/systemd/system/libvirtd.service.d/path.conf
  sudo systemctl daemon-reload && sudo systemctl restart libvirtd
  ```
- **Guest information shows "no agent"** — install and start `qemu-guest-agent` *inside the VM* (not on the host).

## Architecture

```
┌──────────────── Tauri 2 window ────────────────┐
│  Svelte 5 UI  ── invoke() ──►  Rust backend     │
│  noVNC / spice-html5 ◄─ ws://127.0.0.1 ─┐      │
└──────────────────────────────────────────┼──────┘
                                           │ per-session WebSocket bridge
                 libvirt API (virt crate)  │ (random token, closes when idle)
                         │                 ▼
                     libvirtd ──►  QEMU display (OpenGraphicsFD / TCP / ssh -W)
```

| Path | What |
|---|---|
| `src-tauri/src/libvirt.rs` | connections, domain list & stats, lifecycle |
| `src-tauri/src/console.rs` | WebSocket ↔ VNC/SPICE bridge |
| `src-tauri/src/create.rs` | new-VM wizard backend, per-OS domain XML |
| `src-tauri/src/hardware.rs` | CPU/memory, boot order, disks, NICs |
| `src-tauri/src/devices.rs` | removable media |
| `src-tauri/src/passthrough.rs` | USB/PCI passthrough |
| `src-tauri/src/snapshots.rs` | external snapshots |
| `src-tauri/src/clone.rs` | VM cloning |
| `src-tauri/src/migrate.rs` | move a shut-off VM to another host |
| `src-tauri/src/guest.rs` | guest agent info |
| `src/lib/` | Svelte components |

## Roadmap

1. ~~MVP: connections, live stats, lifecycle, console, XML editor~~
2. ~~New VM wizard~~
3. ~~Hardware editing, snapshots, USB/PCI passthrough~~
4. ~~Storage pools/volumes and virtual networks management~~
5. ~~Offline migration~~ (live migration later), ~~cloning~~, ~~SPICE audio~~, SPICE USB redirection (not possible in the webview)
6. ~~English UI~~ — more translations welcome
7. macOS build (connecting to remote hosts over SSH)

Contributions, bug reports and ideas are welcome — please open an issue.

## License

Apuama is licensed under the **GNU General Public License v2.0 or later** (see [LICENSE](LICENSE)).

It bundles [spice-html5](https://gitlab.freedesktop.org/spice/spice-html5) (LGPL-3.0-or-later) in `src/vendor/spice-html5`, with one small change documented in its `VENDORED.md`; as a combined work, distributed builds are therefore covered by the GPL v3. It also uses [noVNC](https://github.com/novnc/noVNC) (MPL-2.0), [libvirt](https://libvirt.org) via the [`virt`](https://crates.io/crates/virt) crate, [Tauri](https://tauri.app), [Svelte](https://svelte.dev) and [Lucide](https://lucide.dev) icons.

---

## Português (Brasil)

O **Apuama** é um gerenciador de máquinas virtuais libvirt/KVM com interface moderna — uma alternativa ao virt-manager, primeiro para Linux e depois para macOS.

**Sobre o nome:** *Apuama* é uma palavra do **tupi-guarani**, família de línguas indígenas do Brasil, e significa **"que não para em casa, veloz, que tem correnteza"** — combina com um app cuja função é manter máquinas virtuais em movimento. O nome também é uma pequena homenagem aos povos indígenas do Brasil e às suas línguas, presentes até hoje em milhares de palavras e nomes de lugares do português brasileiro.

**Principais recursos:** conexões locais e remotas via SSH (chave ou senha), painel com gráficos ao vivo, console SPICE/VNC embutido (com áudio), assistente de criação de VMs com padrões por sistema operacional, edição de hardware (CPU, memória, vídeo, som, TPM, boot, discos, rede, mídia), passthrough USB/PCI, snapshots compatíveis com UEFI, clonagem de VMs, migração de VMs desligadas entre hosts, informações do convidado via qemu-guest-agent e editor de XML.

**Como instalar:** baixe o `.deb`, `.rpm`, pacote do Arch ou AppImage na página de [releases](https://github.com/locossaurorex/apuama-vm/releases), ou compile com `npm install` e `npm run tauri dev`. A interface segue o idioma do sistema (português ou inglês) e pode ser trocada no rodapé da barra lateral.

Sugestões e contribuições são bem-vindas — abra uma *issue*.
