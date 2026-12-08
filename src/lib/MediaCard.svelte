<script>
  import { t } from './i18n.svelte.js';
  import { ask } from './dialog.svelte.js';
  import { untrack } from 'svelte';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { Disc, Eject, FolderOpen } from '@lucide/svelte';
  import { devApi } from './api.js';
  import { toast, friendlyError, app } from './store.svelte.js';

  let { connId, dom, compact = false } = $props();
  let media = $state([]);
  let busy = $state('');
  let uuid = $derived(dom.uuid);
  let local = $derived(connId.split('://')[1]?.startsWith('/') ?? false);

  async function load() {
    try { media = await devApi.listMedia(connId, uuid); } catch (e) { toast(friendlyError(String(e))); }
  }
  $effect(() => { uuid; untrack(load); });

  async function change(target, path) {
    busy = target;
    try {
      await devApi.changeMedia(connId, uuid, target, path);
      toast(path ? t('media.inserted', { t: target }) : t('media.ejected', { t: target }), 'ok');
      await load();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = '';
    }
  }

  async function pick(m) {
    let path;
    if (local) {
      path = await openDialog({ multiple: false, filters: [{ name: t('media.image'), extensions: m.device === 'floppy' ? ['img', 'flp'] : ['iso'] }] });
    } else {
      path = (await ask({ title: t('media.remoteTitle'), message: t('media.remoteMsg'), input: { label: t('media.path') }, confirmLabel: t('media.insert') }))?.value;
    }
    if (path) change(m.target, path);
  }

  export function hasMedia() { return media.some((m) => m.source); }
</script>

{#if compact}
  {#each media.filter((m) => m.source) as m (m.target)}
    <button class="btn ghost sm" disabled={busy === m.target} onclick={() => change(m.target, null)}
      title={t('media.ejectTitle', { v: m.source.split('/').pop() })}><Eject size={14} /> {t('media.ejectIso')}</button>
  {/each}
{:else if media.length}
  <div class="card">
    <h3><Disc size={16} /> {t('media.title')}</h3>
    {#each media as m (m.target)}
      <div class="row">
        <div class="dev"><b>{m.device === 'floppy' ? t('media.floppy') : t('media.cdrom')}</b><span>{m.target} · {m.bus.toUpperCase()}</span></div>
        <div class="src" class:empty={!m.source} title={m.source}>{m.source ? m.source.split('/').pop() : t('media.empty')}</div>
        <button class="btn sm" disabled={busy === m.target} onclick={() => pick(m)}><FolderOpen size={14} /> {m.source ? t('media.change') : t('media.insert')}</button>
        <button class="btn ghost sm" disabled={!m.source || busy === m.target} onclick={() => change(m.target, null)}><Eject size={14} /> {t('media.eject')}</button>
      </div>
    {/each}
  </div>
{/if}

<style>
  h3 { display: flex; align-items: center; gap: 8px; margin: 0 0 12px; font-size: 15px; }
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-top: 1px solid var(--border); }
  .row:first-of-type { border-top: 0; }
  .dev { display: flex; flex-direction: column; width: 120px; }
  .dev b { font-size: 13.5px; } .dev span { font-size: 11.5px; color: var(--text-3); }
  .src { flex: 1; font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-family: ui-monospace, monospace; }
  .src.empty { color: var(--text-3); font-family: inherit; font-style: italic; }
</style>
