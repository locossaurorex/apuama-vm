//! Clone a shut-off VM (like virt-clone): new name/UUID/MACs, fresh NVRAM, full copies of
//! its writable disks made by libvirt inside the same storage pool (works over SSH too).

use std::collections::HashMap;

use tauri::State;
use virt::connect::Connect;
use virt::domain::Domain;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::sys;
use xmltree::{Element, XMLNode};

use crate::create::valid_name;
use crate::libvirt::{e, lookup, AppState, CmdResult};

fn kids<'a>(el: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
    el.children.iter().filter_map(move |n| match n {
        XMLNode::Element(c) if c.name == name => Some(c),
        _ => None,
    })
}

/// (target dev, source path) of every disk that must be copied: writable and non-shared.
/// One that cannot be copied is an error: the clone would write to the same disk as the original.
fn disks_to_copy(root: &Element) -> CmdResult<Vec<(String, String)>> {
    let Some(devs) = root.get_child("devices") else { return Ok(vec![]) };
    kids(devs, "disk")
        .filter(|d| d.attributes.get("device").is_none_or(|v| v == "disk"))
        .filter(|d| d.get_child("readonly").is_none() && d.get_child("shareable").is_none())
        .filter_map(|d| {
            let src = &d.get_child("source")?.attributes;
            let tgt = d.get_child("target")?.attributes.get("dev")?.clone();
            Some(match src.get("file").or(src.get("dev")) {
                Some(path) => Ok((tgt, path.clone())),
                None => Err(format!("disk {tgt} is on the network, so it can't be copied")),
            })
        })
        .collect()
}

/// Rewrite the source VM's XML for the clone. `new_paths` maps disk target -> copied file.
fn clone_xml(root: &mut Element, name: &str, new_paths: &HashMap<String, String>) {
    root.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == "uuid"));
    if let Some(n) = root.get_mut_child("name") {
        n.children = vec![XMLNode::Text(name.into())];
    }
    // shortcut: fresh NVRAM from the template loses the source boot entries; copy the vars file if a guest without \EFI\BOOT fallback fails to boot
    if let Some(os) = root.get_mut_child("os") {
        os.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == "nvram"));
    }
    let Some(devs) = root.get_mut_child("devices") else { return };
    for n in devs.children.iter_mut() {
        let XMLNode::Element(d) = n else { continue };
        match d.name.as_str() {
            "interface" => d.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == "mac")),
            "disk" => {
                let tgt = d.get_child("target").and_then(|t| t.attributes.get("dev")).cloned();
                if let (Some(p), Some(s)) = (tgt.and_then(|t| new_paths.get(&t)), d.get_mut_child("source")) {
                    // same pool, same kind: a block device stays one
                    let attr = if s.attributes.contains_key("dev") { "dev" } else { "file" };
                    s.attributes.insert(attr.into(), p.clone());
                    // the copy is flattened: drop any backing chain described in the XML
                    d.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == "backingStore"));
                }
            }
            _ => {}
        }
    }
}

fn vol_format(vol: &StorageVol) -> String {
    vol.get_xml_desc(0)
        .ok()
        .and_then(|x| {
            let doc = roxmltree::Document::parse(&x).ok()?;
            let f = doc.descendants().find(|n| n.has_tag_name("format") && n.parent().is_some_and(|p| p.has_tag_name("target")))?;
            f.attribute("type").map(String::from)
        })
        .unwrap_or_else(|| "raw".into())
}

#[tauri::command]
pub async fn clone_vm(state: State<'_, AppState>, conn_id: String, uuid: String, name: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || do_clone(&c, &uuid, &name)).await.map_err(|x| x.to_string())?
}

