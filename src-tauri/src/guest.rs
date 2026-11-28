//! Information reported from inside the guest (qemu-guest-agent), with a DHCP-lease
//! fallback for IP addresses when no agent is running.

use std::collections::HashMap;
use std::ffi::CStr;

use serde::Serialize;
use tauri::State;
use virt::domain::Domain;
use virt::sys;

use crate::libvirt::{lookup, AppState, CmdResult};

#[derive(Serialize)]
pub struct Ip {
    iface: String,
    addr: String,
    prefix: u64,
    v6: bool,
}

#[derive(Serialize)]
pub struct Fs {
    mount: String,
    used_bytes: u64,
    total_bytes: u64,
}

#[derive(Serialize, Default)]
pub struct GuestInfo {
    agent: bool,
    hostname: Option<String>,
    os: Option<String>,
    kernel: Option<String>,
    ips: Vec<Ip>,
    ip_source: Option<&'static str>, // "agent" | "dhcp"
    filesystems: Vec<Fs>,
}

enum Val {
    S(String),
    U(u64),
}

/// virDomainGetGuestInfo is not wrapped by the `virt` crate.
fn guest_params(d: &Domain, types: u32) -> Option<HashMap<String, Val>> {
    unsafe {
        let mut params: sys::virTypedParameterPtr = std::ptr::null_mut();
        let mut n: std::os::raw::c_int = 0;
        if sys::virDomainGetGuestInfo(d.as_ptr(), types, &mut params, &mut n, 0) < 0 {
            return None;
        }
        let mut out = HashMap::new();
        for p in std::slice::from_raw_parts(params, n as usize) {
            let key = CStr::from_ptr(p.field.as_ptr()).to_string_lossy().into_owned();
            let v = match p.type_ as u32 {
                sys::VIR_TYPED_PARAM_STRING if !p.value.s.is_null() => {
                    Val::S(CStr::from_ptr(p.value.s).to_string_lossy().into_owned())
                }
                sys::VIR_TYPED_PARAM_ULLONG => Val::U(p.value.ul),
                sys::VIR_TYPED_PARAM_UINT => Val::U(p.value.ui as u64),
                _ => continue,
            };
            out.insert(key, v);
        }
        sys::virTypedParamsFree(params, n);
        Some(out)
    }
}

fn ips(d: &Domain, source: u32) -> Vec<Ip> {
    d.interface_addresses(source, 0)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.name != "lo")
        .flat_map(|i| {
            i.addrs.into_iter().map(move |a| Ip {
                iface: i.name.clone(),
                v6: a.typed == sys::VIR_IP_ADDR_TYPE_IPV6 as i64,
                addr: a.addr,
                prefix: a.prefix,
            })
        })
        // hide link-local noise
        .filter(|ip| !ip.addr.starts_with("fe80:") && !ip.addr.starts_with("127."))
        .collect()
}

#[tauri::command]
pub async fn guest_info(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<GuestInfo> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<GuestInfo> {
        let d = lookup(&c, &uuid)?;
        let mut g = GuestInfo::default();
        if !d.is_active().unwrap_or(false) {
            return Ok(g);
        }
        let types = sys::VIR_DOMAIN_GUEST_INFO_OS | sys::VIR_DOMAIN_GUEST_INFO_HOSTNAME | sys::VIR_DOMAIN_GUEST_INFO_FILESYSTEM;
        if let Some(p) = guest_params(&d, types) {
            g.agent = true;
            let s = |k: &str| match p.get(k) {
                Some(Val::S(v)) => Some(v.clone()),
                _ => None,
            };
            let u = |k: &str| match p.get(k) {
                Some(Val::U(v)) => Some(*v),
                _ => None,
            };
            g.hostname = s("hostname");
            g.os = s("os.pretty-name").or_else(|| s("os.name"));
            g.kernel = s("os.kernel-release");
            for i in 0..u("fs.count").unwrap_or(0) {
                let (Some(mount), Some(total)) = (s(&format!("fs.{i}.mountpoint")), u(&format!("fs.{i}.total-bytes"))) else {
                    continue;
                };
                // skip snap/loop mounts and tiny pseudo filesystems
                if mount.starts_with("/snap/") || total < 64 << 20 {
                    continue;
                }
                g.filesystems.push(Fs { mount, total_bytes: total, used_bytes: u(&format!("fs.{i}.used-bytes")).unwrap_or(0) });
            }
            g.filesystems.sort_by(|a, b| a.mount.cmp(&b.mount));
            g.ips = ips(&d, sys::VIR_DOMAIN_INTERFACE_ADDRESSES_SRC_AGENT);
            if !g.ips.is_empty() {
                g.ip_source = Some("agent");
            }
        }
        if g.ips.is_empty() {
            g.ips = ips(&d, sys::VIR_DOMAIN_INTERFACE_ADDRESSES_SRC_LEASE);
            if !g.ips.is_empty() {
                g.ip_source = Some("dhcp");
            }
        }
        Ok(g)
    })
    .await
    .map_err(|e| e.to_string())?
}
