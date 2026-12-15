//! New-VM wizard backend: host capability probing and domain XML generation.
//! Defaults follow what virt-manager/virt-install pick for each OS family.

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::connect::Connect;
use virt::domain::Domain;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;

use crate::libvirt::{e, esc, AppState, CmdResult};

#[derive(Serialize)]
pub struct PoolInfo {
    name: String,
    active: bool,
    available_bytes: u64,
}

#[derive(Serialize)]
pub struct NetInfo {
    name: String,
    active: bool,
}

#[derive(Serialize)]
pub struct CreateOptions {
    pools: Vec<PoolInfo>,
    networks: Vec<NetInfo>,
    emulator: Option<String>,
    efi: bool,
    tpm: bool,
    host_cpus: u32,
    host_memory_mib: u64,
    local: bool,
}

/// Emulators libvirt lists for x86_64, then common install paths. libvirt's own
/// default may be unusable (e.g. a /usr/local build blocked by AppArmor), so we
/// probe each one through the hypervisor and keep the first that works.
pub(crate) fn find_emulator(c: &Connect) -> Option<(String, String)> {
    let mut cands: Vec<String> = Vec::new();
    if let Ok(caps) = c.get_capabilities() {
        if let Ok(doc) = roxmltree::Document::parse(&caps) {
            for arch in doc.descendants().filter(|n| n.has_tag_name("arch") && n.attribute("name") == Some("x86_64")) {
                for em in arch.descendants().filter(|n| n.has_tag_name("emulator")) {
                    if let Some(t) = em.text() {
                        cands.push(t.to_string());
                    }
                }
            }
        }
    }
    for p in [
        "/usr/bin/qemu-system-x86_64",
        "/usr/libexec/qemu-kvm",
        "/usr/bin/kvm",
        "/opt/homebrew/bin/qemu-system-x86_64",
        "/usr/local/bin/qemu-system-x86_64",
    ] {
        if !cands.iter().any(|c| c == p) {
            cands.push(p.into());
        }
    }
    cands.into_iter().find_map(|bin| {
        c.get_domain_capabilities(Some(&bin), Some("x86_64"), Some("q35"), Some("kvm"), 0)
            .ok()
            .map(|xml| (bin, xml))
    })
}

fn caps_has(domcaps: &str, enum_parent: &str, enum_name: &str, value: &str) -> bool {
    let Ok(doc) = roxmltree::Document::parse(domcaps) else { return false };
    doc.descendants()
        .filter(|n| n.has_tag_name(enum_parent) && n.attribute("supported") != Some("no"))
        .flat_map(|n| n.descendants())
        .filter(|n| n.has_tag_name("enum") && n.attribute("name") == Some(enum_name))
        .flat_map(|n| n.children())
        .any(|v| v.has_tag_name("value") && v.text() == Some(value))
}

