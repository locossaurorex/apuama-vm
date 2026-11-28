# Apuama

Gerenciador de máquinas virtuais libvirt com UI moderna — Linux primeiro, macOS em seguida.
*Apuama* (tupi): "que não para em casa, veloz, que tem correnteza".

Stack: Tauri 2 · Rust (`virt` crate / libvirt) · Svelte 5 · noVNC.
O [virt-manager](https://github.com/virt-manager/virt-manager) é usado como referência de comportamento.

## Dependências (Ubuntu/Debian)

    sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
      libayatana-appindicator3-dev libvirt-dev build-essential
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # Rust >= 1.77

## Rodar

    npm install
    npm run tauri dev

## Roadmap

1. **MVP** — conexões local/SSH, lista e gráficos ao vivo, ciclo de vida, console VNC, editor XML  ← atual
2. Assistente de nova VM (ISO / cloud image, libosinfo)
3. Edição de hardware (discos, NICs, USB/PCI passthrough, boot, UEFI/TPM)
4. Storage pools/volumes, redes virtuais, snapshots
5. Migração, clone, SPICE embutido, build macOS
