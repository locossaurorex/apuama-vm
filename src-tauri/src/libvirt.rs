//! Thin layer over the libvirt API exposed to the UI as Tauri commands.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use serde::Serialize;
use tauri::State;
use virt::connect::Connect;
use virt::domain::Domain;
use virt::sys;

pub type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub struct AppState {
    pub conns: Mutex<HashMap<String, Arc<Connect>>>,
    /// uuid -> (cpu_time ns, io totals [disk rd, disk wr, net rx, net tx] bytes, sampled at)
    samples: Mutex<HashMap<String, (u64, [u64; 4], Instant)>>,
    /// running domains whose balloon stats period we already enabled
    stats_enabled: Mutex<std::collections::HashSet<String>>,
}

impl AppState {
    pub fn conn(&self, id: &str) -> CmdResult<Arc<Connect>> {
        self.conns
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("connection not found: {id}"))
    }
}

/// SSH passwords typed by the user, kept in memory only, keyed by the libvirt URI in use.
static SECRETS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

pub fn secret_for(uri: &str) -> Option<String> {
    SECRETS.lock().unwrap().get(uri).cloned()
}

extern "C" {
    fn strdup(s: *const c_char) -> *mut c_char;
}

struct AuthCtx {
    secret: CString,
    /// prompts already answered: libvirt asking the same one again means the secret was refused
    asked: std::cell::RefCell<Vec<String>>,
}

/// libvirt auth callback: answers password/passphrase prompts with the user's secret, once each,
/// and says "no" to accepting an unknown host key.
// Written against virt::sys because virt 0.4's own callback wrapper dereferences the NULL
// `challenge` libvirt passes for these prompts (segfault).
unsafe extern "C" fn answer_secret(creds: sys::virConnectCredentialPtr, n: c_uint, cbdata: *mut c_void) -> c_int {
    let ctx = &*(cbdata as *const AuthCtx);
    for i in 0..n as usize {
        let c = &mut *creds.add(i);
        let prompt = if c.prompt.is_null() { String::new() } else { CStr::from_ptr(c.prompt).to_string_lossy().into_owned() };
        let answer = match c.type_ as sys::virConnectCredentialType {
            sys::VIR_CRED_PASSPHRASE | sys::VIR_CRED_NOECHOPROMPT => {
                // stop at the first refusal: on retries libssh can hang once sshd hits MaxAuthTries
                if ctx.asked.borrow().contains(&prompt) {
                    return -1;
                }
                ctx.asked.borrow_mut().push(prompt);
                ctx.secret.as_c_str()
            }
            sys::VIR_CRED_ECHOPROMPT => c"n", // "Accept SSH host key ...?": never on the user's behalf
            _ => continue,
        };
        c.result = strdup(answer.as_ptr()); // libvirt free()s it
        c.resultlen = answer.to_bytes().len() as c_uint;
    }
    0
}

/// qemu+ssh:// runs the ssh binary without a terminal, so it can't ask for a password.
/// libvirt's built-in libssh transport can, through the auth callback. It would check host keys
/// against libvirt's own known_hosts, so point it at the one ssh uses (where the user accepted it).
fn libssh_uri(uri: &str) -> String {
    if !uri.contains("+ssh://") {
        return uri.to_string();
    }
    let mut u = uri.replacen("+ssh://", "+libssh://", 1);
    if let (false, Ok(home)) = (u.contains("known_hosts="), std::env::var("HOME")) {
        u.push(if u.contains('?') { '&' } else { '?' });
        u.push_str(&format!("known_hosts={home}/.ssh/known_hosts"));
    }
    u
}

fn open_with_secret(uri: &str, secret: &str) -> CmdResult<Connect> {
    let uri = CString::new(libssh_uri(uri)).map_err(|x| x.to_string())?;
    let ctx = AuthCtx { secret: CString::new(secret).map_err(|_| "invalid password")?, asked: Default::default() };
    let mut types = [sys::VIR_CRED_PASSPHRASE, sys::VIR_CRED_NOECHOPROMPT, sys::VIR_CRED_ECHOPROMPT].map(|t| t as c_int);
    let mut auth = sys::virConnectAuth {
        credtype: types.as_mut_ptr(),
        ncredtype: types.len() as c_uint,
        cb: Some(answer_secret),
        cbdata: &ctx as *const AuthCtx as *mut c_void,
    };
    let p = unsafe { sys::virConnectOpenAuth(uri.as_ptr(), &mut auth, 0) };
    if p.is_null() {
        return Err(e(virt::error::Error::last_error()));
    }
    Ok(unsafe { Connect::from_ptr(p) })
}

