//! VNC console: a one-shot local WebSocket <-> VNC bridge consumed by noVNC.
//! Local hypervisors are reached over TCP; qemu+ssh:// hosts through `ssh -W`.

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tauri::State;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use crate::libvirt::{lookup, AppState, CmdResult};

type Reader = Box<dyn AsyncRead + Unpin + Send>;
type Writer = Box<dyn AsyncWrite + Unpin + Send>;

#[derive(Serialize)]
pub struct ConsoleInfo {
    ws_url: String,
    kind: String,
    password: Option<String>,
}

struct Graphics {
    kind: String,
    host: String,
    port: u16,
    password: Option<String>,
}

fn parse_graphics(xml: &str) -> CmdResult<Graphics> {
    let doc = roxmltree::Document::parse(xml).map_err(|x| x.to_string())?;
    let g = doc
        .descendants()
        .find(|n| n.has_tag_name("graphics") && n.attribute("type") == Some("vnc"))
        .ok_or("esta VM não tem display VNC (SPICE ainda não é suportado no console embutido)")?;
    let port: i32 = g.attribute("port").and_then(|p| p.parse().ok()).unwrap_or(-1);
    if port <= 0 {
        return Err("display VNC sem porta TCP (a VM está ligada? listen type=socket não é suportado ainda)".into());
    }
    let listen = g.attribute("listen").unwrap_or("127.0.0.1");
    let host = match listen {
        "" | "0.0.0.0" | "::" => "127.0.0.1",
        h => h,
    };
    Ok(Graphics {
        kind: "vnc".into(),
        host: host.into(),
        port: port as u16,
        password: g.attribute("passwd").map(String::from),
    })
}

/// "qemu+ssh://user@host:22/system" -> Some(("user@host", Some("22")))
fn ssh_target(uri: &str) -> Option<(String, Option<String>)> {
    let rest = uri.split_once("+ssh://")?.1;
    let authority = rest.split(['/', '?']).next()?;
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => Some((h.into(), Some(p.into()))),
        _ => Some((authority.into(), None)),
    }
}

async fn open_backend(uri: &str, g: &Graphics) -> CmdResult<(Reader, Writer)> {
    if let Some((target, port)) = ssh_target(uri) {
        let mut cmd = Command::new("ssh");
        cmd.args(["-o", "BatchMode=yes", "-T"]);
        if let Some(p) = port {
            cmd.args(["-p", &p]);
        }
        cmd.arg("-W").arg(format!("{}:{}", g.host, g.port)).arg(target);
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|x| format!("ssh: {x}"))?;
        let r = child.stdout.take().unwrap();
        let w = child.stdin.take().unwrap();
        // keep the child alive as long as the reader lives
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        Ok((Box::new(r), Box::new(w)))
    } else {
        let s = TcpStream::connect((g.host.as_str(), g.port))
            .await
            .map_err(|x| format!("VNC {}:{}: {x}", g.host, g.port))?;
        let (r, w) = s.into_split();
        Ok((Box::new(r), Box::new(w)))
    }
}

#[tauri::command]
pub async fn open_console(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<ConsoleInfo> {
    let c = state.conn(&conn_id)?;
    let uri = c.get_uri().map_err(|x| x.to_string())?;
    let xml = lookup(&c, &uuid)?.get_xml_desc(0).map_err(|x| x.to_string())?;
    let g = parse_graphics(&xml)?;

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|x| x.to_string())?;
    let port = listener.local_addr().map_err(|x| x.to_string())?.port();
    let (kind, password) = (g.kind.clone(), g.password.clone());

    tokio::spawn(async move {
        let Ok((sock, _)) = listener.accept().await else { return };
        drop(listener);
        let ws = tokio_tungstenite::accept_hdr_async(sock, |req: &Request, mut resp: Response| {
            // echo the "binary" subprotocol noVNC asks for
            if let Some(p) = req.headers().get("Sec-WebSocket-Protocol") {
                if p.to_str().map(|s| s.contains("binary")).unwrap_or(false) {
                    resp.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_static("binary"));
                }
            }
            Ok(resp)
        })
        .await;
        let Ok(ws) = ws else { return };
        let Ok((mut r, mut w)) = open_backend(&uri, &g).await else { return };
        let (mut tx, mut rx) = ws.split();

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
    });

    Ok(ConsoleInfo { ws_url: format!("ws://127.0.0.1:{port}"), kind, password })
}
