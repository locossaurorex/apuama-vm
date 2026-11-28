<script>
  import { untrack } from 'svelte';
  import { Bot, Copy, Network, HardDrive } from '@lucide/svelte';
  import { guestApi } from './api.js';
  import { fmtMem, toast } from './store.svelte.js';

  let { connId, dom } = $props();
  let info = $state(null);
  let uuid = $derived(dom.uuid);
  let running = $derived(dom.state === 'running');

  async function load() {
    try { info = await guestApi.info(connId, uuid); } catch { info = null; }
  }
  $effect(() => {
    uuid;
    if (!running) { info = null; return; }
    untrack(load);
    const t = setInterval(load, 10000);
    return () => clearInterval(t);
  });

  async function copy(s) {
    await navigator.clipboard.writeText(s);
    toast(`${s} copiado.`, 'ok');
  }
  const pct = (f) => (f.total_bytes ? (f.used_bytes / f.total_bytes) * 100 : 0);
</script>

{#if running && info}
  <div class="card guest">
    <div class="head">
      <h3><Bot size={16} /> Sistema convidado</h3>
      <span class="agent" class:on={info.agent}>{info.agent ? 'agente conectado' : 'sem agente'}</span>
    </div>

    {#if info.agent}
      <div class="os">
        <div class="osname">{info.os ?? 'Sistema desconhecido'}</div>
        <div class="meta">{info.hostname ?? ''}{info.kernel ? ` · kernel ${info.kernel}` : ''}</div>
      </div>
    {:else}
      <p class="hint">Instale o <code>qemu-guest-agent</code> no convidado para ver SO, hostname e discos (no Ubuntu: <code>sudo apt install qemu-guest-agent</code> e reinicie a VM).</p>
    {/if}

    {#if info.ips.length}
      <div class="sect"><Network size={14} /> Endereços {#if info.ip_source === 'dhcp'}<em>via DHCP da rede libvirt</em>{/if}</div>
      <div class="ips">
        {#each info.ips as ip}
          <button class="ip" onclick={() => copy(ip.addr)} title="Copiar">
            <span class="addr">{ip.addr}</span><span class="pfx">/{ip.prefix}</span>
            <span class="if">{ip.iface}</span><Copy size={12} />
          </button>
        {/each}
      </div>
    {/if}

    {#if info.filesystems.length}
      <div class="sect"><HardDrive size={14} /> Sistemas de arquivos</div>
      {#each info.filesystems as f}
        <div class="fs">
          <span class="mnt">{f.mount}</span>
          <div class="bar"><i style="width:{pct(f)}%" class:hot={pct(f) > 90}></i></div>
          <span class="use">{fmtMem(f.used_bytes / 1024)} / {fmtMem(f.total_bytes / 1024)}</span>
        </div>
      {/each}
    {/if}
  </div>
{/if}

<style>
  .head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 12px; }
  h3 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; }
  .agent { font-size: 11px; padding: 2px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-3); }
  .agent.on { color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent); }
  .osname { font-size: 18px; font-weight: 600; letter-spacing: -.01em; }
  .meta { font-size: 12.5px; color: var(--text-3); margin-top: 2px; }
  .hint { margin: 0; font-size: 13px; color: var(--text-2); }
  code { font-size: 12px; background: var(--surface-2); padding: 1px 5px; border-radius: 5px; }
  .sect { display: flex; align-items: center; gap: 7px; margin: 16px 0 8px; font-size: 12px; color: var(--text-3); text-transform: uppercase; letter-spacing: .06em; }
  .sect em { font-style: normal; text-transform: none; letter-spacing: 0; }
  .ips { display: flex; flex-wrap: wrap; gap: 8px; }
  .ip { display: inline-flex; align-items: center; gap: 6px; padding: 6px 10px; border-radius: 10px; background: var(--surface-2);
    border: 1px solid var(--border); color: var(--text-3); font: inherit; cursor: pointer; }
  .ip:hover { border-color: var(--accent); color: var(--text); }
  .addr { font-family: ui-monospace, monospace; font-size: 13px; color: var(--text); }
  .pfx { font-family: ui-monospace, monospace; font-size: 12px; }
  .if { font-size: 11px; }
  .fs { display: grid; grid-template-columns: 140px 1fr 150px; align-items: center; gap: 12px; padding: 5px 0; font-size: 13px; }
  .mnt { font-family: ui-monospace, monospace; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar { height: 6px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .bar i { display: block; height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent-2)); }
  .bar i.hot { background: var(--danger); }
  .use { text-align: right; color: var(--text-3); font-size: 12px; }
</style>
