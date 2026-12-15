//! Storage pools and volumes (phase 4).

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::connect::Connect;
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::sys;

use crate::libvirt::{e, esc, AppState, CmdResult};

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
            let info = p.get_info().ok();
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
    /// "dir" (default) or "nfs"
    #[serde(default)]
    kind: String,
    /// NFS server and exported folder
    #[serde(default)]
    host: String,
    #[serde(default)]
    export: String,
}

fn pool_xml(p: &NewPool) -> CmdResult<String> {
    if !valid_name(&p.name) {
        return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
    }
    if !p.path.starts_with('/') {
        return Err("the path must be absolute".into());
    }
    if p.kind == "nfs" {
        if p.host.is_empty() || !p.host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c)) {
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
        // create the directory (or mount point) if missing; a no-op when it exists
        let _ = p.build(0);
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
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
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
        let xml = format!(
            "<volume><name>{}</name><capacity unit='GiB'>{}</capacity><target><format type='{fmt}'/></target></volume>",
            esc(&vol.name),
            vol.size_gib
        );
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
        NewPool { name: "nas".into(), path: "/mnt/nas".into(), kind: kind.into(), host: "192.168.1.5".into(), export: "/srv/vms".into() }
    }

    #[test]
    fn clone_keeps_format_and_size() {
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
}
