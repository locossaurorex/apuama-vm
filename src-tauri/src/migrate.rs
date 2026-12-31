//! Move a shut-off VM to another host: its disks are streamed through the two libvirt
//! connections (download from the source, upload to a pool on the destination) and the VM is
//! defined there with the same UUID, adapted to the destination's emulator and firmware.
//! Live migration is out of scope (needs compatible CPUs and shared or copied storage).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use virt::connect::Connect;
use virt::domain::Domain;
use virt::network::Network;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::stream::Stream;
use virt::sys;
use xmltree::{Element, XMLNode};

use crate::libvirt::{e, esc, lookup, AppState, CmdResult};

#[derive(Deserialize)]
pub struct MigrateSpec {
    dest_conn: String,
    pool: String,
    remove_source: bool,
}

#[derive(Serialize, Clone)]
struct Progress {
    uuid: String,
    disk: String,
    done: u64,
    total: u64,
}

fn child_elems<'a>(el: &'a mut Element, name: &'a str) -> impl Iterator<Item = &'a mut Element> + 'a {
    el.children.iter_mut().filter_map(move |n| match n {
        XMLNode::Element(c) if c.name == name => Some(c),
        _ => None,
    })
}

fn drop_children(el: &mut Element, name: &str) {
    el.children.retain(|n| !matches!(n, XMLNode::Element(c) if c.name == name));
}

/// (target dev, source file) of the hard disks to copy; CD-ROM/floppy media are not copied.
// shortcut: block devices and network disks are refused, add them when someone needs to move one
fn disks(root: &Element) -> CmdResult<Vec<(String, String)>> {
    let Some(devs) = root.get_child("devices") else { return Ok(vec![]) };
    devs.children
        .iter()
        .filter_map(|n| match n {
            XMLNode::Element(d) if d.name == "disk" && d.attributes.get("device").is_none_or(|v| v == "disk") => {
                let src = &d.get_child("source")?.attributes;
                let tgt = d.get_child("target")?.attributes.get("dev")?.clone();
                Some(src.get("file").map(|f| (tgt.clone(), f.clone())).ok_or(format!("disk {tgt} is not a file, so it can't be moved")))
            }
            _ => None,
        })
        .collect()
}

/// Networks the VM's NICs attach to (must exist on the destination).
fn networks(root: &Element) -> Vec<String> {
    let Some(devs) = root.get_child("devices") else { return vec![] };
    devs.children
        .iter()
        .filter_map(|n| match n {
            XMLNode::Element(i) if i.name == "interface" && i.attributes.get("type").map(String::as_str) == Some("network") => {
                i.get_child("source")?.attributes.get("network").cloned()
            }
            _ => None,
        })
        .collect()
}

/// Rewrite the source XML for the destination host.
fn adapt_xml(root: &mut Element, emulator: &str, new_paths: &HashMap<String, String>) {
    if let Some(os) = root.get_mut_child("os") {
        // versioned machine types (pc-q35-noble…) may not exist there: use the alias for its latest
        if let Some(t) = os.get_mut_child("type") {
            if let Some(m) = t.attributes.get("machine").cloned() {
                t.attributes.insert("machine".into(), if m.contains("q35") { "q35" } else { "pc" }.into());
            }
        }
        // UEFI: firmware paths differ between distros, let the destination pick its own
        let efi = os.attributes.get("firmware").map(String::as_str) == Some("efi")
            || os.get_child("loader").is_some_and(|l| l.attributes.get("type").map(String::as_str) == Some("pflash"));
        if efi {
            os.attributes.insert("firmware".into(), "efi".into());
            drop_children(os, "loader");
            drop_children(os, "nvram");
        }
    }
    let Some(devs) = root.get_mut_child("devices") else { return };
    for em in child_elems(devs, "emulator") {
        em.children = vec![XMLNode::Text(emulator.into())];
    }
    drop_children(devs, "hostdev"); // passthrough devices belong to the source machine
    for d in child_elems(devs, "disk") {
        let tgt = d.get_child("target").and_then(|t| t.attributes.get("dev")).cloned();
        match tgt.and_then(|t| new_paths.get(&t)) {
            Some(p) => {
                if let Some(s) = d.get_mut_child("source") {
                    s.attributes.insert("file".into(), p.clone());
                }
                drop_children(d, "backingStore");
            }
            None => drop_children(d, "source"), // ejected: the ISO path is the source host's
        }
    }
}

fn vol_format(vol: &StorageVol) -> CmdResult<(String, bool)> {
    let x = vol.get_xml_desc(0).map_err(e)?;
    let doc = roxmltree::Document::parse(&x).map_err(|x| x.to_string())?;
    let fmt = doc
        .descendants()
        .find(|n| n.has_tag_name("format") && n.parent().is_some_and(|p| p.has_tag_name("target")))
        .and_then(|f| f.attribute("type"))
        .unwrap_or("raw")
        .to_string();
    Ok((fmt, doc.descendants().any(|n| n.has_tag_name("backingStore") && n.has_children())))
}

