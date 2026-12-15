<script>
  import { t } from './i18n.svelte.js';
  import { confirmAsk } from './dialog.svelte.js';
  import { Play, Pause, Power, RotateCcw, RefreshCcwDot, Zap, Save, Eraser } from '@lucide/svelte';
  import { act, app } from './store.svelte.js';
  let { connId, dom, compact = false } = $props();
  let busy = $derived(app.busy[dom.uuid]);
  const run = (a) => act(connId, dom.uuid, a);
  async function reset() {
    if (await confirmAsk(t('act.resetTitle', { name: dom.name }), t('act.resetMsg'), { danger: true, confirmLabel: t('act.reset') })) run('reset');
  }
  async function discard() {
    if (await confirmAsk(t('act.discardTitle', { name: dom.name }), t('act.discardMsg'), { danger: true, confirmLabel: t('act.discard') })) run('discard-saved');
  }
  async function forceOff() {
    if (await confirmAsk(t('act.forceOffTitle', { name: dom.name }), t('act.forceOffMsg'), { danger: true, confirmLabel: t('act.forceOff') })) run('force-off');
  }
</script>

<div class="actions">
  {#if dom.state === 'shutoff' || dom.state === 'crashed'}
    <button class="btn primary" disabled={!!busy} onclick={() => run('start')}><Play size={16} /> {dom.saved ? t('act.resume') : t('act.start')}</button>
    {#if dom.saved && !compact}<button class="btn" disabled={!!busy} onclick={discard} title={t('act.discard')}><Eraser size={16} /></button>{/if}
  {:else if dom.state === 'paused'}
    <button class="btn primary" disabled={!!busy} onclick={() => run('resume')}><Play size={16} /> {t('act.resume')}</button>
  {:else}
    <button class="btn" disabled={!!busy} onclick={() => run('pause')} title={t('act.pause')}><Pause size={16} /></button>
    {#if !compact}<button class="btn" disabled={!!busy} onclick={() => run('save')} title={t('act.save')}><Save size={16} /></button>{/if}
    <button class="btn" disabled={!!busy} onclick={() => run('reboot')} title={t('act.reboot')}><RotateCcw size={16} /></button>
    {#if !compact}<button class="btn" disabled={!!busy} onclick={reset} title={t('act.reset')}><RefreshCcwDot size={16} /></button>{/if}
    <button class="btn" disabled={!!busy} onclick={() => run('shutdown')} title={t('act.shutdown')}><Power size={16} />{#if !compact} {t('act.shutdown')}{/if}</button>
  {/if}
  {#if dom.state !== 'shutoff' && !compact}
    <button class="btn danger" disabled={!!busy} onclick={forceOff} title={t('act.forceOff')}><Zap size={16} /></button>
  {/if}
</div>

<style>
  .actions { display: flex; gap: 8px; }
</style>
