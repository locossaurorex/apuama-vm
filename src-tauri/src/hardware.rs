//! Hardware view & editing (phase 3): CPU/memory, boot order, disks, NICs.
//!
//! Persistent changes are made by editing the *inactive* XML as a tree (xmltree) and
//! redefining the domain; hot-pluggable changes (disks, NICs) also go to the live VM.

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::connect::Connect;
use virt::domain::Domain;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::sys;
use xmltree::{Element, XMLNode};

use crate::libvirt::{e, esc, lookup, AppState, CmdResult};

// ---------------------------------------------------------------- read model

#[derive(Serialize)]
pub struct Disk {
    target: String,
    bus: String,
    device: String,
    source: Option<String>,
    format: Option<String>,
    /// TRIM/discard passed to the image (driver discard='unmap')
    discard: bool,
    /// driver cache mode ("" = libvirt default)
    cache: String,
    /// driver io mode ("" = libvirt default)
    io: String,
    boot_order: Option<u32>,
    capacity_bytes: Option<u64>,
    allocation_bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct Nic {
    mac: String,
    kind: String,
    source: Option<String>,
    model: Option<String>,
    link_up: bool,
    boot_order: Option<u32>,
}

#[derive(Serialize)]
pub struct Hardware {
    vcpus: u32,
    memory_mib: u64,
    /// memory the running guest currently has (balloon); None when the VM is off
    balloon_mib: Option<u64>,
    firmware: String,
    machine: String,
    cpu_mode: Option<String>,
    /// threads per core in the CPU topology (1 when none is set)
    cpu_threads: u32,
    /// guest NUMA nodes (1 = none)
    numa_nodes: u32,
    /// memory hot-plug: maximum memory (MiB, 0 = off), DIMM slots, and the DIMMs' sizes (MiB)
    max_memory_mib: u64,
    mem_slots: u32,
    dimms: Vec<u64>,
    boot_menu: bool,
    disks: Vec<Disk>,
    nics: Vec<Nic>,
    host_cpus: u32,
    host_memory_mib: u64,
    /// changes saved to config that differ from the running VM
    pending_restart: bool,
    shares: Vec<Share>,
    /// model of the primary <video> device ("" when the VM has none)
    video: String,
    tpm: bool,
    /// optional devices present: tablet, rng, watchdog
    usb: String,
    /// per-vCPU host CPU sets ("" = not pinned), one entry per vCPU
    vcpu_pins: Vec<String>,
    /// kernel path when the VM boots a kernel directly (installer from a mirror)
    direct_kernel: Option<String>,
    smbios: Smbios,
    on_crash: String,
    hyperv: Vec<String>,
    /// guest clock: "utc" or "localtime" (Windows expects localtime)
    clock: String,
    /// vCPUs online now (`<vcpu current>`); equals `vcpus` unless some are held offline
    vcpu_current: u32,
    /// host CPUs the vCPUs may run on, e.g. "0-3,8"; empty = any
    cpuset: String,
    extras: Vec<String>,
    /// model of the sound card ("" when none)
    sound: String,
}

#[derive(Serialize, Deserialize)]
pub struct Share {
    source: String,
    tag: String,
}

fn parse_shares(xml: &str) -> Vec<Share> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    doc.descendants()
        .filter(|n| n.has_tag_name("filesystem"))
        .filter_map(|f| {
            Some(Share {
                source: child(&f, "source")?.attribute("dir")?.into(),
                tag: child(&f, "target")?.attribute("dir")?.into(),
            })
        })
        .collect()
}

fn to_mib(n: &roxmltree::Node) -> u64 {
    let v: u64 = n.text().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    match n.attribute("unit").unwrap_or("KiB") {
        "b" | "bytes" => v / 1024 / 1024,
        "KB" => v * 1000 / 1024 / 1024,
        "k" | "KiB" => v / 1024,
        "MB" => v * 1_000_000 / 1024 / 1024,
        "M" | "MiB" => v,
        "GB" => v * 1_000_000_000 / 1024 / 1024,
        "G" | "GiB" => v * 1024,
        _ => v / 1024,
    }
}

fn child<'a>(n: &roxmltree::Node<'a, 'a>, tag: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn boot_of(n: &roxmltree::Node) -> Option<u32> {
    child(n, "boot").and_then(|b| b.attribute("order")).and_then(|o| o.parse().ok())
}

fn parse_hw(xml: &str) -> CmdResult<(u32, u64, String, String, Option<String>, bool, Vec<Disk>, Vec<Nic>)> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let root = doc.root_element();
    let vcpus = child(&root, "vcpu").and_then(|v| v.text()).and_then(|t| t.trim().parse().ok()).unwrap_or(1);
    let memory_mib = child(&root, "memory").map(|m| to_mib(&m)).unwrap_or(0);
    let os = child(&root, "os");
    let firmware = match os {
        Some(o) if o.attribute("firmware") == Some("efi") || child(&o, "loader").map(|l| l.attribute("type") == Some("pflash")).unwrap_or(false) => "efi",
        _ => "bios",
    }
    .to_string();
    let machine = os.and_then(|o| child(&o, "type")).and_then(|t| t.attribute("machine")).unwrap_or("").to_string();
    let boot_menu = os.and_then(|o| child(&o, "bootmenu")).map(|b| b.attribute("enable") == Some("yes")).unwrap_or(false);
    let cpu_mode = child(&root, "cpu").and_then(|c| c.attribute("mode")).map(String::from);

    let devices = child(&root, "devices").ok_or("XML without <devices>")?;
    let disks = devices
        .children()
        .filter(|n| n.has_tag_name("disk"))
        .filter_map(|d| {
            let t = child(&d, "target")?;
            Some(Disk {
                target: t.attribute("dev")?.into(),
                bus: t.attribute("bus").unwrap_or("").into(),
                device: d.attribute("device").unwrap_or("disk").into(),
                source: child(&d, "source").and_then(|s| s.attribute("file").or(s.attribute("dev")).or(s.attribute("volume")).map(String::from).or_else(|| net_source(&s))),
                format: child(&d, "driver").and_then(|s| s.attribute("type")).map(String::from),
                cache: child(&d, "driver").and_then(|s| s.attribute("cache")).unwrap_or("").into(),
                io: child(&d, "driver").and_then(|s| s.attribute("io")).unwrap_or("").into(),
                discard: child(&d, "driver").and_then(|s| s.attribute("discard")) == Some("unmap"),
                boot_order: boot_of(&d),
                capacity_bytes: None,
                allocation_bytes: None,
            })
        })
        .collect();
    let nics = devices
        .children()
        .filter(|n| n.has_tag_name("interface"))
        .map(|i| Nic {
            mac: child(&i, "mac").and_then(|m| m.attribute("address")).unwrap_or("").into(),
            kind: i.attribute("type").unwrap_or("").into(),
            source: child(&i, "source").and_then(|s| s.attribute("network").or(s.attribute("bridge")).or(s.attribute("dev"))).map(String::from),
            model: child(&i, "model").and_then(|m| m.attribute("type")).map(String::from),
            link_up: child(&i, "link").map(|l| l.attribute("state") != Some("down")).unwrap_or(true),
            boot_order: boot_of(&i),
        })
        .collect();
    Ok((vcpus, memory_mib, firmware, machine, cpu_mode, boot_menu, disks, nics))
}

#[tauri::command]
pub async fn get_hardware(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<Hardware> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Hardware> {
        let d = lookup(&c, &uuid)?;
        let inactive = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?;
        let (vcpus, memory_mib, firmware, machine, cpu_mode, boot_menu, mut disks, nics) = parse_hw(&inactive)?;
        for dk in disks.iter_mut().filter(|d| d.device == "disk") {
            if let Ok(bi) = d.get_block_info(&dk.target, 0) {
                dk.capacity_bytes = Some(bi.capacity);
                dk.allocation_bytes = Some(bi.allocation);
            }
        }
        let mem_hot = parse_mem_hotplug(&inactive);
        let mut balloon_mib = None;
        let pending_restart = d.is_active().unwrap_or(false) && {
            let live = d.get_xml_desc(0).map_err(e)?;
            balloon_mib = parse_current_memory(&live);
            let (lv, lm, ..) = parse_hw(&live)?;
            lv != vcpus || lm != memory_mib
        };
        let ni = c.get_node_info().map_err(e)?;
        Ok(Hardware {
            vcpus, memory_mib, balloon_mib, firmware, machine, cpu_mode, boot_menu, disks, nics,
            host_cpus: ni.cpus,
            host_memory_mib: ni.memory / 1024,
            pending_restart,
            shares: parse_shares(&inactive),
            video: parse_video(&inactive),
            cpu_threads: parse_threads(&inactive),
            max_memory_mib: mem_hot.0,
            mem_slots: mem_hot.1,
            dimms: mem_hot.2,
            numa_nodes: roxmltree::Document::parse(&inactive).ok().map(|d| d.descendants().filter(|n| n.has_tag_name("cell") && n.parent().is_some_and(|p| p.has_tag_name("numa"))).count() as u32).filter(|n| *n > 0).unwrap_or(1),
            tpm: parse_tpm(&inactive),
            usb: parse_usb(&inactive),
            vcpu_pins: parse_vcpu_pins(&inactive, vcpus),
            direct_kernel: parse_direct_kernel(&inactive),
            smbios: parse_smbios(&inactive),
            on_crash: parse_on_crash(&inactive),
            hyperv: parse_hyperv(&inactive),
            clock: parse_clock(&inactive),
            vcpu_current: parse_vcpu_current(&inactive),
            cpuset: parse_cpuset(&inactive),
            extras: parse_extras(&inactive),
            sound: parse_sound(&inactive),
        })
    })
    .await
    .map_err(|x| x.to_string())?
}

// ---------------------------------------------------------------- xml editing

fn load_tree(d: &Domain) -> CmdResult<Element> {
    let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE | sys::VIR_DOMAIN_XML_SECURE).map_err(e)?;
    Element::parse(xml.as_bytes()).map_err(|x| x.to_string())
}

fn save_tree(c: &Connect, root: &Element) -> CmdResult<()> {
    let mut buf = Vec::new();
    root.write_with_config(&mut buf, xmltree::EmitterConfig::new().perform_indent(true).write_document_declaration(false))
        .map_err(|x| x.to_string())?;
    let xml = String::from_utf8(buf).map_err(|x| x.to_string())?;
    Domain::define_xml(c, &xml).map(|_| ()).map_err(e)
}

fn elem(name: &str, attrs: &[(&str, &str)], text: Option<&str>) -> Element {
    let mut el = Element::new(name);
    for (k, v) in attrs {
        el.attributes.insert((*k).into(), (*v).into());
    }
    if let Some(t) = text {
        el.children.push(XMLNode::Text(t.into()));
    }
    el
}

fn set_text(el: &mut Element, text: &str) {
    el.children.retain(|n| !matches!(n, XMLNode::Text(_)));
    el.children.push(XMLNode::Text(text.into()));
}

fn remove_children(el: &mut Element, name: &str) {
    el.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == name));
}

/// Video models offered in the UI; each is a plain `<model type=…/>` libvirt fills in.
const VIDEO_MODELS: [&str; 4] = ["virtio", "qxl", "vga", "bochs"];

fn parse_video(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| {
            d.descendants()
                .find(|n| n.has_tag_name("video"))
                .and_then(|v| v.children().find(|c| c.has_tag_name("model")).and_then(|m| m.attribute("type").map(String::from)))
        })
        .unwrap_or_default()
}

