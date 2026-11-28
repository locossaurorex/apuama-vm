//! Host device passthrough (USB and PCI).
//!
//! USB devices are matched by vendor/product with startupPolicy='optional', so the VM
//! still boots when the device is unplugged. PCI devices are only added to the
//! persistent config (applies on next boot): live-attaching a managed PCI device
//! detaches it from the host driver immediately, which can take down the host's
//! display or input if the wrong device is picked.

use serde::Serialize;
use tauri::State;
use virt::domain::Domain;
use virt::sys;

use crate::libvirt::{lookup, AppState, CmdResult};

fn e(err: virt::error::Error) -> String {
    err.to_string()
}

#[derive(Serialize)]
pub struct UsbDev {
    vendor_id: String,
    product_id: String,
    vendor: String,
    product: String,
    bus: u32,
    device: u32,
}

#[derive(Serialize)]
pub struct PciDev {
    address: String, // 0000:03:00.0
    vendor: String,
    product: String,
    class: String,   // 0x030000
    kind: String,    // human readable class
    driver: Option<String>,
    iommu_group: Option<u32>,
    /// in use by the host in a way that is risky to take away
    risk: Option<String>,
}

#[derive(Serialize)]
pub struct HostDevices {
    usb: Vec<UsbDev>,
    pci: Vec<PciDev>,
}

fn class_kind(class: u32) -> &'static str {
    match class >> 8 {
        0x0100..=0x01ff => "Armazenamento",
        0x0200..=0x02ff => "Rede",
        0x0300..=0x03ff => "Vídeo",
        0x0400..=0x04ff => "Multimídia/áudio",
        0x0c03 => "Controladora USB",
        0x0c05 => "SMBus",
        0x0c00..=0x0cff => "Barramento serial",
        0x0d00..=0x0dff => "Sem fio",
        0x1080 => "Criptografia",
        _ => "Outro",
    }
}

fn pci_risk(class: u32, driver: Option<&str>) -> Option<String> {
    let bound = driver.is_some() && driver != Some("vfio-pci");
    match class >> 8 {
        0x0300..=0x03ff if bound => Some("Provavelmente é a placa de vídeo em uso pelo host: a tela do host pode apagar.".into()),
        0x0c03 if bound => Some("Controladora USB do host: teclado e mouse ligados a ela deixarão de funcionar.".into()),
        0x0100..=0x01ff if bound => Some("Controladora de disco do host: se o sistema estiver nela, o host trava.".into()),
        0x0200..=0x02ff if bound => Some("Placa de rede do host: o host perde essa conexão.".into()),
        _ => None,
    }
}

fn text<'a>(n: &roxmltree::Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text())
}

