//! Storage pools and volumes (phase 4).

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use tauri::{AppHandle, Emitter, State};
use virt::stream::Stream;
use virt::connect::Connect;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::sys;

use crate::libvirt::{e, esc, AppState, CmdResult};

pub(crate) fn pool_kind(p: &StoragePool) -> CmdResult<String> {
    let xml = p.get_xml_desc(0).map_err(e)?;
    Ok(roxmltree::Document::parse(&xml).ok().and_then(|d| d.root_element().attribute("type").map(String::from)).unwrap_or_default())
}

/// A disk for a VM: a qcow2 file, or a raw block device in LVM and ZFS pools, which have no files.
pub(crate) fn create_disk(p: &StoragePool, name: &str, size_gib: u64) -> CmdResult<StorageVol> {
    StorageVol::create_xml(p, &disk_vol_xml(&pool_kind(p)?, name, size_gib), 0).map_err(e)
}

fn disk_vol_xml(kind: &str, name: &str, size_gib: u64) -> String {
    let name = esc(name);
    match kind {
        "logical" | "zfs" => format!("<volume><name>{name}</name><capacity unit='GiB'>{size_gib}</capacity></volume>"),
        _ => format!("<volume><name>{name}.qcow2</name><capacity unit='GiB'>{size_gib}</capacity><target><format type='qcow2'/></target></volume>"),
    }
}

