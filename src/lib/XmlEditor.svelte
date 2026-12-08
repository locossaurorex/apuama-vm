<script>
  import { t } from './i18n.svelte.js';
  import { untrack } from 'svelte';
  import { Save, RotateCcw } from '@lucide/svelte';
  import { api } from './api.js';
  import { toast, friendlyError } from './store.svelte.js';
  let { connId, dom } = $props();
  let original = $state('');
  let text = $state('');
  let dirty = $derived(text !== original);

  async function load() {
    try { original = text = await api.getXml(connId, uuid, true); }
    catch (e) { toast(friendlyError(String(e))); }
  }
  async function save() {
    try {
      await api.defineXml(connId, text);
      toast(dom.state === 'running' ? t('xml.savedNextBoot') : t('xml.saved'), 'ok');
      await load();
    } catch (e) { toast(friendlyError(String(e))); }
  }
  // `dom` is replaced on every 2 s poll: key the reload on the uuid only
  let uuid = $derived(dom.uuid);
  $effect(() => { uuid; untrack(load); });
</script>

<div class="xml">
  <div class="bar">
    <span class="hint">{t('xml.hint')}</span>
    <div class="sp"></div>
    <button class="btn ghost sm" disabled={!dirty} onclick={() => (text = original)}><RotateCcw size={14} /> {t('xml.discard')}</button>
    <button class="btn primary sm" disabled={!dirty} onclick={save}><Save size={14} /> {t('xml.apply')}</button>
  </div>
  <textarea bind:value={text} spellcheck="false"
    onkeydown={(e) => { if ((e.ctrlKey || e.metaKey) && e.key === 's') { e.preventDefault(); if (dirty) save(); } }}></textarea>
</div>

<style>
  .xml { display: flex; flex-direction: column; height: 100%; gap: 12px; }
  .bar { display: flex; align-items: center; gap: 8px; }
  .sp { flex: 1; } .hint { font-size: 12px; color: var(--text-3); }
  textarea { flex: 1; resize: none; background: var(--bg); color: var(--text); border: 1px solid var(--border);
    border-radius: 16px; padding: 16px; font: 12.5px/1.6 'JetBrains Mono', ui-monospace, monospace; tab-size: 2; outline: none; }
  textarea:focus { border-color: var(--accent); }
</style>