pub fn e(err: virt::error::Error) -> String {
    err.to_string()
}

/// Escape text for libvirt XML (element text and attributes in either quote style).
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&apos;").replace('"', "&quot;")
}

#[derive(Serialize)]
pub struct HostInfo {
    id: String,
    uri: String,
    hostname: String,
    hypervisor: String,
    /// e.g. QEMU 8.2.2 (empty when unknown)
    hyp_version: String,
    lib_version: String,
    cpu_model: String,
    cpus: u32,
    mhz: u32,
    memory_kib: u64,
    free_memory_kib: u64,
    /// total - free - buffers - cached
    used_memory_kib: u64,
}

#[derive(Serialize)]
pub struct DomainInfo {
    uuid: String,
    name: String,
    state: &'static str,
    vcpus: u32,
    max_mem_kib: u64,
    mem_kib: u64,
    /// Guest-reported used memory (needs balloon driver), else None
    used_mem_kib: Option<u64>,
    cpu_pct: f64,
    /// bytes/s: [disk read, disk write, net rx, net tx]
    io_bps: [f64; 4],
    autostart: bool,
    persistent: bool,
    /// shut off with its memory saved to disk: Start resumes it
    saved: bool,
}

fn version_str(v: u32) -> String {
    format!("{}.{}.{}", v / 1_000_000, (v / 1000) % 1000, v % 1000)
}

fn state_name(s: sys::virDomainState) -> &'static str {
    match s {
        sys::VIR_DOMAIN_RUNNING => "running",
        sys::VIR_DOMAIN_BLOCKED => "running",
        sys::VIR_DOMAIN_PAUSED => "paused",
        sys::VIR_DOMAIN_SHUTDOWN => "shutting-down",
        sys::VIR_DOMAIN_SHUTOFF => "shutoff",
        sys::VIR_DOMAIN_CRASHED => "crashed",
        sys::VIR_DOMAIN_PMSUSPENDED => "suspended",
        _ => "unknown",
    }
}