/// (disk type, source attribute, driver format) for a path: QEMU refuses a block device declared as a file.
pub(crate) fn disk_kind(path: &str) -> (&'static str, &'static str, &'static str) {
    if path.starts_with("/dev/") {
        ("block", "dev", "raw")
    } else {
        ("file", "file", if path.ends_with(".qcow2") { "qcow2" } else { "raw" })
    }
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

#[derive(Serialize)]
pub struct Pool {
    name: String,
    kind: String,
    path: Option<String>,
    active: bool,
    autostart: bool,
    persistent: bool,
    capacity: u64,
    allocation: u64,
    available: u64,
    volumes: u32,
}

#[tauri::command]
pub async fn list_pools(state: State<'_, AppState>, conn_id: String) -> CmdResult<Vec<Pool>> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<Pool>> {
        let mut out = Vec::new();
        for p in c.list_all_storage_pools(0).map_err(e)? {
            let xml = p.get_xml_desc(0).map_err(e)?;
            let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
            let root = doc.root_element();
            let path = doc
                .descendants()
                .find(|n| n.has_tag_name("path") && n.parent().map(|p| p.has_tag_name("target")).unwrap_or(false))
                .and_then(|n| n.text())
                .map(String::from);
            let mut info = p.get_info().ok();
            // libvirt loses count when a resized volume is deleted (seen on ZFS: 2^64 bytes used); a refresh recounts
            if info.as_ref().is_some_and(|i| i.allocation > i.capacity || i.available > i.capacity) && p.refresh(0).is_ok() {
                info = p.get_info().ok();
            }
            let active = p.is_active().unwrap_or(false);
            out.push(Pool {
                name: p.get_name().map_err(e)?,
                kind: root.attribute("type").unwrap_or("").into(),
                path,
                active,
                autostart: p.get_autostart().unwrap_or(false),
                persistent: p.is_persistent().unwrap_or(true),
                capacity: info.as_ref().map(|i| i.capacity).unwrap_or(0),
                allocation: info.as_ref().map(|i| i.allocation).unwrap_or(0),
                available: info.as_ref().map(|i| i.available).unwrap_or(0),
                volumes: if active { p.num_of_volumes().unwrap_or(0) } else { 0 },
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn pool_action(state: State<'_, AppState>, conn_id: String, name: String, action: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let p = StoragePool::lookup_by_name(&c, &name).map_err(e)?;
        match action.as_str() {
            "start" => p.create(0).map(|_| ()),
            "stop" => p.destroy().map(|_| ()),
            "refresh" => p.refresh(0).map(|_| ()),
            "autostart-on" => p.set_autostart(true).map(|_| ()),
            "autostart-off" => p.set_autostart(false).map(|_| ()),
            // removes the pool definition only; files on disk are kept
            "undefine" => {
                if p.is_active().unwrap_or(false) {
                    p.destroy().map_err(e)?;
                }
                p.undefine().map(|_| ())
            }
            other => return Err(format!("unknown action: {other}")),
        }
        .map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize)]
pub struct NewPool {
    name: String,
    /// directory pool: the folder; NFS pool: where to mount it on the host
    path: String,
    /// "dir" (default), "nfs", "lvm" or "iscsi"
    #[serde(default)]
    kind: String,
    /// NFS server and exported folder
    #[serde(default)]
    host: String,
    #[serde(default)]
    export: String,
    /// lvm: name of an existing volume group; iscsi: the target IQN
    #[serde(default)]
    device: String,
}

fn pool_xml(p: &NewPool) -> CmdResult<String> {
    if !valid_name(&p.name) {
        return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
    }
    let host_ok = !p.host.is_empty() && p.host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
    if p.kind == "lvm" {
        if !valid_name(&p.device) {
            return Err("invalid volume group name".into());
        }
        return Ok(format!(
            "<pool type='logical'><name>{}</name><source><name>{}</name><format type='lvm2'/></source><target><path>/dev/{}</path></target></pool>",
            esc(&p.name), esc(&p.device), esc(&p.device)
        ));
    }
    if p.kind == "zfs" {
        // an existing zpool; its volumes are zvols
        if !valid_name(&p.device) {
            return Err("invalid ZFS pool name".into());
        }
        return Ok(format!("<pool type='zfs'><name>{}</name><source><name>{}</name></source></pool>", esc(&p.name), esc(&p.device)));
    }
    if p.kind == "iscsi" {
        if !host_ok {
            return Err("invalid iSCSI server name".into());
        }
        if p.device.is_empty() || !p.device.chars().all(|c| c.is_ascii_alphanumeric() || ".-:_".contains(c)) {
            return Err("invalid iSCSI target name".into());
        }
        return Ok(format!(
            "<pool type='iscsi'><name>{}</name><source><host name='{}'/><device path='{}'/></source><target><path>/dev/disk/by-path</path></target></pool>",
            esc(&p.name), esc(&p.host), esc(&p.device)
        ));
    }
    if !p.path.starts_with('/') {
        return Err("the path must be absolute".into());
    }
    if p.kind == "nfs" {
        if !host_ok {
            return Err("invalid NFS server name".into());
        }
        if !p.export.starts_with('/') {
            return Err("the NFS export must be an absolute path".into());
        }
        return Ok(format!(
            "<pool type='netfs'><name>{}</name><source><host name='{}'/><dir path='{}'/><format type='nfs'/></source><target><path>{}</path></target></pool>",
            esc(&p.name), esc(&p.host), esc(&p.export), esc(&p.path)
        ));
    }
    Ok(format!("<pool type='dir'><name>{}</name><target><path>{}</path></target></pool>", esc(&p.name), esc(&p.path)))
}

/// Directory pool (the most common) or NFS share mounted by libvirt.
#[tauri::command]
pub async fn create_pool(state: State<'_, AppState>, conn_id: String, pool: NewPool) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let xml = pool_xml(&pool)?;
        let p = StoragePool::define_xml(&c, &xml, 0).map_err(e)?;
        // create the directory (or mount point) if missing; a no-op when it exists.
        // LVM and iSCSI pools use storage that already exists: building would not make sense
        if matches!(pool.kind.as_str(), "" | "dir" | "nfs") {
            let _ = p.build(0);
        }
        p.create(0).map_err(e)?;
        p.set_autostart(true).map_err(e)?;
        Ok(())
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Serialize)]
pub struct Volume {
    name: String,
    path: String,
    format: Option<String>,
    capacity: u64,
    allocation: u64,
    used_by: Vec<String>,
}

/// Map disk/cdrom file paths to the VMs that reference them.
pub(crate) fn disk_users(c: &Connect) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in c.list_all_domains(0).unwrap_or_default() {
        let (Ok(name), Ok(xml)) = (d.get_name(), d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE)) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
        for s in doc.descendants().filter(|n| n.has_tag_name("source") && n.parent().map(|p| p.has_tag_name("disk")).unwrap_or(false)) {
            if let Some(f) = s.attribute("file").or(s.attribute("dev")) {
                out.push((f.to_string(), name.clone()));
            }
        }
    }
    out
}

#[tauri::command]
pub async fn list_volumes(state: State<'_, AppState>, conn_id: String, pool: String) -> CmdResult<Vec<Volume>> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<Volume>> {
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        let users = disk_users(&c);
        let mut out = Vec::new();
        for v in p.list_all_volumes(0).map_err(e)? {
            let path = v.get_path().map_err(e)?;
            let info = v.get_info().ok();
            let format = v.get_xml_desc(0).ok().and_then(|x| {
                let doc = roxmltree::Document::parse(&x).ok()?;
                let f = doc.descendants().find(|n| n.has_tag_name("format"))?.attribute("type")?.to_string();
                Some(f)
            });
            let mut used_by: Vec<String> = users.iter().filter(|(f, _)| *f == path).map(|(_, n)| n.clone()).collect();
            used_by.dedup();
            out.push(Volume {
                name: v.get_name().map_err(e)?,
                capacity: info.as_ref().map(|i| i.capacity).unwrap_or(0),
                allocation: info.as_ref().map(|i| i.allocation).unwrap_or(0),
                format,
                used_by,
                path,
            });
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize)]
pub struct NewVolume {
    name: String,
    size_gib: u64,
    format: String, // qcow2 | raw
}

#[tauri::command]
pub async fn create_volume(state: State<'_, AppState>, conn_id: String, pool: String, vol: NewVolume) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        if !valid_name(&vol.name) {
            return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
        }
        let fmt = if vol.format == "raw" { "raw" } else { "qcow2" };
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        let xml = match pool_kind(&p)?.as_str() {
            "iscsi" => return Err("volumes of an iSCSI pool are its LUNs; they cannot be created here".into()),
            // logical volumes and zvols are raw block devices: no file format
            "logical" | "zfs" => format!("<volume><name>{}</name><capacity unit='GiB'>{}</capacity></volume>", esc(&vol.name), vol.size_gib),
            _ => format!(
                "<volume><name>{}</name><capacity unit='GiB'>{}</capacity><target><format type='{fmt}'/></target></volume>",
                esc(&vol.name),
                vol.size_gib
            ),
        };
        StorageVol::create_xml(&p, &xml, 0).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

fn clone_xml(name: &str, capacity: u64, src_xml: &str) -> CmdResult<String> {
    if !valid_name(name) {
        return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
    }
    let doc = roxmltree::Document::parse(src_xml).map_err(|x| x.to_string())?;
    let fmt = doc
        .descendants()
        .find(|n| n.has_tag_name("target"))
        .and_then(|t| t.children().find(|c| c.has_tag_name("format")))
        .and_then(|f| f.attribute("type"))
        .filter(|f| *f == "qcow2" || *f == "raw")
        .unwrap_or("raw");
    Ok(format!("<volume><name>{}</name><capacity unit='bytes'>{capacity}</capacity><target><format type='{fmt}'/></target></volume>", esc(name)))
}

/// Full copy of a volume inside its pool (same format and size).
#[tauri::command]
pub async fn clone_volume(state: State<'_, AppState>, conn_id: String, pool: String, name: String, new_name: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        let src = StorageVol::lookup_by_name(&p, &name).map_err(e)?;
        let xml = clone_xml(&new_name, src.get_info().map_err(e)?.capacity, &src.get_xml_desc(0).map_err(e)?)?;
        StorageVol::create_xml_from(&p, &xml, &src, 0).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Serialize, Clone)]
