//! Embedded console (VNC via noVNC, SPICE via spice-html5).
//!
//! Each console session gets a local WebSocket listener on 127.0.0.1 guarded by a
//! random path token. Every WebSocket connection opens a fresh backend stream —
//! SPICE uses one connection per channel (main, display, inputs, cursor…).
//!
//! Backends, in order of preference:
//!  * local hypervisor: `virDomainOpenGraphicsFD` (works even with listen type='none')
//!  * TCP port on a local hypervisor
//!  * qemu+ssh:// hosts: `ssh -W host:port`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tauri::State;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tokio_tungstenite::tungstenite::Message;
use virt::connect::Connect;
use virt::sys;

use crate::libvirt::{lookup, AppState, CmdResult};

pub(crate) type Reader = Box<dyn AsyncRead + Unpin + Send>;
pub(crate) type Writer = Box<dyn AsyncWrite + Unpin + Send>;

/// Listener shuts down after this long with no open WebSocket.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize)]
pub struct ConsoleInfo {
    ws_url: String,
    kind: String,
    password: Option<String>,
}

#[derive(Clone)]
struct Graphics {
    kind: String,
    /// index among the domain's <graphics> elements (for OpenGraphicsFD)
    idx: u32,
    host: String,
    port: Option<u16>,
    password: Option<String>,
}

fn parse_graphics(xml: &str) -> CmdResult<Graphics> {
    // prefer VNC (better client), then SPICE
    parse_graphics_of(xml, &["vnc", "spice"])
}

fn parse_graphics_of(xml: &str, kinds: &[&str]) -> CmdResult<Graphics> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let all: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("graphics")).collect();
    let (idx, g) = kinds
        .iter()
        .find_map(|t| all.iter().enumerate().find(|(_, n)| n.attribute("type") == Some(*t)))
        .ok_or("this VM has no VNC or SPICE display")?;
    let port = g.attribute("port").and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 0).map(|p| p as u16);
    let host = match g.attribute("listen").unwrap_or("127.0.0.1") {
        "" | "0.0.0.0" | "::" => "127.0.0.1",
        h => h,
    };
    Ok(Graphics {
        kind: g.attribute("type").unwrap().into(),
        idx: idx as u32,
        host: host.into(),
        port,
        password: g.attribute("passwd").map(String::from),
    })
}

/// "qemu+ssh://user@host:22/system" -> Some(("user@host", Some("22"))); also +libssh/+libssh2
fn ssh_target(uri: &str) -> Option<(String, Option<String>)> {
    let (scheme, rest) = uri.split_once("://")?;
    if !(scheme.ends_with("+ssh") || scheme.ends_with("+libssh") || scheme.ends_with("+libssh2")) {
        return None;
    }
    let authority = rest.split(['/', '?']).next()?;
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => Some((h.into(), Some(p.into()))),
        _ => Some((authority.into(), None)),
    }
}

/// "qemu+tcp://user@host:16509/system" or "qemu+tls://[::1]/system" -> Some("host") / Some("::1");
/// the machine whose VNC/SPICE port the console connects to directly.
fn tcp_host(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.split_once("://")?;
    if !(scheme.ends_with("+tcp") || scheme.ends_with("+tls")) {
        return None;
    }
    let authority = rest.split(['/', '?']).next()?.rsplit('@').next()?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_string())
}

/// Value of a libvirt URI query parameter (keyfile, known_hosts…).
// shortcut: no percent-decoding; paths with spaces or '&' need it
fn uri_param(uri: &str, key: &str) -> Option<String> {
    uri.split_once('?')?.1.split('&').find_map(|kv| kv.strip_prefix(key)?.strip_prefix('=').map(String::from))
}

/// True when the URI has no host part (qemu:///system, qemu+unix:///session…).
fn is_local(uri: &str) -> bool {
    uri.split_once("://").map(|(_, r)| r.starts_with('/')).unwrap_or(false)
}

