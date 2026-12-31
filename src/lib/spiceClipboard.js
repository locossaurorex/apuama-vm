import { Constants } from '../vendor/spice-html5/enums.js';
import * as Messages from '../vendor/spice-html5/spicemsg.js';

const TEXT = Constants.VD_AGENT_CLIPBOARD_UTF8_TEXT;

/**
 * Share text between this computer's clipboard and a SPICE guest running spice-vdagent.
 * Replaces the vendored handlers, which answer any request: here the guest only gets
 * text that was offered to it, and nothing while sharing is off.
 * Returns `offer()`: call it when the user comes to the console.
 */
export function shareClipboard(sc, enabled, clipboard) {
  let stale = null;   // text not to offer: the guest copied it, or copied something newer
  let offered = null; // text the guest may ask for

  sc.handle_clipboard_grab = () => {
    stale = offered ?? stale;
    offered = null; // the guest owns the clipboard now
    if (enabled()) sc.send_agent_message(Constants.VD_AGENT_CLIPBOARD_REQUEST, new Messages.SpiceMsgClipboardRequest(TEXT, sc.agent_caps));
  };
  sc.handle_clipboard_receive = (data) => {
    if (!enabled()) return;
    const msg = new Messages.SpiceMsgClipboardReceive(data, sc.agent_caps);
    const text = msg.type === TEXT ? msg.get_text() : '';
    if (!text) return;
    stale = text;
    clipboard.writeText(text).catch((e) => console.warn('clipboard write failed:', e));
  };
  sc.handle_clipboard_send = () => {
    // the guest waits for an answer, so a refusal is an empty text
    const text = enabled() && offered !== null ? offered : '';
    sc.send_agent_message(Constants.VD_AGENT_CLIPBOARD, new Messages.SpiceMsgClipboardSend(TEXT, text, sc.agent_caps));
  };

  return async function offer() {
    // caps 0: the agent has not introduced itself yet, and the message format depends on it
    if (!enabled() || !sc.agent_connected || !sc.agent_caps[0]) return;
    const text = await clipboard.readText().catch(() => '');
    if (!text || text === stale) return;
    offered = text; // offered again on every visit: a guest forgets it when its user logs in
    sc.send_clipboard_grab();
  };
}