struct XferProgress {
    name: String,
    done: u64,
    total: u64,
}

/// Copy a file of the computer running Apuama into a new raw volume of the pool
/// (works for remote hosts too: the data is streamed through libvirt).
fn upload_file(c: &Connect, pool: &str, path: &str, progress: &dyn Fn(&str, u64, u64)) -> CmdResult<String> {
    let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    if !valid_name(&name) {
        return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
    }
    let mut file = std::fs::File::open(path).map_err(|x| x.to_string())?;
    let total = file.metadata().map_err(|x| x.to_string())?.len();
    if total == 0 {
        return Err("the file is empty".into());
    }
    let p = StoragePool::lookup_by_name(c, pool).map_err(e)?;
    if StorageVol::lookup_by_name(&p, &name).is_ok() {
        return Err(format!("a volume named \"{name}\" already exists in this pool"));
    }
    let xml = format!("<volume><name>{}</name><capacity unit='bytes'>{total}</capacity><target><format type='raw'/></target></volume>", esc(&name));
    let vol = StorageVol::create_xml(&p, &xml, 0).map_err(e)?;
    let res = (|| -> CmdResult<()> {
        let tx = Stream::new(c, 0).map_err(e)?;
        vol.upload(&tx, 0, total, 0).map_err(e)?;
        let mut buf = vec![0u8; 4 << 20];
        let (mut done, mut last) = (0u64, 0u64);
        let r = (|| -> CmdResult<()> {
            loop {
                let n = file.read(&mut buf).map_err(|x| x.to_string())?;
                if n == 0 {
                    return Ok(());
                }
                let mut off = 0;
                while off < n {
                    off += tx.send(&buf[off..n]).map_err(e)?;
                }
                done += n as u64;
                if done - last >= 32 << 20 {
                    last = done;
                    progress(&name, done, total);
                }
            }
        })();
        match r {
            Ok(()) => tx.finish().map_err(e),
            Err(err) => {
                let _ = tx.abort();
                Err(err)
            }
        }
    })();
    if let Err(err) = res {
        let _ = vol.delete(0);
        return Err(err);
    }
    vol.get_path().map_err(e)
}