pub(crate) fn random_token() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // extremely unlikely; still better than a fixed token
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        b.copy_from_slice(&t.to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(unix)]
async fn open_graphics_fd(conn: Arc<Connect>, uuid: String, idx: u32) -> CmdResult<(Reader, Writer)> {
    use std::os::fd::FromRawFd;
    let fd = tauri::async_runtime::spawn_blocking(move || {
        lookup(&conn, &uuid)?
            .open_graphics_fd(idx, sys::VIR_DOMAIN_OPEN_GRAPHICS_SKIPAUTH)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    // SAFETY: libvirt hands us a fresh, owned socket fd.
    let std_sock = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd as i32) };
    std_sock.set_nonblocking(true).map_err(|e| e.to_string())?;
    let s = tokio::net::UnixStream::from_std(std_sock).map_err(|e| e.to_string())?;
    let (r, w) = s.into_split();
    Ok((Box::new(r), Box::new(w)))
}

/// ssh with the connection's auth options (password via askpass, keyfile, known_hosts, port).
fn ssh_cmd(uri: &str, ssh_port: Option<&str>) -> CmdResult<Command> {
    let mut cmd = Command::new("ssh");
    cmd.arg("-T");
    match crate::libvirt::secret_for(uri) {
        // the password reaches ssh through this binary in askpass mode (see main.rs), only in the child's env
        Some(pw) => {
            let me = std::env::current_exe().map_err(|x| x.to_string())?;
            cmd.env("SSH_ASKPASS", me).env("SSH_ASKPASS_REQUIRE", "force").env("APUAMA_ASKPASS", pw);
            cmd.args(["-o", "NumberOfPasswordPrompts=1"]);
        }
        None => {
            cmd.args(["-o", "BatchMode=yes"]);
        }
    }
    if let Some(k) = uri_param(uri, "keyfile") {
        cmd.arg("-i").arg(k);
    }
    if let Some(k) = uri_param(uri, "known_hosts") {
        cmd.arg("-o").arg(format!("UserKnownHostsFile={k}"));
    }
    if let Some(p) = ssh_port {
        cmd.args(["-p", p]);
    }
    Ok(cmd)
}

/// uri -> whether the server refuses `ssh -W` (AllowTcpForwarding no); probed once per connection.
static NO_FORWARDING: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

async fn forwarding_blocked(uri: &str, ssh_port: Option<&str>, target: &str, hp: &str) -> CmdResult<bool> {
    if let Some(b) = NO_FORWARDING.lock().unwrap().get(uri) {
        return Ok(*b);
    }
    // stdin closed: ssh -W opens the channel (or is refused) and exits right away
    let mut probe = ssh_cmd(uri, ssh_port)?;
    probe.arg("-W").arg(hp).arg(target).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    let out = tokio::time::timeout(Duration::from_secs(20), probe.output())
        .await
        .map_err(|_| "ssh: timed out")?
        .map_err(|x| format!("ssh: {x}"))?;
    let blocked = String::from_utf8_lossy(&out.stderr).contains("administratively prohibited");
    NO_FORWARDING.lock().unwrap().insert(uri.to_string(), blocked);
    Ok(blocked)
}

/// Remote command that relays stdin/stdout to host:port, like libvirt's own nc fallback.
fn remote_relay(host: &str, port: u16) -> CmdResult<String> {
    // host comes from the VM XML and goes into a remote shell line
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".:-".contains(c)) {
        return Err(format!("unexpected display address: {host}"));
    }
    Ok(format!(
        "sh -c 'command -v nc >/dev/null && exec nc {host} {port}; command -v socat >/dev/null && exec socat - TCP:{host}:{port}; \
echo \"this server blocks SSH forwarding and has neither nc nor socat\" >&2; exit 1'"
    ))
}