const NIC_MODELS: [&str; 4] = ["virtio", "e1000e", "e1000", "rtl8139"];
const SOUND_MODELS: [&str; 3] = ["ich9", "ac97", "ich6"];

fn parse_sound(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| d.descendants().find(|n| n.has_tag_name("sound")).and_then(|n| n.attribute("model").map(String::from)))
        .unwrap_or_default()
}

/// Set the sound card model; "" removes the card. A SPICE display gets a matching
/// `<audio type='spice'>` backend so the sound reaches the console.
pub fn apply_sound(root: &mut Element, model: &str) -> CmdResult<()> {
    if !model.is_empty() && !SOUND_MODELS.contains(&model) {
        return Err("invalid sound model".into());
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    let spice = has_spice(devices);
    remove_children(devices, "sound");
    if model.is_empty() {
        remove_children(devices, "audio");
        return Ok(());
    }
    devices.children.push(XMLNode::Element(elem("sound", &[("model", model)], None)));
    if spice && devices.get_child("audio").is_none() {
        devices.children.push(XMLNode::Element(elem("audio", &[("id", "1"), ("type", "spice")], None)));
    }
    Ok(())
}

fn parse_tpm(xml: &str) -> bool {
    roxmltree::Document::parse(xml).map(|d| d.descendants().any(|n| n.has_tag_name("tpm"))).unwrap_or(false)
}

/// Switch between legacy BIOS and UEFI: libvirt picks the firmware files (and creates the
/// NVRAM) itself at the next start, so loader/nvram/secure-boot settings are dropped.
pub fn apply_firmware(root: &mut Element, efi: bool) -> CmdResult<()> {
    let os = root.get_mut_child("os").ok_or("XML without <os>")?;
    for tag in ["loader", "nvram", "firmware"] {
        remove_children(os, tag);
    }
    if efi {
        os.attributes.insert("firmware".into(), "efi".into());
        // UEFI needs ACPI; libvirt refuses to define the VM otherwise
        let feat = match root.get_mut_child("features") {
            Some(f) => f,
            None => {
                root.children.push(XMLNode::Element(elem("features", &[], None)));
                root.get_mut_child("features").unwrap()
            }
        };
        if feat.get_child("acpi").is_none() {
            feat.children.push(XMLNode::Element(elem("acpi", &[], None)));
        }
    } else {
        os.attributes.remove("firmware");
    }
    Ok(())
}

#[tauri::command]
pub async fn set_firmware(state: State<'_, AppState>, conn_id: String, uuid: String, efi: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if d.is_active().unwrap_or(false) {
            return Err("shut the VM down first to change the firmware".into());
        }
        let mut root = load_tree(&d)?;
        apply_firmware(&mut root, efi)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

const EXTRAS: [&str; 8] = ["tablet", "keyboard", "mouse", "rng", "watchdog", "panic", "guest-agent", "spice-agent"];

/// The virtio port name of the extras that are channels between the host and an agent in the guest.
fn channel_name(kind: &str) -> Option<&'static str> {
    match kind {
        "guest-agent" => Some("org.qemu.guest_agent.0"),
        "spice-agent" => Some("com.redhat.spice.0"),
        _ => None,
    }
}

fn is_channel(e: &Element, name: &str) -> bool {
    e.name == "channel" && e.get_child("target").and_then(|t| t.attributes.get("name")).map(String::as_str) == Some(name)
}

fn has_spice(devices: &Element) -> bool {
    devices.children.iter().any(|c| matches!(c, XMLNode::Element(g) if g.name == "graphics" && g.attributes.get("type").map(String::as_str) == Some("spice")))
}

/// Extras that are an <input> of that type (keyboard and mouse only count on the USB bus: the
/// PS/2 pair libvirt adds on its own is not ours to remove).
fn is_input(kind: &str) -> bool {
    matches!(kind, "tablet" | "keyboard" | "mouse")
}

fn input_matches(e: &Element, kind: &str) -> bool {
    e.name == "input" && e.attributes.get("type").map(String::as_str) == Some(kind) && (kind == "tablet" || e.attributes.get("bus").map(String::as_str) == Some("usb"))
}

/// What the guest sees as its machine identity (SMBIOS "system" entries).
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Smbios {
    manufacturer: String,
    product: String,
    version: String,
    serial: String,
}

fn parse_smbios(xml: &str) -> Smbios {
    let mut out = Smbios::default();
    let Ok(doc) = roxmltree::Document::parse(xml) else { return out };
    let Some(sys) = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("sysinfo") && n.attribute("type") == Some("smbios"))
        .and_then(|n| n.children().find(|c| c.has_tag_name("system")))
    else {
        return out;
    };
    for en in sys.children().filter(|c| c.has_tag_name("entry")) {
        let v = en.text().unwrap_or("").trim().to_string();
        match en.attribute("name") {
            Some("manufacturer") => out.manufacturer = v,
            Some("product") => out.product = v,
            Some("version") => out.version = v,
            Some("serial") => out.serial = v,
            _ => {}
        }
    }
    out
}

/// Set (or clear, when every field is empty) the SMBIOS system identity.
pub fn apply_smbios(root: &mut Element, sm: &Smbios) -> CmdResult<()> {
    let vals = [("manufacturer", &sm.manufacturer), ("product", &sm.product), ("version", &sm.version), ("serial", &sm.serial)];
    for (_, v) in vals {
        if v.len() > 64 || v.chars().any(|c| c.is_control()) {
            return Err("invalid machine identity text".into());
        }
    }
    root.children.retain(|c| !matches!(c, XMLNode::Element(e) if e.name == "sysinfo" && e.attributes.get("type").map(String::as_str) == Some("smbios")));
    let os = root.get_mut_child("os").ok_or("XML without <os>")?;
    remove_children(os, "smbios");
    if vals.iter().all(|(_, v)| v.trim().is_empty()) {
        return Ok(());
    }
    let mut system = elem("system", &[], None);
    for (name, v) in vals.iter().filter(|(_, v)| !v.trim().is_empty()) {
        system.children.push(XMLNode::Element(elem("entry", &[("name", name)], Some(v.trim()))));
    }
    os.children.push(XMLNode::Element(elem("smbios", &[("mode", "sysinfo")], None)));
    let mut info = elem("sysinfo", &[("type", "smbios")], None);
    info.children.push(XMLNode::Element(system));
    // sysinfo goes right after <os> (libvirt does not care about order, but readers do)
    let pos = root.children.iter().position(|c| matches!(c, XMLNode::Element(e) if e.name == "os")).map(|i| i + 1).unwrap_or(root.children.len());
    root.children.insert(pos, XMLNode::Element(info));
    Ok(())
}

#[tauri::command]
pub async fn set_smbios(state: State<'_, AppState>, conn_id: String, uuid: String, smbios: Smbios) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_smbios(&mut root, &smbios)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_direct_kernel(xml: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let os = doc.root_element().children().find(|n| n.has_tag_name("os"))?;
    os.children().find(|n| n.has_tag_name("kernel")).and_then(|k| k.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Stop booting a kernel directly: the VM starts from its disk again (and reboots normally).
pub fn apply_clear_kernel(root: &mut Element) -> CmdResult<()> {
    let os = root.get_mut_child("os").ok_or("XML without <os>")?;
    for tag in ["kernel", "initrd", "cmdline"] {
        remove_children(os, tag);
    }
    if let Some(r) = root.get_mut_child("on_reboot") {
        set_text(r, "restart");
    }
    Ok(())
}

#[tauri::command]
pub async fn clear_direct_kernel(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if d.is_active().unwrap_or(false) {
            return Err("shut the VM down first to change the boot".into());
        }
        let mut root = load_tree(&d)?;
        apply_clear_kernel(&mut root)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

const CRASH_ACTIONS: [&str; 5] = ["destroy", "restart", "preserve", "coredump-destroy", "coredump-restart"];

fn parse_on_crash(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| d.root_element().children().find(|n| n.has_tag_name("on_crash")).and_then(|n| n.text().map(|t| t.trim().to_string())))
        .unwrap_or_else(|| "destroy".into())
}

/// What libvirt does when the guest crashes (reported by pvpanic or the hypervisor).
pub fn apply_on_crash(root: &mut Element, action: &str) -> CmdResult<()> {
    if !CRASH_ACTIONS.contains(&action) {
        return Err("unknown crash action".into());
    }
    match root.get_mut_child("on_crash") {
        Some(el) => set_text(el, action),
        None => root.children.push(XMLNode::Element(elem("on_crash", &[], Some(action)))),
    }
    Ok(())
}

#[tauri::command]
pub async fn set_on_crash(state: State<'_, AppState>, conn_id: String, uuid: String, action: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_on_crash(&mut root, &action)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Hyper-V enlightenments libvirt can switch on, and what each needs to work.
const HYPERV_FLAGS: [(&str, Option<&str>); 11] = [
    ("relaxed", None),
    ("vapic", None),
    ("spinlocks", None),
    ("vpindex", None),
    ("runtime", None),
    ("synic", None),
    ("stimer", Some("synic")),
    ("reset", None),
    ("frequencies", None),
    ("tlbflush", Some("vpindex")),
    ("ipi", Some("vpindex")),
];

/// Hyper-V flags that are on, in `HYPERV_FLAGS` order.
fn parse_hyperv(xml: &str) -> Vec<String> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    let Some(h) = doc.descendants().find(|n| n.has_tag_name("hyperv")) else { return vec![] };
    HYPERV_FLAGS
        .iter()
        .filter(|(f, _)| h.children().any(|c| c.has_tag_name(*f) && c.attribute("state") != Some("off")))
        .map(|(f, _)| f.to_string())
        .collect()
}

/// Hyper-V enlightenments make Windows guests faster and lighter on the host. An empty
/// list turns them (and the Hyper-V clock) off.
pub fn apply_hyperv(root: &mut Element, flags: &[String]) -> CmdResult<()> {
    for f in flags {
        match HYPERV_FLAGS.iter().find(|(n, _)| n == f) {
            None => return Err("invalid Hyper-V flags".into()),
            Some((_, Some(dep))) if !flags.iter().any(|x| x == dep) => return Err("invalid Hyper-V flags".into()),
            _ => {}
        }
    }
    let on = !flags.is_empty();
    if root.get_child("features").is_none() {
        root.children.push(XMLNode::Element(elem("features", &[], None)));
    }
    let f = root.get_mut_child("features").unwrap();
    remove_children(f, "hyperv");
    if on {
        let mut h = elem("hyperv", &[("mode", "custom")], None);
        for (n, _) in HYPERV_FLAGS.iter().filter(|(n, _)| flags.iter().any(|x| x == n)) {
            let mut a = vec![("state", "on")];
            if *n == "spinlocks" {
                a.push(("retries", "8191"));
            }
            h.children.push(XMLNode::Element(elem(n, &a, None)));
        }
        f.children.push(XMLNode::Element(h));
    }
    if root.get_child("clock").is_none() {
        root.children.push(XMLNode::Element(elem("clock", &[("offset", "localtime")], None)));
    }
    let clock = root.get_mut_child("clock").unwrap();
    clock.children.retain(|c| !matches!(c, XMLNode::Element(t) if t.name == "timer" && t.attributes.get("name").map(String::as_str) == Some("hypervclock")));
    if on {
        clock.children.push(XMLNode::Element(elem("timer", &[("name", "hypervclock"), ("present", "yes")], None)));
    }
    Ok(())
}

#[tauri::command]
pub async fn set_hyperv(state: State<'_, AppState>, conn_id: String, uuid: String, flags: Vec<String>) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_hyperv(&mut root, &flags)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_clock(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| d.root_element().children().find(|n| n.has_tag_name("clock")).and_then(|c| c.attribute("offset").map(String::from)))
        .unwrap_or_else(|| "utc".into())
}

/// Guest clock offset. Windows keeps local time in the hardware clock, Linux keeps UTC.
pub fn apply_clock(root: &mut Element, offset: &str) -> CmdResult<()> {
    if !matches!(offset, "utc" | "localtime") {
        return Err("unknown clock offset".into());
    }
    match root.get_mut_child("clock") {
        Some(c) => {
            c.attributes.insert("offset".into(), offset.into());
        }
        None => root.children.push(XMLNode::Element(elem("clock", &[("offset", offset)], None))),
    }
    Ok(())
}

#[tauri::command]
pub async fn set_clock(state: State<'_, AppState>, conn_id: String, uuid: String, offset: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_clock(&mut root, &offset)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_vcpu_current(xml: &str) -> u32 {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| {
            let v = d.root_element().children().find(|n| n.has_tag_name("vcpu"))?;
            let max: u32 = v.text()?.trim().parse().ok()?;
            Some(v.attribute("current").and_then(|c| c.parse().ok()).unwrap_or(max))
        })
        .unwrap_or(1)
}