#[tauri::command]
pub async fn create_options(state: State<'_, AppState>, conn_id: String) -> CmdResult<CreateOptions> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<CreateOptions> {
        let pools = c
            .list_all_storage_pools(0)
            .map_err(e)?
            .into_iter()
            .filter_map(|p| {
                Some(PoolInfo {
                    name: p.get_name().ok()?,
                    active: p.is_active().unwrap_or(false),
                    available_bytes: p.get_info().map(|i| i.available).unwrap_or(0),
                })
            })
            .collect();
        let networks = c
            .list_all_networks(0)
            .map_err(e)?
            .into_iter()
            .filter_map(|n| Some(NetInfo { name: n.get_name().ok()?, active: n.is_active().unwrap_or(false) }))
            .collect();
        let found = find_emulator(&c);
        let (efi, tpm) = match &found {
            Some((_, caps)) => (
                caps_has(caps, "os", "firmware", "efi") || caps_has(caps, "loader", "type", "pflash"),
                caps_has(caps, "tpm", "backendModel", "emulator"),
            ),
            None => (false, false),
        };
        let ni = c.get_node_info().map_err(e)?;
        let uri = c.get_uri().unwrap_or_default();
        Ok(CreateOptions {
            pools,
            networks,
            emulator: found.map(|(b, _)| b),
            efi,
            tpm,
            host_cpus: ni.cpus,
            host_memory_mib: ni.memory / 1024,
            local: uri.split_once("://").map(|(_, r)| r.starts_with('/')).unwrap_or(false),
        })
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Family {
    Linux,
    Windows,       // 10 / 11 / Server
    WindowsLegacy, // XP / 7 — no virtio drivers in the installer
    Other,
}

#[derive(Deserialize)]
pub struct VmSpec {
    name: String,
    family: Family,
    /// libosinfo id, stored as metadata (same as virt-manager)
    osinfo: Option<String>,
    vcpus: u32,
    memory_mib: u64,
    /// None = reuse `existing_disk`
    disk_gib: Option<u64>,
    existing_disk: Option<String>,
    pool: String,
    iso: Option<String>,
    network: Option<String>,
    efi: bool,
    tpm: bool,
    start: bool,
    /// VNC instead of SPICE (no audio, USB redirection or clipboard agent)
    #[serde(default)]
    vnc: bool,
    /// no installer media: boot from the network first (needs a network)
    #[serde(default)]
    pxe: bool,
    /// direct kernel boot (installer tree): files already in a pool on the host
    #[serde(default)]
    kernel: Option<KernelBoot>,
}

#[derive(Deserialize, Clone)]
pub struct KernelBoot {
    kernel: String,
    initrd: Option<String>,
    cmdline: String,
}

fn valid_boot_path(p: &str) -> bool {
    p.starts_with('/') && p.len() < 512 && !p.chars().any(|c| c.is_control())
}

/// Reject kernel boot settings that would not be a plain absolute path / printable command line.
pub(crate) fn check_kernel_boot(k: &KernelBoot) -> Result<(), String> {
    if !valid_boot_path(&k.kernel) || k.initrd.as_deref().is_some_and(|i| !valid_boot_path(i)) {
        return Err("invalid kernel boot files".into());
    }
    if k.cmdline.len() > 1024 || k.cmdline.chars().any(|c| c.is_control()) {
        return Err("invalid kernel command line".into());
    }
    Ok(())
}

pub(crate) fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn disk_format(path: &str) -> &'static str {
    if path.ends_with(".qcow2") { "qcow2" } else { "raw" }
}