/// Stream one volume's bytes from the source connection to a volume on the destination.
// shortcut: plain (non-sparse) streams: a raw image sends its zeros too; add VIR_STORAGE_VOL_*_SPARSE_STREAM if raw disks get common
fn copy_vol(src: &Connect, dst: &Connect, from: &StorageVol, to: &StorageVol, mut tick: impl FnMut(u64)) -> CmdResult<()> {
    let rx = Stream::new(src, 0).map_err(e)?;
    let tx = Stream::new(dst, 0).map_err(e)?;
    from.download(&rx, 0, 0, 0).map_err(e)?;
    to.upload(&tx, 0, 0, 0).map_err(e)?;
    let mut buf = vec![0u8; 4 << 20];
    let mut done = 0u64;
    let res = (|| -> CmdResult<()> {
        loop {
            let n = rx.recv(&mut buf).map_err(e)?;
            if n == 0 {
                return Ok(());
            }
            let mut off = 0;
            while off < n {
                off += tx.send(&buf[off..n]).map_err(e)?;
            }
            done += n as u64;
            tick(done);
        }
    })();
    match res {
        Ok(()) => {
            rx.finish().map_err(e)?;
            tx.finish().map_err(e)
        }
        Err(err) => {
            let _ = rx.abort();
            let _ = tx.abort();
            Err(err)
        }
    }
}

fn do_migrate(progress: &dyn Fn(Progress), src: &Connect, dst: &Connect, uuid: &str, spec: &MigrateSpec) -> CmdResult<String> {
    let d = lookup(src, uuid)?;
    if d.is_active().unwrap_or(false) {
        return Err("shut the VM down before moving it".into());
    }
    let name = d.get_name().map_err(e)?;
    if Domain::lookup_by_uuid_string(dst, uuid).is_ok() || Domain::lookup_by_name(dst, &name).is_ok() {
        return Err(format!("the destination already has a VM \"{name}\" or one with the same UUID"));
    }
    let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE | sys::VIR_DOMAIN_XML_SECURE).map_err(e)?;
    let mut root = Element::parse(xml.as_bytes()).map_err(|x| x.to_string())?;

    // check everything before copying a single byte
    for net in networks(&root) {
        Network::lookup_by_name(dst, &net).map_err(|_| format!("the destination has no network \"{net}\""))?;
    }
    let (emulator, _) = crate::create::find_emulator(dst).ok_or("no usable x86_64 QEMU was found on the destination")?;
    let pool = StoragePool::lookup_by_name(dst, &spec.pool).map_err(e)?;
    if !pool.is_active().unwrap_or(false) {
        return Err(format!("storage pool \"{}\" is not active on the destination", spec.pool));
    }
    let _ = pool.refresh(0);
    if let Ok(pools) = src.list_all_storage_pools(sys::VIR_CONNECT_LIST_STORAGE_POOLS_ACTIVE) {
        pools.iter().for_each(|p| drop(p.refresh(0)));
    }
    let mut plan = Vec::new(); // (target, source vol, new vol xml, size)
    let mut need = 0u64;
    for (tgt, path) in disks(&root)? {
        let vol = StorageVol::lookup_by_path(src, &path)
            .map_err(|err| format!("disk {tgt} ({path}) is not in a storage pool, so it can't be copied: {err}"))?;
        let (fmt, chained) = vol_format(&vol)?;
        if chained {
            return Err(format!("disk {tgt} has snapshots (a backing chain); delete them before moving the VM"));
        }
        let vname = vol.get_name().map_err(e)?;
        if StorageVol::lookup_by_name(&pool, &vname).is_ok() {
            return Err(format!("pool \"{}\" on the destination already has a volume \"{vname}\"", spec.pool));
        }
        let info = vol.get_info().map_err(e)?;
        need += info.allocation;
        let vxml = format!(
            "<volume><name>{}</name><capacity unit='bytes'>{}</capacity><target><format type='{}'/></target></volume>",
            esc(&vname),
            info.capacity,
            esc(&fmt)
        );
        plan.push((tgt, vol, vxml, info.allocation));
    }
    let free = pool.get_info().map_err(e)?.available;
    if need > free {
        return Err(format!("not enough space in pool \"{}\": needs {} GiB, has {} GiB", spec.pool, need >> 30, free >> 30));
    }

    let mut created: Vec<StorageVol> = Vec::new();
    let mut new_paths = HashMap::new();
    let res = (|| -> CmdResult<String> {
        for (tgt, vol, vxml, size) in &plan {
            let nv = StorageVol::create_xml(&pool, vxml, 0).map_err(e)?;
            let path = nv.get_path();
            let mut last = 0u64;
            let copied = copy_vol(src, dst, vol, &nv, |done| {
                if done - last >= 64 << 20 {
                    last = done;
                    progress(Progress { uuid: uuid.into(), disk: tgt.clone(), done, total: *size });
                }
            });
            created.push(nv);
            copied?;
            new_paths.insert(tgt.clone(), path.map_err(e)?);
        }
        adapt_xml(&mut root, &emulator, &new_paths);
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().perform_indent(true).write_document_declaration(false))
            .map_err(|x| x.to_string())?;
        let nd = Domain::define_xml(dst, &String::from_utf8_lossy(&buf)).map_err(e)?;
        nd.get_uuid_string().map_err(e)
    })();
    if res.is_err() {
        created.iter().for_each(|v| drop(v.delete(0)));
        return res;
    }
    if spec.remove_source {
        // the disk files stay on the source host; only the definition (and its NVRAM) goes
        d.undefine_flags(sys::VIR_DOMAIN_UNDEFINE_NVRAM | sys::VIR_DOMAIN_UNDEFINE_SNAPSHOTS_METADATA)
            .map_err(|err| format!("VM copied, but removing it from the source failed: {err}"))?;
    }
    res
}

