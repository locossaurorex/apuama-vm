//! Minimal SPICE client side of one channel: link handshake and framed messages.
//! Used to attach the USB-redirection channel (type 9) to the session that the
//! in-app spice-html5 console already opened. No capabilities are advertised, so
//! the server uses the full 18-byte data header.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[cfg(test)]
pub const CHANNEL_MAIN: u8 = 1;
pub const CHANNEL_USBREDIR: u8 = 9;

pub const MSG_SET_ACK: u16 = 3;
pub const MSG_PING: u16 = 4;
#[cfg(test)]
pub const MSG_MAIN_INIT: u16 = 103;
pub const MSG_SPICEVMC_DATA: u16 = 101;

pub const MSGC_ACK_SYNC: u16 = 1;
pub const MSGC_ACK: u16 = 2;
pub const MSGC_PONG: u16 = 3;
pub const MSGC_SPICEVMC_DATA: u16 = 101;

const MAGIC: &[u8; 4] = b"REDQ";
const PUBKEY_BYTES: usize = 162;
const TICKET_BYTES: usize = 128;

type Res<T> = Result<T, String>;

fn io(e: std::io::Error) -> String {
    format!("SPICE: {e}")
}

/// Link handshake for one channel. `session` is 0 for a new MAIN channel, or the
/// session id of an existing client for any other channel.
/// The ticket is the password (NUL-terminated) encrypted with the server's RSA key
/// (OAEP/SHA-1), even when the display has no password.
pub async fn link<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(r: &mut R, w: &mut W, session: u32, kind: u8, id: u8, password: &str) -> Res<()> {
    // SpiceLinkMess: connection_id u32, channel_type u8, channel_id u8, num_common_caps u32, num_channel_caps u32, caps_offset u32
    let mut mess = Vec::with_capacity(18);
    mess.extend_from_slice(&session.to_le_bytes());
    mess.push(kind);
    mess.push(id);
    mess.extend_from_slice(&0u32.to_le_bytes());
    mess.extend_from_slice(&0u32.to_le_bytes());
    mess.extend_from_slice(&18u32.to_le_bytes());
    let mut hdr = Vec::with_capacity(16 + mess.len());
    hdr.extend_from_slice(MAGIC);
    hdr.extend_from_slice(&2u32.to_le_bytes()); // major
    hdr.extend_from_slice(&2u32.to_le_bytes()); // minor
    hdr.extend_from_slice(&(mess.len() as u32).to_le_bytes());
    hdr.extend_from_slice(&mess);
    w.write_all(&hdr).await.map_err(io)?;

    let mut rh = [0u8; 16];
    r.read_exact(&mut rh).await.map_err(io)?;
    if &rh[0..4] != MAGIC {
        return Err("SPICE: not a SPICE server".into());
    }
    let size = u32::from_le_bytes(rh[12..16].try_into().unwrap()) as usize;
    if !(4 + PUBKEY_BYTES..=64 << 10).contains(&size) {
        return Err(format!("SPICE: bad link reply size {size}"));
    }
    let mut reply = vec![0u8; size];
    r.read_exact(&mut reply).await.map_err(io)?;
    let err = u32::from_le_bytes(reply[0..4].try_into().unwrap());
    if err != 0 {
        return Err(format!("SPICE: link refused (error {err})"));
    }
    w.write_all(&ticket(&reply[4..4 + PUBKEY_BYTES], password)?).await.map_err(io)?;
    let mut res = [0u8; 4];
    r.read_exact(&mut res).await.map_err(io)?;
    match u32::from_le_bytes(res) {
        0 => Ok(()),
        // SPICE_LINK_ERR_PERMISSION_DENIED = 7
        7 => Err("SPICE: permission denied (does the display need a password?)".into()),
        n => Err(format!("SPICE: link failed (error {n})")),
    }
}

fn ticket(pubkey_der: &[u8], password: &str) -> Res<Vec<u8>> {
    use rsa::pkcs8::DecodePublicKey;
    let key = rsa::RsaPublicKey::from_public_key_der(pubkey_der).map_err(|x| format!("SPICE: server key: {x}"))?;
    let mut pw = password.as_bytes().to_vec();
    pw.push(0);
    let t = key
        .encrypt(&mut rand::thread_rng(), rsa::Oaep::new::<sha1::Sha1>(), &pw)
        .map_err(|x| format!("SPICE: ticket: {x}"))?;
    if t.len() != TICKET_BYTES {
        return Err(format!("SPICE: unexpected ticket size {}", t.len()));
    }
    Ok(t)
}

/// One server→client message (full header: serial u64, type u16, size u32, sub_list u32).
pub async fn read_msg<R: AsyncRead + Unpin>(r: &mut R) -> Res<(u16, Vec<u8>)> {
    let mut h = [0u8; 18];
    r.read_exact(&mut h).await.map_err(io)?;
    let kind = u16::from_le_bytes(h[8..10].try_into().unwrap());
    let size = u32::from_le_bytes(h[10..14].try_into().unwrap()) as usize;
    if size > 16 << 20 {
        return Err(format!("SPICE: message too large ({size} bytes)"));
    }
    let mut body = vec![0u8; size];
    r.read_exact(&mut body).await.map_err(io)?;
    Ok((kind, body))
}

/// Client→server messages carry their own serial number, starting at 1.
pub struct Writer<W> {
    pub w: W,
    serial: u64,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    pub fn new(w: W) -> Self {
        Writer { w, serial: 0 }
    }

