<script>
  import { untrack } from 'svelte';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import '@xterm/xterm/css/xterm.css';
  import { RefreshCw, Plus } from '@lucide/svelte';
  import { serialApi } from './api.js';
  import { toast, friendlyError } from './store.svelte.js';
  import { t } from './i18n.svelte.js';

  let { connId, dom } = $props();
  let uuid = $derived(dom.uuid);
  let live = $derived(dom.state === 'running' || dom.state === 'paused');

  let host;
  let status = $state('idle'); // idle | connecting | connected | closed | error
  let error = $state('');
  let noPort = $state(false);
  let term = null, fit = null, ws = null, ro = null;

  function close() {
    ws?.close(); ws = null;
    ro?.disconnect(); ro = null;
    term?.dispose(); term = null;
  }

  async function open() {
    close();
    status = 'connecting'; error = ''; noPort = false;
    let url;
    try {
      url = await serialApi.open(connId, uuid);
    } catch (e) {
      status = 'error';
      noPort = String(e).includes('no serial port');
      error = noPort ? t('ser.noPort') : friendlyError(String(e));
      return;
    }
    term = new Terminal({
      cursorBlink: true, fontSize: 13, scrollback: 5000,
      fontFamily: "'JetBrains Mono', ui-monospace, monospace",
      theme: { background: '#000000', foreground: '#e6e6e6', cursor: '#7c5cff' },
    });
    fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    fit.fit();
    ro = new ResizeObserver(() => fit?.fit());
    ro.observe(host);
    const enc = new TextEncoder();
    ws = new WebSocket(url);
    ws.binaryType = 'arraybuffer';
    ws.onopen = () => { status = 'connected'; term.focus(); ws.send(enc.encode('\r')); };
    ws.onmessage = (ev) => term?.write(new Uint8Array(ev.data));
    ws.onclose = () => { if (status === 'connected') status = 'closed'; };
    ws.onerror = () => { status = 'error'; error = t('ser.lost'); };
    term.onData((d) => ws?.readyState === 1 && ws.send(enc.encode(d)));
  }

  async function addPort() {
    try {
      await serialApi.add(connId, uuid);
      toast(t('ser.added'), 'ok');
    } catch (e) {
      toast(friendlyError(String(e)));
    }
  }

  $effect(() => {
    uuid;
    if (live) untrack(open);
    return close;
  });
</script>

<div class="serial">
  <div class="bar">
    <span class="st {status}">{t(`ser.${status}`)}</span>
    <span class="hint">{t('ser.hint')}</span>
    <div class="sp"></div>
    <button class="btn ghost sm" disabled={!live} onclick={open}><RefreshCw size={14} /> {t('con.reconnect')}</button>
  </div>
  <div class="term">
    <div class="host" bind:this={host}></div>
    {#if !live}
      <div class="msg">{t('con.off')}</div>
    {:else if status === 'error'}
      <div class="msg err">
        <span>{error}</span>
        {#if noPort}<button class="btn sm" onclick={addPort}><Plus size={14} /> {t('ser.addPort')}</button>{/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .serial { display: flex; flex-direction: column; height: 100%; gap: 12px; }
  .bar { display: flex; align-items: center; gap: 10px; }
  .sp { flex: 1; }
  .st { font-size: 12px; color: var(--text-3); }
  .st.connected { color: var(--ok); } .st.error { color: var(--danger); }
  .hint { font-size: 11.5px; color: var(--text-3); }
  .term { flex: 1; min-height: 0; position: relative; border-radius: 16px; background: #000; border: 1px solid var(--border); padding: 10px; overflow: hidden; }
  .host { width: 100%; height: 100%; }
  .msg { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px;
    color: var(--text-3); padding: 24px; text-align: center; background: #000; }
  .msg.err span { color: var(--danger); white-space: pre-wrap; }
</style>
