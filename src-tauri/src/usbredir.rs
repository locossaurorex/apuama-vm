//! USB redirection over SPICE: a USB device plugged into the machine running Apuama
//! is forwarded into a VM through the display's usbredir channel (type 9).
//!
//! libusb and libusbredirhost are loaded at runtime, so Apuama still starts (without
//! this feature) where they are missing. One thread per redirected device runs the
//! libusb event loop and libusbredirhost; an async task frames its bytes as SPICEVMC
//! messages on a SPICE channel linked to the console's existing session.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex};

use libloading::Library;
use serde::Serialize;
use tauri::State;

use virt::sys;

use crate::libvirt::{e, lookup, AppState, CmdResult};
use crate::spice;

#[repr(C)]
#[derive(Default)]
struct DevDesc {
    b_length: u8,
    b_descriptor_type: u8,
    bcd_usb: u16,
    b_device_class: u8,
    b_device_sub_class: u8,
    b_device_protocol: u8,
    b_max_packet_size0: u8,
    id_vendor: u16,
    id_product: u16,
    bcd_device: u16,
    i_manufacturer: u8,
    i_product: u8,
    i_serial_number: u8,
    b_num_configurations: u8,
}

type LogFn = unsafe extern "C" fn(*mut c_void, c_int, *const c_char);
type IoFn = unsafe extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int;

struct Libs {
    _usb: Library,
    _redir: Library,
    init: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
    exit: unsafe extern "C" fn(*mut c_void),
    get_device_list: unsafe extern "C" fn(*mut c_void, *mut *mut *mut c_void) -> isize,
    free_device_list: unsafe extern "C" fn(*mut *mut c_void, c_int),
    get_bus_number: unsafe extern "C" fn(*mut c_void) -> u8,
    get_device_address: unsafe extern "C" fn(*mut c_void) -> u8,
    get_device_descriptor: unsafe extern "C" fn(*mut c_void, *mut DevDesc) -> c_int,
    open: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int,
    handle_events_timeout: unsafe extern "C" fn(*mut c_void, *mut libc::timeval) -> c_int,
    rh_open: unsafe extern "C" fn(*mut c_void, *mut c_void, LogFn, IoFn, IoFn, *mut c_void, *const c_char, c_int, c_int) -> *mut c_void,
    rh_close: unsafe extern "C" fn(*mut c_void),
    rh_read: unsafe extern "C" fn(*mut c_void) -> c_int,
    rh_has_data: unsafe extern "C" fn(*mut c_void) -> c_int,
    rh_write: unsafe extern "C" fn(*mut c_void) -> c_int,
}

#[cfg(target_os = "macos")]
const LIB_NAMES: (&str, &str) = ("libusb-1.0.0.dylib", "libusbredirhost.1.dylib");
#[cfg(not(target_os = "macos"))]
const LIB_NAMES: (&str, &str) = ("libusb-1.0.so.0", "libusbredirhost.so.1");

fn load() -> Result<Libs, String> {
    unsafe {
        let usb = Library::new(LIB_NAMES.0).map_err(|x| format!("libusb not found: {x}"))?;
        let redir = Library::new(LIB_NAMES.1).map_err(|x| format!("libusbredirhost not found (install usbredir): {x}"))?;
        macro_rules! sym {
            ($lib:expr, $name:literal) => {
                *$lib.get(concat!($name, "\0").as_bytes()).map_err(|x| format!("{}: {x}", $name))?
            };
        }
        Ok(Libs {
            init: sym!(usb, "libusb_init"),
            exit: sym!(usb, "libusb_exit"),
            get_device_list: sym!(usb, "libusb_get_device_list"),
            free_device_list: sym!(usb, "libusb_free_device_list"),
            get_bus_number: sym!(usb, "libusb_get_bus_number"),
            get_device_address: sym!(usb, "libusb_get_device_address"),
            get_device_descriptor: sym!(usb, "libusb_get_device_descriptor"),
            open: sym!(usb, "libusb_open"),
            handle_events_timeout: sym!(usb, "libusb_handle_events_timeout"),
            rh_open: sym!(redir, "usbredirhost_open"),
            rh_close: sym!(redir, "usbredirhost_close"),
            rh_read: sym!(redir, "usbredirhost_read_guest_data"),
            rh_has_data: sym!(redir, "usbredirhost_has_data_to_write"),
            rh_write: sym!(redir, "usbredirhost_write_guest_data"),
            _usb: usb,
            _redir: redir,
        })
    }
}