fn build_xml(s: &VmSpec, emulator: &str, disk_path: &str) -> String {
    let win = matches!(s.family, Family::Windows | Family::WindowsLegacy);
    let virtio = matches!(s.family, Family::Linux | Family::Other);
    let (disk_bus, disk_dev) = if virtio { ("virtio", "vda") } else { ("sata", "sda") };
    let net_model = if virtio { "virtio" } else { "e1000e" };
    let video = if virtio { "virtio" } else { "qxl" };

    let mut x = String::new();
    x += "<domain type='kvm'>\n";
    x += &format!("  <name>{}</name>\n", esc(&s.name));
    x += "  <metadata>\n";
    if let Some(id) = &s.osinfo {
        x += &format!(
            "    <libosinfo:libosinfo xmlns:libosinfo='http://libosinfo.org/xmlns/libvirt/domain/1.0'><libosinfo:os id='{}'/></libosinfo:libosinfo>\n",
            esc(id)
        );
    }
    x += "    <apuama:vm xmlns:apuama='https://apuama.dev/xmlns/vm/1.0'><apuama:created-by>apuama</apuama:created-by></apuama:vm>\n";
    x += "  </metadata>\n";
    x += &format!("  <memory unit='MiB'>{0}</memory>\n  <currentMemory unit='MiB'>{0}</currentMemory>\n", s.memory_mib);
    x += &format!("  <vcpu placement='static'>{}</vcpu>\n", s.vcpus);
    if s.efi {
        x += "  <os firmware='efi'>\n    <type arch='x86_64' machine='q35'>hvm</type>\n";
        if s.family == Family::Windows && s.tpm {
            x += "    <firmware><feature enabled='yes' name='secure-boot'/><feature enabled='yes' name='enrolled-keys'/></firmware>\n";
        }
    } else {
        x += "  <os>\n    <type arch='x86_64' machine='q35'>hvm</type>\n";
    }
    if let Some(k) = &s.kernel {
        x += &format!("    <kernel>{}</kernel>\n", esc(&k.kernel));
        if let Some(i) = &k.initrd {
            x += &format!("    <initrd>{}</initrd>\n", esc(i));
        }
        if !k.cmdline.trim().is_empty() {
            x += &format!("    <cmdline>{}</cmdline>\n", esc(k.cmdline.trim()));
        }
    }
    x += "  </os>\n";
    x += "  <features>\n    <acpi/>\n    <apic/>\n";
    if win {
        x += "    <hyperv mode='custom'>\n      <relaxed state='on'/>\n      <vapic state='on'/>\n      <spinlocks state='on' retries='8191'/>\n      <vpindex state='on'/>\n      <synic state='on'/>\n      <stimer state='on'/>\n    </hyperv>\n";
    }
    if s.efi && s.family == Family::Windows && s.tpm {
        x += "    <smm state='on'/>\n";
    }
    x += "    <vmport state='off'/>\n  </features>\n";
    x += "  <cpu mode='host-passthrough' check='none' migratable='on'/>\n";
    x += &format!("  <clock offset='{}'>\n", if win { "localtime" } else { "utc" });
    x += "    <timer name='rtc' tickpolicy='catchup'/>\n    <timer name='pit' tickpolicy='delay'/>\n    <timer name='hpet' present='no'/>\n";
    if win {
        x += "    <timer name='hypervclock' present='yes'/>\n";
    }
    x += "  </clock>\n";
    // an installer that reboots into its own kernel again would loop: stop instead, so the
    // user can drop the direct kernel boot and start from the new disk
    let on_reboot = if s.kernel.is_some() { "destroy" } else { "restart" };
    x += &format!("  <on_poweroff>destroy</on_poweroff>\n  <on_reboot>{on_reboot}</on_reboot>\n  <on_crash>destroy</on_crash>\n");
    x += "  <pm>\n    <suspend-to-mem enabled='no'/>\n    <suspend-to-disk enabled='no'/>\n  </pm>\n";
    x += "  <devices>\n";
    x += &format!("    <emulator>{}</emulator>\n", esc(emulator));
    x += &format!(
        "    <disk type='file' device='disk'>\n      <driver name='qemu' type='{}' discard='unmap'/>\n      <source file='{}'/>\n      <target dev='{disk_dev}' bus='{disk_bus}'/>\n      <boot order='{}'/>\n    </disk>\n",
        disk_format(disk_path),
        esc(disk_path),
        if s.iso.is_some() || s.pxe { 2 } else { 1 }
    );
    if let Some(iso) = &s.iso {
        let cd_dev = if virtio { "sda" } else { "sdb" };
        x += &format!(
            "    <disk type='file' device='cdrom'>\n      <driver name='qemu' type='raw'/>\n      <source file='{}'/>\n      <target dev='{cd_dev}' bus='sata'/>\n      <readonly/>\n      <boot order='1'/>\n    </disk>\n",
            esc(iso)
        );
    }
    x += "    <controller type='usb' model='qemu-xhci' ports='15'/>\n";
    if let Some(net) = &s.network {
        let boot = if s.pxe { "      <boot order='1'/>\n" } else { "" };
        x += &format!("    <interface type='network'>\n      <source network='{}'/>\n      <model type='{net_model}'/>\n{boot}    </interface>\n", esc(net));
    }
    x += "    <channel type='unix'>\n      <target type='virtio' name='org.qemu.guest_agent.0'/>\n    </channel>\n";
    if !s.vnc {
        x += "    <channel type='spicevmc'>\n      <target type='virtio' name='com.redhat.spice.0'/>\n    </channel>\n";
    }
    x += "    <serial type='pty'>\n      <target port='0'/>\n    </serial>\n    <console type='pty'>\n      <target type='serial' port='0'/>\n    </console>\n";
    x += "    <input type='tablet' bus='usb'/>\n";
    // TCP on loopback works both locally (OpenGraphicsFD/TCP) and over `ssh -W`
    if s.vnc {
        x += "    <graphics type='vnc' autoport='yes'>\n      <listen type='address' address='127.0.0.1'/>\n    </graphics>\n";
    } else {
        x += "    <graphics type='spice' autoport='yes'>\n      <listen type='address' address='127.0.0.1'/>\n      <image compression='off'/>\n    </graphics>\n";
        x += "    <sound model='ich9'/>\n    <audio id='1' type='spice'/>\n";
    }
    x += &format!("    <video>\n      <model type='{video}' heads='1' primary='yes'/>\n    </video>\n");
    if !s.vnc {
        x += "    <redirdev bus='usb' type='spicevmc'/>\n    <redirdev bus='usb' type='spicevmc'/>\n";
    }
    x += "    <memballoon model='virtio'>\n      <stats period='5'/>\n    </memballoon>\n";
    x += "    <rng model='virtio'>\n      <backend model='random'>/dev/urandom</backend>\n    </rng>\n";
    if s.tpm {
        x += "    <tpm model='tpm-crb'>\n      <backend type='emulator' version='2.0'/>\n    </tpm>\n";
    }
    x += "  </devices>\n</domain>\n";
    x
}