/// How many of the defined vCPUs are online (the rest can be plugged in later, live).
pub fn apply_vcpu_current(root: &mut Element, n: u32) -> CmdResult<()> {
    let v = root.get_mut_child("vcpu").ok_or("XML without <vcpu>")?;
    let max: u32 = v.get_text().and_then(|t| t.trim().parse().ok()).unwrap_or(1);
    if n == 0 || n > max {
        return Err("the online vCPUs must be between 1 and the VM's vCPU count".into());
    }
    if n == max {
        v.attributes.remove("current");
    } else {
        v.attributes.insert("current".into(), n.to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn set_vcpu_current(state: State<'_, AppState>, conn_id: String, uuid: String, n: u32) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_vcpu_current(&mut root, n)?; // validates against the maximum
        if d.is_active().unwrap_or(false) {
            // hot-plug now; CONFIG keeps it for the next boot
            d.set_vcpus_flags(n, sys::VIR_DOMAIN_AFFECT_LIVE | sys::VIR_DOMAIN_AFFECT_CONFIG).map_err(e)?;
            Ok(())
        } else {
            save_tree(&c, &root)
        }
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_cpuset(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| d.root_element().children().find(|n| n.has_tag_name("vcpu")).and_then(|v| v.attribute("cpuset").map(String::from)))
        .unwrap_or_default()
}

/// "0-3,8" is valid when every number is below `host_cpus` and ranges ascend; "" is valid.
fn check_cpuset(set: &str, host_cpus: u32) -> CmdResult<()> {
    if set.is_empty() {
        return Ok(());
    }
    for part in set.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u32, u32) = match (a.parse(), b.parse()) {
            (Ok(a), Ok(b)) => (a, b),
            _ => return Err("invalid CPU set".into()),
        };
        if a > b || b >= host_cpus {
            return Err("invalid CPU set".into());
        }
    }
    Ok(())
}

/// Pin all vCPUs to a set of host CPUs ("0-3,8"); an empty set removes the pinning.
pub fn apply_cpuset(root: &mut Element, set: &str, host_cpus: u32) -> CmdResult<()> {
    let set = set.trim();
    check_cpuset(set, host_cpus)?;
    let v = root.get_mut_child("vcpu").ok_or("XML without <vcpu>")?;
    if set.is_empty() {
        v.attributes.remove("cpuset");
    } else {
        v.attributes.insert("cpuset".into(), set.into());
    }
    Ok(())
}

/// Per-vCPU pins from `<cputune><vcpupin>`: one entry per vCPU, "" when not pinned.
fn parse_vcpu_pins(xml: &str, vcpus: u32) -> Vec<String> {
    let mut out = vec![String::new(); vcpus as usize];
    if let Ok(doc) = roxmltree::Document::parse(xml) {
        for pin in doc.descendants().filter(|n| n.has_tag_name("vcpupin")) {
            if let (Some(i), Some(set)) = (pin.attribute("vcpu").and_then(|v| v.parse::<usize>().ok()), pin.attribute("cpuset")) {
                if i < out.len() {
                    out[i] = set.to_string();
                }
            }
        }
    }
    out
}

/// Pin each vCPU to its own host CPU set (`pins[i]` for vCPU i, "" = free). Replaces the
/// <vcpupin> entries and leaves the rest of <cputune> alone.
pub fn apply_vcpu_pins(root: &mut Element, pins: &[String], host_cpus: u32) -> CmdResult<()> {
    let vcpus: usize = root.get_child("vcpu").and_then(|v| v.get_text()).and_then(|t| t.trim().parse().ok()).unwrap_or(1);
    if pins.len() != vcpus {
        return Err("invalid CPU set: one entry per vCPU is needed".into());
    }
    for p in pins {
        check_cpuset(p.trim(), host_cpus)?;
    }
    if root.get_child("cputune").is_none() {
        // <cputune> goes after <vcpu>
        let pos = root.children.iter().position(|c| matches!(c, XMLNode::Element(e) if e.name == "vcpu")).map(|i| i + 1).unwrap_or(root.children.len());
        root.children.insert(pos, XMLNode::Element(elem("cputune", &[], None)));
    }
    let tune = root.get_mut_child("cputune").unwrap();
    remove_children(tune, "vcpupin");
    for (i, p) in pins.iter().enumerate().filter(|(_, p)| !p.trim().is_empty()) {
        tune.children.insert(i.min(tune.children.len()), XMLNode::Element(elem("vcpupin", &[("vcpu", &i.to_string()), ("cpuset", p.trim())], None)));
    }
    if tune.children.is_empty() {
        root.children.retain(|c| !matches!(c, XMLNode::Element(e) if e.name == "cputune"));
    }
    Ok(())
}

#[tauri::command]
pub async fn set_vcpu_pins(state: State<'_, AppState>, conn_id: String, uuid: String, pins: Vec<String>) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_vcpu_pins(&mut root, &pins, c.get_node_info().map_err(e)?.cpus)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_cpuset(state: State<'_, AppState>, conn_id: String, uuid: String, set: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_cpuset(&mut root, &set, c.get_node_info().map_err(e)?.cpus)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

pub const USB_MODELS: [&str; 4] = ["qemu-xhci", "nec-xhci", "ich9-ehci1", "none"];

/// The model of the first USB controller ("none" when there is none).
fn parse_usb(xml: &str) -> String {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| {
            d.descendants()
                .find(|n| n.has_tag_name("controller") && n.attribute("type") == Some("usb"))
                .map(|n| n.attribute("model").unwrap_or("piix3-uhci").to_string())
        })
        .unwrap_or_else(|| "none".into())
}

/// Replace every USB controller (and its companions) with a single one of `model`.
/// Devices pinned to an old USB bus/port lose that address so libvirt re-assigns it.
pub fn apply_usb(root: &mut Element, model: &str) -> CmdResult<()> {
    if !USB_MODELS.contains(&model) {
        return Err("unknown USB controller".into());
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    devices.children.retain(|c| !matches!(c, XMLNode::Element(e) if e.name == "controller" && e.attributes.get("type").map(String::as_str) == Some("usb")));
    for c in devices.children.iter_mut() {
        if let XMLNode::Element(d) = c {
            d.children.retain(|a| !matches!(a, XMLNode::Element(x) if x.name == "address" && x.attributes.get("type").map(String::as_str) == Some("usb")));
        }
    }
    let attrs: Vec<(&str, &str)> = if model == "qemu-xhci" { vec![("type", "usb"), ("model", model), ("ports", "15")] } else { vec![("type", "usb"), ("model", model)] };
    devices.children.push(XMLNode::Element(elem("controller", &attrs, None)));
    Ok(())
}

#[tauri::command]
pub async fn set_usb_controller(state: State<'_, AppState>, conn_id: String, uuid: String, model: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if d.is_active().unwrap_or(false) {
            return Err("shut the VM down first to change the USB controller".into());
        }
        let mut root = load_tree(&d)?;
        apply_usb(&mut root, &model)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_extras(xml: &str) -> Vec<String> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    let has = |k: &str| {
        doc.descendants().any(|n| match k {
            "tablet" | "keyboard" | "mouse" => n.has_tag_name("input") && n.attribute("type") == Some(k) && (k == "tablet" || n.attribute("bus") == Some("usb")),
            other => match channel_name(other) {
                Some(name) => n.has_tag_name("channel") && n.children().any(|t| t.has_tag_name("target") && t.attribute("name") == Some(name)),
                None => n.has_tag_name(other),
            },
        })
    };
    EXTRAS.iter().filter(|k| has(k)).map(|k| k.to_string()).collect()
}

/// Add or remove one optional device: a USB tablet (absolute mouse), the VirtIO random
/// number generator, an i6300esb watchdog that resets the VM when the guest hangs, or the
/// channel an agent inside the guest talks through.
pub fn apply_extra(root: &mut Element, kind: &str, on: bool) -> CmdResult<()> {
    if !EXTRAS.contains(&kind) {
        return Err("unknown device".into());
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    if on && kind == "spice-agent" && !has_spice(devices) {
        return Err("the SPICE agent channel needs a SPICE display".into()); // the VM would not start
    }
    // only this kind of <input> or <channel> goes; the others stay
    devices.children.retain(|c| match c {
        XMLNode::Element(e) if is_input(kind) => !input_matches(e, kind),
        XMLNode::Element(e) if channel_name(kind).is_some_and(|n| is_channel(e, n)) => false,
        XMLNode::Element(e) => e.name != kind,
        _ => true,
    });
    if on {
        let dev = match kind {
            "tablet" | "keyboard" | "mouse" => elem("input", &[("type", kind), ("bus", "usb")], None),
            "watchdog" => elem("watchdog", &[("model", "i6300esb"), ("action", "reset")], None),
            "panic" => elem("panic", &[("model", "isa")], None),
            "guest-agent" | "spice-agent" => {
                let mut ch = elem("channel", &[("type", if kind == "spice-agent" { "spicevmc" } else { "unix" })], None);
                ch.children.push(XMLNode::Element(elem("target", &[("type", "virtio"), ("name", channel_name(kind).unwrap_or_default())], None)));
                ch
            }
            _ => {
                let mut r = elem("rng", &[("model", "virtio")], None);
                r.children.push(XMLNode::Element(elem("backend", &[("model", "random")], Some("/dev/urandom"))));
                r
            }
        };
        devices.children.push(XMLNode::Element(dev));
    }
    Ok(())
}

#[tauri::command]
pub async fn set_extra(state: State<'_, AppState>, conn_id: String, uuid: String, kind: String, on: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_extra(&mut root, &kind, on)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Add (a TPM 2.0 emulated by swtpm) or remove the VM's TPM device.
pub fn apply_tpm(root: &mut Element, enabled: bool) -> CmdResult<()> {
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    remove_children(devices, "tpm");
    if enabled {
        let mut tpm = elem("tpm", &[("model", "tpm-crb")], None);
        tpm.children.push(XMLNode::Element(elem("backend", &[("type", "emulator"), ("version", "2.0")], None)));
        devices.children.push(XMLNode::Element(tpm));
    }
    Ok(())
}

/// Replace the video device's model (dropping vram/ram sizes that belong to the old one).
pub fn apply_video(root: &mut Element, model: &str) -> CmdResult<()> {
    if !VIDEO_MODELS.contains(&model) {
        return Err("invalid video model".into());
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    let new_model = XMLNode::Element(elem("model", &[("type", model), ("heads", "1"), ("primary", "yes")], None));
    match devices.get_mut_child("video") {
        Some(v) => {
            v.children.retain(|c| !matches!(c, XMLNode::Element(m) if m.name == "model"));
            v.children.insert(0, new_model);
            v.attributes.clear();
        }
        None => {
            let mut v = elem("video", &[], None);
            v.children.push(new_model);
            devices.children.push(XMLNode::Element(v));
        }
    }
    Ok(())
}

const DISK_IO: [&str; 4] = ["", "native", "threads", "io_uring"];
const DISK_CACHES: [&str; 6] = ["", "none", "writeback", "writethrough", "directsync", "unsafe"];

/// Set the cache mode of one disk ("" = libvirt default).
pub fn apply_cache(root: &mut Element, target: &str, mode: &str) -> CmdResult<()> {
    if !DISK_CACHES.contains(&mode) {
        return Err("invalid cache mode".into());
    }
    set_driver_attr(root, target, "cache", mode)
}

/// Set the asynchronous I/O mode of one disk ("" = libvirt default).
pub fn apply_io(root: &mut Element, target: &str, mode: &str) -> CmdResult<()> {
    if !DISK_IO.contains(&mode) {
        return Err("invalid I/O mode".into());
    }
    set_driver_attr(root, target, "io", mode)
}

fn set_driver_attr(root: &mut Element, target: &str, attr: &str, mode: &str) -> CmdResult<()> {
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    for dev in devices.children.iter_mut() {
        let XMLNode::Element(d) = dev else { continue };
        if d.name != "disk" || d.get_child("target").and_then(|t| t.attributes.get("dev")).map(String::as_str) != Some(target) {
            continue;
        }
        if d.get_child("driver").is_none() {
            d.children.insert(0, XMLNode::Element(elem("driver", &[("name", "qemu")], None)));
        }
        let drv = d.get_mut_child("driver").unwrap();
        if mode.is_empty() {
            drv.attributes.remove(attr);
        } else {
            drv.attributes.insert(attr.into(), mode.into());
        }
        return Ok(());
    }
    Err(format!("no disk {target}"))
}

#[tauri::command]
pub async fn set_disk_io(state: State<'_, AppState>, conn_id: String, uuid: String, target: String, mode: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_io(&mut root, &target, &mode)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_disk_cache(state: State<'_, AppState>, conn_id: String, uuid: String, target: String, mode: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_cache(&mut root, &target, &mode)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Turn TRIM/discard on or off for one disk, so deleted guest data shrinks a sparse image.
pub fn apply_discard(root: &mut Element, target: &str, on: bool) -> CmdResult<()> {
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    for dev in devices.children.iter_mut() {
        let XMLNode::Element(d) = dev else { continue };
        if d.name != "disk" || d.get_child("target").and_then(|t| t.attributes.get("dev")).map(String::as_str) != Some(target) {
            continue;
        }
        if d.get_child("target").and_then(|t| t.attributes.get("bus")).map(String::as_str) == Some("ide") {
            return Err("TRIM needs a virtio, SCSI or SATA disk".into());
        }
        if d.get_child("driver").is_none() {
            d.children.insert(0, XMLNode::Element(elem("driver", &[("name", "qemu")], None)));
        }
        let drv = d.get_mut_child("driver").unwrap();
        if on {
            drv.attributes.insert("discard".into(), "unmap".into());
        } else {
            drv.attributes.remove("discard");
        }
        return Ok(());
    }
    Err(format!("no disk {target}"))
}

/// CPU count and memory, saved to the persistent config (applies on next boot).
pub fn apply_resources(root: &mut Element, vcpus: u32, memory_mib: u64) {
    let v = vcpus.to_string();
    match root.get_mut_child("vcpu") {
        Some(el) => {
            el.attributes.remove("current");
            set_text(el, &v);
        }
        None => root.children.push(XMLNode::Element(elem("vcpu", &[("placement", "static")], Some(&v)))),
    }
    let kib = (memory_mib * 1024).to_string();
    for tag in ["memory", "currentMemory"] {
        match root.get_mut_child(tag) {
            Some(el) => {
                el.attributes.insert("unit".into(), "KiB".into());
                set_text(el, &kib);
            }
            None => root.children.push(XMLNode::Element(elem(tag, &[("unit", "KiB")], Some(&kib)))),
        }
    }
    // keep an explicit topology consistent with the new count
    if let Some(cpu) = root.get_mut_child("cpu") {
        if let Some(t) = cpu.get_mut_child("topology") {
            t.attributes.insert("sockets".into(), "1".into());
            t.attributes.insert("dies".into(), "1".into());
            t.attributes.insert("cores".into(), v.clone());
            t.attributes.insert("threads".into(), "1".into());
        }
    }
    let nodes = numa_cells(root);
    if nodes > 0 {
        let _ = apply_numa(root, nodes.min(vcpus), vcpus);
    }
}

/// (max memory MiB, slots, DIMM sizes MiB) from the persistent XML.
fn parse_mem_hotplug(xml: &str) -> (u64, u32, Vec<u64>) {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return (0, 0, vec![]) };
    let root = doc.root_element();
    let max = root.children().find(|n| n.has_tag_name("maxMemory"));
    let dimms = root
        .descendants()
        .filter(|n| n.has_tag_name("memory") && n.attribute("model") == Some("dimm"))
        .filter_map(|m| m.descendants().find(|n| n.has_tag_name("size")).map(|n| to_mib(&n)))
        .collect();
    (max.map(|n| to_mib(&n)).unwrap_or(0), max.and_then(|m| m.attribute("slots")?.parse().ok()).unwrap_or(0), dimms)
}

/// Allow memory hot-plug: a maximum and a number of DIMM slots (0 slots = off).
/// DIMMs live on a guest NUMA node, so one is created if the VM has none.
pub fn apply_max_memory(root: &mut Element, slots: u32, max_mib: u64, vcpus: u32) -> CmdResult<()> {
    if slots == 0 {
        if root.children.iter().any(|c| matches!(c, XMLNode::Element(d) if d.name == "devices" && d.children.iter().any(|x| matches!(x, XMLNode::Element(m) if m.name == "memory")))) {
            return Err("remove the DIMMs first".into());
        }
        root.children.retain(|c| !matches!(c, XMLNode::Element(e) if e.name == "maxMemory"));
        return Ok(());
    }
    let mem = root.get_child("memory").and_then(|m| m.get_text()).and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) / 1024;
    if slots > 32 || max_mib <= mem || max_mib % 128 != 0 {
        return Err("invalid memory hot-plug limits".into());
    }
    root.children.retain(|c| !matches!(c, XMLNode::Element(e) if e.name == "maxMemory"));
    let pos = root.children.iter().position(|c| matches!(c, XMLNode::Element(e) if e.name == "memory")).map(|i| i + 1).unwrap_or(root.children.len());
    let mut m = elem("maxMemory", &[("slots", &slots.to_string()), ("unit", "KiB")], Some(&(max_mib * 1024).to_string()));
    m.attributes.insert("unit".into(), "KiB".into());
    root.children.insert(pos, XMLNode::Element(m));
    // QEMU only accepts memory hot-plug with ACPI
    if root.get_child("features").is_none() {
        root.children.push(XMLNode::Element(elem("features", &[], None)));
    }
    let f = root.get_mut_child("features").unwrap();
    if f.get_child("acpi").is_none() {
        f.children.push(XMLNode::Element(elem("acpi", &[], None)));
    }
    apply_numa(root, numa_cells(root).max(1), vcpus)
}

fn dimm_xml(size_mib: u64) -> CmdResult<String> {
    if size_mib < 128 || size_mib % 128 != 0 {
        return Err("invalid DIMM size".into());
    }
    Ok(format!("<memory model='dimm'><target><size unit='MiB'>{size_mib}</size><node>0</node></target></memory>"))
}

#[tauri::command]
pub async fn set_max_memory(state: State<'_, AppState>, conn_id: String, uuid: String, slots: u32, max_mib: u64) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if d.is_active().unwrap_or(false) {
            return Err("shut the VM down first to change the boot".into());
        }
        let mut root = load_tree(&d)?;
        let vcpus = root.get_child("vcpu").and_then(|v| v.get_text()).and_then(|t| t.trim().parse().ok()).unwrap_or(1);
        apply_max_memory(&mut root, slots, max_mib, vcpus)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Plug a DIMM in (live when running, and kept in the config).
#[tauri::command]
pub async fn add_dimm(state: State<'_, AppState>, conn_id: String, uuid: String, size_mib: u64) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        d.attach_device_flags(&dimm_xml(size_mib)?, affect(&d)).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// The last plugged DIMM of this size (the least likely to be in use) and how many there are.
fn find_dimm(xml: &str, size_mib: u64) -> CmdResult<(Option<String>, usize)> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let found: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("memory") && n.attribute("model") == Some("dimm"))
        .filter(|n| n.descendants().any(|s| s.has_tag_name("size") && to_mib(&s) == size_mib))
        .collect();
    Ok((found.last().map(|n| xml[n.range()].to_string()), found.len()))
}

/// A Linux guest asked to give back memory it is using can freeze for good, so leave it this much.
const DIMM_MARGIN_MIB: u64 = 256;

/// Memory the guest could free right now, when its balloon driver reports it.
/// shortcut: up to 5 s old (the stats period), the confirmation in the UI covers that gap.
fn usable_mib(d: &Domain) -> Option<u64> {
    let stats = d.memory_stats(0).ok()?;
    stats.iter().find(|s| s.tag == sys::VIR_DOMAIN_MEMORY_STAT_USABLE).map(|s| s.val / 1024)
}

/// Unplug a DIMM. Live, it is only a request to the guest: libvirt reports success even when the
/// guest has not answered, so the config keeps the DIMM until it is really gone.
#[tauri::command]
pub async fn remove_dimm(state: State<'_, AppState>, conn_id: String, uuid: String, size_mib: u64) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let config = || d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e).and_then(|x| find_dimm(&x, size_mib));
        let (in_config, kept) = config()?;
        if d.is_active().unwrap_or(false) {
            let live = || d.get_xml_desc(0).map_err(e).and_then(|x| find_dimm(&x, size_mib));
            let (dimm, before) = live()?;
            // fewer live than configured: an earlier request was honoured late
            if let Some(dimm) = dimm.filter(|_| before >= kept) {
                if usable_mib(&d).is_some_and(|free| free < size_mib + DIMM_MARGIN_MIB) {
                    return Err("the guest is using the memory of this DIMM".into());
                }
                d.detach_device_flags(&dimm, sys::VIR_DOMAIN_AFFECT_LIVE).map_err(e)?;
                if live()?.1 >= before {
                    return Err("the guest did not release the DIMM".into());
                }
            }
        }
        match in_config {
            Some(dimm) => d.detach_device_flags(&dimm, sys::VIR_DOMAIN_AFFECT_CONFIG).map(|_| ()).map_err(e),
            None => Ok(()),
        }
    })
    .await
    .map_err(|x| x.to_string())?
}

