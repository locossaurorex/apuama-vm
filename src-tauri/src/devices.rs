//! Hardware editing (phase 3). Starts with removable media.

use serde::Serialize;
use tauri::State;
use virt::sys;

use crate::libvirt::{lookup, AppState, CmdResult};

#[derive(Serialize)]
pub struct Media {
    target: String,
    bus: String,
    device: String, // cdrom | floppy
    source: Option<String>,
}

fn removable(n: &roxmltree::Node) -> bool {
    n.has_tag_name("disk") && matches!(n.attribute("device"), Some("cdrom") | Some("floppy"))
}

fn target_of<'a>(n: &roxmltree::Node<'a, 'a>) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name("target"))
}

#[tauri::command]
pub async fn list_media(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<Vec<Media>> {
    let c = state.conn(&conn_id)?;
    let xml = lookup(&c, &uuid)?.get_xml_desc(0).map_err(|e| e.to_string())?;
    let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
    Ok(doc
        .descendants()
        .filter(removable)
        .filter_map(|d| {
            let t = target_of(&d)?;
            Some(Media {
                target: t.attribute("dev")?.into(),
                bus: t.attribute("bus").unwrap_or("").into(),
                device: d.attribute("device").unwrap_or("cdrom").into(),
                source: d
                    .children()
                    .find(|c| c.has_tag_name("source"))
                    .and_then(|s| s.attribute("file").or(s.attribute("dev")))
                    .map(String::from),
            })
        })
        .collect())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&apos;")
}

/// Rewrite one removable <disk> element keeping everything but its <source>.
fn disk_with_source(xml: &str, target: &str, path: Option<&str>) -> CmdResult<String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let disk = doc
        .descendants()
        .filter(removable)
        .find(|d| target_of(d).and_then(|t| t.attribute("dev")) == Some(target))
        .ok_or_else(|| format!("unidade {target} não encontrada"))?;
    let mut out = String::from(&xml[disk.range()]);
    if let Some(src) = disk.children().find(|c| c.has_tag_name("source")) {
        let r = src.range();
        let rel = (r.start - disk.range().start)..(r.end - disk.range().start);
        out.replace_range(rel, "");
    }
    // a file-backed source needs type='file'
    if let Some(p) = path {
        let open_end = out.find('>').ok_or("XML inesperado")? + 1;
        out.insert_str(open_end, &format!("\n  <source file='{}'/>", esc(p)));
        if !out.starts_with("<disk type='file'") && !out.starts_with("<disk type=\"file\"") {
            out = out.replacen(&format!("type='{}'", disk.attribute("type").unwrap_or("")), "type='file'", 1);
        }
    }
    Ok(out)
}

/// Insert (`path`) or eject (`None`) the media in a CD/floppy drive.
/// Applied live when the VM is running and always to the persistent config.
#[tauri::command]
pub async fn change_media(
    state: State<'_, AppState>,
    conn_id: String,
    uuid: String,
    target: String,
    path: Option<String>,
) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let active = d.is_active().unwrap_or(false);
        let path = path.filter(|p| !p.trim().is_empty());
        let xml = d.get_xml_desc(0).map_err(|e| e.to_string())?;
        let dev = disk_with_source(&xml, &target, path.as_deref())?;
        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        if active {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        d.update_device_flags(&dev, flags).map(|_| ()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    const XML: &str = "<domain><devices><disk type='file' device='cdrom'>\n<driver name='qemu' type='raw'/>\n<source file='/a.iso' index='1'/>\n<target dev='sda' bus='sata'/>\n<readonly/>\n<boot order='1'/>\n</disk></devices></domain>";

    #[test]
    fn eject_and_insert() {
        let ej = disk_with_source(XML, "sda", None).unwrap();
        assert!(!ej.contains("<source"));
        assert!(ej.contains("<boot order='1'/>"));
        let ins = disk_with_source(XML, "sda", Some("/b'c.iso")).unwrap();
        assert!(ins.contains("<source file='/b&apos;c.iso'/>"));
        assert!(!ins.contains("/a.iso"));
        assert!(disk_with_source(XML, "sdz", None).is_err());
    }
}