fn do_clone(c: &Connect, uuid: &str, name: &str) -> CmdResult<String> {
    if !valid_name(name) {
        return Err("invalid name: use letters, digits, '.', '_' or '-' (max 64)".into());
    }
    if Domain::lookup_by_name(c, name).is_ok() {
        return Err(format!("a VM named \"{name}\" already exists"));
    }
    let d = lookup(c, uuid)?;
    if d.is_active().unwrap_or(false) {
        return Err("shut the VM down before cloning it".into());
    }
    let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE | sys::VIR_DOMAIN_XML_SECURE).map_err(e)?;
    let mut root = Element::parse(xml.as_bytes()).map_err(|x| x.to_string())?;
    let disks = disks_to_copy(&root)?;

    // overlays from external snapshots may not be known to their pool yet
    if let Ok(pools) = c.list_all_storage_pools(sys::VIR_CONNECT_LIST_STORAGE_POOLS_ACTIVE) {
        pools.iter().for_each(|p| drop(p.refresh(0)));
    }

    let mut created: Vec<StorageVol> = Vec::new();
    let mut new_paths = HashMap::new();
    let copy = |created: &mut Vec<StorageVol>, new_paths: &mut HashMap<String, String>| -> CmdResult<()> {
        for (tgt, src) in &disks {
            let vol = StorageVol::lookup_by_path(c, src)
                .map_err(|err| format!("disk {tgt} ({src}) is not in a storage pool, so it can't be copied: {err}"))?;
            let pool = StoragePool::lookup_by_volume(&vol).map_err(e)?;
            let fmt = vol_format(&vol);
            let ext = if fmt == "raw" { "img" } else { fmt.as_str() };
            let cap = vol.get_info().map_err(e)?.capacity;
            let vxml = format!(
                "<volume><name>{name}-{tgt}.{ext}</name><capacity unit='bytes'>{cap}</capacity><target><format type='{fmt}'/></target></volume>"
            );
            let nv = StorageVol::create_xml_from(&pool, &vxml, &vol, 0).map_err(e)?;
            new_paths.insert(tgt.clone(), nv.get_path().map_err(e)?);
            created.push(nv);
        }
        Ok(())
    };
    let res = copy(&mut created, &mut new_paths).and_then(|_| {
        clone_xml(&mut root, name, &new_paths);
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().perform_indent(true).write_document_declaration(false))
            .map_err(|x| x.to_string())?;
        let dom = Domain::define_xml(c, &String::from_utf8_lossy(&buf)).map_err(e)?;
        dom.get_uuid_string().map_err(e)
    });
    if res.is_err() {
        created.iter().for_each(|v| drop(v.delete(0)));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<domain type='kvm'>
  <name>src</name><uuid>11111111-2222-3333-4444-555555555555</uuid>
  <os firmware='efi'><type machine='q35'>hvm</type><nvram template='/x/VARS.fd'>/var/lib/libvirt/qemu/nvram/src_VARS.fd</nvram></os>
  <devices>
    <disk type='file' device='disk'><driver type='qcow2'/><source file='/p/src.snap1'/><backingStore type='file'><source file='/p/src.qcow2'/></backingStore><target dev='vda' bus='virtio'/></disk>
    <disk type='file' device='disk'><source file='/p/shared.img'/><target dev='vdb' bus='virtio'/><shareable/></disk>
    <disk type='file' device='cdrom'><source file='/iso/x.iso'/><target dev='sda' bus='sata'/><readonly/></disk>
    <interface type='network'><mac address='52:54:00:aa:bb:cc'/><source network='default'/></interface>
  </devices>
</domain>"#;

    #[test]
    fn rewrites_for_clone() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        assert_eq!(disks_to_copy(&root).unwrap(), vec![("vda".to_string(), "/p/src.snap1".to_string())]);
        clone_xml(&mut root, "dst", &HashMap::from([("vda".to_string(), "/p/dst-vda.qcow2".to_string())]));
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().write_document_declaration(false)).unwrap();
        let out = String::from_utf8(buf).unwrap();
        assert!(out.contains("<name>dst</name>"));
        for gone in ["<uuid>", "nvram", "52:54:00:aa:bb:cc", "backingStore", "src.snap1"] {
            assert!(!out.contains(gone), "{gone} still in {out}");
        }
        assert!(out.contains("/p/dst-vda.qcow2") && out.contains("/p/shared.img") && out.contains("/iso/x.iso"));
    }

    #[test]
    fn never_shares_a_disk() {
        let disk = |d: &str| Element::parse(format!("<domain><devices>{d}<target dev='vda'/></disk></devices></domain>").as_bytes()).unwrap();
        let mut lv = disk("<disk type='block' device='disk'><source dev='/dev/vg0/a'/>");
        assert_eq!(disks_to_copy(&lv).unwrap(), vec![("vda".to_string(), "/dev/vg0/a".to_string())]);
        clone_xml(&mut lv, "b", &HashMap::from([("vda".to_string(), "/dev/vg0/b".to_string())]));
        let src = lv.get_child("devices").unwrap().get_child("disk").unwrap().get_child("source").unwrap();
        assert!(src.attributes.len() == 1 && src.attributes["dev"] == "/dev/vg0/b");
        assert!(disks_to_copy(&disk("<disk type='network' device='disk'><source protocol='nbd' name='x'/>")).is_err());
    }

    /// Needs a shut-off throwaway VM: APUAMA_CLONE_SRC=<uuid> cargo test --lib -- --ignored real_clone
    #[test]
    #[ignore]
    fn real_clone() {
        let c = Connect::open(Some("qemu:///system")).unwrap();
        let src = std::env::var("APUAMA_CLONE_SRC").unwrap();
        println!("clone uuid {}", do_clone(&c, &src, "apuama-clone-test").unwrap());
    }
}
