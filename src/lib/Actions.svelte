<script>
  import { confirmAsk } from './dialog.svelte.js';
  import { Play, Pause, Power, RotateCcw, RefreshCcwDot, Zap } from '@lucide/svelte';
  import { act, app } from './store.svelte.js';
  let { connId, dom, compact = false } = $props();
  let busy = $derived(app.busy[dom.uuid]);
  const run = (a) => act(connId, dom.uuid, a);
  async function reset() {
    if (await confirmAsk(`Reset forçado em "${dom.name}"?`, 'Equivale a apertar o botão reset do gabinete: dados não salvos no convidado serão perdidos.', { danger: true, confirmLabel: 'Reset' })) run('reset');
  }
  async function forceOff() {
    if (await confirmAsk(`Forçar desligamento de "${dom.name}"?`, 'Equivale a tirar da tomada: dados não salvos no convidado serão perdidos.', { danger: true, confirmLabel: 'Forçar desligamento' })) run('force-off');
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
    {#if !compact}<button class="btn" disabled={!!busy} onclick={reset} title="Reset forçado"><RefreshCcwDot size={16} /></button>{/if}
    <button class="btn" disabled={!!busy} onclick={() => run('shutdown')} title="Desligar"><Power size={16} />{#if !compact} Desligar{/if}</button>
  {/if}
  {#if dom.state !== 'shutoff' && !compact}
    <button class="btn danger" disabled={!!busy} onclick={forceOff} title="Forçar desligamento"><Zap size={16} /></button>
  {/if}
</div>

<style>
  .actions { display: flex; gap: 8px; }
</style>