#[tauri::command]
pub async fn list_host_devices(state: State<'_, AppState>, conn_id: String) -> CmdResult<HostDevices> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<HostDevices> {
        let mut usb = Vec::new();
        for dev in c.list_all_node_devices(sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_USB_DEV).map_err(e)? {
            let xml = dev.get_xml_desc(0).map_err(e)?;
            let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
            let Some(cap) = doc.descendants().find(|n| n.has_tag_name("capability") && n.attribute("type") == Some("usb_device")) else { continue };
            let v = cap.children().find(|n| n.has_tag_name("vendor"));
            let p = cap.children().find(|n| n.has_tag_name("product"));
            let vendor_id = v.and_then(|n| n.attribute("id")).unwrap_or("").to_string();
            // root hubs (Linux Foundation) are never useful to pass through
            if vendor_id == "0x1d6b" {
                continue;
            }
            usb.push(UsbDev {
                product_id: p.and_then(|n| n.attribute("id")).unwrap_or("").into(),
                vendor: v.and_then(|n| n.text()).unwrap_or("").into(),
                product: p.and_then(|n| n.text()).unwrap_or("").into(),
                bus: text(&cap, "bus").and_then(|t| t.parse().ok()).unwrap_or(0),
                device: text(&cap, "device").and_then(|t| t.parse().ok()).unwrap_or(0),
                vendor_id,
            });
        }
        let mut pci = Vec::new();
        for dev in c.list_all_node_devices(sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_PCI_DEV).map_err(e)? {
            let xml = dev.get_xml_desc(0).map_err(e)?;
            let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
            let Some(cap) = doc.descendants().find(|n| n.has_tag_name("capability") && n.attribute("type") == Some("pci")) else { continue };
            let class = text(&cap, "class").and_then(|t| u32::from_str_radix(t.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
            // bridges (host/PCI/ISA) cannot be passed through meaningfully
            if class >> 16 == 0x06 {
                continue;
            }
            let num = |tag: &str| text(&cap, tag).and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
            let driver = doc
                .descendants()
                .find(|n| n.has_tag_name("driver"))
                .and_then(|d| text(&d, "name"))
                .map(String::from);
            pci.push(PciDev {
                address: format!("{:04x}:{:02x}:{:02x}.{:x}", num("domain"), num("bus"), num("slot"), num("function")),
                vendor: text(&cap, "vendor").unwrap_or("").into(),
                product: text(&cap, "product").unwrap_or("").into(),
                class: format!("0x{class:06x}"),
                kind: class_kind(class).into(),
                iommu_group: cap.children().find(|n| n.has_tag_name("iommuGroup")).and_then(|g| g.attribute("number")).and_then(|n| n.parse().ok()),
                risk: pci_risk(class, driver.as_deref()),
                driver,
            });
        }
        pci.sort_by(|a, b| a.address.cmp(&b.address));
        Ok(HostDevices { usb, pci })
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Serialize)]
pub struct Attached {
    kind: String,             // usb | pci
    id: String,               // "0x8087:0x0032" | "0000:03:00.0"
    optional: bool,           // usb startupPolicy=optional
    live: bool,               // present in the running VM
}

fn hostdevs(xml: &str) -> CmdResult<Vec<(String, String, bool)>> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let mut out = Vec::new();
    for h in doc.descendants().filter(|n| n.has_tag_name("hostdev") && n.attribute("mode") == Some("subsystem")) {
        let Some(src) = h.children().find(|c| c.has_tag_name("source")) else { continue };
        match h.attribute("type") {
            Some("usb") => {
                let v = src.children().find(|c| c.has_tag_name("vendor")).and_then(|c| c.attribute("id"));
                let p = src.children().find(|c| c.has_tag_name("product")).and_then(|c| c.attribute("id"));
                if let (Some(v), Some(p)) = (v, p) {
                    out.push(("usb".into(), format!("{v}:{p}"), src.attribute("startupPolicy") == Some("optional")));
                }
            }
            Some("pci") => {
                if let Some(a) = src.children().find(|c| c.has_tag_name("address")) {
                    let n = |k: &str| a.attribute(k).and_then(|x| u32::from_str_radix(x.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
                    out.push(("pci".into(), format!("{:04x}:{:02x}:{:02x}.{:x}", n("domain"), n("bus"), n("slot"), n("function")), false));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn list_passthrough(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<Vec<Attached>> {
    let c = state.conn(&conn_id)?;
    let d = lookup(&c, &uuid)?;
    let cfg = hostdevs(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?)?;
    let live = if d.is_active().unwrap_or(false) { hostdevs(&d.get_xml_desc(0).map_err(e)?)? } else { vec![] };
    Ok(cfg
        .into_iter()
        .map(|(kind, id, optional)| Attached { live: live.iter().any(|(k, i, _)| *k == kind && *i == id), kind, id, optional })
        .collect())
}

fn hostdev_xml(kind: &str, id: &str) -> CmdResult<String> {
    match kind {
        "usb" => {
            let (v, p) = id.split_once(':').ok_or("id USB inválido")?;
            let ok = |s: &str| s.starts_with("0x") && s.len() == 6 && s[2..].chars().all(|c| c.is_ascii_hexdigit());
            if !ok(v) || !ok(p) {
                return Err("id USB inválido".into());
            }
            Ok(format!(
                "<hostdev mode='subsystem' type='usb' managed='yes'><source startupPolicy='optional'><vendor id='{v}'/><product id='{p}'/></source></hostdev>"
            ))
        }
        "pci" => {
            // 0000:03:00.0
            let (dom, rest) = id.split_once(':').ok_or("endereço PCI inválido")?;
            let (bus, rest) = rest.split_once(':').ok_or("endereço PCI inválido")?;
            let (slot, func) = rest.split_once('.').ok_or("endereço PCI inválido")?;
            let hex = |s: &str| u32::from_str_radix(s, 16).map_err(|_| "endereço PCI inválido".to_string());
            Ok(format!(
                "<hostdev mode='subsystem' type='pci' managed='yes'><source><address domain='0x{:04x}' bus='0x{:02x}' slot='0x{:02x}' function='0x{:x}'/></source></hostdev>",
                hex(dom)?, hex(bus)?, hex(slot)?, hex(func)?
            ))
        }
        _ => Err("tipo inválido".into()),
    }
}

fn flags_for(d: &Domain, kind: &str) -> u32 {
    let mut f = sys::VIR_DOMAIN_AFFECT_CONFIG;
    if kind == "usb" && d.is_active().unwrap_or(false) {
        f |= sys::VIR_DOMAIN_AFFECT_LIVE;
    }
    f
}

#[tauri::command]
pub async fn attach_hostdev(state: State<'_, AppState>, conn_id: String, uuid: String, kind: String, id: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let xml = hostdev_xml(&kind, &id)?;
        d.attach_device_flags(&xml, flags_for(&d, &kind)).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn detach_hostdev(state: State<'_, AppState>, conn_id: String, uuid: String, kind: String, id: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let xml = hostdev_xml(&kind, &id)?;
        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        // remove from the running VM too when it is live there
        if d.is_active().unwrap_or(false) && hostdevs(&d.get_xml_desc(0).map_err(e)?)?.iter().any(|(k, i, _)| *k == kind && *i == id) {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        d.detach_device_flags(&xml, flags).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_and_parse() {
        let u = hostdev_xml("usb", "0x8087:0x0032").unwrap();
        assert!(u.contains("startupPolicy='optional'"));
        assert!(hostdev_xml("usb", "0x8087:'><x").is_err());
        let p = hostdev_xml("pci", "0000:03:00.0").unwrap();
        assert!(p.contains("bus='0x03'") && p.contains("function='0x0'"));
        let dom = format!("<domain><devices>{u}{p}</devices></domain>");
        let hs = hostdevs(&dom).unwrap();
        assert_eq!(hs[0], ("usb".into(), "0x8087:0x0032".into(), true));
        assert_eq!(hs[1], ("pci".into(), "0000:03:00.0".into(), false));
    }
}