static LIBS: LazyLock<Result<Libs, String>> = LazyLock::new(load);

fn libs() -> CmdResult<&'static Libs> {
    LIBS.as_ref().map_err(|x| x.clone())
}

#[derive(Serialize, Clone)]
pub struct UsbDev {
    bus: u8,
    addr: u8,
    vid: String,
    pid: String,
    name: String,
}

/// Product/manufacturer strings from sysfs (Linux); elsewhere vendor:product only.
fn sysfs_name(bus: u8, addr: u8) -> Option<String> {
    for entry in std::fs::read_dir("/sys/bus/usb/devices").ok()?.flatten() {
        let p = entry.path();
        let num = |f: &str| std::fs::read_to_string(p.join(f)).ok().and_then(|s| s.trim().parse::<u8>().ok());
        if num("busnum") == Some(bus) && num("devnum") == Some(addr) {
            let s = |f: &str| std::fs::read_to_string(p.join(f)).ok().map(|s| s.trim().to_string());
            return match (s("manufacturer"), s("product")) {
                (Some(m), Some(pr)) => Some(format!("{m} {pr}")),
                (None, Some(pr)) => Some(pr),
                (Some(m), None) => Some(m),
                _ => None,
            };
        }
    }
    None
}

/// Calls `f` for every device on a fresh libusb context.
unsafe fn each_device(l: &Libs, ctx: *mut c_void, mut f: impl FnMut(*mut c_void, &DevDesc) -> bool) {
    let mut list: *mut *mut c_void = std::ptr::null_mut();
    let n = (l.get_device_list)(ctx, &mut list);
    for i in 0..n.max(0) as usize {
        let dev = *list.add(i);
        let mut d = DevDesc::default();
        if (l.get_device_descriptor)(dev, &mut d) == 0 && !f(dev, &d) {
            break;
        }
    }
    if !list.is_null() {
        (l.free_device_list)(list, 1);
    }
}

/// USB devices of the machine running Apuama (hubs left out).
#[tauri::command]
pub fn usb_list_local() -> CmdResult<Vec<UsbDev>> {
    let l = libs()?;
    let mut out = Vec::new();
    unsafe {
        let mut ctx = std::ptr::null_mut();
        if (l.init)(&mut ctx) != 0 {
            return Err("libusb_init failed".into());
        }
        each_device(l, ctx, |dev, d| {
            if d.b_device_class != 9 {
                let (bus, addr) = ((l.get_bus_number)(dev), (l.get_device_address)(dev));
                out.push(UsbDev {
                    bus,
                    addr,
                    vid: format!("{:04x}", d.id_vendor),
                    pid: format!("{:04x}", d.id_product),
                    name: sysfs_name(bus, addr).unwrap_or_default(),
                });
            }
            true
        });
        (l.exit)(ctx);
    }
    Ok(out)
}

#[derive(Serialize, Clone)]
pub struct Redirection {
    id: String,
    uuid: String,
    bus: u8,
    addr: u8,
    channel: u8,
}

struct Active {
    info: Redirection,
    stop: Arc<AtomicBool>,
}

static ACTIVE: LazyLock<Mutex<HashMap<String, Active>>> = LazyLock::new(Default::default);

struct Bridge {
    rx: mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
    off: usize,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
}

unsafe extern "C" fn read_cb(p: *mut c_void, data: *mut u8, count: c_int) -> c_int {
    let b = &mut *(p as *mut Bridge);
    if b.off >= b.pending.len() {
        match b.rx.try_recv() {
            Ok(v) => {
                b.pending = v;
                b.off = 0;
            }
            Err(mpsc::TryRecvError::Empty) => return 0,
            Err(mpsc::TryRecvError::Disconnected) => return -1, // SPICE side gone
        }
    }
    let n = (b.pending.len() - b.off).min(count.max(0) as usize);
    std::ptr::copy_nonoverlapping(b.pending.as_ptr().add(b.off), data, n);
    b.off += n;
    n as c_int
}

unsafe extern "C" fn write_cb(p: *mut c_void, data: *mut u8, count: c_int) -> c_int {
    let b = &mut *(p as *mut Bridge);
    let buf = std::slice::from_raw_parts(data, count.max(0) as usize).to_vec();
    if b.tx.send(buf).is_err() {
        return -1;
    }
    count
}

