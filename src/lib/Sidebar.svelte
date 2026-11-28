<script>
  import { Plus, LayoutGrid, Unplug } from '@lucide/svelte';
  import { app, removeConnection } from './store.svelte.js';
  import StatePill from './StatePill.svelte';
  let { onconnect } = $props();
</script>

<aside>
  <div class="brand">
    <svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true">
      <defs><linearGradient id="lg" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stop-color="#7c5cff" /><stop offset="1" stop-color="#22d3ee" /></linearGradient></defs>
      <rect width="32" height="32" rx="9" fill="url(#lg)" />
      <path d="M6 13c3-3 6-3 10 0s7 3 10 0M6 19c3-3 6-3 10 0s7 3 10 0" stroke="#fff" stroke-width="2.4" fill="none" stroke-linecap="round" />
    </svg>
    <span>Apuama</span>
  </div>

  <button class="nav" class:on={!app.selected} onclick={() => (app.selected = null)}>
    <LayoutGrid size={16} /> Visão geral
  </button>

  <div class="scroll">
    {#each app.hosts as h (h.id)}
      <div class="group">
        <div class="ghead">
          <span title={h.uri}>{h.hostname}</span>
          <span class="gact">
            <button class="icon add-vm" title="Nova VM" onclick={() => (app.wizard = h.id)}><Plus size={14} /></button>
            <button class="icon" title="Desconectar" onclick={() => removeConnection(h.id)}><Unplug size={13} /></button>
          </span>
        </div>
        {#each app.domains[h.id] ?? [] as d (d.uuid)}
          <button class="nav vm" class:on={app.selected?.uuid === d.uuid && app.selected?.connId === h.id}
            onclick={() => (app.selected = { connId: h.id, uuid: d.uuid })}>
            <StatePill state={d.state} compact />
            <span class="n">{d.name}</span>
            {#if d.state === 'running'}<span class="pct">{d.cpu_pct.toFixed(0)}%</span>{/if}
          </button>
        {/each}
      </div>
    {/each}
  </div>

  <button class="btn ghost add" onclick={onconnect}><Plus size={16} /> Nova conexão</button>
</aside>

<style>
  aside { width: 260px; flex-shrink: 0; background: var(--surface); border-right: 1px solid var(--border);
    display: flex; flex-direction: column; padding: 18px 12px; gap: 6px; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 4px 10px 18px; font-weight: 700; font-size: 18px; letter-spacing: -.01em; }
  .scroll { flex: 1; overflow: auto; margin-top: 8px; }
  .group { margin-bottom: 14px; }
  .ghead { display: flex; align-items: center; justify-content: space-between; padding: 6px 10px; font-size: 11px;
    text-transform: uppercase; letter-spacing: .08em; color: var(--text-3); }
  .icon { background: none; border: 0; color: var(--text-3); cursor: pointer; padding: 2px; border-radius: 6px; opacity: 0; }
  .gact { display: flex; gap: 2px; }
  .ghead:hover .icon { opacity: 1; } .icon:hover { color: var(--danger); }
  .icon.add-vm { opacity: 1; } .icon.add-vm:hover { color: var(--accent); }
  .nav { display: flex; align-items: center; gap: 10px; width: 100%; background: none; border: 0; color: var(--text-2);
    font: inherit; font-size: 14px; padding: 9px 10px; border-radius: 10px; cursor: pointer; text-align: left; }
  .nav:hover { background: var(--surface-2); color: var(--text); }
  .nav.on { background: var(--surface-3); color: var(--text); }
  .vm .n { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pct { font-size: 11px; color: var(--text-3); font-variant-numeric: tabular-nums; }
  .add { justify-content: center; }
</style>