    pub async fn send(&mut self, kind: u16, body: &[u8]) -> Res<()> {
        self.serial += 1;
        let mut m = Vec::with_capacity(18 + body.len());
        m.extend_from_slice(&self.serial.to_le_bytes());
        m.extend_from_slice(&kind.to_le_bytes());
        m.extend_from_slice(&(body.len() as u32).to_le_bytes());
        m.extend_from_slice(&0u32.to_le_bytes());
        m.extend_from_slice(body);
        self.w.write_all(&m).await.map_err(io)
    }
}

/// Answers the generic messages every channel must handle. Returns true when consumed.
/// `acks` = (window, received since last ack).
pub async fn handle_common<W: AsyncWrite + Unpin>(wr: &mut Writer<W>, kind: u16, body: &[u8], acks: &mut (u32, u32)) -> Res<bool> {
    acks.1 += 1;
    if acks.0 > 0 && acks.1 >= acks.0 {
        acks.1 = 0;
        wr.send(MSGC_ACK, &[]).await?;
    }
    match kind {
        MSG_SET_ACK if body.len() >= 8 => {
            acks.0 = u32::from_le_bytes(body[4..8].try_into().unwrap());
            acks.1 = 0;
            wr.send(MSGC_ACK_SYNC, &body[0..4]).await?; // echo the generation
            Ok(true)
        }
        MSG_PING if body.len() >= 12 => {
            wr.send(MSGC_PONG, &body[0..12]).await?; // id u32 + timestamp u64
            Ok(true)
        }
        _ => Ok(kind < 100), // other base-range messages (notify, migrate...) are ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// APUAMA_SPICE=127.0.0.1:5900 cargo test --lib -- --ignored spice_usbredir_link
    /// Needs a running VM with a passwordless SPICE display and a spicevmc redirdev,
    /// and no other client connected.
    #[tokio::test]
    #[ignore]
    async fn spice_usbredir_link() {
        let addr = std::env::var("APUAMA_SPICE").unwrap();
        let s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let (mut r, w) = s.into_split();
        let mut wr = Writer::new(w);
        link(&mut r, &mut wr.w, 0, CHANNEL_MAIN, 0, "").await.unwrap();
        let mut acks = (0, 0);
        let session = loop {
            let (kind, body) = read_msg(&mut r).await.unwrap();
            if kind == MSG_MAIN_INIT {
                break u32::from_le_bytes(body[0..4].try_into().unwrap());
            }
            handle_common(&mut wr, kind, &body, &mut acks).await.unwrap();
        };
        eprintln!("session id {session:#x}");
        let s2 = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let (mut r2, mut w2) = s2.into_split();
        link(&mut r2, &mut w2, session, CHANNEL_USBREDIR, 0, "").await.unwrap();
        eprintln!("usbredir channel 0 linked");
        // keep the main channel serviced while waiting for usbredir data
        for _ in 0..5 {
            tokio::select! {
                m = read_msg(&mut r2) => { eprintln!("usbredir msg: {:?}", m.map(|(k, b)| (k, b.len()))); break; }
                m = read_msg(&mut r) => { let (k, b) = m.unwrap(); eprintln!("main msg {k} len {}", b.len()); handle_common(&mut wr, k, &b, &mut acks).await.unwrap(); }
                _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => { eprintln!("usbredir: no data in 3 s"); break; }
            }
        }
    }

    /// Same as above but through virDomainOpenGraphicsFD (what the app uses locally).
    /// APUAMA_VM=<name> cargo test --lib -- --ignored spice_usbredir_fd
    #[tokio::test]
    #[ignore]
    async fn spice_usbredir_fd() {
        use std::os::fd::FromRawFd;
        let c = virt::connect::Connect::open(Some("qemu:///system")).unwrap();
        let d = virt::domain::Domain::lookup_by_name(&c, &std::env::var("APUAMA_VM").unwrap()).unwrap();
        let sock = || {
            let fd = d.open_graphics_fd(0, virt::sys::VIR_DOMAIN_OPEN_GRAPHICS_SKIPAUTH).unwrap();
            let s = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd as i32) };
            s.set_nonblocking(true).unwrap();
            tokio::net::UnixStream::from_std(s).unwrap().into_split()
        };
        let (mut r, w) = sock();
        let mut wr = Writer::new(w);
        link(&mut r, &mut wr.w, 0, CHANNEL_MAIN, 0, "").await.unwrap();
        let mut acks = (0, 0);
        let session = loop {
            let (kind, body) = read_msg(&mut r).await.unwrap();
            if kind == MSG_MAIN_INIT {
                break u32::from_le_bytes(body[0..4].try_into().unwrap());
            }
            handle_common(&mut wr, kind, &body, &mut acks).await.unwrap();
        };
        if std::env::var("APUAMA_ATTACH").is_ok() {
            wr.send(104, &[]).await.unwrap(); // SPICE_MSGC_MAIN_ATTACH_CHANNELS, as spice-html5 does
            eprintln!("fd: sent ATTACH_CHANNELS");
        }
        let (mut r2, mut w2) = sock();
        link(&mut r2, &mut w2, session, CHANNEL_USBREDIR, 0, "").await.unwrap();
        eprintln!("fd: usbredir linked, session {session:#x}");
        let m = tokio::time::timeout(std::time::Duration::from_secs(3), read_msg(&mut r2)).await;
        eprintln!("fd: usbredir first msg: {:?}", m.map(|x| x.map(|(k, b)| (k, b.len()))));
    }
}