unsafe extern "C" fn log_cb(_p: *mut c_void, level: c_int, msg: *const c_char) {
    // usbredirparser levels: 1 error, 2 warning, 3 info, 4 debug
    if level <= 2 && !msg.is_null() {
        eprintln!("usbredir: {}", CStr::from_ptr(msg).to_string_lossy());
    }
}

/// Runs libusb + libusbredirhost for one device until `stop` is set or either side closes.
fn host_loop(bus: u8, addr: u8, mut bridge: Box<Bridge>, stop: Arc<AtomicBool>) -> CmdResult<()> {
    let l = libs()?;
    unsafe {
        let mut ctx = std::ptr::null_mut();
        if (l.init)(&mut ctx) != 0 {
            return Err("libusb_init failed".into());
        }
        let mut handle: *mut c_void = std::ptr::null_mut();
        let mut open_err = 0;
        each_device(l, ctx, |dev, _| {
            if (l.get_bus_number)(dev) == bus && (l.get_device_address)(dev) == addr {
                open_err = (l.open)(dev, &mut handle);
                return false;
            }
            true
        });
        if handle.is_null() {
            (l.exit)(ctx);
            return Err(if open_err == -3 {
                "no permission to open this USB device (add your user to the plugdev group or a udev rule)".into()
            } else {
                format!("could not open the USB device (libusb error {open_err})")
            });
        }
        let host = (l.rh_open)(
            ctx,
            handle,
            log_cb,
            read_cb,
            write_cb,
            &mut *bridge as *mut Bridge as *mut c_void,
            c"apuama".as_ptr(),
            2,
            0,
        );
        if host.is_null() {
            (l.exit)(ctx);
            return Err("usbredirhost_open failed".into());
        }
        while !stop.load(Ordering::Relaxed) {
            let mut tv = libc::timeval { tv_sec: 0, tv_usec: 10_000 };
            (l.handle_events_timeout)(ctx, &mut tv);
            if (l.rh_read)(host) < 0 {
                break; // SPICE side closed, or the device was lost/rejected
            }
            if (l.rh_has_data)(host) != 0 && (l.rh_write)(host) < 0 {
                break;
            }
        }
        // closing hands the device back to its host kernel driver
        (l.rh_close)(host);
        (l.exit)(ctx);
    }
    Ok(())
}