#[tauri::command]
pub async fn upload_volume(app: AppHandle, state: State<'_, AppState>, conn_id: String, pool: String, path: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        upload_file(&c, &pool, &path, &|name, done, total| {
            let _ = app.emit("vol-progress", XferProgress { name: name.into(), done, total });
        })
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Save a volume to a file on the computer running Apuama.
fn download_file(c: &Connect, pool: &str, name: &str, dest: &str, progress: &dyn Fn(&str, u64, u64)) -> CmdResult<()> {
    let p = StoragePool::lookup_by_name(c, pool).map_err(e)?;
    let vol = StorageVol::lookup_by_name(&p, name).map_err(e)?;
    let total = vol.get_info().map_err(e)?.capacity;
    let mut out = std::fs::File::create(dest).map_err(|x| x.to_string())?;
    let rx = Stream::new(c, 0).map_err(e)?;
    vol.download(&rx, 0, 0, 0).map_err(e)?;
    let mut buf = vec![0u8; 4 << 20];
    let (mut done, mut last) = (0u64, 0u64);
    let r = (|| -> CmdResult<()> {
        loop {
            let n = rx.recv(&mut buf).map_err(e)?;
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buf[..n]).map_err(|x| x.to_string())?;
            done += n as u64;
            if done - last >= 32 << 20 {
                last = done;
                progress(name, done, total);
            }
        }
    })();
    match r {
        Ok(()) => rx.finish().map_err(e),
        Err(err) => {
            let _ = rx.abort();
            drop(out);
            let _ = std::fs::remove_file(dest);
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn download_volume(app: AppHandle, state: State<'_, AppState>, conn_id: String, pool: String, name: String, dest: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        download_file(&c, &pool, &name, &dest, &|n, done, total| {
            let _ = app.emit("vol-progress", XferProgress { name: n.into(), done, total });
        })
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn delete_volume(state: State<'_, AppState>, conn_id: String, pool: String, name: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        let v = StorageVol::lookup_by_name(&p, &name).map_err(e)?;
        let path = v.get_path().map_err(e)?;
        let users: Vec<String> = disk_users(&c).into_iter().filter(|(f, _)| *f == path).map(|(_, n)| n).collect();
        if !users.is_empty() {
            return Err(format!("volume in use by: {}", users.join(", ")));
        }
        v.delete(0).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn np(kind: &str) -> NewPool {
        NewPool { name: "nas".into(), path: "/mnt/nas".into(), kind: kind.into(), host: "192.168.1.5".into(), export: "/srv/vms".into(), device: "vg0".into() }
    }

    /// Needs libvirt on qemu:///system and a dir pool named by APUAMA_TEST_POOL.
    #[test]
    #[ignore]
    fn upload_download_roundtrip() {
        let pool = std::env::var("APUAMA_TEST_POOL").expect("APUAMA_TEST_POOL");
        let dir = std::env::var("APUAMA_TEST_DIR").expect("APUAMA_TEST_DIR");
        let c = Connect::open(Some("qemu:///system")).unwrap();
        let src = format!("{dir}/rt-src.img");
        let data: Vec<u8> = (0..(40u64 << 20)).map(|i| (i.wrapping_mul(2654435761) >> 7) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let ticks = std::cell::Cell::new(0);
        let path = upload_file(&c, &pool, &src, &|_, _, _| ticks.set(ticks.get() + 1)).unwrap();
        assert!(path.ends_with("rt-src.img"));
        assert!(ticks.get() >= 1, "progress was reported");
        assert!(upload_file(&c, &pool, &src, &|_, _, _| {}).is_err(), "duplicate name is refused");
        let dst = format!("{dir}/rt-dst.img");
        download_file(&c, &pool, "rt-src.img", &dst, &|_, _, _| {}).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), data);
        let p = StoragePool::lookup_by_name(&c, &pool).unwrap();
        StorageVol::lookup_by_name(&p, "rt-src.img").unwrap().delete(0).unwrap();
    }

    #[test]
    fn clone_keeps_format_and_size() {
        for kind in ["logical", "zfs"] {
            let x = disk_vol_xml(kind, "vm-vdb", 5);
            assert!(x.contains("<name>vm-vdb</name>") && !x.contains("format"), "{x}");
        }
        assert!(disk_vol_xml("dir", "vm", 5).contains("<name>vm.qcow2</name>"));
        assert_eq!(disk_kind("/dev/zvol/tank/vm.qcow2"), ("block", "dev", "raw"));
        assert_eq!(disk_kind("/images/vm.qcow2"), ("file", "file", "qcow2"));
        let src = "<volume><name>a</name><target><path>/x/a</path><format type='qcow2'/></target></volume>";
        let x = clone_xml("b", 1 << 30, src).unwrap();
        assert!(x.contains("<name>b</name>") && x.contains("1073741824") && x.contains("type='qcow2'"), "{x}");
        assert!(clone_xml("b", 1, "<volume><target><format type='iso'/></target></volume>").unwrap().contains("type='raw'"));
        assert!(clone_xml("b/../c", 1, src).is_err());
    }

    #[test]
    fn nfs_and_dir_xml() {
        let x = pool_xml(&np("nfs")).unwrap();
        roxmltree::Document::parse(&x).unwrap();
        assert!(x.contains("type='netfs'") && x.contains("host name='192.168.1.5'") && x.contains("dir path='/srv/vms'") && x.contains("<path>/mnt/nas</path>"));
        assert!(pool_xml(&np("")).unwrap().contains("type='dir'"));
        let mut bad = np("nfs");
        bad.host = "a b'><x".into();
        assert!(pool_xml(&bad).is_err());
        bad = np("nfs");
        bad.export = "srv".into();
        assert!(pool_xml(&bad).is_err());
    }

    #[test]
    fn lvm_and_iscsi_xml() {
        let l = pool_xml(&np("lvm")).unwrap();
        roxmltree::Document::parse(&l).unwrap();
        assert!(l.contains("type='logical'") && l.contains("<name>vg0</name>") && l.contains("<path>/dev/vg0</path>"), "{l}");
        let mut i = np("iscsi");
        i.device = "iqn.2024-01.com.example:disk1".into();
        let x = pool_xml(&i).unwrap();
        roxmltree::Document::parse(&x).unwrap();
        assert!(x.contains("type='iscsi'") && x.contains("device path='iqn.2024-01.com.example:disk1'") && x.contains("/dev/disk/by-path"), "{x}");
        let z = pool_xml(&np("zfs")).unwrap();
        roxmltree::Document::parse(&z).unwrap();
        assert!(z.contains("type='zfs'") && z.contains("<source><name>vg0</name></source>"), "{z}");
        i.device = "iqn' evil".into();
        assert!(pool_xml(&i).is_err());
        let mut v = np("lvm");
        v.device = "../etc".into();
        assert!(pool_xml(&v).is_err());
    }
}
