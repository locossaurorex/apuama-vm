<script>
  import { Play, Pause, Power, RotateCcw, Zap } from '@lucide/svelte';
  import { act, app } from './store.svelte.js';
  let { connId, dom } = $props();
  let busy = $derived(app.busy[dom.uuid]);
  const run = (a) => act(connId, dom.uuid, a);
  function forceOff() {
    if (confirm(`Forçar o desligamento de "${dom.name}"? Equivale a tirar da tomada.`)) run('force-off');
  }
</script>

<div class="actions">
  {#if dom.state === 'shutoff' || dom.state === 'crashed'}
    <button class="btn primary" disabled={!!busy} onclick={() => run('start')}><Play size={16} /> Ligar</button>
  {:else if dom.state === 'paused'}
    <button class="btn primary" disabled={!!busy} onclick={() => run('resume')}><Play size={16} /> Retomar</button>
  {:else}
    <button class="btn" disabled={!!busy} onclick={() => run('pause')} title="Pausar"><Pause size={16} /></button>
    <button class="btn" disabled={!!busy} onclick={() => run('reboot')} title="Reiniciar"><RotateCcw size={16} /></button>
    <button class="btn" disabled={!!busy} onclick={() => run('shutdown')}><Power size={16} /> Desligar</button>
  {/if}
  {#if dom.state !== 'shutoff'}
    <button class="btn danger" disabled={!!busy} onclick={forceOff} title="Forçar desligamento"><Zap size={16} /></button>
  {/if}
</div>

<style>
  .actions { display: flex; gap: 8px; }
</style>