#[tauri::command]
pub async fn connect(state: State<'_, AppState>, uri: String, password: Option<String>) -> CmdResult<HostInfo> {
    let id = uri.clone();
    // drop a dead handle (e.g. libvirtd restarted) so we reconnect below
    {
        let mut conns = state.conns.lock().unwrap();
        if conns.get(&id).map(|c| !c.is_alive().unwrap_or(false)).unwrap_or(false) {
            conns.remove(&id);
        }
    }
    if !state.conns.lock().unwrap().contains_key(&id) {
        let u = uri.clone();
        let conn = tauri::async_runtime::spawn_blocking(move || -> CmdResult<Connect> {
            match password {
                Some(pw) => {
                    let c = open_with_secret(&u, &pw)?;
                    SECRETS.lock().unwrap().insert(c.get_uri().map_err(e)?, pw);
                    Ok(c)
                }
                None => Connect::open(Some(&u)).map_err(e),
            }
        })
        .await
        .map_err(|x| x.to_string())??;
        state.conns.lock().unwrap().insert(id.clone(), Arc::new(conn));
    }
    host_info(state, id).await
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, conn_id: String) -> CmdResult<()> {
    if let Some(c) = state.conns.lock().unwrap().remove(&conn_id) {
        if let Ok(u) = c.get_uri() {
            SECRETS.lock().unwrap().remove(&u);
        }
        if let Ok(mut c) = Arc::try_unwrap(c) {
            let _ = c.close();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn host_info(state: State<'_, AppState>, conn_id: String) -> CmdResult<HostInfo> {
    let c = state.conn(&conn_id)?;
    let ni = c.get_node_info().map_err(e)?;
    Ok(HostInfo {
        id: conn_id,
        uri: c.get_uri().map_err(e)?,
        hostname: c.get_hostname().unwrap_or_default(),
        hypervisor: c.get_type().unwrap_or_default(),
        hyp_version: c.get_hyp_version().map(version_str).unwrap_or_default(),
        lib_version: c.get_lib_version().map(version_str).unwrap_or_default(),
        cpu_model: ni.model,
        cpus: ni.cpus,
        mhz: ni.mhz,
        memory_kib: ni.memory,
        free_memory_kib: c.get_free_memory().map(|b| b / 1024).unwrap_or(0),
        used_memory_kib: node_used_mem(&c).unwrap_or(0),
    })
}

/// A C array as a slice. libvirt hands back a null pointer for an empty array, which
/// `slice::from_raw_parts` must never be given.
pub(crate) unsafe fn c_slice<'a, T>(p: *const T, n: i32) -> &'a [T] {
    if p.is_null() || n <= 0 { &[] } else { std::slice::from_raw_parts(p, n as usize) }
}

/// Cumulative disk/network byte counters of all running domains, in one libvirt call.
/// The `virt` crate wraps virConnectGetAllDomainStats but never frees the records,
/// which would leak on every 2 s poll, hence the direct FFI.
fn io_totals(c: &Connect) -> HashMap<String, [u64; 4]> {
    let mut out = HashMap::new();
    unsafe {
        let mut recs: *mut sys::virDomainStatsRecordPtr = std::ptr::null_mut();
        let n = sys::virConnectGetAllDomainStats(
            c.as_ptr(),
            sys::VIR_DOMAIN_STATS_BLOCK | sys::VIR_DOMAIN_STATS_INTERFACE,
            &mut recs,
            sys::VIR_CONNECT_GET_ALL_DOMAINS_STATS_ACTIVE,
        );
        if n < 0 || recs.is_null() {
            return out;
        }
        for i in 0..n as usize {
            let r = *recs.add(i);
            let mut buf = [0 as std::os::raw::c_char; 37];
            if sys::virDomainGetUUIDString((*r).dom, buf.as_mut_ptr()) < 0 {
                continue;
            }
            let uuid = std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned();
            let mut t = [0u64; 4];
            for p in c_slice((*r).params, (*r).nparams) {
                let key = std::ffi::CStr::from_ptr(p.field.as_ptr()).to_string_lossy();
                let slot = if key.ends_with(".rd.bytes") && key.starts_with("block.") { 0 }
                    else if key.ends_with(".wr.bytes") && key.starts_with("block.") { 1 }
                    else if key.ends_with(".rx.bytes") && key.starts_with("net.") { 2 }
                    else if key.ends_with(".tx.bytes") && key.starts_with("net.") { 3 }
                    else { continue };
                t[slot] += p.value.ul;
            }
            out.insert(uuid, t);
        }
        sys::virDomainStatsRecordListFree(recs);
    }
    out
}

/// Press a key combination in the guest (Linux evdev keycodes, pressed together),
/// for combos the host keyboard would swallow (Ctrl+Alt+F1, SysRq...). Works the same
/// for VNC and SPICE because it goes through libvirt, not the display protocol.
#[tauri::command]
pub async fn send_keys(state: State<'_, AppState>, conn_id: String, uuid: String, keys: Vec<u32>) -> CmdResult<()> {
    if keys.is_empty() || keys.len() > 16 || keys.iter().any(|k| *k == 0 || *k > 767) {
        return Err("invalid key combination".into());
    }
    let c = state.conn(&conn_id)?;
    let mut keys = keys;
    lookup(&c, &uuid)?
        .send_key(sys::VIR_KEYCODE_SET_LINUX, 0, keys.as_mut_ptr(), keys.len() as i32, 0)
        .map_err(e)
}

/// Save a screenshot of the VM's display to a local file (the user picked the path).
/// libvirt 10 + QEMU 8 deliver PNG; returns the MIME type it reported.
// shortcut: older QEMU sends PPM, written as-is under the chosen name; convert if that matters
#[tauri::command]
pub async fn screenshot_vm(state: State<'_, AppState>, conn_id: String, uuid: String, path: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let d = lookup(&c, &uuid)?;
        let st = virt::stream::Stream::new(&c, 0).map_err(e)?;
        let mime = d.screenshot(&st, 0, 0).map_err(e)?;
        let mut data = Vec::new();
        let mut buf = vec![0u8; 256 << 10];
        loop {
            let n = st.recv(&mut buf).map_err(e)?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
        }
        st.finish().map_err(e)?;
        std::fs::write(&path, &data).map_err(|x| format!("{path}: {x}"))?;
        Ok(mime)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Rename a shut-off VM (libvirt refuses it while running).
#[tauri::command]
pub async fn rename_vm(state: State<'_, AppState>, conn_id: String, uuid: String, name: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let name = name.trim().to_string();
        if !crate::create::valid_name(&name) {
            return Err("invalid name: use letters, digits, '.', '_' or '-'".into());
        }
        lookup(&c, &uuid)?.rename(&name, 0).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// The VM's free-text notes (libvirt's <description>); empty when none.
#[tauri::command]
pub async fn get_description(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let d = lookup(&c, &uuid)?;
        let flag = if d.is_active().unwrap_or(false) && !d.is_persistent().unwrap_or(true) { sys::VIR_DOMAIN_AFFECT_LIVE } else { sys::VIR_DOMAIN_AFFECT_CONFIG };
        // libvirt reports "no description" as an error
        Ok(d.get_metadata(sys::VIR_DOMAIN_METADATA_DESCRIPTION as i32, None, flag).unwrap_or_default())
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Save the VM's notes; an empty text removes the <description>.
#[tauri::command]
pub async fn set_description(state: State<'_, AppState>, conn_id: String, uuid: String, text: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        let flag = if d.is_persistent().unwrap_or(true) { sys::VIR_DOMAIN_AFFECT_CONFIG } else { sys::VIR_DOMAIN_AFFECT_LIVE };
        let text = text.trim();
        let meta = if text.is_empty() { None } else { Some(text) };
        d.set_metadata(sys::VIR_DOMAIN_METADATA_DESCRIPTION as i32, meta, None, None, flag).map(|_| ()).map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Remove a VM definition (with NVRAM, TPM state and snapshot metadata) and, if asked,
/// its writable disk files. A disk is only deleted when it lives in a storage pool and no
/// other VM uses it; everything kept is returned so the UI can say so.
// shortcut: deletes only the current disk files, not backing files of external snapshots; walk backingStore if that matters
#[tauri::command]
pub async fn delete_vm(state: State<'_, AppState>, conn_id: String, uuid: String, delete_disks: bool) -> CmdResult<Vec<String>> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<String>> {
        let d = lookup(&c, &uuid)?;
        if d.is_active().unwrap_or(false) {
            return Err("shut the VM down first".into());
        }
        let name = d.get_name().map_err(e)?;
        let xml = d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?;
        let doc = roxmltree::Document::parse(&xml).map_err(|x| x.to_string())?;
        let disks: Vec<String> = doc
            .descendants()
            .filter(|n| n.has_tag_name("disk") && n.attribute("device") == Some("disk"))
            .filter(|n| !n.children().any(|c| c.has_tag_name("readonly") || c.has_tag_name("shareable")))
            .filter_map(|n| n.children().find(|c| c.has_tag_name("source")).and_then(|s| s.attribute("file").or(s.attribute("dev"))).map(String::from))
            .collect();
        d.undefine_flags(
            sys::VIR_DOMAIN_UNDEFINE_NVRAM
                | sys::VIR_DOMAIN_UNDEFINE_TPM
                | sys::VIR_DOMAIN_UNDEFINE_SNAPSHOTS_METADATA
                | sys::VIR_DOMAIN_UNDEFINE_CHECKPOINTS_METADATA,
        )
        .map_err(e)?;
        let mut kept = Vec::new();
        if !delete_disks {
            return Ok(kept);
        }
        let users = crate::storage::disk_users(&c);
        for path in disks {
            if users.iter().any(|(f, vm)| *f == path && *vm != name) {
                kept.push(format!("{path} (used by another VM)"));
                continue;
            }
            match virt::storage_vol::StorageVol::lookup_by_path(&c, &path) {
                Ok(v) => {
                    if let Err(err) = v.delete(0) {
                        kept.push(format!("{path} ({err})"));
                    }
                }
                Err(_) => kept.push(format!("{path} (not in a storage pool)")),
            }
        }
        Ok(kept)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn list_domains(state: State<'_, AppState>, conn_id: String) -> CmdResult<Vec<DomainInfo>> {
    let c = state.conn(&conn_id)?;
    let doms = c.list_all_domains(0).map_err(e)?;
    let now = Instant::now();
    let io = io_totals(&c);
    let mut samples = state.samples.lock().unwrap();
    let mut out = Vec::with_capacity(doms.len());
    for d in doms {
        let info = d.get_info().map_err(e)?;
        let uuid = d.get_uuid_string().map_err(e)?;
        let st = state_name(info.state);

        let mut cpu_pct = 0.0;
        let mut io_bps = [0.0; 4];
        if st == "running" {
            let cur_io = io.get(&uuid).copied().unwrap_or_default();
            if let Some((prev, prev_io, t)) = samples.get(&uuid) {
                let dt = now.duration_since(*t).as_nanos() as f64;
                if dt > 0.0 && info.cpu_time >= *prev {
                    let vcpus = info.nr_virt_cpu.max(1) as f64;
                    cpu_pct = ((info.cpu_time - prev) as f64 / (dt * vcpus) * 100.0).clamp(0.0, 100.0);
                }
                if dt > 0.0 {
                    for i in 0..4 {
                        io_bps[i] = cur_io[i].saturating_sub(prev_io[i]) as f64 / (dt / 1e9);
                    }
                }
            }
            samples.insert(uuid.clone(), (info.cpu_time, cur_io, now));
        } else {
            samples.remove(&uuid);
        }

        let used_mem_kib = if st == "running" {
            // balloon stats are only refreshed when a collection period is set
            let mut en = state.stats_enabled.lock().unwrap();
            if !en.contains(&uuid) {
                let _ = d.set_memory_stats_period(5, sys::VIR_DOMAIN_AFFECT_LIVE);
                en.insert(uuid.clone());
            }
            guest_used_mem(&d)
        } else {
            state.stats_enabled.lock().unwrap().remove(&uuid);
            None
        };

        out.push(DomainInfo {
            name: d.get_name().map_err(e)?,
            uuid,
            state: st,
            vcpus: info.nr_virt_cpu,
            max_mem_kib: info.max_mem,
            mem_kib: info.memory,
            used_mem_kib,
            cpu_pct,
            io_bps,
            autostart: d.get_autostart().unwrap_or(false),
            persistent: d.is_persistent().unwrap_or(true),
            saved: st == "shutoff" && d.has_managed_save(0).unwrap_or(false),
        });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

/// Host memory in use, excluding page cache/buffers (like `free`'s "used").
fn node_used_mem(c: &Connect) -> Option<u64> {
    unsafe {
        let mut n: std::os::raw::c_int = 0;
        let cell = sys::VIR_NODE_MEMORY_STATS_ALL_CELLS;
        if sys::virNodeGetMemoryStats(c.as_ptr(), cell, std::ptr::null_mut(), &mut n, 0) < 0 || n <= 0 {
            return None;
        }
        let mut params: Vec<sys::virNodeMemoryStats> = vec![std::mem::zeroed(); n as usize];
        if sys::virNodeGetMemoryStats(c.as_ptr(), cell, params.as_mut_ptr(), &mut n, 0) < 0 {
            return None;
        }
        let get = |name: &str| {
            params[..n as usize].iter().find_map(|p| {
                let f = std::ffi::CStr::from_ptr(p.field.as_ptr()).to_str().ok()?;
                (f == name).then_some(p.value)
            })
        };
        let total = get("total")?;
        let unused = get("free")? + get("buffers").unwrap_or(0) + get("cached").unwrap_or(0);
        Some(total.saturating_sub(unused))
    }
}

fn guest_used_mem(d: &Domain) -> Option<u64> {
    let stats = d.memory_stats(0).ok()?;
    let get = |tag: u32| stats.iter().find(|s| s.tag == tag).map(|s| s.val);
    let avail = get(sys::VIR_DOMAIN_MEMORY_STAT_AVAILABLE)?;
    // "usable" ≈ guest MemAvailable (excludes reclaimable cache); older agents lack it
    let free = get(sys::VIR_DOMAIN_MEMORY_STAT_USABLE).or(get(sys::VIR_DOMAIN_MEMORY_STAT_UNUSED))?;
    Some(avail.saturating_sub(free))
}

pub fn lookup(c: &Connect, uuid: &str) -> CmdResult<Domain> {
    Domain::lookup_by_uuid_string(c, uuid).map_err(e)
}

#[tauri::command]
pub async fn domain_action(
    state: State<'_, AppState>,
    conn_id: String,
    uuid: String,
    action: String,
) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        match action.as_str() {
            "start" => d.create().map(|_| ()),
            "shutdown" => d.shutdown().map(|_| ()),
            "reboot" => d.reboot(0).map(|_| ()),
            "force-off" => d.destroy().map(|_| ()),
            "reset" => d.reset().map(|_| ()),
            "pause" => d.suspend().map(|_| ()),
            "save" => d.managed_save(0).map(|_| ()),
            "discard-saved" => d.managed_save_remove(0).map(|_| ()),
            "resume" => d.resume().map(|_| ()),
            "autostart-on" => d.set_autostart(true).map(|_| ()),
            "autostart-off" => d.set_autostart(false).map(|_| ()),
            "undefine" => d.undefine_flags(sys::VIR_DOMAIN_UNDEFINE_NVRAM).map(|_| ()),
            other => return Err(format!("unknown action: {other}")),
        }
        .map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[tauri::command]
pub async fn get_xml(state: State<'_, AppState>, conn_id: String, uuid: String, inactive: bool) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    let flags = if inactive { sys::VIR_DOMAIN_XML_INACTIVE } else { 0 };
    lookup(&c, &uuid)?.get_xml_desc(flags).map_err(e)
}

#[tauri::command]
pub async fn define_xml(state: State<'_, AppState>, conn_id: String, xml: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    let d = Domain::define_xml(&c, &xml).map_err(e)?;
    d.get_uuid_string().map_err(e)
}

#[cfg(test)]
mod tests {
    #[test]
    fn empty_c_array() {
        unsafe {
            assert!(super::c_slice::<u64>(std::ptr::null(), 0).is_empty());
            assert_eq!(super::c_slice([7u8, 8].as_ptr(), 2), [7, 8]);
        }
    }

    #[test]
    fn libssh_rewrite() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(super::libssh_uri("qemu+ssh://u@h/system"), format!("qemu+libssh://u@h/system?known_hosts={home}/.ssh/known_hosts"));
        assert_eq!(super::libssh_uri("qemu+ssh://u@h/system?keyfile=/k"), format!("qemu+libssh://u@h/system?keyfile=/k&known_hosts={home}/.ssh/known_hosts"));
        assert_eq!(super::libssh_uri("qemu+libssh://u@h/system?known_hosts=/kh"), "qemu+libssh://u@h/system?known_hosts=/kh");
    }

    /// Needs an sshd that accepts a passphrase-protected key, e.g.
    /// APUAMA_SSH_URI='qemu+libssh://me@127.0.0.1:2222/system?keyfile=/k&known_hosts=/kh&sshauth=privkey' APUAMA_SSH_SECRET=...
    #[test]
    #[ignore]
    fn real_secret_connect() {
        let uri = std::env::var("APUAMA_SSH_URI").unwrap();
        assert!(virt::connect::Connect::open(Some(&uri)).is_err(), "should need the secret");
        let c = super::open_with_secret(&uri, &std::env::var("APUAMA_SSH_SECRET").unwrap()).unwrap();
        assert!(c.num_of_domains().is_ok());
        assert!(super::open_with_secret(&uri, "wrong").is_err());
    }
}
