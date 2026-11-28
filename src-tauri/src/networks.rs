//! Virtual networks (phase 4).

use std::ffi::CStr;

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::network::Network;
use virt::sys;

use crate::libvirt::{AppState, CmdResult};

fn e(err: virt::error::Error) -> String {
    err.to_string()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&apos;")
}

#[derive(Serialize)]
pub struct Lease {
    mac: String,
    ip: String,
    prefix: u32,
    hostname: Option<String>,
    expires: i64,
}

#[derive(Serialize)]
pub struct Net {
    name: String,
    active: bool,
    autostart: bool,
    persistent: bool,
    bridge: Option<String>,
    mode: String, // nat | route | open | bridge | isolated | ...
    ip: Option<String>,
    prefix: Option<u32>,
    dhcp_start: Option<String>,
    dhcp_end: Option<String>,
    leases: Vec<Lease>,
}

/// virNetworkGetDHCPLeases is not wrapped by the `virt` crate.
fn leases(n: &Network) -> Vec<Lease> {
    let mut out = Vec::new();
    unsafe {
        let mut arr: *mut sys::virNetworkDHCPLeasePtr = std::ptr::null_mut();
        let cnt = sys::virNetworkGetDHCPLeases(n.as_ptr(), std::ptr::null(), &mut arr, 0);
        if cnt < 0 || arr.is_null() {
            return out;
        }
        let s = |p: *mut std::os::raw::c_char| (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned());
        for i in 0..cnt as usize {
            let l = *arr.add(i);
            if l.is_null() {
                continue;
            }
            out.push(Lease {
                mac: s((*l).mac).unwrap_or_default(),
                ip: s((*l).ipaddr).unwrap_or_default(),
                prefix: (*l).prefix,
                hostname: s((*l).hostname),
                expires: (*l).expirytime,
            });
            sys::virNetworkDHCPLeaseFree(l);
        }
        libc_free(arr as *mut std::ffi::c_void);
    }
    out
}

extern "C" {
    #[link_name = "free"]
    fn libc_free(p: *mut std::ffi::c_void);
}

#[tauri::command]
pub async fn list_networks(state: State<'_, AppState>, conn_id: String) -> CmdResult<Vec<Net>> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<Net>> {
        let mut out = Vec::new();
        for n in c.list_all_networks(0).map_err(e)? {
            let xml = n.get_xml_desc(0).map_err(e)?;
            let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
            let fwd = doc.descendants().find(|x| x.has_tag_name("forward"));
            let ip = doc.descendants().find(|x| x.has_tag_name("ip") && x.attribute("family").unwrap_or("ipv4") == "ipv4");
            let range = ip.and_then(|i| i.descendants().find(|x| x.has_tag_name("range")));
            let prefix = ip.and_then(|i| {
                i.attribute("prefix").and_then(|p| p.parse().ok()).or_else(|| {
                    i.attribute("netmask").map(|m| m.split('.').filter_map(|o| o.parse::<u8>().ok()).map(|o| o.count_ones()).sum())
                })
            });
            let active = n.is_active().unwrap_or(false);
            out.push(Net {
                name: n.get_name().map_err(e)?,
                active,
                autostart: n.get_autostart().unwrap_or(false),
                persistent: n.is_persistent().unwrap_or(true),
                bridge: doc.descendants().find(|x| x.has_tag_name("bridge")).and_then(|b| b.attribute("name")).map(String::from),
                mode: fwd.map(|f| f.attribute("mode").unwrap_or("nat").to_string()).unwrap_or_else(|| "isolated".into()),
                ip: ip.and_then(|i| i.attribute("address")).map(String::from),
                prefix,
                dhcp_start: range.and_then(|r| r.attribute("start")).map(String::from),
                dhcp_end: range.and_then(|r| r.attribute("end")).map(String::from),
                leases: if active { leases(&n) } else { vec![] },
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn network_action(state: State<'_, AppState>, conn_id: String, name: String, action: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let n = Network::lookup_by_name(&c, &name).map_err(e)?;
        match action.as_str() {
            "start" => n.create().map(|_| ()),
            "stop" => n.destroy().map(|_| ()),
            "autostart-on" => n.set_autostart(true).map(|_| ()),
            "autostart-off" => n.set_autostart(false).map(|_| ()),
            "undefine" => {
                if n.is_active().unwrap_or(false) {
                    n.destroy().map_err(e)?;
                }
                n.undefine().map(|_| ())
            }
            other => return Err(format!("unknown action: {other}")),
        }
        .map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Deserialize)]
pub struct NewNet {
    name: String,
    mode: String,   // nat | isolated
    subnet: String, // "192.168.150.0/24"
    dhcp: bool,
}

/// "192.168.150.0/24" -> (gateway .1, prefix, dhcp .2 .. last-1)
fn plan_subnet(subnet: &str) -> CmdResult<(String, u32, String, String)> {
    let (addr, pfx) = subnet.split_once('/').ok_or("subnet must look like 192.168.150.0/24")?;
    let prefix: u32 = pfx.parse().map_err(|_| "invalid prefix")?;
    if !(8..=30).contains(&prefix) {
        return Err("prefix must be between /8 and /30".into());
    }
    let ip: std::net::Ipv4Addr = addr.parse().map_err(|_| "invalid IPv4 address")?;
    let mask = u32::MAX << (32 - prefix);
    let net = u32::from(ip) & mask;
    let bcast = net | !mask;
    let a = |v: u32| std::net::Ipv4Addr::from(v).to_string();
    Ok((a(net + 1), prefix, a(net + 2), a(bcast - 1)))
}

#[tauri::command]
pub async fn create_network(state: State<'_, AppState>, conn_id: String, net: NewNet) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        if net.name.is_empty() || !net.name.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
            return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
        }
        let (gw, prefix, start, end) = plan_subnet(&net.subnet)?;
        let mut x = format!("<network><name>{}</name>", esc(&net.name));
        if net.mode == "nat" {
            x += "<forward mode='nat'/>";
        }
        // libvirt picks a free virbrN when the bridge name is omitted
        x += "<bridge stp='on' delay='0'/>";
        x += &format!("<ip address='{gw}' prefix='{prefix}'>");
        if net.dhcp {
            x += &format!("<dhcp><range start='{start}' end='{end}'/></dhcp>");
        }
        x += "</ip></network>";
        let n = Network::define_xml(&c, &x).map_err(e)?;
        n.create().map_err(e)?;
        n.set_autostart(true).map_err(e)?;
        Ok(())
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    use super::plan_subnet;
    #[test]
    fn subnet() {
        assert_eq!(plan_subnet("192.168.150.0/24").unwrap(), ("192.168.150.1".into(), 24, "192.168.150.2".into(), "192.168.150.254".into()));
        assert_eq!(plan_subnet("10.10.0.77/16").unwrap().0, "10.10.0.1");
        assert!(plan_subnet("10.0.0.0/31").is_err());
        assert!(plan_subnet("abc/24").is_err());
    }
}
