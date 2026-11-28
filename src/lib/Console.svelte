<script>
  import RFB from '@novnc/novnc';
  import { Maximize, Keyboard, RefreshCw } from '@lucide/svelte';
  import { api } from './api.js';
  let { connId, dom } = $props();

  let screen;
  let rfb = null;
  let status = $state('idle'); // idle | connecting | connected | error
  let error = $state('');

  async function open() {
    close();
    status = 'connecting';
    error = '';
    try {
      const info = await api.openConsole(connId, dom.uuid);
      rfb = new RFB(screen, info.ws_url, {
        wsProtocols: ['binary'],
        credentials: info.password ? { password: info.password } : undefined,
      });
      rfb.scaleViewport = true;
      rfb.background = 'transparent';
      rfb.addEventListener('connect', () => { status = 'connected'; rfb.focus(); });
      rfb.addEventListener('disconnect', (e) => {
        status = e.detail.clean ? 'idle' : 'error';
        if (!e.detail.clean) error = 'Conexão VNC perdida';
        rfb = null;
      });
      rfb.addEventListener('credentialsrequired', () => {
        const p = prompt('Senha VNC');
        if (p != null) rfb.sendCredentials({ password: p });
      });
    } catch (e) {
      status = 'error';
      error = String(e);
    }
  }
  function close() { rfb?.disconnect(); rfb = null; }

  $effect(() => {
    if (dom.state === 'running' || dom.state === 'paused') open();
    return close;
  });
</script>

<div class="console">
  <div class="bar">
    <span class="st {status}">{({ idle: 'Desconectado', connecting: 'Conectando…', connected: 'Conectado', error: 'Erro' })[status]}</span>
    <div class="sp"></div>
    <button class="btn ghost sm" disabled={status !== 'connected'} onclick={() => rfb.sendCtrlAltDel()}><Keyboard size={14} /> Ctrl+Alt+Del</button>
    <button class="btn ghost sm" onclick={open}><RefreshCw size={14} /> Reconectar</button>
    <button class="btn ghost sm" onclick={() => screen.requestFullscreen()}><Maximize size={14} /></button>
  </div>
  <div class="screen" bind:this={screen}>
    {#if dom.state === 'shutoff'}
      <div class="msg">A VM está desligada.</div>
    {:else if status === 'error'}
      <div class="msg err">{error}</div>
    {/if}
  </div>
</div>

<style>
  .console { display: flex; flex-direction: column; height: 100%; gap: 12px; }
  .bar { display: flex; align-items: center; gap: 8px; }
  .sp { flex: 1; }
  .st { font-size: 12px; color: var(--text-3); }
  .st.connected { color: var(--ok); } .st.error { color: var(--danger); }
  .screen { flex: 1; min-height: 0; border-radius: 16px; background: #000; overflow: hidden; position: relative;
    border: 1px solid var(--border); }
  .msg { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-3); padding: 24px; text-align: center; }
  .msg.err { color: var(--danger); }
</style>
