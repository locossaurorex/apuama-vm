//! Download an official installer ISO straight into a storage pool.
//!
//! The newest file is picked from the distribution's own checksum list, fetched with
//! `curl` (present on Linux and macOS) and streamed into a pool volume through libvirt,
//! so it also works for remote hosts and root-owned pools. The SHA-256 is checked while
//! streaming; on mismatch the volume is deleted.

use std::io::Read;
use std::process::{Command, Stdio};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::stream::Stream;

use crate::libvirt::{e, esc, AppState, CmdResult};

struct Entry {
    id: &'static str,
    label: &'static str,
    dir: &'static str,
    /// file name must start with `prefix`, end with `suffix`, and the char after
    /// `prefix` must be a digit (skips variants like debian-edu-*)
    prefix: &'static str,
    suffix: &'static str,
    /// name of the checksum list in `dir`
    sums: &'static str,
}

// shortcut: fixed catalog with the release dir in the URL; bump `dir` for a new Ubuntu LTS
const CATALOG: &[Entry] = &[
    Entry { id: "ubuntu-desktop", label: "Ubuntu 26.04 LTS Desktop", dir: "https://releases.ubuntu.com/26.04/", prefix: "ubuntu-", suffix: "-desktop-amd64.iso", sums: "SHA256SUMS" },
    Entry { id: "ubuntu-server", label: "Ubuntu 26.04 LTS Server", dir: "https://releases.ubuntu.com/26.04/", prefix: "ubuntu-", suffix: "-live-server-amd64.iso", sums: "SHA256SUMS" },
    Entry { id: "debian", label: "Debian 13 (netinst)", dir: "https://cdimage.debian.org/debian-cd/current/amd64/iso-cd/", prefix: "debian-", suffix: "-amd64-netinst.iso", sums: "SHA256SUMS" },
    Entry { id: "arch", label: "Arch Linux (rolling)", dir: "https://geo.mirror.pkgbuild.com/iso/latest/", prefix: "archlinux-", suffix: "-x86_64.iso", sums: "sha256sums.txt" },
    Entry { id: "kali", label: "Kali Linux (installer)", dir: "https://cdimage.kali.org/current/", prefix: "kali-linux-", suffix: "-installer-amd64.iso", sums: "SHA256SUMS" },
];

#[derive(Serialize)]
pub struct CatalogItem {
    id: &'static str,
    label: &'static str,
}

#[tauri::command]
pub fn iso_catalog() -> Vec<CatalogItem> {
    CATALOG.iter().map(|c| CatalogItem { id: c.id, label: c.label }).collect()
}

