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
        .next_back()
        .ok_or_else(|| "server did not report the file size".into())
}

#[derive(Serialize, Clone)]
struct Progress {
    id: String,
    done: u64,
    total: u64,
}

/// Create a volume named `name` in `p`, stream `url` into it and verify the SHA-256
/// when one is known. The volume is deleted again on any failure.
fn fetch_into_pool(app: &AppHandle, c: &virt::connect::Connect, p: &StoragePool, id: &str, url: &str, name: &str, want: Option<&str>) -> CmdResult<String> {
    let total = content_length(url)?;
    let xml = format!(
        "<volume><name>{}</name><capacity unit='bytes'>{total}</capacity><target><format type='raw'/></target></volume>",
        esc(name)
    );
    let vol = StorageVol::create_xml(p, &xml, 0).map_err(e)?;
    let res = (|| -> CmdResult<()> {
        let tx = Stream::new(c, 0).map_err(e)?;
        vol.upload(&tx, 0, 0, 0).map_err(e)?;
        let mut child = Command::new("curl")
            .args(["-fsSL", "--proto", "=https", url])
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
                    let _ = app.emit("iso-progress", Progress { id: id.into(), done, total });
                }
            }
            if !child.wait().map_err(|x| x.to_string())?.success() || done != total {
                return Err(format!("download interrupted ({done} of {total} bytes)"));
            }
            if let Some(want) = want {
                let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
                if !got.eq_ignore_ascii_case(want) {
                    return Err(format!("checksum mismatch for {name}: the download is corrupted"));
                }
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
    let _ = app.emit("iso-progress", Progress { id: id.into(), done: total, total });
    vol.get_path().map_err(e)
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
        fetch_into_pool(&app, &c, &p, &id, &format!("{}{}", entry.dir, name), &name, Some(&want))
    })
    .await
    .map_err(|x| x.to_string())?
}

/// File name of an https URL for a kernel or initrd ("https://h/d/linux" -> "linux"): any plain name.
pub fn boot_file_name(url: &str) -> CmdResult<String> {
    let rest = url.strip_prefix("https://").ok_or("the address must start with https://")?;
    if url.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') || !rest.contains('/') {
        return Err("invalid download address".into());
    }
    let name = rest.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    if name.is_empty() || name.len() > 100 || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err("the address must point to a file".into());
    }
    Ok(name.to_string())
}

/// Download a kernel or initrd (role "kernel" | "initrd") into the pool as `apuama-boot-<role>-<file>`,
/// replacing an earlier copy made by this feature, and return its path on the host.
#[tauri::command]
pub async fn download_boot_file(app: AppHandle, state: State<'_, AppState>, conn_id: String, pool: String, role: String, url: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        if role != "kernel" && role != "initrd" {
            return Err("unknown boot file role".into());
        }
        let url = url.trim();
        let name = format!("apuama-boot-{role}-{}", boot_file_name(url)?);
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        if let Ok(old) = StorageVol::lookup_by_name(&p, &name) {
            old.delete(0).map_err(e)?;
        }
        fetch_into_pool(&app, &c, &p, &name, url, &name, None)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// File name of an https URL ("https://h/a/b.iso?x=1" -> "b.iso"); only plain ISO/IMG names.
pub fn url_file_name(url: &str) -> CmdResult<String> {
    let rest = url.strip_prefix("https://").ok_or("the address must start with https://")?;
    if url.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') || !rest.contains('/') {
        return Err("invalid download address".into());
    }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let name = path.rsplit('/').next().unwrap_or("");
    let lower = name.to_ascii_lowercase();
    if name.len() > 128 || !(lower.ends_with(".iso") || lower.ends_with(".img")) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err("the address must point to an .iso or .img file".into());
    }
    Ok(name.to_string())
}

#[tauri::command]
pub async fn download_iso_url(app: AppHandle, state: State<'_, AppState>, conn_id: String, pool: String, url: String, sha256: Option<String>) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let name = url_file_name(url.trim())?;
        let want = sha256.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(w) = &want {
            if w.len() != 64 || !w.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("invalid SHA-256: expected 64 hexadecimal characters".into());
            }
        }
        let p = StoragePool::lookup_by_name(&c, &pool).map_err(e)?;
        if let Ok(v) = StorageVol::lookup_by_name(&p, &name) {
            return v.get_path().map_err(e);
        }
        fetch_into_pool(&app, &c, &p, &name, url.trim(), &name, want.as_deref())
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

    #[test]
    fn boot_names() {
        assert_eq!(boot_file_name("https://deb.example.org/dists/stable/netboot/debian-installer/amd64/linux").unwrap(), "linux");
        assert_eq!(boot_file_name("https://h/a/initrd.gz?x=1").unwrap(), "initrd.gz");
        for bad in ["http://h/linux", "https://h", "https://h/dir/", "https://h/a b", "https://h/a'b"] {
            assert!(boot_file_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn url_names() {
        assert_eq!(url_file_name("https://mirror.example.org/iso/alpine-3.20-x86_64.iso").unwrap(), "alpine-3.20-x86_64.iso");
        assert_eq!(url_file_name("https://h/a/b.ISO?token=1#x").unwrap(), "b.ISO");
        for bad in ["http://h/a.iso", "https://h", "https://h/a.zip", "https://h/a b.iso", "https://h/../x'y.iso", "ftp://h/a.iso", "https://h/dir/"] {
            assert!(url_file_name(bad).is_err(), "{bad}");
        }
    }
}
