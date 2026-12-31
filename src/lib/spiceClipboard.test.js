import { describe, it, expect, beforeEach } from 'vitest';
import { shareClipboard } from './spiceClipboard.js';
import { Constants as C } from '../vendor/spice-html5/enums.js';
import { SpiceMainConn } from '../vendor/spice-html5/main.js';

let sc, host, on, offer, sent;
const guestCopies = (text) => {
  sc.handle_clipboard_grab();
  const body = new TextEncoder().encode(text);
  const data = new Uint8Array(8 + body.length); // selection, type, text
  data[4] = C.VD_AGENT_CLIPBOARD_UTF8_TEXT;
  data.set(body, 8);
  sc.handle_clipboard_receive({ data: data.buffer });
};
const guestPastes = () => { sent.length = 0; sc.handle_clipboard_send(); return sent[0].msg.text; };
const grabs = () => sent.filter((m) => m.type === 'grab').length;

beforeEach(() => {
  sent = [];
  host = '';
  on = true;
  sc = {
    agent_connected: true,
    agent_caps: [1 << C.VD_AGENT_CAP_CLIPBOARD_SELECTION],
    send_agent_message: (type, msg) => sent.push({ type, msg }),
    send_clipboard_grab: () => sent.push({ type: 'grab' }),
  };
  offer = shareClipboard(sc, () => on, { readText: async () => host, writeText: async (t) => { host = t; } });
});

describe('SPICE clipboard', () => {
  it('goes both ways, accents included', async () => {
    host = 'olá do host';
    await offer();
    expect(grabs()).toBe(1);
    expect(guestPastes()).toBe('olá do host');
    guestCopies('olá da VM');
    expect(host).toBe('olá da VM');
  });
  it('does not take the clipboard back after the guest copied something', async () => {
    host = 'a';
    await offer();
    guestCopies('b');
    sent.length = 0;
    await offer();
    expect(grabs()).toBe(0);
  });
  it('keeps an image copied in the guest: the older text here is not offered again', async () => {
    host = 'a';
    await offer();
    sc.handle_clipboard_grab(); // no text follows
    sent.length = 0;
    await offer();
    expect(grabs()).toBe(0);
  });
  it('never hands over text that was not offered, or anything while off', async () => {
    host = 'secret';
    expect(guestPastes()).toBe('');
    await offer();
    on = false;
    expect(guestPastes()).toBe('');
    guestCopies('x');
    expect(host).toBe('secret');
  });
  it('waits for the agent to introduce itself', async () => {
    host = 'a';
    sc.agent_caps = [0];
    await offer();
    expect(sent).toEqual([]);
  });
});

describe('agent messages split over several channel messages', () => {
  const header = (size) => {
    const b = new Uint8Array(20);
    const dv = new DataView(b.buffer);
    dv.setUint32(0, C.VD_AGENT_PROTOCOL, true);
    dv.setUint32(4, C.VD_AGENT_CLIPBOARD, true);
    dv.setUint32(16, size, true);
    return b;
  };
  const feed = (conn, bytes) => SpiceMainConn.prototype.assemble_agent_data.call(conn, bytes.buffer);
  const body = Uint8Array.from({ length: 5000 }, (_, i) => i % 251);

  it('come out whole, and the next message starts clean', () => {
    const conn = {};
    expect(feed(conn, Uint8Array.from([...header(5000), ...body.slice(0, 2028)]))).toBeNull();
    expect(feed(conn, body.slice(2028, 4076))).toBeNull();
    const m = feed(conn, body.slice(4076));
    expect(m.type).toBe(C.VD_AGENT_CLIPBOARD);
    expect(new Uint8Array(m.data)).toEqual(body);
    expect(feed(conn, Uint8Array.from([...header(3), 1, 2, 3])).data.byteLength).toBe(3);
  });
  it('are dropped, not stored, when the guest announces too much', () => {
    const conn = {};
    expect(feed(conn, Uint8Array.from([...header(17 * 1024 * 1024), 1]))).toBeNull();
    expect(conn.agent_partial.chunks).toEqual([]);
  });
});