fn numa_cells(root: &Element) -> u32 {
    root.get_child("cpu").and_then(|c| c.get_child("numa")).map(|n| n.children.iter().filter(|c| matches!(c, XMLNode::Element(e) if e.name == "cell")).count() as u32).unwrap_or(0)
}

/// Split the vCPUs and the memory evenly over `nodes` guest NUMA nodes; 1 removes the layout.
/// The cells must add up to the VM's maximum memory, so this is redone whenever it changes.
pub fn apply_numa(root: &mut Element, nodes: u32, vcpus: u32) -> CmdResult<()> {
    if nodes == 0 || nodes > 8 || nodes > vcpus {
        return Err("invalid NUMA node count".into());
    }
    let mem_mib = {
        let m = root.get_child("memory").ok_or("XML without <memory>")?;
        let n: u64 = m.get_text().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
        match m.attributes.get("unit").map(String::as_str).unwrap_or("KiB") {
            "GiB" => n * 1024,
            "MiB" => n,
            _ => n / 1024,
        }
    };
    if nodes > 1 && mem_mib < 128 * nodes as u64 {
        return Err("invalid NUMA node count".into());
    }
    if root.get_child("cpu").is_none() {
        root.children.push(XMLNode::Element(elem("cpu", &[("mode", "host-passthrough"), ("check", "none")], None)));
    }
    remove_children(root.get_mut_child("cpu").unwrap(), "numa");
    // a single cell is kept only when memory hot-plug needs it (DIMMs must sit on a NUMA node)
    if nodes == 1 && root.get_child("maxMemory").is_none() {
        return Ok(());
    }
    let cpu = root.get_mut_child("cpu").unwrap();
    let (per, mut numa) = (mem_mib / nodes as u64, elem("numa", &[], None));
    for i in 0..nodes {
        let (a, b) = (i * vcpus / nodes, (i + 1) * vcpus / nodes - 1);
        let mib = if i + 1 == nodes { mem_mib - per * (nodes as u64 - 1) } else { per };
        let cpus = if a == b { a.to_string() } else { format!("{a}-{b}") };
        numa.children.push(XMLNode::Element(elem("cell", &[("id", &i.to_string()), ("cpus", &cpus), ("memory", &(mib * 1024).to_string()), ("unit", "KiB")], None)));
    }
    cpu.children.push(XMLNode::Element(numa));
    Ok(())
}