/// Forward a local USB device into the VM through the SPICE session `session`
/// (the console's connection_id).
#[tauri::command]
pub async fn usb_redirect(state: State<'_, AppState>, conn_id: String, uuid: String, session: u32, bus: u8, addr: u8) -> CmdResult<Redirection> {
    libs()?;
    if ACTIVE.lock().unwrap().values().any(|a| a.info.bus == bus && a.info.addr == addr) {
        return Err("this USB device is already redirected".into());
    }
    let c = state.conn(&conn_id)?;
    let used: Vec<u8> = ACTIVE.lock().unwrap().values().filter(|a| a.info.uuid == uuid).map(|a| a.info.channel).collect();
    // libvirt numbers the redirdev channels 0, 1, ...; take the first free one that links
    let mut linked = None;
    let mut last_err = String::from("this VM has no USB redirection channel (<redirdev type='spicevmc'>)");
    for chan in (0u8..4).filter(|c| !used.contains(c)) {
        let (mut r, mut w, pw) = crate::console::open_spice(c.clone(), &uuid).await?;
        match spice::link(&mut r, &mut w, session, spice::CHANNEL_USBREDIR, chan, &pw).await {
            Ok(()) => {
                linked = Some((r, w, chan));
                break;
            }
            Err(e) => last_err = e,
        }
    }
    let (mut r, w, chan) = linked.ok_or(last_err)?;

    let id = format!("{uuid}:{bus}:{addr}");
    let stop = Arc::new(AtomicBool::new(false));
    let info = Redirection { id: id.clone(), uuid, bus, addr, channel: chan };
    ACTIVE.lock().unwrap().insert(id.clone(), Active { info: info.clone(), stop: stop.clone() });

    let (to_host, from_spice) = mpsc::channel::<Vec<u8>>();
    let (to_spice, mut from_host) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let bridge = Box::new(Bridge { rx: from_spice, pending: Vec::new(), off: 0, tx: to_spice });

    let (err_tx, err_rx) = tokio::sync::oneshot::channel::<CmdResult<()>>();
    let thread_stop = stop.clone();
    let thread_id = id.clone();
    std::thread::spawn(move || {
        let res = host_loop(bus, addr, bridge, thread_stop.clone());
        thread_stop.store(true, Ordering::Relaxed);
        ACTIVE.lock().unwrap().remove(&thread_id);
        let _ = err_tx.send(res);
    });

    // SPICE side: a reader task feeds parsed messages; the loop below writes
    let (msg_tx, mut msg_rx) = tokio::sync::mpsc::unbounded_channel::<(u16, Vec<u8>)>();
    tokio::spawn(async move {
        loop {
            match spice::read_msg(&mut r).await {
                Ok(m) => { if msg_tx.send(m).is_err() { break; } }
                Err(_) => break,
            }
        }
    });
    let loop_stop = stop.clone();
    tokio::spawn(async move {
        let mut wr = spice::Writer::new(w);
        let mut acks = (0u32, 0u32);
        loop {
            tokio::select! {
                m = msg_rx.recv() => match m {
                    Some((kind, body)) if kind == spice::MSG_SPICEVMC_DATA => {
                        let _ = spice::handle_common(&mut wr, kind, &body, &mut acks).await; // counts toward ACKs
                        if to_host.send(body).is_err() { break; }
                    }
                    Some((kind, body)) => { if spice::handle_common(&mut wr, kind, &body, &mut acks).await.is_err() { break; } }
                    None => break,
                },
                d = from_host.recv() => match d {
                    Some(data) => { if wr.send(spice::MSGC_SPICEVMC_DATA, &data).await.is_err() { break; } }
                    None => break,
                },
            }
        }
        loop_stop.store(true, Ordering::Relaxed);
    });

    // surface an immediate failure (e.g. permission denied opening the device)
    match tokio::time::timeout(std::time::Duration::from_millis(500), err_rx).await {
        Ok(Ok(Err(e))) => Err(e),
        _ => Ok(info),
    }
}

#[tauri::command]
pub fn usb_stop(id: String) {
    if let Some(a) = ACTIVE.lock().unwrap().get(&id) {
        a.stop.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn usb_redirections(uuid: String) -> Vec<Redirection> {
    ACTIVE.lock().unwrap().values().filter(|a| a.info.uuid == uuid).map(|a| a.info.clone()).collect()
}

const REDIRDEV: &str = "<redirdev bus='usb' type='spicevmc'/>";

fn count_channels(xml: &str) -> usize {
    roxmltree::Document::parse(xml)
        .map(|d| {
            d.descendants()
                .filter(|n| n.has_tag_name("redirdev") && n.attribute("type") == Some("spicevmc"))
                .count()
        })
        .unwrap_or(0)
}

/// How many USB redirection channels (spicevmc redirdev) the VM defines.
#[tauri::command]
pub async fn usb_channels(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<usize> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<usize> {
        let d = lookup(&c, &uuid)?;
        Ok(count_channels(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?))
    })
    .await
    .map_err(|x| x.to_string())?
}

/// Give a VM created elsewhere (or by an older Apuama) its two USB redirection channels.
/// A running VM gets them live when libvirt allows it; otherwise at the next boot.
/// Returns true when they are already usable.
#[tauri::command]
pub async fn usb_add_channels(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<bool> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<bool> {
        let d = lookup(&c, &uuid)?;
        let missing = 2usize.saturating_sub(count_channels(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?));
        let running = d.is_active().map_err(e)?;
        let mut live = running;
        for _ in 0..missing {
            let both = sys::VIR_DOMAIN_AFFECT_CONFIG | sys::VIR_DOMAIN_AFFECT_LIVE;
            if running && d.attach_device_flags(REDIRDEV, both).is_ok() {
                continue;
            }
            live = false;
            d.attach_device_flags(REDIRDEV, sys::VIR_DOMAIN_AFFECT_CONFIG).map_err(e)?;
        }
        Ok(live)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod channel_tests {
    #[test]
    fn counts_only_spicevmc() {
        let x = "<domain><devices><redirdev bus='usb' type='spicevmc'/><redirdev bus='usb' type='tcp'/><redirdev type='spicevmc'/></devices></domain>";
        assert_eq!(super::count_channels(x), 2);
        assert_eq!(super::count_channels("<domain/>"), 0);
    }
}