#[tauri::command]
pub async fn create_vm(state: State<'_, AppState>, conn_id: String, spec: VmSpec) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        if !valid_name(&spec.name) {
            return Err("invalid name: use letters, digits, '.', '_' or '-' (max 64)".into());
        }
        if Domain::lookup_by_name(&c, &spec.name).is_ok() {
            return Err(format!("a VM named \"{}\" already exists", spec.name));
        }
        if let Some(k) = &spec.kernel {
            check_kernel_boot(k)?;
        }
        let (emulator, _) = find_emulator(&c).ok_or("no usable x86_64 QEMU was found on this host")?;

        // disk: create a qcow2 volume in the chosen pool, or reuse an existing file
        let mut created: Option<StorageVol> = None;
        let disk_path = match (spec.disk_gib, &spec.existing_disk) {
            (_, Some(p)) if !p.is_empty() => p.clone(),
            (Some(gib), _) => {
                let pool = StoragePool::lookup_by_name(&c, &spec.pool).map_err(e)?;
                let vol_xml = format!(
                    "<volume><name>{}.qcow2</name><capacity unit='GiB'>{gib}</capacity><target><format type='qcow2'/></target></volume>",
                    esc(&spec.name)
                );
                let vol = StorageVol::create_xml(&pool, &vol_xml, 0).map_err(e)?;
                let path = vol.get_path().map_err(e)?;
                created = Some(vol);
                path
            }
            _ => return Err("provide a disk size or an existing disk".into()),
        };

        let xml = build_xml(&spec, &emulator, &disk_path);
        let dom = match Domain::define_xml(&c, &xml) {
            Ok(d) => d,
            Err(err) => {
                if let Some(v) = created {
                    let _ = v.delete(0);
                }
                return Err(e(err));
            }
        };
        let uuid = dom.get_uuid_string().map_err(e)?;
        if spec.start {
            dom.create().map_err(|err| format!("VM created, but failed to start: {err}"))?;
        }
        Ok(uuid)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(family: Family, efi: bool, tpm: bool) -> VmSpec {
        VmSpec {
            name: "t<est>".into(), family, osinfo: Some("http://ubuntu.com/ubuntu/26.04".into()),
            vcpus: 2, memory_mib: 4096, disk_gib: Some(30), existing_disk: None, pool: "default".into(),
            iso: Some("/tmp/a b.iso".into()), network: Some("default".into()), efi, tpm, start: false, vnc: false, pxe: false, kernel: None,
        }
    }

    #[test]
    fn kernel_boot_xml() {
        let mut s = spec(Family::Linux, false, false);
        s.iso = None;
        s.kernel = Some(KernelBoot { kernel: "/pool/vmlinuz".into(), initrd: Some("/pool/initrd.gz".into()), cmdline: "console=ttyS0 url=http://h/x?a=1&b=2".into() });
        let x = build_xml(&s, "/usr/bin/qemu-system-x86_64", "/d.qcow2");
        roxmltree::Document::parse(&x).unwrap();
        assert!(x.contains("<kernel>/pool/vmlinuz</kernel>") && x.contains("<initrd>/pool/initrd.gz</initrd>"), "{x}");
        assert!(x.contains("a=1&amp;b=2") && x.contains("<on_reboot>destroy</on_reboot>"), "{x}");
        assert!(!x.contains("cdrom"));
        assert!(build_xml(&spec(Family::Linux, false, false), "/e", "/d").contains("<on_reboot>restart</on_reboot>"));
        let k = |p: &str, c: &str| KernelBoot { kernel: p.into(), initrd: None, cmdline: c.into() };
        assert!(check_kernel_boot(&k("/a/b", "x")).is_ok());
        assert!(check_kernel_boot(&k("rel", "x")).is_err());
        assert!(check_kernel_boot(&k("/a\nb", "x")).is_err());
        assert!(check_kernel_boot(&k("/a", "x\ny")).is_err());
    }

    #[test]
    fn pxe_boots_from_the_network_first() {
        let mut s = spec(Family::Linux, false, false);
        s.pxe = true;
        s.iso = None;
        let x = build_xml(&s, "/usr/bin/qemu-system-x86_64", "/var/lib/libvirt/images/t.qcow2");
        roxmltree::Document::parse(&x).expect("well-formed");
        let doc = roxmltree::Document::parse(&x).unwrap();
        let order = |tag: &str| doc.descendants().find(|n| n.has_tag_name(tag)).and_then(|n| n.descendants().find(|b| b.has_tag_name("boot"))).and_then(|b| b.attribute("order")).map(String::from);
        assert_eq!(order("interface").as_deref(), Some("1"));
        assert_eq!(order("disk").as_deref(), Some("2"));
        assert!(!x.contains("cdrom"));
    }

    #[test]
    fn vnc_has_no_spice_parts() {
        let mut s = spec(Family::Linux, true, false);
        s.vnc = true;
        let x = build_xml(&s, "/usr/bin/qemu-system-x86_64", "/var/lib/libvirt/images/t.qcow2");
        roxmltree::Document::parse(&x).expect("well-formed");
        assert!(x.contains("<graphics type='vnc'") && !x.contains("spice"), "{x}");
    }

    #[test]
    fn writes_sample_xml() {
        let dir = std::env::var("APUAMA_XML_OUT").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
        let mut vnc = spec(Family::Linux, false, false);
        vnc.vnc = true;
        for (n, s) in [("vnc", vnc), ("linux", spec(Family::Linux, true, false)), ("win11", spec(Family::Windows, true, true)), ("win7", spec(Family::WindowsLegacy, false, false))] {
            let x = build_xml(&s, "/usr/bin/qemu-system-x86_64", "/var/lib/libvirt/images/t.qcow2");
            assert!(x.contains("<name>t&lt;est&gt;</name>"));
            roxmltree::Document::parse(&x).expect("well-formed");
            std::fs::write(format!("{dir}/apuama-{n}.xml"), x).unwrap();
        }
    }
}
