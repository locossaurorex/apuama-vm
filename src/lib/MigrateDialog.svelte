<script>
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { t } from './i18n.svelte.js';
  import { api, storageApi } from './api.js';
  import { app, refresh, toast, friendlyError, fmtMem } from './store.svelte.js';
  let { connId, dom, onclose } = $props();

  let hosts = $derived(app.hosts.filter((h) => h.id !== connId));
  let dest = $state(app.hosts.find((h) => h.id !== connId)?.id ?? '');
  let pools = $state([]);
  let pool = $state('');
  let removeSource = $state(false);
  let busy = $state(false);
  let progress = $state(null);

  $effect(() => {
    const d = dest;
    pools = [];
    if (!d) return;
    storageApi.pools(d).then((ps) => {
      if (d !== dest) return;
      pools = ps.filter((p) => p.active && !['logical', 'zfs', 'iscsi'].includes(p.kind)) // disks are moved as files;
      pool = [...pools].sort((a, b) => b.available - a.available)[0]?.name ?? '';
    }).catch((e) => toast(friendlyError(String(e))));
  });

  onMount(() => {
    const un = listen('migrate-progress', (e) => { if (e.payload.uuid === dom.uuid) progress = e.payload; });
    return () => un.then((f) => f());
  });

  async function submit(e) {
    e.preventDefault();
    busy = true;
    try {
      const uuid = await api.migrateVm(connId, dom.uuid, { dest_conn: dest, pool, remove_source: removeSource });
      await Promise.all([refresh(dest), refresh(connId)]);
      app.selected = { connId: dest, uuid };
      app.tab = 'overview';
      toast(t('mig.done', { n: dom.name, h: app.hosts.find((h) => h.id === dest)?.hostname ?? dest }), 'ok');
      onclose();
    } catch (err) {
      toast(friendlyError(String(err)));
    } finally {
      busy = false;
      progress = null;
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && !busy && onclose()}>
  <form class="dialog" onsubmit={submit}>
    <h2>{t('mig.title', { name: dom.name })}</h2>
    <p class="hint">{t('mig.note')}</p>
    <label>{t('mig.dest')}
      <select bind:value={dest} disabled={busy}>
        {#each hosts as h}<option value={h.id}>{h.hostname} — {h.uri}</option>{/each}
      </select>
    </label>
    <label>{t('mig.pool')}
      <select bind:value={pool} disabled={busy || !pools.length}>
        {#each pools as p}<option value={p.name}>{p.name} — {t('hw.free', { v: fmtMem(p.available / 1024) })}</option>{/each}
      </select>
    </label>
    <label class="check"><input type="checkbox" bind:checked={removeSource} disabled={busy} /> {t('mig.remove')}</label>
    {#if progress}
      <div class="prog">
        <span>{t('mig.copying', { d: progress.disk, done: fmtMem(progress.done / 1024), total: fmtMem(progress.total / 1024) })}</span>
        <progress max={progress.total} value={Math.min(progress.done, progress.total)}></progress>
      </div>
    {/if}
    <div class="foot">
      <button type="button" class="btn ghost" disabled={busy} onclick={onclose}>{t('common.cancel')}</button>
      <button class="btn primary" disabled={busy || !dest || !pool}>{busy ? t('mig.moving') : t('mig.move')}</button>
    </div>
  </form>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .55); backdrop-filter: blur(6px);
    display: grid; place-items: center; z-index: 50; }
  .dialog { width: 520px; background: var(--surface); border: 1px solid var(--border); border-radius: 20px;
    padding: 28px; display: flex; flex-direction: column; gap: 16px; box-shadow: var(--shadow-lg); }
  h2 { margin: 0; font-size: 20px; }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  label.check { flex-direction: row; align-items: center; font-size: 13px; }
  .hint { margin: 0; font-size: 12px; color: var(--text-3); }
  .prog { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  progress { width: 100%; accent-color: var(--accent); }
  .foot { display: flex; justify-content: flex-end; gap: 8px; }
</style>
