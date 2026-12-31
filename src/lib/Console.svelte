<script>
  import { t } from './i18n.svelte.js';
  import { ask } from './dialog.svelte.js';
  import { untrack } from 'svelte';
  import RFB from '@novnc/novnc';
  import { SpiceMainConn, sendCtrlAltDel } from '../vendor/spice-html5/main.js';
  import { Maximize, Keyboard, RefreshCw, Expand, Volume2, VolumeX, Camera, Usb, ClipboardCopy, ClipboardX } from '@lucide/svelte';
  import { save as saveDialog } from '@tauri-apps/plugin-dialog';
  import { api, clipboardApi, usbApi } from './api.js';
  import { toast, friendlyError } from './store.svelte.js';
  import { shareClipboard } from './spiceClipboard.js';
  import MediaCard from './MediaCard.svelte';
  let { connId, dom } = $props();

  const screenId = `spice-${Math.random().toString(36).slice(2)}`;
  let wrap;          // outer box (fixed size)
  let screen;        // element the client renders into
  let client = null; // { kind, obj }
  let kind = $state('');
  let status = $state('idle'); // idle | connecting | connected | error
  let error = $state('');
  let fitGuest = $state(true); // SPICE: ask guest agent to match window size
  let clip = $state(localStorage.getItem('apuama.clipboard') !== '0'); // SPICE: share the clipboard with the guest
  let offerClipboard = () => {};
  function toggleClip() {
    clip = !clip;
    localStorage.setItem('apuama.clipboard', clip ? '1' : '0');
    offerClipboard();
  }
  let muted = $state(localStorage.getItem('apuama.muted') === '1');
  function toggleMute() {
    muted = !muted;
    localStorage.setItem('apuama.muted', muted ? '1' : '0');
    screen?.querySelectorAll('audio').forEach((a) => (a.muted = muted));
  }
  // spice-html5 creates its <audio> lazily on the first sound; 'play' doesn't bubble, so catch it in capture
  const muteOnPlay = (e) => { if (e.target instanceof HTMLAudioElement) e.target.muted = muted; };
  let observers = [];

  async function open() {
    close();
    status = 'connecting';
    error = '';
    try {
      const info = await api.openConsole(connId, uuid);
      kind = info.kind;
      if (info.kind === 'vnc') openVnc(info); else openSpice(info);
    } catch (e) {
      status = 'error';
      error = friendlyError(String(e));
    }
  }

  function openVnc(info) {
    const rfb = new RFB(screen, info.ws_url, {
      wsProtocols: ['binary'],
      credentials: info.password ? { password: info.password } : undefined,
    });
    rfb.scaleViewport = true;
    rfb.background = 'transparent';
    rfb.addEventListener('connect', () => { status = 'connected'; rfb.focus(); });
    rfb.addEventListener('disconnect', (e) => {
      if (client?.obj !== rfb) return;
      status = e.detail.clean ? 'idle' : 'error';
      if (!e.detail.clean) error = t('con.vncLost');
      client = null;
    });
    rfb.addEventListener('credentialsrequired', async () => {
      const r = await ask({ title: t('con.vncPassword'), input: { label: t('con.password'), type: 'password' }, confirmLabel: t('con.connect') });
      if (r) rfb.sendCredentials({ password: r.value });
    });
    client = { kind: 'vnc', obj: rfb };
  }

  function openSpice(info) {
    const sc = new SpiceMainConn({
      uri: info.ws_url,
      password: info.password ?? '',
      screen_id: screenId,
      onerror: (e) => {
        if (client?.obj !== sc) return;
        status = 'error';
        error = `SPICE: ${e?.message ?? e}`;
      },
      onsuccess: () => { status = 'connected'; },
      onagent: () => requestGuestResize(),
    });
    client = { kind: 'spice', obj: sc };
    offerClipboard = shareClipboard(sc, () => clip, clipboardApi);

    // spice-html5 draws canvases at the guest's native size: scale them to fit.
    const ro = new ResizeObserver(() => { fitScale(); scheduleGuestResize(); });
    ro.observe(wrap);
    const mo = new MutationObserver(fitScale);
    mo.observe(screen, { childList: true, subtree: true, attributes: true, attributeFilter: ['width', 'height'] });
    observers = [ro, mo];
  }

  function fitScale() {
    if (!screen || !wrap) return;
    // spice-html5 appends a new canvas for every new primary surface (e.g. after a
    // guest resolution change) and the old one can linger: show only the newest.
    // (hidden, not removed: spice-html5 may still removeChild() it later)
    const all = screen.querySelectorAll('canvas');
    all.forEach((cv, i) => { cv.style.display = i === all.length - 1 ? 'block' : 'none'; });
    const c = all[all.length - 1];
    if (!c) return;
    const s = Math.min(wrap.clientWidth / c.width, wrap.clientHeight / c.height, fitGuest ? 1 : Infinity);
    screen.style.width = `${c.width}px`;
    screen.style.height = `${c.height}px`;
    // transform (not CSS size) keeps spice-html5's offsetX/offsetY mouse math correct
    screen.style.transform = `translate(-50%, -50%) scale(${s})`;
  }

  let resizeTimer;
  function scheduleGuestResize() {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(requestGuestResize, 400);
  }
  function requestGuestResize() {
    const sc = client?.kind === 'spice' ? client.obj : null;
    if (!sc || !fitGuest || !sc.agent_connected || !wrap) return;
    const w = wrap.clientWidth - (wrap.clientWidth % 8);
    const h = wrap.clientHeight - (wrap.clientHeight % 8);
    const cs = screen?.querySelectorAll('canvas');
    const c = cs?.[cs.length - 1];
    if (c && c.width === w && c.height === h) return;
    if (w > 0 && h > 0) sc.resize_window(0, w, h, 32, 0, 0);
  }

  function close() {
    observers.forEach((o) => o.disconnect());
    observers = [];
    const c = client;
    client = null;
    offerClipboard = () => {};
    if (c?.kind === 'vnc') c.obj.disconnect();
    if (c?.kind === 'spice') { try { c.obj.stop(); } catch {} }
    if (screen) { screen.replaceChildren(); screen.removeAttribute('style'); }
  }

  // Linux evdev keycodes; sent through libvirt so they work for VNC and SPICE alike
  const CTRL = 29, ALT = 56;
  const COMBOS = [
    ...[1, 2, 3, 4, 5, 6, 7].map((n) => [`Ctrl+Alt+F${n}`, [CTRL, ALT, 58 + n]]),
    ['Ctrl+Alt+Backspace', [CTRL, ALT, 14]],
    ['Ctrl+Alt+Del', [CTRL, ALT, 111]],
    ['Alt+Tab', [ALT, 15]],
    ['Alt+F4', [ALT, 62]],
    ['PrintScreen', [99]],
    ['Esc', [1]],
  ];
  async function sendCombo(e) {
    const combo = COMBOS[+e.currentTarget.value];
    e.currentTarget.value = '';
    if (!combo) return;
    try { await api.sendKeys(connId, uuid, combo[1]); } catch (err) { toast(friendlyError(String(err))); }
  }

  // USB redirection (SPICE): local devices forwarded into the VM
  let usbOpen = $state(false);
  let usbDevs = $state([]);
  let usbActive = $state([]);
  let usbBusy = $state('');
  let usbChannels = $state(2);
  async function usbAddChannels() {
    usbBusy = 'add';
    try {
      const live = await usbApi.addChannels(connId, uuid);
      toast(t(live ? 'usb.channelsAdded' : 'usb.channelsNextBoot'), 'ok');
    } catch (err) {
      toast(friendlyError(String(err)));
    } finally {
      usbBusy = '';
      usbRefresh();
    }
  }
  async function usbRefresh() {
    try {
      [usbDevs, usbActive, usbChannels] = await Promise.all([usbApi.listLocal(), usbApi.active(uuid), usbApi.channels(connId, uuid)]);
    } catch (err) {
      toast(friendlyError(String(err)));
      usbOpen = false;
    }
  }
  async function usbToggle(d) {
    const act = usbActive.find((a) => a.bus === d.bus && a.addr === d.addr);
    usbBusy = `${d.bus}:${d.addr}`;
    try {
      if (act) await usbApi.stop(act.id);
      else await usbApi.redirect(connId, uuid, client?.obj?.connection_id ?? 0, d.bus, d.addr);
      await new Promise((r) => setTimeout(r, 300));
    } catch (err) {
      toast(friendlyError(String(err)));
    } finally {
      usbBusy = '';
      usbRefresh();
    }
  }

  let shooting = $state(false); // one save dialog at a time
  async function screenshot() {
    if (shooting) return;
    shooting = true;
    try { await doScreenshot(); } finally { shooting = false; }
  }
  async function doScreenshot() {
    const p = (n) => String(n).padStart(2, '0');
    const d = new Date();
    const stamp = `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
    const path = await saveDialog({ defaultPath: `${dom.name}-${stamp}.png`, filters: [{ name: 'PNG', extensions: ['png'] }] });
    if (!path) return;
    try {
      await api.screenshot(connId, uuid, path);
      toast(t('con.shotSaved', { p: path }), 'ok');
    } catch (err) {
      toast(friendlyError(String(err)));
    }
  }

  function ctrlAltDel() {
    if (client?.kind === 'vnc') client.obj.sendCtrlAltDel();
    else if (client?.kind === 'spice') sendCtrlAltDel(client.obj);
  }

  // The VM list is re-fetched every 2 s, so `dom` is a new object each time.
  // Depend only on primitives that matter, or the console would reconnect on every poll.
  let uuid = $derived(dom.uuid);
  let live = $derived(dom.state === 'running' || dom.state === 'paused');
  $effect(() => {
    uuid;
    if (live) untrack(open);
    return close;
  });
</script>

<svelte:window onfocus={() => offerClipboard()} />
<div class="console">
  <div class="bar">
    <span class="st {status}">
      {t(`con.${status}`)}
      {#if kind}<span class="kind">{kind.toUpperCase()}</span>{/if}
    </span>
    <div class="sp"></div>
    {#if kind === 'spice'}
      <label class="fit" title={t('con.fitHint')}>
        <input type="checkbox" bind:checked={fitGuest} onchange={() => { fitScale(); requestGuestResize(); }} />
        <Expand size={14} /> {t('con.fit')}
      </label>
      <button class="btn ghost sm" onclick={toggleClip} aria-pressed={clip} title={`${t(clip ? 'con.clipOn' : 'con.clipOff')}. ${t('con.clipHint')}`} aria-label={t('con.clip')}>
        {#if clip}<ClipboardCopy size={14} />{:else}<ClipboardX size={14} />{/if}
      </button>
    {/if}
    {#if kind === 'spice'}
      <button class="btn ghost sm" onclick={toggleMute} title={t(muted ? 'con.unmute' : 'con.mute')} aria-label={t(muted ? 'con.unmute' : 'con.mute')}>
        {#if muted}<VolumeX size={14} />{:else}<Volume2 size={14} />{/if}
      </button>
    {/if}
    {#if kind === 'spice'}
      <div class="usbwrap">
        <button class="btn ghost sm" class:on={usbOpen} disabled={status !== 'connected'} onclick={() => { usbOpen = !usbOpen; if (usbOpen) usbRefresh(); }}
          title={t('usb.title')}><Usb size={14} />{#if usbActive.length} {usbActive.length}{/if}</button>
        {#if usbOpen}
          <div class="usbpop">
            <div class="uh">{t('usb.title')}</div>
            {#if usbChannels === 0}
              <p class="ue">{t('usb.noChannels')}</p>
              <button class="btn sm" disabled={usbBusy === 'add'} onclick={usbAddChannels}>{t('usb.addChannels')}</button>
            {/if}
            {#each usbDevs as d (d.bus + ':' + d.addr)}
              {@const on = usbActive.some((a) => a.bus === d.bus && a.addr === d.addr)}
              <label class="ud" class:on>
                <input type="checkbox" checked={on} disabled={usbBusy === `${d.bus}:${d.addr}`} onchange={() => usbToggle(d)} />
                <span class="un">{d.name || t('pt.unnamed')}</span>
                <span class="ui">{d.vid}:{d.pid}</span>
              </label>
            {:else}
              <p class="ue">{t('pt.nothing')}</p>
            {/each}
            <small>{t('usb.hint')}</small>
          </div>
        {/if}
      </div>
    {/if}
    <MediaCard {connId} {dom} compact />
    <button class="btn ghost sm" disabled={status !== 'connected'} onclick={ctrlAltDel}><Keyboard size={14} /> Ctrl+Alt+Del</button>
    <select class="keys" disabled={!live} onchange={sendCombo} title={t('con.sendKeys')} aria-label={t('con.sendKeys')}>
      <option value="">{t('con.sendKeys')}…</option>
      {#each COMBOS as [label], i}<option value={i}>{label}</option>{/each}
    </select>
    <button class="btn ghost sm" onclick={open}><RefreshCw size={14} /> {t('con.reconnect')}</button>
    <button class="btn ghost sm" disabled={!live || shooting} onclick={screenshot} title={t('con.screenshot')} aria-label={t('con.screenshot')}><Camera size={14} /></button>
    <button class="btn ghost sm" onclick={() => wrap.requestFullscreen()}><Maximize size={14} /></button>
  </div>
  <div class="wrap" class:spice={kind === 'spice'} bind:this={wrap} onpointerenter={() => offerClipboard()} role="presentation">
    <div class="screen" id={screenId} bind:this={screen} onplaycapture={muteOnPlay}></div>
    {#if dom.state === 'shutoff'}
      <div class="msg">{t('con.off')}</div>
    {:else if status === 'error'}
      <div class="msg err">{error}</div>
    {/if}
  </div>
</div>

<style>
  .console { display: flex; flex-direction: column; height: 100%; gap: 12px; }
  .bar { display: flex; align-items: center; gap: 8px; }
  .sp { flex: 1; }
  .usbwrap { position: relative; }
  .usbpop { position: absolute; right: 0; top: calc(100% + 6px); z-index: 20; width: 340px; max-height: 360px; overflow: auto; padding: 10px;
    background: var(--surface); border: 1px solid var(--border-strong); border-radius: 12px; box-shadow: var(--shadow-lg); display: flex; flex-direction: column; gap: 4px; }
  .uh { font-size: 11.5px; text-transform: uppercase; letter-spacing: .06em; color: var(--text-3); padding: 2px 4px 6px; }
  .ud { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 8px; cursor: pointer; font-size: 13px; }
  .ud:hover { background: var(--surface-2); } .ud.on { color: var(--ok); }
  .un { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ui { font-family: ui-monospace, monospace; font-size: 11px; color: var(--text-3); }
  .ue { margin: 4px; font-size: 12.5px; color: var(--text-3); }
  .usbpop small { font-size: 11px; color: var(--text-3); padding: 6px 4px 2px; }
  .keys { background: transparent; color: var(--text-2); border: 1px solid var(--border-strong); border-radius: 10px; padding: 5px 8px; font: inherit; font-size: 12.5px; }
  .st { font-size: 12px; color: var(--text-3); display: flex; align-items: center; gap: 8px; }
  .st.connected { color: var(--ok); } .st.error { color: var(--danger); }
  .kind { font-size: 10px; letter-spacing: .06em; padding: 2px 6px; border-radius: 6px; background: var(--surface-2); color: var(--text-2); }
  .fit { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); margin-right: 6px; cursor: pointer; }
  .wrap { flex: 1; min-height: 0; border-radius: 16px; background: #000; overflow: hidden; position: relative;
    border: 1px solid var(--border); }
  .wrap:not(.spice) .screen { width: 100%; height: 100%; }
  .wrap.spice .screen { position: absolute; left: 50%; top: 50%; transform-origin: center; }
  .wrap.spice .screen :global(canvas) { display: block; outline: none; }
  .msg { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-3); padding: 24px; text-align: center; }
  .msg.err { color: var(--danger); white-space: pre-line; }
</style>