#[tauri::command]
pub async fn migrate_vm(app: AppHandle, state: State<'_, AppState>, conn_id: String, uuid: String, spec: MigrateSpec) -> CmdResult<String> {
    if spec.dest_conn == conn_id {
        return Err("choose a different host".into());
    }
    let src = state.conn(&conn_id)?;
    let dst = state.conn(&spec.dest_conn)?;
    tauri::async_runtime::spawn_blocking(move || {
        let emit = |p: Progress| drop(app.emit("migrate-progress", p));
        do_migrate(&emit, &src, &dst, &uuid, &spec)
    }).await.map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<domain type='kvm'><name>v</name><uuid>11111111-2222-3333-4444-555555555555</uuid>
  <os firmware='efi'><type machine='pc-q35-noble'>hvm</type><loader readonly='yes' type='pflash'>/usr/share/OVMF/OVMF_CODE_4M.ms.fd</loader><nvram>/var/lib/libvirt/qemu/nvram/v_VARS.fd</nvram></os>
  <devices><emulator>/usr/bin/qemu-system-x86_64</emulator>
    <disk type='file' device='disk'><driver type='qcow2'/><source file='/p/v.qcow2'/><target dev='vda'/></disk>
    <disk type='file' device='cdrom'><source file='/iso/x.iso'/><target dev='sda'/><readonly/></disk>
    <interface type='network'><source network='default'/></interface>
    <hostdev mode='subsystem' type='usb'><source><vendor id='0x1234'/></source></hostdev>
  </devices></domain>"#;

    #[test]
    fn adapts_for_destination() {
        let mut root = Element::parse(XML.as_bytes()).unwrap();
        assert_eq!(disks(&root).unwrap(), vec![("vda".to_string(), "/p/v.qcow2".to_string())]);
        assert_eq!(networks(&root), vec!["default".to_string()]);
        adapt_xml(&mut root, "/usr/bin/kvm", &HashMap::from([("vda".to_string(), "/dst/v.qcow2".to_string())]));
        let mut buf = Vec::new();
        root.write_with_config(&mut buf, xmltree::EmitterConfig::new().write_document_declaration(false)).unwrap();
        let out = String::from_utf8(buf).unwrap();
        for want in ["machine=\"q35\"", "/usr/bin/kvm", "/dst/v.qcow2", "11111111-2222-3333-4444-555555555555", "firmware=\"efi\""] {
            assert!(out.contains(want), "{want} missing in {out}");
        }
        for gone in ["OVMF_CODE", "nvram", "x.iso", "hostdev", "/p/v.qcow2"] {
            assert!(!out.contains(gone), "{gone} still in {out}");
        }
    }

    /// Moves a shut-off throwaway VM between two libvirt URIs:
    /// APUAMA_MIG_SRC=qemu:///system APUAMA_MIG_DST=qemu+ssh://root@host/system APUAMA_MIG_UUID=… APUAMA_MIG_POOL=default
    #[test]
    #[ignore]
    fn real_migrate() {
        let v = |k: &str| std::env::var(k).unwrap();
        let src = Connect::open(Some(&v("APUAMA_MIG_SRC"))).unwrap();
        let dst = Connect::open(Some(&v("APUAMA_MIG_DST"))).unwrap();
        let spec = MigrateSpec { dest_conn: String::new(), pool: v("APUAMA_MIG_POOL"), remove_source: false };
        let log = |p: Progress| println!("{} {}/{}", p.disk, p.done >> 20, p.total >> 20);
        println!("defined {}", do_migrate(&log, &src, &dst, &v("APUAMA_MIG_UUID"), &spec).unwrap());
    }
}
