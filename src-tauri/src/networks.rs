//! Virtual networks (phase 4).

use std::ffi::CStr;

use serde::{Deserialize, Serialize};
use tauri::State;
use virt::network::Network;
use virt::sys;

use crate::libvirt::{e, esc, AppState, CmdResult};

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
    hosts: Vec<Reservation>,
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
                hosts: ip
                    .map(|i| i.descendants().filter(|x| x.has_tag_name("host")).filter_map(|h| Some(Reservation {
                        mac: h.attribute("mac")?.to_lowercase(),
                        ip: h.attribute("ip")?.into(),
                        name: h.attribute("name").map(String::from),
                    })).collect())
                    .unwrap_or_default(),
                leases: if active { leases(&n) } else { vec![] },
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[derive(Serialize, Deserialize)]
pub struct Reservation {
    mac: String,
    ip: String,
    name: Option<String>,
}

fn valid_mac(m: &str) -> bool {
    let p: Vec<&str> = m.split(':').collect();
    p.len() == 6 && p.iter().all(|x| x.len() == 2 && x.chars().all(|c| c.is_ascii_hexdigit()))
}

fn ipv4(s: &str) -> CmdResult<String> {
    s.trim().parse::<std::net::Ipv4Addr>().map(|a| a.to_string()).map_err(|_| format!("invalid IPv4 address: {s}"))
}

/// Applies a virNetworkUpdate to the persistent config and, when running, to the live network.
fn update(n: &Network, cmd: u32, section: u32, xml: &str) -> CmdResult<()> {
    let mut flags = sys::VIR_NETWORK_UPDATE_AFFECT_CONFIG;
    if n.is_active().unwrap_or(false) {
        flags |= sys::VIR_NETWORK_UPDATE_AFFECT_LIVE;
    }
    n.update(cmd, section, -1, xml, flags).map_err(e)
}

/// libvirt cannot modify a DHCP range in place: delete the old one, add the new one,
/// and put the old one back if the new one is refused.
#[tauri::command]
pub async fn set_dhcp_range(state: State<'_, AppState>, conn_id: String, name: String, start: String, end: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let (start, end) = (ipv4(&start)?, ipv4(&end)?);
        let n = Network::lookup_by_name(&c, &name).map_err(e)?;
        let xml = n.get_xml_desc(sys::VIR_NETWORK_XML_INACTIVE).map_err(e)?;
        let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
        let old = doc.descendants().find(|x| x.has_tag_name("range")).and_then(|r| Some((r.attribute("start")?.to_string(), r.attribute("end")?.to_string())));
        let range = |a: &str, b: &str| format!("<range start='{}' end='{}'/>", esc(a), esc(b));
        if let Some((a, b)) = &old {
            update(&n, sys::VIR_NETWORK_UPDATE_COMMAND_DELETE, sys::VIR_NETWORK_SECTION_IP_DHCP_RANGE, &range(a, b))?;
        }
        if let Err(err) = update(&n, sys::VIR_NETWORK_UPDATE_COMMAND_ADD_LAST, sys::VIR_NETWORK_SECTION_IP_DHCP_RANGE, &range(&start, &end)) {
            if let Some((a, b)) = &old {
                let _ = update(&n, sys::VIR_NETWORK_UPDATE_COMMAND_ADD_LAST, sys::VIR_NETWORK_SECTION_IP_DHCP_RANGE, &range(a, b));
            }
            return Err(err);
        }
        Ok(())
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Fixed IP for a MAC address (a VM's NIC) on this network.
#[tauri::command]
pub async fn add_dhcp_host(state: State<'_, AppState>, conn_id: String, name: String, host: Reservation) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let mac = host.mac.trim().to_lowercase();
        if !valid_mac(&mac) {
            return Err(format!("invalid MAC address: {}", host.mac));
        }
        let mut xml = format!("<host mac='{mac}' ip='{}'", ipv4(&host.ip)?);
        if let Some(h) = host.name.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            xml += &format!(" name='{}'", esc(h));
        }
        xml += "/>";
        let n = Network::lookup_by_name(&c, &name).map_err(e)?;
        update(&n, sys::VIR_NETWORK_UPDATE_COMMAND_ADD_LAST, sys::VIR_NETWORK_SECTION_IP_DHCP_HOST, &xml)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn remove_dhcp_host(state: State<'_, AppState>, conn_id: String, name: String, mac: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        if !valid_mac(&mac) {
            return Err(format!("invalid MAC address: {mac}"));
        }
        let n = Network::lookup_by_name(&c, &name).map_err(e)?;
        update(&n, sys::VIR_NETWORK_UPDATE_COMMAND_DELETE, sys::VIR_NETWORK_SECTION_IP_DHCP_HOST, &format!("<host mac='{mac}'/>"))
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
    mode: String,   // nat | route | isolated | bridge
    subnet: String, // "192.168.150.0/24" (not used by bridge)
    dhcp: bool,
    /// existing host bridge, for mode "bridge"
    #[serde(default)]
    bridge: String,
    /// optional IPv6 prefix, e.g. "fd00:150::/64" (not used by bridge)
    #[serde(default)]
    ipv6: String,
}

/// "fd00:150::/64" -> (gateway ::1, prefix)
fn plan_ipv6(subnet: &str) -> CmdResult<(String, u32)> {
    let (addr, pfx) = subnet.trim().split_once('/').ok_or("IPv6 prefix must look like fd00:150::/64")?;
    let prefix: u32 = pfx.parse().map_err(|_| "invalid IPv6 prefix")?;
    if !(48..=64).contains(&prefix) {
        return Err("IPv6 prefix must be between /48 and /64".into());
    }
    let ip: std::net::Ipv6Addr = addr.parse().map_err(|_| "invalid IPv6 address")?;
    let mask = u128::MAX << (128 - prefix);
    let gw = std::net::Ipv6Addr::from((u128::from(ip) & mask) | 1);
    Ok((gw.to_string(), prefix))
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

fn network_xml(net: &NewNet) -> CmdResult<String> {
    if net.name.is_empty() || !net.name.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
        return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
    }
    let mut x = format!("<network><name>{}</name>", esc(&net.name));
    if net.mode == "bridge" {
        // the VMs join a bridge that already exists on the host: no addressing here
        if net.bridge.is_empty() || !net.bridge.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
            return Err("invalid host bridge name".into());
        }
        return Ok(x + &format!("<forward mode='bridge'/><bridge name='{}'/></network>", esc(&net.bridge)));
    }
    let (gw, prefix, start, end) = plan_subnet(&net.subnet)?;
    match net.mode.as_str() {
        "nat" => x += "<forward mode='nat'/>",
        "route" => x += "<forward mode='route'/>",
        _ => {}
    }
    // libvirt picks a free virbrN when the bridge name is omitted
    x += "<bridge stp='on' delay='0'/>";
    x += &format!("<ip address='{gw}' prefix='{prefix}'>");
    if net.dhcp {
        x += &format!("<dhcp><range start='{start}' end='{end}'/></dhcp>");
    }
    x += "</ip>";
    if !net.ipv6.trim().is_empty() {
        let (gw6, p6) = plan_ipv6(&net.ipv6)?;
        x += &format!("<ip family='ipv6' address='{gw6}' prefix='{p6}'/>");
    }
    x += "</network>";
    Ok(x)
}