/// A fresh socket to the VM's SPICE display (for extra channels such as USB
/// redirection), plus the display password if it has one.
pub(crate) async fn open_spice(conn: Arc<Connect>, uuid: &str) -> CmdResult<(Reader, Writer, String)> {
    let uri = conn.get_uri().map_err(|x| x.to_string())?;
    let xml = lookup(&conn, uuid)?.get_xml_desc(sys::VIR_DOMAIN_XML_SECURE).map_err(|x| x.to_string())?;
    let g = parse_graphics_of(&xml, &["spice"]).map_err(|_| "this VM has no SPICE display".to_string())?;
    let pw = g.password.clone().unwrap_or_default();
    let (r, w) = open_backend(conn, &uri, uuid, &g).await?;
    Ok((r, w, pw))
}

async fn open_backend(conn: Arc<Connect>, uri: &str, uuid: &str, g: &Graphics) -> CmdResult<(Reader, Writer)> {
    if is_local(uri) {
        #[cfg(unix)]
        match open_graphics_fd(conn, uuid.to_string(), g.idx).await {
            Ok(rw) => return Ok(rw),
            Err(e) if g.port.is_none() => return Err(e),
            Err(_) => {} // fall back to TCP
        }
        let port = g.port.ok_or("display has no TCP port")?;
        let s = TcpStream::connect((g.host.as_str(), port))
            .await
            .map_err(|x| format!("{} {}:{port}: {x}", g.kind, g.host))?;
        let (r, w) = s.into_split();
        return Ok((Box::new(r), Box::new(w)));
    }

    if let Some(libvirt_host) = tcp_host(uri) {
        // no tunnel on tcp/tls connections: reach the display port on the host itself. A display that
        // listens on all addresses (parsed as 127.0.0.1) is reached through the libvirt host's address.
        let port = g.port.ok_or("this VM's display does not listen on a TCP port (listen type='none'), which is not supported on remote hosts yet")?;
        let host = if g.host == "127.0.0.1" { libvirt_host } else { g.host.clone() };
        let s = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| format!("{} {host}:{port}: timed out (is the display listening on the network?)", g.kind))?
            .map_err(|x| format!("{} {host}:{port}: {x}", g.kind))?;
        let (r, w) = s.into_split();
        return Ok((Box::new(r), Box::new(w)));
    }
    let (target, ssh_port) = ssh_target(uri).ok_or("remote consoles are only supported over SSH, TCP and TLS connections")?;
    let port = g.port.ok_or(
        "this VM's display does not listen on a TCP port (listen type='none'), which is not supported on remote hosts yet",
    )?;
    let hp = format!("{}:{port}", g.host);
    let mut cmd = ssh_cmd(uri, ssh_port.as_deref())?;
    if forwarding_blocked(uri, ssh_port.as_deref(), &target, &hp).await? {
        cmd.arg(&target).arg(remote_relay(&g.host, port)?);
    } else {
        cmd.arg("-W").arg(&hp).arg(&target);
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|x| format!("ssh: {x}"))?;
    let r = child.stdout.take().unwrap();
    let w = child.stdin.take().unwrap();
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok((Box::new(r), Box::new(w)))
}

