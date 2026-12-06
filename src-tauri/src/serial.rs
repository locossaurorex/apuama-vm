//! Text console: the VM's serial port (virDomainOpenConsole) bridged to a one-shot
//! local WebSocket for xterm.js. The data travels inside the libvirt connection, so it
//! also works for remote hosts without any extra SSH tunnel.

use std::sync::mpsc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tauri::State;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use virt::stream::Stream;
use virt::sys;

use crate::libvirt::{e, lookup, AppState, CmdResult};

fn has_console(xml: &str) -> bool {
    roxmltree::Document::parse(xml)
        .map(|d| d.descendants().any(|n| n.has_tag_name("console") || n.has_tag_name("serial")))
        .unwrap_or(false)
}

/// Returns the ws:// URL to connect to (valid for one connection, 30 s).
#[tauri::command]
pub async fn open_serial(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<String> {
    let c = state.conn(&conn_id)?;
    let d = lookup(&c, &uuid)?;
    if !d.is_active().unwrap_or(false) {
        return Err("the VM is not running".into());
    }
    if !has_console(&d.get_xml_desc(0).map_err(e)?) {
        return Err("this VM has no serial port".into());
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|x| x.to_string())?;
    let port = listener.local_addr().map_err(|x| x.to_string())?.port();
    let token = crate::console::random_token();
    let url = format!("ws://127.0.0.1:{port}/{token}");

    tokio::spawn(async move {
        let Ok(Ok((sock, _))) = tokio::time::timeout(Duration::from_secs(30), listener.accept()).await else { return };
        drop(listener);
        let ws = tokio_tungstenite::accept_hdr_async(sock, |req: &Request, resp: Response| {
            if req.uri().path().trim_start_matches('/') != token {
                let mut r = ErrorResponse::new(None);
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(resp)
        })
        .await;
        let Ok(ws) = ws else { return };
        let (mut ws_tx, mut ws_rx) = ws.split();
        let (to_vm, from_ws) = mpsc::channel::<Vec<u8>>();
        let (to_ws, mut from_vm) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();

        // libvirt streams are blocking C calls: pump them on a plain thread, non-blocking mode
        let pump = tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
            let d = lookup(&c, &uuid)?;
            let st = Stream::new(&c, sys::VIR_STREAM_NONBLOCK).map_err(e)?;
            // FORCE: take the console over from another client (e.g. `virsh console`)
            d.open_console(None, &st, sys::VIR_DOMAIN_CONSOLE_FORCE).map_err(e)?;
            let mut buf = [0u8; 16 << 10];
            loop {
                // the crate's recv() turns "no data yet" (-2) into an error, so call it directly
                let n = unsafe { sys::virStreamRecv(st.as_ptr(), buf.as_mut_ptr() as *mut _, buf.len()) };
                match n {
                    0 => break,  // console closed (VM shut down)
                    -1 => break, // stream error
                    -2 => {}     // nothing to read right now
                    n => {
                        if to_ws.send(buf[..n as usize].to_vec()).is_err() {
                            break;
                        }
                    }
                }
                loop {
                    match from_ws.try_recv() {
                        Ok(data) => {
                            let mut off = 0;
                            while off < data.len() {
                                let r = unsafe { sys::virStreamSend(st.as_ptr(), data[off..].as_ptr() as *const _, data.len() - off) };
                                match r {
                                    -2 => std::thread::sleep(Duration::from_millis(5)),
                                    r if r < 0 => return Ok(()),
                                    r => off += r as usize,
                                }
                            }
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            let _ = st.abort();
                            return Ok(());
                        }
                    }
                }
                if n == -2 {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            let _ = st.finish();
            Ok(())
        });

        let up = async {
            while let Some(data) = from_vm.recv().await {
                if ws_tx.send(Message::Binary(data)).await.is_err() {
                    break;
                }
            }
            let _ = ws_tx.send(Message::Close(None)).await;
        };
        let down = async {
            while let Some(Ok(m)) = ws_rx.next().await {
                let data = match m {
                    Message::Binary(b) => b,
                    Message::Text(t) => t.into_bytes(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                if to_vm.send(data).is_err() {
                    break;
                }
            }
            drop(to_vm);
        };
        tokio::select! { _ = up => {}, _ = down => {} }
        let _ = pump.await;
    });

    Ok(url)
}

/// Add a serial port + console to a VM that has none (takes effect on next boot).
#[tauri::command]
pub async fn add_serial(state: State<'_, AppState>, conn_id: String, uuid: String) -> CmdResult<()> {
    let c = state.conn(&conn_id)?;
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let d = lookup(&c, &uuid)?;
        if has_console(&d.get_xml_desc(sys::VIR_DOMAIN_XML_INACTIVE).map_err(e)?) {
            return Ok(());
        }
        d.attach_device_flags("<serial type='pty'><target port='0'/></serial>", sys::VIR_DOMAIN_AFFECT_CONFIG)
            .map(|_| ())
            .map_err(e)
    })
    .await
    .map_err(|x| x.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn detects_console() {
        assert!(super::has_console("<domain><devices><serial type='pty'/></devices></domain>"));
        assert!(!super::has_console("<domain><devices><video/></devices></domain>"));
    }
}