#[tauri::command]
pub async fn create_network(state: State<'_, AppState>, conn_id: String, net: NewNet) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let x = network_xml(&net)?;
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
    use super::{network_xml, plan_subnet, NewNet};

    fn nn(mode: &str) -> NewNet {
        NewNet { name: "lab".into(), mode: mode.into(), subnet: "192.168.150.0/24".into(), dhcp: true, bridge: "br0".into(), ipv6: String::new() }
    }

    #[test]
    fn network_modes() {
        assert!(network_xml(&nn("nat")).unwrap().contains("forward mode='nat'"));
        assert!(network_xml(&nn("route")).unwrap().contains("forward mode='route'"));
        let iso = network_xml(&nn("isolated")).unwrap();
        assert!(!iso.contains("forward") && iso.contains("dhcp"));
        let br = network_xml(&nn("bridge")).unwrap();
        assert!(br.contains("forward mode='bridge'") && br.contains("bridge name='br0'") && !br.contains("<ip"));
        let mut bad = nn("bridge");
        bad.bridge = "br0'/>".into();
        assert!(network_xml(&bad).is_err());
        roxmltree::Document::parse(&br).unwrap();
    }
    #[test]
    fn ipv6_prefix() {
        let mut n = nn("nat");
        n.ipv6 = "fd00:150:0:1::/64".into();
        let x = network_xml(&n).unwrap();
        roxmltree::Document::parse(&x).unwrap();
        assert!(x.contains("family='ipv6' address='fd00:150:0:1::1' prefix='64'"), "{x}");
        assert!(!network_xml(&nn("nat")).unwrap().contains("ipv6"));
        for bad in ["fd00::/32", "fd00::", "zz::/64", "fd00::/x"] {
            n.ipv6 = bad.into();
            assert!(network_xml(&n).is_err(), "{bad}");
        }
    }

    #[test]
    fn mac_and_ip() {
        assert!(super::valid_mac("52:54:00:aa:BB:0c"));
        assert!(!super::valid_mac("52:54:00:aa:bb"));
        assert!(!super::valid_mac("52:54:00:aa:bb:0c'/>"));
        assert_eq!(super::ipv4(" 192.168.122.50 ").unwrap(), "192.168.122.50");
        assert!(super::ipv4("192.168.1.300").is_err());
    }

    #[test]
    fn subnet() {
        assert_eq!(plan_subnet("192.168.150.0/24").unwrap(), ("192.168.150.1".into(), 24, "192.168.150.2".into(), "192.168.150.254".into()));
        assert_eq!(plan_subnet("10.10.0.77/16").unwrap().0, "10.10.0.1");
        assert!(plan_subnet("10.0.0.0/31").is_err());
        assert!(plan_subnet("abc/24").is_err());
    }
}
