//! Snapshots. Always external: internal (qcow2) snapshots are refused by libvirt
//! for UEFI/pflash VMs, while external create/revert/delete work on libvirt >= 9.9.
//! Running VM -> disks + memory state; shut-off VM -> disks only.

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::domain::Domain;
use virt::domain_snapshot::DomainSnapshot;
use virt::sys;

use crate::libvirt::{lookup, AppState, CmdResult};

fn e(err: virt::error::Error) -> String {
    err.to_string()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&apos;")
}

#[derive(Serialize)]
pub struct Snapshot {
    name: String,
    description: Option<String>,
    created: i64,
    state: String,
    parent: Option<String>,
    current: bool,
    with_memory: bool,
}

fn parse(snap: &DomainSnapshot) -> CmdResult<Snapshot> {
    let xml = snap.get_xml_desc(0).map_err(e)?;
    let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
    let root = doc.root_element();
    let text = |tag: &str| root.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.text()).map(|t| t.trim().to_string());
    Ok(Snapshot {
        name: snap.get_name().map_err(e)?,
        description: text("description").filter(|d| !d.is_empty()),
        created: text("creationTime").and_then(|t| t.parse().ok()).unwrap_or(0),
        state: text("state").unwrap_or_default(),
        parent: root
            .children()
            .find(|n| n.has_tag_name("parent"))
            .and_then(|p| p.children().find(|n| n.has_tag_name("name")))
            .and_then(|n| n.text())
            .map(String::from),
        current: snap.is_current(0).unwrap_or(false),
        with_memory: root
            .children()
            .find(|n| n.has_tag_name("memory"))
            .map(|m| m.attribute("snapshot") == Some("external") || m.attribute("snapshot") == Some("internal"))
            .unwrap_or(false),
    })
}

#[tauri::command]
pub async fn list_snapshots(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<Vec<Snapshot>> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<Snapshot>> {
        let d = lookup(&c, &uuid)?;
        let mut out: Vec<Snapshot> = d.list_all_snapshots(0).map_err(e)?.iter().filter_map(|s| parse(s).ok()).collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.created));
        Ok(out)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize)]
pub struct NewSnapshot {
    name: String,
    description: Option<String>,
}

fn snapshot_xml(d: &Domain, s: &NewSnapshot, running: bool) -> CmdResult<String> {
    let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?;
    let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
    let mut disks = String::new();
    let mut first_dir: Option<String> = None;
    for disk in doc.descendants().filter(|n| n.has_tag_name("disk")) {
        let Some(target) = disk.children().find(|c| c.has_tag_name("target")).and_then(|t| t.attribute("dev")) else { continue };
        let writable = disk.attribute("device") == Some("disk")
            && !disk.children().any(|c| c.has_tag_name("readonly") || c.has_tag_name("shareable"));
        if writable {
            if first_dir.is_none() {
                first_dir = disk
                    .children()
                    .find(|c| c.has_tag_name("source"))
                    .and_then(|s| s.attribute("file"))
                    .and_then(|f| std::path::Path::new(f).parent())
                    .map(|p| p.display().to_string());
            }
            disks += &format!("<disk name='{}' snapshot='external'/>", esc(target));
        } else {
            disks += &format!("<disk name='{}' snapshot='no'/>", esc(target));
        }
    }
    if first_dir.is_none() {
        return Err("a VM não tem disco gravável para o snapshot".into());
    }
    let mut x = format!("<domainsnapshot><name>{}</name>", esc(&s.name));
    if let Some(desc) = s.description.as_deref().filter(|d| !d.trim().is_empty()) {
        x += &format!("<description>{}</description>", esc(desc));
    }
    if running {
        let vm = d.get_name().map_err(e)?;
        x += &format!("<memory snapshot='external' file='{}/{}.{}.mem'/>", esc(first_dir.as_deref().unwrap()), esc(&vm), esc(&s.name));
    }
    x += &format!("<disks>{disks}</disks></domainsnapshot>");
    Ok(x)
}

#[tauri::command]
pub async fn create_snapshot(state: State<'_, AppState>, conn_id: String, uuid: String, snap: NewSnapshot) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        if snap.name.is_empty() || !snap.name.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
            return Err("nome inválido: use letras, números, '.', '_' ou '-'".into());
        }
        let d = lookup(&c, &uuid)?;
        let running = d.is_active().unwrap_or(false);
        let xml = snapshot_xml(&d, &snap, running)?;
        let mut flags = sys::VIR_DOMAIN_SNAPSHOT_CREATE_ATOMIC;
        if !running {
            flags |= sys::VIR_DOMAIN_SNAPSHOT_CREATE_DISK_ONLY;
        }
        DomainSnapshot::create_xml(&d, &xml, flags).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn revert_snapshot(state: State<'_, AppState>, conn_id: String, uuid: String, name: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let s = DomainSnapshot::lookup_by_name(&d, &name, 0).map_err(e)?;
        // a running VM must be stopped before reverting to an external snapshot
        if d.is_active().unwrap_or(false) {
            d.destroy().map_err(e)?;
        }
        // libvirt names the new overlay after the current second; two reverts within
        // the same second collide ("already exists"), so retry once a moment later
        match s.revert(0) {
            Err(err) if err.to_string().contains("already exists") => {
                std::thread::sleep(std::time::Duration::from_millis(1100));
                s.revert(0).map_err(e)
            }
            r => r.map_err(e),
        }
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn delete_snapshot(state: State<'_, AppState>, conn_id: String, uuid: String, name: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        DomainSnapshot::lookup_by_name(&d, &name, 0).map_err(e)?.delete(0).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}