#[tauri::command]
pub async fn set_numa(state: State<'_, AppState>, conn_id: String, uuid: String, nodes: u32) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        let vcpus = root.get_child("vcpu").and_then(|v| v.get_text()).and_then(|t| t.trim().parse().ok()).unwrap_or(1);
        apply_numa(&mut root, nodes, vcpus)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// "nbd://host:port/name" for a network disk source (display only).
fn net_source(s: &roxmltree::Node) -> Option<String> {
    let proto = s.attribute("protocol")?;
    let host = child(s, "host")?;
    let port = host.attribute("port").map(|p| format!(":{p}")).unwrap_or_default();
    let name = s.attribute("name").map(|n| format!("/{n}")).unwrap_or_default();
    Some(format!("{proto}://{}{port}{name}", host.attribute("name").unwrap_or("?")))
}

fn parse_current_memory(xml: &str) -> Option<u64> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let n = doc.root_element().children().find(|n| n.has_tag_name("currentMemory"))?;
    Some(to_mib(&n))
}

/// Largest/smallest memory a live balloon change may ask for, given the VM's maximum.
pub fn check_balloon(mib: u64, max_mib: u64) -> CmdResult<()> {
    if mib < 128 {
        return Err("invalid values".into());
    }
    if mib > max_mib {
        return Err("the live memory cannot exceed the VM's maximum memory".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn set_balloon(state: State<'_, AppState>, conn_id: String, uuid: String, mib: u64) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if !d.is_active().unwrap_or(false) {
            return Err("start the VM first to change its live memory".into());
        }
        let live = d.get_xml_desc(0).map_err(e)?;
        let doc = roxmltree::Document::parse(&live).map_err(|x| x.to_string())?;
        let max = doc.root_element().children().find(|n| n.has_tag_name("memory")).map(|n| to_mib(&n)).unwrap_or(0);
        check_balloon(mib, max)?;
        // LIVE | CONFIG: the guest changes now and the value is kept for the next boot
        d.set_memory_flags(mib * 1024, sys::VIR_DOMAIN_AFFECT_LIVE | sys::VIR_DOMAIN_AFFECT_CONFIG).map_err(e)?;
        Ok(())
    })
    .await
    .map_err(|x| x.to_string())?
}

fn parse_threads(xml: &str) -> u32 {
    roxmltree::Document::parse(xml)
        .ok()
        .and_then(|d| {
            let t = d.descendants().find(|n| n.has_tag_name("cpu"))?.children().find(|n| n.has_tag_name("topology"))?;
            t.attribute("threads")?.parse().ok()
        })
        .filter(|t| *t > 0)
        .unwrap_or(1)
}

/// Threads per core: one socket, `vcpus / threads` cores. 1 with no explicit topology leaves it alone.
pub fn apply_threads(root: &mut Element, vcpus: u32, threads: u32) -> CmdResult<()> {
    if threads == 0 || threads > 8 || !vcpus.is_multiple_of(threads) {
        return Err("the vCPU count must be a multiple of the threads per core".into());
    }
    if root.get_child("cpu").and_then(|c| c.get_child("topology")).is_none() && threads == 1 {
        return Ok(());
    }
    let cpu = match root.get_mut_child("cpu") {
        Some(c) => c,
        None => {
            root.children.push(XMLNode::Element(elem("cpu", &[("mode", "host-passthrough"), ("check", "none")], None)));
            root.get_mut_child("cpu").unwrap()
        }
    };
    remove_children(cpu, "topology");
    let (cores, th) = ((vcpus / threads).to_string(), threads.to_string());
    cpu.children.push(XMLNode::Element(elem("topology", &[("sockets", "1"), ("dies", "1"), ("cores", &cores), ("threads", &th)], None)));
    Ok(())
}

const CPU_MODES: [&str; 3] = ["host-passthrough", "host-model", "maximum"];

/// Switch the guest CPU mode. A named model and its feature list belong to the old mode
/// and are dropped; an explicit <topology> is kept.
pub fn apply_cpu_mode(root: &mut Element, mode: &str) -> CmdResult<()> {
    if !CPU_MODES.contains(&mode) {
        return Err("invalid CPU mode".into());
    }
    let cpu = match root.get_mut_child("cpu") {
        Some(c) => c,
        None => {
            root.children.push(XMLNode::Element(elem("cpu", &[], None)));
            root.get_mut_child("cpu").unwrap()
        }
    };
    cpu.children.retain(|c| matches!(c, XMLNode::Element(e) if e.name == "topology" || e.name == "numa"));
    cpu.attributes.clear();
    cpu.attributes.insert("mode".into(), mode.into());
    cpu.attributes.insert("check".into(), if mode == "host-model" { "partial" } else { "none" }.into());
    if mode == "host-passthrough" {
        cpu.attributes.insert("migratable".into(), "on".into());
    }
    Ok(())
}