fn curl(args: &[&str]) -> CmdResult<String> {
    let out = Command::new("curl").args(["-fsSL", "--proto", "=https"]).args(args).output().map_err(|x| format!("curl: {x}"))?;
    if !out.status.success() {
        return Err(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Newest matching file in a `SHA256SUMS` listing -> (file name, sha256 hex).
fn pick(sums: &str, c: &Entry) -> Option<(String, String)> {
    let mut found: Vec<(String, String)> = sums
        .lines()
        .filter_map(|l| {
            let (hash, name) = l.split_once(char::is_whitespace)?;
            let name = name.trim().trim_start_matches('*');
            let rest = name.strip_prefix(c.prefix)?;
            (rest.starts_with(|ch: char| ch.is_ascii_digit()) && name.ends_with(c.suffix) && hash.len() == 64)
                .then(|| (name.to_string(), hash.to_lowercase()))
        })
        .collect();
    // "26.04-" sorts before "26.04.1-" ('-' < '.'), so the last one is the newest point release
    found.sort();
    found.pop()
}

fn content_length(url: &str) -> CmdResult<u64> {
    let head = curl(&["-I", url])?;
    head.lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .filter_map(|(_, v)| v.trim().parse().ok())
        .last()
        .ok_or_else(|| "server did not report the file size".into())
}

#[derive(Serialize, Clone)]
struct Progress {
    id: String,
    done: u64,
    total: u64,
}

#[tauri::command]
pub async fn download_iso(app: AppHandle, state: State<'_, AppState>, conn_id: String, pool: String, id: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let entry = CATALOG.iter().find(|x| x.id == id).ok_or("unknown ISO")?;
        let sums = curl(&[&format!("{}{}", entry.dir, entry.sums)])?;
        let (name, want) = pick(&sums, entry).ok_or("no matching ISO in the checksum list")?;
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        // already downloaded earlier: reuse it
        if let Ok(v) = StorageVol::lookup_by_name(&p, &name) {
            return v.get_path().map_err(e);
        }
        let url = format!("{}{}", entry.dir, name);
        let total = content_length(&url)?;
        let xml = format!(
            "<volume><name>{}</name><capacity unit='bytes'>{total}</capacity><target><format type='raw'/></target></volume>",
            esc(&name)
        );
        let vol = StorageVol::create_xml(&p, &xml, 0).map_err(e)?;
        let res = (|| -> CmdResult<()> {
            let tx = Stream::new(&c, 0).map_err(e)?;
            vol.upload(&tx, 0, 0, 0).map_err(e)?;
            let mut child = Command::new("curl")
                .args(["-fsSL", "--proto", "=https", &url])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|x| format!("curl: {x}"))?;
            let mut out = child.stdout.take().unwrap();
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 4 << 20];
            let (mut done, mut last) = (0u64, 0u64);
            let r = (|| -> CmdResult<()> {
                loop {
                    let n = out.read(&mut buf).map_err(|x| x.to_string())?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    let mut off = 0;
                    while off < n {
                        off += tx.send(&buf[off..n]).map_err(e)?;
                    }
                    done += n as u64;
                    if done - last >= 32 << 20 {
                        last = done;
                        let _ = app.emit("iso-progress", Progress { id: id.clone(), done, total });
                    }
                }
                if !child.wait().map_err(|x| x.to_string())?.success() || done != total {
                    return Err(format!("download interrupted ({done} of {total} bytes)"));
                }
                let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
                if got != want {
                    return Err(format!("checksum mismatch for {name}: the download is corrupted"));
                }
                Ok(())
            })();
            match r {
                Ok(()) => tx.finish().map_err(e),
                Err(err) => {
                    let _ = child.kill();
                    let _ = tx.abort();
                    Err(err)
                }
            }
        })();
        if let Err(err) = res {
            let _ = vol.delete(0);
            return Err(err);
        }
        let _ = app.emit("iso-progress", Progress { id, done: total, total });
        vol.get_path().map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_newest_and_skips_variants() {
        let ubuntu = format!("{} *ubuntu-26.04-desktop-amd64.iso\n", "a".repeat(64))
            + &format!("{} *ubuntu-26.04.1-desktop-amd64.iso\n", "b".repeat(64))
            + &format!("{} *ubuntu-26.04.1-live-server-amd64.iso\n", "c".repeat(64));
        assert_eq!(pick(&ubuntu, &CATALOG[0]).unwrap().0, "ubuntu-26.04.1-desktop-amd64.iso");
        assert_eq!(pick(&ubuntu, &CATALOG[1]).unwrap(), ("ubuntu-26.04.1-live-server-amd64.iso".into(), "c".repeat(64)));
        let debian = format!("{}  debian-13.8.0-amd64-netinst.iso\n{}  debian-edu-13.8.0-amd64-netinst.iso\n", "d".repeat(64), "e".repeat(64));
        assert_eq!(pick(&debian, &CATALOG[2]).unwrap(), ("debian-13.8.0-amd64-netinst.iso".into(), "d".repeat(64)));
        assert!(pick("garbage", &CATALOG[2]).is_none());
        let arch = format!("{h}  archlinux-2026.12.01-x86_64.iso\n{h}  archlinux-x86_64.iso\n", h = "f".repeat(64));
        assert_eq!(pick(&arch, &CATALOG[3]).unwrap().0, "archlinux-2026.12.01-x86_64.iso");
        let kali = format!("{}  kali-linux-2026.3-installer-everything-amd64.iso\n{}  kali-linux-2026.3-installer-amd64.iso\n{}  kali-linux-2026.3-installer-amd64.iso.torrent\n", "1".repeat(64), "2".repeat(64), "3".repeat(64));
        assert_eq!(pick(&kali, &CATALOG[4]).unwrap(), ("kali-linux-2026.3-installer-amd64.iso".into(), "2".repeat(64)));
    }
}