async fn serve_one(sock: TcpStream, token: Arc<String>, conn: Arc<Connect>, uri: Arc<String>, uuid: Arc<String>, g: Graphics) {
    let ws = tokio_tungstenite::accept_hdr_async(sock, |req: &Request, mut resp: Response| {
        if req.uri().path().trim_start_matches('/') != token.as_str() {
            let mut r = ErrorResponse::new(None);
            *r.status_mut() = StatusCode::FORBIDDEN;
            return Err(r);
        }
        if let Some(p) = req.headers().get("Sec-WebSocket-Protocol") {
            if p.to_str().map(|s| s.contains("binary")).unwrap_or(false) {
                resp.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_static("binary"));
            }
        }
        Ok(resp)
    })
    .await;
    let Ok(ws) = ws else { return };
    let (mut tx, mut rx) = ws.split();
    let (mut r, mut w) = match open_backend(conn, &uri, &uuid, &g).await {
        Ok(rw) => rw,
        Err(e) => {
            eprintln!("console backend: {e}");
            let _ = tx.send(Message::Close(None)).await;
            return;
        }
    };

    let up = async {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(Message::Binary(buf[..n].to_vec())).await.is_err() {
                        break;
                    }
                }
            }
        }
    };
    let down = async {
        while let Some(Ok(m)) = rx.next().await {
            match m {
                Message::Binary(d) => {
                    if w.write_all(&d).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    };
    tokio::select! { _ = up => {}, _ = down => {} }
}

#[tauri::command]
pub async fn open_console(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<ConsoleInfo> {
    let conn = state.conn(&conn_id)?;
    let uri = conn.get_uri().map_err(|x| x.to_string())?;
    let xml = lookup(&conn, &uuid)?
        .get_xml_desc(sys::VIR_DOMAIN_XML_SECURE)
        .map_err(|x| x.to_string())?;
    let g = parse_graphics(&xml)?;

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|x| x.to_string())?;
    let port = listener.local_addr().map_err(|x| x.to_string())?.port();
    let token = Arc::new(random_token());
    // With OpenGraphicsFD auth is skipped, so the client needs no password.
    let password = if is_local(&uri) { None } else { g.password.clone() };
    let info = ConsoleInfo {
        ws_url: format!("ws://127.0.0.1:{port}/{token}"),
        kind: g.kind.clone(),
        password,
    };

    let (uri, uuid) = (Arc::new(uri), Arc::new(uuid));
    tokio::spawn(async move {
        let active = Arc::new(AtomicUsize::new(0));
        loop {
            let accepted = tokio::time::timeout(IDLE_TIMEOUT, listener.accept()).await;
            match accepted {
                Ok(Ok((sock, _))) => {
                    let active = active.clone();
                    active.fetch_add(1, Ordering::SeqCst);
                    let (t, c, u, d, g) = (token.clone(), conn.clone(), uri.clone(), uuid.clone(), g.clone());
                    tokio::spawn(async move {
                        serve_one(sock, t, c, u, d, g).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Ok(Err(_)) => break,
                Err(_) if active.load(Ordering::SeqCst) == 0 => break, // idle
                Err(_) => {}
            }
        }
    });

    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_uris() {
        assert_eq!(ssh_target("qemu+ssh://root@h:2222/system"), Some(("root@h".into(), Some("2222".into()))));
        assert_eq!(ssh_target("qemu+libssh://u@h/system?keyfile=/k"), Some(("u@h".into(), None)));
        assert_eq!(ssh_target("qemu+tls://h/system"), None);
        assert_eq!(tcp_host("qemu+tcp://h:16509/system").as_deref(), Some("h"));
        assert_eq!(tcp_host("qemu+tls://u@h.example/system?no_verify=1").as_deref(), Some("h.example"));
        assert_eq!(tcp_host("qemu+tcp://[fe80::1]:16509/system").as_deref(), Some("fe80::1"));
        assert_eq!(tcp_host("qemu+ssh://u@h/system"), None);
        assert_eq!(tcp_host("qemu:///system"), None);
        assert_eq!(ssh_target("qemu:///system"), None);
        let u = "qemu+libssh://u@h/system?keyfile=/k/id&known_hosts=/k/kh";
        assert_eq!(uri_param(u, "keyfile").as_deref(), Some("/k/id"));
        assert_eq!(uri_param(u, "known_hosts").as_deref(), Some("/k/kh"));
        assert_eq!(uri_param(u, "key"), None);
        assert!(remote_relay("127.0.0.1", 5900).unwrap().contains("exec nc 127.0.0.1 5900"));
        assert!(remote_relay("x;rm -rf /", 5900).is_err());
    }
}