/// Boot order as a list of "disk:<target>" / "nic:<mac>" (first boots first).
pub fn apply_boot_order(root: &mut Element, order: &[String], menu: bool) -> CmdResult<()> {
    if let Some(os) = root.get_mut_child("os") {
        // per-device <boot order> and <os><boot dev> are mutually exclusive
        remove_children(os, "boot");
        remove_children(os, "bootmenu");
        if menu {
            os.children.push(XMLNode::Element(elem("bootmenu", &[("enable", "yes"), ("timeout", "3000")], None)));
        }
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    for dev in devices.children.iter_mut() {
        let XMLNode::Element(d) = dev else { continue };
        if d.name != "disk" && d.name != "interface" {
            continue;
        }
        remove_children(d, "boot");
        let key = if d.name == "disk" {
            d.get_child("target").and_then(|t| t.attributes.get("dev")).map(|t| format!("disk:{t}"))
        } else {
            d.get_child("mac").and_then(|m| m.attributes.get("address")).map(|m| format!("nic:{m}"))
        };
        if let Some(pos) = key.and_then(|k| order.iter().position(|o| *o == k)) {
            d.children.push(XMLNode::Element(elem("boot", &[("order", &(pos + 1).to_string())], None)));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Resources {
    vcpus: u32,
    memory_mib: u64,
    /// one of CPU_MODES; None leaves the <cpu> element alone
    #[serde(default)]
    cpu_mode: Option<String>,
    /// threads per core; None leaves the topology alone
    #[serde(default)]
    threads: Option<u32>,
}

#[tauri::command]
pub async fn set_resources(state: State<'_, AppState>, conn_id: String, uuid: String, res: Resources) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        if res.vcpus == 0 || res.memory_mib < 128 {
            return Err("invalid values".into());
        }
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_resources(&mut root, res.vcpus, res.memory_mib);
        if let Some(mode) = res.cpu_mode.as_deref() {
            apply_cpu_mode(&mut root, mode)?;
        }
        if let Some(th) = res.threads {
            apply_threads(&mut root, res.vcpus, th)?;
        }
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_video(state: State<'_, AppState>, conn_id: String, uuid: String, model: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_video(&mut root, &model)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_tpm(state: State<'_, AppState>, conn_id: String, uuid: String, enabled: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_tpm(&mut root, enabled)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_sound(state: State<'_, AppState>, conn_id: String, uuid: String, model: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_sound(&mut root, &model)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_disk_discard(state: State<'_, AppState>, conn_id: String, uuid: String, target: String, on: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_discard(&mut root, &target, on)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Point an existing virtual-network NIC (found by MAC) at another network and/or model.
pub fn apply_nic(root: &mut Element, mac: &str, network: &str, model: &str) -> CmdResult<()> {
    if !NIC_MODELS.contains(&model) {
        return Err("invalid network card model".into());
    }
    let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
    for dev in devices.children.iter_mut() {
        let XMLNode::Element(i) = dev else { continue };
        if i.name != "interface" || i.get_child("mac").and_then(|m| m.attributes.get("address")).map(String::as_str) != Some(mac) {
            continue;
        }
        if i.attributes.get("type").map(String::as_str) != Some("network") {
            return Err("only cards on a virtual network can be edited here".into());
        }
        i.children.retain(|c| !matches!(c, XMLNode::Element(x) if x.name == "source" || x.name == "model"));
        i.children.push(XMLNode::Element(elem("source", &[("network", network)], None)));
        i.children.push(XMLNode::Element(elem("model", &[("type", model)], None)));
        return Ok(());
    }
    Err("network card not found".into())
}

#[tauri::command]
pub async fn set_nic(state: State<'_, AppState>, conn_id: String, uuid: String, mac: String, network: String, model: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_nic(&mut root, &mac, &network, &model)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn set_boot_order(state: State<'_, AppState>, conn_id: String, uuid: String, order: Vec<String>, menu: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_boot_order(&mut root, &order, menu)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

// ---------------------------------------------------------------- shared folders

/// Host folder shared with the guest over virtiofs. Config-only (next boot): virtiofs
/// needs shared guest memory from the start, which is added here when missing.
pub fn apply_add_share(root: &mut Element, share: &Share) -> CmdResult<()> {
    if !share.source.starts_with('/') {
        return Err("the folder path must be absolute".into());
    }
    if share.tag.is_empty() || share.tag.len() > 36 || !share.tag.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err("invalid tag: use letters, digits, '.', '_' or '-' (max 36)".into());
    }
    if parse_shares_tree(root).contains(&share.tag) {
        return Err(format!("a shared folder tagged \"{}\" already exists", share.tag));
    }
    if root.get_child("memoryBacking").is_none() {
        root.children.push(XMLNode::Element(elem("memoryBacking", &[], None)));
    }
    let mb = root.get_mut_child("memoryBacking").unwrap();
    if mb.get_child("source").is_none() {
        mb.children.push(XMLNode::Element(elem("source", &[("type", "memfd")], None)));
    }
    remove_children(mb, "access");
    mb.children.push(XMLNode::Element(elem("access", &[("mode", "shared")], None)));

    let mut fs = elem("filesystem", &[("type", "mount"), ("accessmode", "passthrough")], None);
    fs.children.push(XMLNode::Element(elem("driver", &[("type", "virtiofs")], None)));
    fs.children.push(XMLNode::Element(elem("source", &[("dir", &share.source)], None)));
    fs.children.push(XMLNode::Element(elem("target", &[("dir", &share.tag)], None)));
    root.get_mut_child("devices").ok_or("XML without <devices>")?.children.push(XMLNode::Element(fs));
    Ok(())
}

fn parse_shares_tree(root: &Element) -> Vec<String> {
    root.get_child("devices")
        .map(|d| {
            d.children
                .iter()
                .filter_map(|n| match n {
                    XMLNode::Element(f) if f.name == "filesystem" => f.get_child("target")?.attributes.get("dir").cloned(),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tauri::command]
pub async fn add_share(state: State<'_, AppState>, conn_id: String, uuid: String, share: Share) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        apply_add_share(&mut root, &share)?;
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn remove_share(state: State<'_, AppState>, conn_id: String, uuid: String, tag: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let mut root = load_tree(&d)?;
        let devices = root.get_mut_child("devices").ok_or("XML without <devices>")?;
        devices.children.retain(|n| !matches!(n, XMLNode::Element(f) if f.name == "filesystem"
            && f.get_child("target").and_then(|t| t.attributes.get("dir")) == Some(&tag)));
        save_tree(&c, &root)
    })
    .await
    .map_err(|x| x.to_string())?
}

// ---------------------------------------------------------------- hotplug

/// True when the XML already has a SCSI controller of any model.
fn has_scsi_controller(xml: &str) -> bool {
    roxmltree::Document::parse(xml)
        .map(|d| d.descendants().any(|n| n.has_tag_name("controller") && n.attribute("type") == Some("scsi")))
        .unwrap_or(false)
}

/// SCSI disks get a virtio-scsi controller (fast, hot-pluggable) instead of the
/// slow emulated LSI one libvirt would add on its own.
fn ensure_scsi_controller(d: &Domain) -> CmdResult<()> {
    if !has_scsi_controller(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?) {
        d.attach_device_flags("<controller type='scsi' model='virtio-scsi'/>", affect(d)).map_err(e)?;
    }
    Ok(())
}

fn affect(d: &Domain) -> u32 {
    let mut f = sys::VIR_DOMAIN_AFFECT_CONFIG;
    if d.is_active().unwrap_or(false) {
        f |= sys::VIR_DOMAIN_AFFECT_LIVE;
    }
    f
}

fn next_target(xml: &str, prefix: &str) -> CmdResult<String> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let used: Vec<String> = doc
        .descendants()
        .filter(|n| n.has_tag_name("target") && n.parent().map(|p| p.has_tag_name("disk")).unwrap_or(false))
        .filter_map(|t| t.attribute("dev").map(String::from))
        .collect();
    (b'a'..=b'z')
        .map(|ch| format!("{prefix}{}", ch as char))
        .find(|t| !used.contains(t))
        .ok_or_else(|| "no free device names".into())
}

#[derive(Deserialize)]
pub struct NewDisk {
    size_gib: u64,
    pool: String,
    bus: String, // virtio | sata | scsi
}

#[derive(Deserialize)]
pub struct NetDisk {
    protocol: String, // nbd | iscsi
    host: String,
    port: Option<u16>,
    /// nbd: export name (may be empty); iscsi: "iqn.…/lun"
    name: String,
    bus: String,
}

/// Libvirt XML for a disk served over the network (NBD export or iSCSI LUN).
pub fn net_disk_xml(d: &NetDisk, target: &str) -> CmdResult<String> {
    if !matches!(d.protocol.as_str(), "nbd" | "iscsi") {
        return Err("unknown network disk protocol".into());
    }
    if !matches!(d.bus.as_str(), "virtio" | "sata" | "scsi") {
        return Err("unknown disk bus".into());
    }
    if d.host.is_empty() || !d.host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c)) {
        return Err("invalid network disk server".into());
    }
    let ok_name = |n: &str| n.chars().all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c));
    if !ok_name(&d.name) || (d.protocol == "iscsi" && d.name.is_empty()) {
        return Err("invalid network disk name".into());
    }
    let port = d.port.map(|p| format!(" port='{p}'")).unwrap_or_default();
    let name = if d.name.is_empty() { String::new() } else { format!(" name='{}'", esc(&d.name)) };
    Ok(format!(
        "<disk type='network' device='disk'><driver name='qemu' type='raw'/><source protocol='{}'{name}><host name='{}'{port}/></source><target dev='{target}' bus='{}'/></disk>",
        d.protocol, esc(&d.host), d.bus
    ))
}

#[tauri::command]
pub async fn add_network_disk(state: State<'_, AppState>, conn_id: String, uuid: String, disk: NetDisk) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let d = lookup(&c, &uuid)?;
        let prefix = if disk.bus == "virtio" { "vd" } else { "sd" };
        let target = next_target(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?, prefix)?;
        let xml = net_disk_xml(&disk, &target)?;
        if disk.bus == "scsi" {
            ensure_scsi_controller(&d)?;
        }
        d.attach_device_flags(&xml, affect(&d)).map_err(e)?;
        Ok(target)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn add_disk(state: State<'_, AppState>, conn_id: String, uuid: String, disk: NewDisk) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let d = lookup(&c, &uuid)?;
        let prefix = if disk.bus == "virtio" { "vd" } else { "sd" };
        let target = next_target(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?, prefix)?;
        let name = d.get_name().map_err(e)?;
        if disk.bus == "scsi" {
            ensure_scsi_controller(&d)?;
        }
        let pool = StoragePool::lookup_by_name(&c, &disk.pool).map_err(e)?;
        let vol_xml = format!(
            "<volume><name>{}-{target}.qcow2</name><capacity unit='GiB'>{}</capacity><target><format type='qcow2'/></target></volume>",
            esc(&name),
            disk.size_gib
        );
        let vol = StorageVol::create_xml(&pool, &vol_xml, 0).map_err(e)?;
        let path = vol.get_path().map_err(e)?;
        let dev = format!(
            "<disk type='file' device='disk'><driver name='qemu' type='qcow2' discard='unmap'/><source file='{}'/><target dev='{target}' bus='{}'/></disk>",
            esc(&path),
            esc(&disk.bus)
        );
        if let Err(err) = d.attach_device_flags(&dev, affect(&d)) {
            let _ = vol.delete(0);
            return Err(e(err));
        }
        Ok(target)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn remove_disk(state: State<'_, AppState>, conn_id: String, uuid: String, target: String, delete_file: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?;
        let (.., disks, _) = parse_hw(&xml)?;
        let dk = disks.iter().find(|x| x.target == target).ok_or("disk not found")?;
        let mut dev = format!("<disk type='file' device='{}'>", esc(&dk.device));
        if let Some(s) = &dk.source {
            dev += &format!("<source file='{}'/>", esc(s));
        }
        dev += &format!("<target dev='{}' bus='{}'/></disk>", esc(&dk.target), esc(&dk.bus));
        d.detach_device_flags(&dev, affect(&d)).map_err(e)?;
        if delete_file {
            if let Some(src) = &dk.source {
                StorageVol::lookup_by_path(&c, src)
                    .and_then(|v| v.delete(0))
                    .map_err(|err| format!("disk detached, but the file was not deleted: {err}"))?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn resize_disk(state: State<'_, AppState>, conn_id: String, uuid: String, target: String, size_gib: u64) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let bytes = size_gib * (1 << 30);
        let cur = d.get_block_info(&target, 0).map_err(e)?.capacity;
        if bytes < cur {
            return Err("shrinking a disk is not supported (risk of data loss)".into());
        }
        if d.is_active().unwrap_or(false) {
            d.block_resize(&target, bytes, sys::VIR_DOMAIN_BLOCK_RESIZE_BYTES).map(|_| ()).map_err(e)
        } else {
            let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?;
            let (.., disks, _) = parse_hw(&xml)?;
            let src = disks.iter().find(|x| x.target == target).and_then(|x| x.source.clone()).ok_or("disk has no file")?;
            StorageVol::lookup_by_path(&c, &src)
                .map_err(|err| format!("the file does not belong to a storage pool: {err}"))?
                .resize(bytes, 0)
                .map(|_| ())
                .map_err(e)
        }
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize)]
pub struct NewNic {
    network: String,
    model: String,
}

#[tauri::command]
pub async fn add_nic(state: State<'_, AppState>, conn_id: String, uuid: String, nic: NewNic) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let dev = format!(
            "<interface type='network'><source network='{}'/><model type='{}'/></interface>",
            esc(&nic.network),
            esc(&nic.model)
        );
        d.attach_device_flags(&dev, affect(&d)).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn nic_xml(xml: &str, mac: &str) -> CmdResult<(String, String)> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let n = doc
        .descendants()
        .find(|n| n.has_tag_name("interface") && child(n, "mac").and_then(|m| m.attribute("address")) == Some(mac))
        .ok_or("network card not found")?;
    Ok((xml[n.range()].to_string(), n.attribute("type").unwrap_or("network").to_string()))
}

#[tauri::command]
pub async fn remove_nic(state: State<'_, AppState>, conn_id: String, uuid: String, mac: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let (dev, _) = nic_xml(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?, &mac)?;
        d.detach_device_flags(&dev, affect(&d)).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Plug/unplug the virtual cable without removing the NIC.
#[tauri::command]
pub async fn set_nic_link(state: State<'_, AppState>, conn_id: String, uuid: String, mac: String, up: bool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let xml = d.get_xml_desc(if d.is_active().unwrap_or(false) { 0 } else { sys::VIR_DOMAIN_XML_INACTIVE }).map_err(e)?;
        let (dev, _) = nic_xml(&xml, &mac)?;
        let mut el = Element::parse(dev.as_bytes()).map_err(|x| x.to_string())?;
        remove_children(&mut el, "link");
        el.children.push(XMLNode::Element(elem("link", &[("state", if up { "up" } else { "down" })], None)));
        // live-only elements libvirt rejects on update
        remove_children(&mut el, "alias");
        remove_children(&mut el, "target");
        let mut buf = Vec::new();
        el.write_with_config(&mut buf, xmltree::EmitterConfig::new().write_document_declaration(false)).map_err(|x| x.to_string())?;
        d.update_device_flags(&String::from_utf8_lossy(&buf), affect(&d)).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<domain type='kvm'>
  <name>t</name>
  <metadata><libosinfo:libosinfo xmlns:libosinfo="http://libosinfo.org/xmlns/libvirt/domain/1.0"><libosinfo:os id="http://ubuntu.com/ubuntu/26.04"/></libosinfo:libosinfo></metadata>
  <memory unit='KiB'>4194304</memory>
  <currentMemory unit='KiB'>4194304</currentMemory>
  <vcpu placement='static' current='1'>2</vcpu>
  <os firmware='efi'><type arch='x86_64' machine='pc-q35-8.2'>hvm</type><boot dev='hd'/></os>
  <devices>
    <disk type='file' device='disk'><source file='/a.qcow2'/><target dev='vda' bus='virtio'/><boot order='2'/></disk>
    <disk type='file' device='cdrom'><target dev='sda' bus='sata'/><boot order='1'/></disk>
    <interface type='network'><mac address='52:54:00:aa:bb:cc'/><source network='default'/><model type='virtio'/></interface>
  </devices>
</domain>"#;

    fn roundtrip(root: &Element) -> String {
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().write_document_declaration(false)).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn parse_model() {
        let (v, m, fw, _, _, _, disks, nics) = parse_hw(XML).unwrap();
        assert_eq!((v, m, fw.as_str()), (2, 4096, "efi"));
        assert_eq!(disks.len(), 2);
        assert_eq!(disks[1].boot_order, Some(1));
        assert_eq!(nics[0].mac, "52:54:00:aa:bb:cc");
    }

    #[test]
    fn nic_edit() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_nic(&mut root, "52:54:00:aa:bb:cc", "isolated", "e1000e").unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("network=\"isolated\"") && out.contains("type=\"e1000e\""), "{out}");
        assert!(!out.contains("network=\"default\""));
        assert!(apply_nic(&mut root, "00:00:00:00:00:00", "x", "virtio").is_err());
        assert!(apply_nic(&mut root, "52:54:00:aa:bb:cc", "x", "bogus").is_err());
    }

    #[test]
    fn direct_kernel_clear() {
        let xml = "<domain><os><type>hvm</type><kernel>/p/linux</kernel><initrd>/p/i.gz</initrd><cmdline>a=b</cmdline></os><on_reboot>destroy</on_reboot></domain>";
        assert_eq!(parse_direct_kernel(xml).as_deref(), Some("/p/linux"));
        let mut root = Element::parse(xml.as_bytes()).unwrap();
        apply_clear_kernel(&mut root).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_direct_kernel(&out), None);
        assert!(!out.contains("initrd") && !out.contains("cmdline") && out.contains("<on_reboot>restart</on_reboot>"), "{out}");
    }

    #[test]
    fn smbios_identity() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        let sm = Smbios { manufacturer: "ACME".into(), product: "Rocket & Co".into(), version: String::new(), serial: "SN-1".into() };
        apply_smbios(&mut root, &sm).unwrap();
        apply_smbios(&mut root, &sm).unwrap();
        let out = roundtrip(&root);
        let got = parse_smbios(&out);
        assert_eq!((got.manufacturer.as_str(), got.product.as_str(), got.version.as_str(), got.serial.as_str()), ("ACME", "Rocket & Co", "", "SN-1"), "{out}");
        assert_eq!(out.matches("<sysinfo").count(), 1);
        assert_eq!(out.matches("<smbios").count(), 1);
        apply_smbios(&mut root, &Smbios::default()).unwrap();
        let out = roundtrip(&root);
        assert!(!out.contains("sysinfo") && !out.contains("<smbios"), "{out}");
        assert!(apply_smbios(&mut root, &Smbios { manufacturer: "a\nb".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn crash_action() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_on_crash(&mut root, "restart").unwrap();
        apply_on_crash(&mut root, "preserve").unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_on_crash(&out), "preserve");
        assert_eq!(out.matches("<on_crash").count(), 1, "{out}");
        assert!(apply_on_crash(&mut root, "x</on_crash>").is_err());
        assert_eq!(parse_on_crash("<domain/>"), "destroy");
    }

    #[test]
    fn hyperv_toggle() {
        let all = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_hyperv(&mut root, &all(&["relaxed", "vapic", "spinlocks", "vpindex", "synic", "stimer"])).unwrap();
        apply_hyperv(&mut root, &all(&["relaxed", "vpindex", "ipi"])).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_hyperv(&out), all(&["relaxed", "vpindex", "ipi"]), "{out}");
        assert_eq!(out.matches("<hyperv").count(), 1, "{out}");
        assert_eq!(out.matches("hypervclock").count(), 1, "{out}");
        // a flag without what it depends on, or an unknown one, is refused
        assert!(apply_hyperv(&mut root, &all(&["stimer"])).is_err() && apply_hyperv(&mut root, &all(&["ipi"])).is_err() && apply_hyperv(&mut root, &all(&["nope"])).is_err());
        apply_hyperv(&mut root, &[]).unwrap();
        let out = roundtrip(&root);
        assert!(parse_hyperv(&out).is_empty() && !out.contains("hypervclock"), "{out}");
    }

    #[test]
    fn clock_offset() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_clock(&mut root, "localtime").unwrap();
        assert_eq!(parse_clock(&roundtrip(&root)), "localtime");
        apply_clock(&mut root, "utc").unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_clock(&out), "utc");
        assert_eq!(out.matches("<clock").count(), 1);
        assert!(apply_clock(&mut root, "x'/>").is_err());
        assert_eq!(parse_clock("<domain/>"), "utc");
    }

    #[test]
    fn scsi_controller_detection() {
        assert!(!has_scsi_controller("<domain><devices><controller type='usb'/></devices></domain>"));
        assert!(has_scsi_controller("<domain><devices><controller type='scsi' model='lsilogic'/></devices></domain>"));
    }

    #[test]
    fn vcpu_online_count() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        assert_eq!(parse_vcpu_current(&roundtrip(&root)), 1);
        apply_vcpu_current(&mut root, 2).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_vcpu_current(&out), 2);
        assert!(!out.contains("current="), "{out}");
        assert!(apply_vcpu_current(&mut root, 3).is_err());
        assert!(apply_vcpu_current(&mut root, 0).is_err());
    }

    #[test]
    fn cpu_pinning() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_cpuset(&mut root, "0-3,8", 16).unwrap();
        assert_eq!(parse_cpuset(&roundtrip(&root)), "0-3,8");
        for bad in ["4-2", "16", "a", "1,,2", "0-16"] {
            assert!(apply_cpuset(&mut root, bad, 16).is_err(), "{bad}");
        }
        apply_cpuset(&mut root, " ", 16).unwrap();
        assert_eq!(parse_cpuset(&roundtrip(&root)), "");
    }

    #[test]
    fn numa_split() {
        let mut root = Element::parse(XML.as_bytes()).unwrap(); // 2 vCPUs
        apply_numa(&mut root, 2, 2).unwrap();
        let out = roundtrip(&root);
        assert_eq!(out.matches("<cell ").count(), 2, "{out}");
        assert!(out.contains("cpus=\"0\"") && out.contains("cpus=\"1\""), "{out}");
        // growing memory keeps the cells equal to the total
        apply_resources(&mut root, 4, 2048);
        let out = roundtrip(&root);
        assert!(out.contains("cpus=\"0-1\"") && out.contains("cpus=\"2-3\"") && out.matches("memory=\"1048576\"").count() == 2, "{out}");
        assert!(apply_numa(&mut root, 9, 4).is_err() && apply_numa(&mut root, 5, 4).is_err());
        apply_numa(&mut root, 1, 4).unwrap();
        assert!(!roundtrip(&root).contains("numa"));
    }

    #[test]
    fn memory_hotplug_limits() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_max_memory(&mut root, 4, 16384, 2).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_mem_hotplug(&out).0, 16384, "{out}");
        assert_eq!(parse_mem_hotplug(&out).1, 4);
        assert_eq!(out.matches("<cell ").count(), 1, "{out}"); // DIMMs need a node
        assert!(out.contains("<acpi"), "{out}");
        // a single node survives the NUMA "none" choice while hot-plug is on
        apply_numa(&mut root, 1, 2).unwrap();
        assert_eq!(roundtrip(&root).matches("<cell ").count(), 1);
        assert!(apply_max_memory(&mut root, 4, 100, 2).is_err() && apply_max_memory(&mut root, 99, 16384, 2).is_err());
        apply_max_memory(&mut root, 0, 0, 2).unwrap();
        assert!(!roundtrip(&root).contains("maxMemory"));
        assert!(dimm_xml(256).unwrap().contains("<size unit='MiB'>256") && dimm_xml(100).is_err());
        assert_eq!(parse_mem_hotplug("<domain><maxMemory slots='2' unit='MiB'>2048</maxMemory><devices><memory model='dimm'><target><size unit='MiB'>512</size></target></memory></devices></domain>"), (2048, 2, vec![512]));
        let two = "<domain><devices><memory model='dimm'><target><size unit='KiB'>524288</size></target><alias name='dimm0'/></memory><memory model='dimm'><target><size unit='MiB'>512</size></target><alias name='dimm1'/></memory></devices></domain>";
        let (last, n) = find_dimm(two, 512).unwrap();
        assert!(n == 2 && last.unwrap().contains("dimm1"));
        assert_eq!(find_dimm(two, 256).unwrap(), (None, 0));
    }

    #[test]
    fn per_vcpu_pins() {
        let mut root = Element::parse(XML.as_bytes()).unwrap(); // 2 vCPUs
        let pins = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        apply_vcpu_pins(&mut root, &pins("2", "4-5"), 16).unwrap();
        apply_vcpu_pins(&mut root, &pins("2", "4-5"), 16).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_vcpu_pins(&out, 2), vec!["2", "4-5"], "{out}");
        assert_eq!(out.matches("<cputune").count(), 1);
        apply_vcpu_pins(&mut root, &pins("", "7"), 16).unwrap();
        assert_eq!(parse_vcpu_pins(&roundtrip(&root), 2), vec!["", "7"]);
        assert!(apply_vcpu_pins(&mut root, &pins("99", ""), 16).is_err());
        assert!(apply_vcpu_pins(&mut root, &["1".to_string()], 16).is_err());
        apply_vcpu_pins(&mut root, &pins("", ""), 16).unwrap();
        assert!(!roundtrip(&root).contains("cputune"));
    }

    #[test]
    fn network_disk() {
        let mk = |p: &str, h: &str, n: &str| NetDisk { protocol: p.into(), host: h.into(), port: Some(10809), name: n.into(), bus: "virtio".into() };
        let x = net_disk_xml(&mk("nbd", "nas.lan", "vm1"), "vdb").unwrap();
        roxmltree::Document::parse(&x).unwrap();
        assert!(x.contains("protocol='nbd' name='vm1'") && x.contains("host name='nas.lan' port='10809'") && x.contains("dev='vdb'"), "{x}");
        let mut full = String::from("<domain><devices>");
        full += &x;
        full += "</devices></domain>";
        assert_eq!(parse_hw(&full).unwrap().6[0].source.as_deref(), Some("nbd://nas.lan:10809/vm1"));
        assert!(net_disk_xml(&mk("iscsi", "10.0.0.5", "iqn.2024-01.com.example:d/1"), "sdb").is_ok());
        assert!(net_disk_xml(&mk("iscsi", "10.0.0.5", ""), "sdb").is_err());
        assert!(net_disk_xml(&mk("nbd", "h' evil", "x"), "vdb").is_err());
        assert!(net_disk_xml(&mk("ftp", "h", "x"), "vdb").is_err());
        assert!(net_disk_xml(&mk("nbd", "h", "a'b"), "vdb").is_err());
    }

    #[test]
    fn usb_controller_swap() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_usb(&mut root, "nec-xhci").unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_usb(&out), "nec-xhci", "{out}");
        assert_eq!(out.matches("type=\"usb\"").count() + out.matches("type='usb'").count(), 1, "one controller: {out}");
        apply_usb(&mut root, "none").unwrap();
        assert_eq!(parse_usb(&roundtrip(&root)), "none");
        assert!(apply_usb(&mut root, "x'/>").is_err());
        assert_eq!(parse_usb("<domain><devices/></domain>"), "none");
    }

    #[test]
    fn balloon_limits() {
        assert!(check_balloon(2048, 4096).is_ok());
        assert!(check_balloon(4096, 4096).is_ok());
        assert!(check_balloon(8192, 4096).is_err());
        assert!(check_balloon(64, 4096).is_err());
        assert_eq!(parse_current_memory("<domain><memory unit='KiB'>4194304</memory><currentMemory unit='KiB'>2097152</currentMemory></domain>"), Some(2048));
    }

    #[test]
    fn firmware_switch() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_firmware(&mut root, false).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_hw(&out).unwrap().2, "bios", "{out}");
        assert!(!out.contains("firmware="));
        apply_firmware(&mut root, true).unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_hw(&out).unwrap().2, "efi", "{out}");
        assert!(out.contains("<boot dev=\"hd\""), "boot settings are kept: {out}");
        assert!(out.contains("<acpi"), "UEFI needs ACPI: {out}");
        assert_eq!(out.matches("<acpi").count(), 1);
        apply_firmware(&mut root, true).unwrap();
        assert_eq!(roundtrip(&root).matches("<acpi").count(), 1, "not duplicated");
    }

    #[test]
    fn extra_devices() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        assert!(apply_extra(&mut root, "spice-agent", true).is_err(), "no SPICE display");
        root.get_mut_child("devices").unwrap().children.push(XMLNode::Element(elem("graphics", &[("type", "spice")], None)));
        for k in EXTRAS {
            apply_extra(&mut root, k, true).unwrap();
            apply_extra(&mut root, k, true).unwrap(); // idempotent
        }
        let out = roundtrip(&root);
        assert_eq!(parse_extras(&out), EXTRAS);
        assert_eq!(out.matches("<channel").count(), 2);
        assert_eq!(out.matches("<rng").count(), 1);
        assert_eq!(out.matches("type=\"tablet\"").count(), 1);
        apply_extra(&mut root, "tablet", false).unwrap();
        apply_extra(&mut root, "watchdog", false).unwrap();
        apply_extra(&mut root, "guest-agent", false).unwrap();
        assert_eq!(parse_extras(&roundtrip(&root)), vec!["keyboard", "mouse", "rng", "panic", "spice-agent"]);
        // a PS/2 mouse added by libvirt is not the USB mouse: it stays when the USB one goes
        let mut ps2 = Element::parse("<domain><devices><input type='mouse' bus='ps2'/></devices></domain>".as_bytes()).unwrap();
        assert!(parse_extras(&roundtrip(&ps2)).is_empty());
        apply_extra(&mut ps2, "mouse", true).unwrap();
        apply_extra(&mut ps2, "mouse", false).unwrap();
        assert!(roundtrip(&ps2).contains("ps2"));
        assert!(apply_extra(&mut root, "usb", true).is_err());
    }

    #[test]
    fn cpu_threads() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_threads(&mut root, 4, 1).unwrap();
        assert_eq!(parse_threads(&roundtrip(&root)), 1);
        apply_threads(&mut root, 4, 2).unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("sockets=\"1\"") && out.contains("cores=\"2\"") && out.contains("threads=\"2\""), "{out}");
        assert_eq!(parse_threads(&out), 2);
        assert!(apply_threads(&mut root, 3, 2).is_err());
    }

    #[test]
    fn disk_cache() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_cache(&mut root, "vda", "none").unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("cache=\"none\""), "{out}");
        assert_eq!(parse_hw(&out).unwrap().6[0].cache, "none");
        apply_cache(&mut root, "vda", "").unwrap();
        assert!(!roundtrip(&root).contains("cache="));
        assert!(apply_cache(&mut root, "vda", "fast").is_err());
        assert!(apply_cache(&mut root, "vdz", "none").is_err());
        apply_io(&mut root, "vda", "native").unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("io=\"native\"") && parse_hw(&out).unwrap().6[0].io == "native", "{out}");
        apply_io(&mut root, "vda", "").unwrap();
        assert!(!roundtrip(&root).contains("io="));
        assert!(apply_io(&mut root, "vda", "fast").is_err());
    }

    #[test]
    fn disk_discard() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_discard(&mut root, "vda", true).unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("discard=\"unmap\""), "{out}");
        assert!(parse_hw(&out).unwrap().6[0].discard);
        apply_discard(&mut root, "vda", false).unwrap();
        assert!(!roundtrip(&root).contains("discard"));
        assert!(apply_discard(&mut root, "vdz", true).is_err());
        let ide = XML.replace("<target dev='vda' bus='virtio'/>", "<target dev='hda' bus='ide'/>");
        let mut root = Element::parse(ide.as_bytes()).unwrap();
        assert!(apply_discard(&mut root, "hda", true).is_err());
    }

    #[test]
    fn cpu_mode() {
        let with = XML.replace("<devices>", "<cpu mode='custom' match='exact'><model fallback='allow'>Skylake-Client</model><feature policy='require' name='vmx'/><topology sockets='1' dies='1' cores='2' threads='1'/></cpu><devices>");
        let mut root = Element::parse(with.as_bytes()).unwrap();
        apply_cpu_mode(&mut root, "host-model").unwrap();
        let out = roundtrip(&root);
        assert!(out.contains("mode=\"host-model\"") && out.contains("check=\"partial\""), "{out}");
        assert!(out.contains("<topology") && !out.contains("Skylake") && !out.contains("vmx") && !out.contains("match"), "{out}");
        let mut bare = Element::parse(XML.as_bytes()).unwrap();
        apply_cpu_mode(&mut bare, "host-passthrough").unwrap();
        assert!(roundtrip(&bare).contains("migratable=\"on\""));
        assert!(apply_cpu_mode(&mut bare, "bogus").is_err());
    }

    #[test]
    fn sound_card() {
        assert_eq!(parse_sound(XML), "");
        let spice = XML.replace("</devices>", "<graphics type='spice'/></devices>");
        let mut root = Element::parse(spice.as_bytes()).unwrap();
        apply_sound(&mut root, "ich9").unwrap();
        apply_sound(&mut root, "ac97").unwrap(); // replaces, never duplicates
        let out = roundtrip(&root);
        assert_eq!(parse_sound(&out), "ac97");
        assert_eq!(out.matches("<sound").count(), 1, "{out}");
        assert_eq!(out.matches("<audio").count(), 1, "{out}");
        apply_sound(&mut root, "").unwrap();
        let out = roundtrip(&root);
        assert!(!out.contains("<sound") && !out.contains("<audio"), "{out}");
        assert!(apply_sound(&mut root, "x").is_err());
        let mut vnc = Element::parse(XML.as_bytes()).unwrap();
        apply_sound(&mut vnc, "ich9").unwrap();
        assert!(!roundtrip(&vnc).contains("<audio"));
    }

    #[test]
    fn tpm_toggle() {
        assert!(!parse_tpm(XML));
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_tpm(&mut root, true).unwrap();
        apply_tpm(&mut root, true).unwrap(); // idempotent: still one device
        let out = roundtrip(&root);
        assert_eq!(out.matches("<tpm").count(), 1, "{out}");
        assert!(parse_tpm(&out) && out.contains("tpm-crb") && out.contains("version=\"2.0\""));
        apply_tpm(&mut root, false).unwrap();
        assert!(!parse_tpm(&roundtrip(&root)));
    }

    #[test]
    fn video_model() {
        let with = XML.replace("</devices>", "<video><model type='qxl' ram='65536' vram='65536'/><address type='pci'/></video></devices>");
        assert_eq!(parse_video(&with), "qxl");
        assert_eq!(parse_video(XML), "");
        let mut root = Element::parse(with.as_bytes()).unwrap();
        apply_video(&mut root, "virtio").unwrap();
        let out = roundtrip(&root);
        assert_eq!(parse_video(&out), "virtio");
        assert!(!out.contains("vram") && out.contains("<address type=\"pci\""), "{out}");
        let mut none = Element::parse(XML.as_bytes()).unwrap();
        apply_video(&mut none, "vga").unwrap();
        assert_eq!(parse_video(&roundtrip(&none)), "vga");
        assert!(apply_video(&mut none, "cirrus; rm").is_err());
    }

    #[test]
    fn resources_and_boot() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        apply_resources(&mut root, 4, 8192);
        apply_boot_order(&mut root, &["disk:vda".into(), "nic:52:54:00:aa:bb:cc".into()], true).unwrap();
        let out = roundtrip(&root);
        let (v, m, .., disks, nics) = parse_hw(&out).unwrap();
        assert_eq!((v, m), (4, 8192));
        assert_eq!(disks[0].boot_order, Some(1));
        assert_eq!(disks[1].boot_order, None);
        assert_eq!(nics[0].boot_order, Some(2));
        assert!(!out.contains("<boot dev"));
        assert!(!out.contains("current="));
        assert!(out.contains("bootmenu"));
        assert!(out.contains("libosinfo:os"), "namespaced metadata must survive: {out}");
        roxmltree::Document::parse(&out).expect("well-formed");
    }

    #[test]
    fn shares() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        let sh = Share { source: "/srv/data".into(), tag: "data".into() };
        apply_add_share(&mut root, &sh).unwrap();
        assert!(apply_add_share(&mut root, &sh).is_err(), "duplicate tag");
        assert!(apply_add_share(&mut root, &Share { source: "rel".into(), tag: "x".into() }).is_err());
        assert!(apply_add_share(&mut root, &Share { source: "/x".into(), tag: "a'b".into() }).is_err());
        let out = roundtrip(&root);
        assert!(out.contains("memfd") && out.contains("mode=\"shared\""), "{out}");
        let got = parse_shares(&out);
        assert_eq!((got[0].source.as_str(), got[0].tag.as_str()), ("/srv/data", "data"));
    }

    /// APUAMA_REAL_XML=in.xml APUAMA_XML_OUT=dir cargo test -- --ignored real_xml
    #[test]
    #[ignore]
    fn real_xml_roundtrip() {
        let xml = std::fs::read_to_string(std::env::var("APUAMA_REAL_XML").unwrap()).unwrap();
        let mut root = Element::parse(xml.as_bytes()).unwrap();
        apply_resources(&mut root, 3, 6144);
        apply_boot_order(&mut root, &["disk:vda".into()], false).unwrap();
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().perform_indent(true).write_document_declaration(false)).unwrap();
        std::fs::write(format!("{}/roundtrip.xml", std::env::var("APUAMA_XML_OUT").unwrap()), buf).unwrap();
    }
}
