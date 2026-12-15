<script>
  import { t, intlLocale } from './i18n.svelte.js';
  import { untrack } from 'svelte';
  import { Camera, History, Trash2, Power, Play, Info } from '@lucide/svelte';
  import { snapApi } from './api.js';
  import { toast, friendlyError, refresh } from './store.svelte.js';
  import { ask, confirmAsk } from './dialog.svelte.js';

  let { connId, dom } = $props();
  let uuid = $derived(dom.uuid);
  let running = $derived(dom.state === 'running' || dom.state === 'paused');
  let snaps = $state([]);
  // tree order: each snapshot right under its parent, indented by depth (newest first among siblings)
  let tree = $derived.by(() => {
    const names = new Set(snaps.map((s) => s.name));
    const out = [];
    const walk = (parent, depth) => {
      for (const s of snaps.filter((x) => (names.has(x.parent) ? x.parent : null) === parent).sort((a, b) => b.created - a.created)) {
        out.push({ s, depth });
        walk(s.name, depth + 1);
      }
    };
    walk(null, 0);
    return out;
  });
  let busy = $state('');

  async function load() {
    try { snaps = await snapApi.list(connId, uuid); } catch (e) { toast(friendlyError(String(e))); }
  }
  $effect(() => { uuid; untrack(load); });

  async function run(label, fn, ok) {
    busy = label;
    try {
      await fn();
      toast(ok, 'ok');
      await load();
      await refresh(connId);
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = '';
    }
  }

  function stamp() {
    const d = new Date(), p = (n) => String(n).padStart(2, '0');
    return `snap-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`;
  }

  async function create() {
    const r = await ask({
      title: t('snap.newTitle'),
      message: running ? t('snap.newRunning') : t('snap.newOff'),
      input: { label: t('snap.name'), value: stamp() },
      confirmLabel: t('snap.create'),
    });
    if (!r?.value) return;
    const name = r.value.trim().replace(/\s+/g, '-');
    run('create', () => snapApi.create(connId, uuid, { name, description: null }), t('snap.created', { n: name }));
  }

  async function revert(s) {
    const msg = running ? t('snap.revertRunning', { n: s.name }) : t('snap.revertOff', { n: s.name });
    if (await confirmAsk(t('snap.revertTitle', { n: s.name }), msg, { danger: true, confirmLabel: t('snap.restore') }))
      run(s.name, () => snapApi.revert(connId, uuid, s.name), t('snap.restored', { n: s.name }));
  }

  async function remove(s) {
    if (await confirmAsk(t('snap.deleteTitle', { n: s.name }), t('snap.deleteMsg'), { danger: true, confirmLabel: t('snap.delete') }))
      run(s.name, () => snapApi.remove(connId, uuid, s.name), t('snap.deleted', { n: s.name }));
  }

  const fmt = (ts) => new Date(ts * 1000).toLocaleString(intlLocale(), { dateStyle: 'medium', timeStyle: 'short' });
  function ago(ts) {
    const s = Date.now() / 1000 - ts;
    if (s < 60) return t('snap.now');
    if (s < 3600) return t('snap.min', { n: Math.floor(s / 60) });
    if (s < 86400) return t('snap.h', { n: Math.floor(s / 3600) });
    return t('snap.d', { n: Math.floor(s / 86400) });
  }
</script>

<div class="snaps">
  <div class="top">
    <div>
      <h3><History size={16} /> {t('snap.title')}</h3>
      <p>{t('snap.subtitle')}</p>
    </div>
    <button class="btn primary" disabled={!!busy} onclick={create}><Camera size={16} /> {busy === 'create' ? t('snap.creating') : t('snap.create')}</button>
  </div>

  {#if snaps.length}
    <ol class="timeline">
      {#each tree as { s, depth } (s.name)}
        <li class:current={s.current} style:margin-left={depth * 28 + 'px'}>
          <span class="dot"></span>
          <div class="card item">
            <div class="main">
              <div class="name">{s.name} {#if s.current}<span class="badge">{t('snap.current')}</span>{/if}</div>
              <div class="meta">
                {fmt(s.created)} · {ago(s.created)} ·
                {#if s.with_memory}<Play size={12} /> {t('snap.withMem')}{:else}<Power size={12} /> {t('snap.diskOnly')}{/if}
              </div>
              {#if s.description}<div class="desc">{s.description}</div>{/if}
            </div>
            <button class="btn sm" disabled={!!busy} onclick={() => revert(s)}><History size={14} /> {busy === s.name ? '…' : t('snap.restore')}</button>
            <button class="btn ghost sm danger" disabled={!!busy} onclick={() => remove(s)} title={t('snap.delete')}><Trash2 size={14} /></button>
          </div>
        </li>
      {/each}
    </ol>
  {:else}
    <div class="empty card">
      <Camera size={34} />
      <b>{t('snap.empty')}</b>
      <span>{t('snap.emptyHint')}</span>
    </div>
  {/if}

  <p class="note"><Info size={13} /> {t('snap.note')}</p>
</div>

<style>
  .snaps { display: flex; flex-direction: column; gap: 16px; }
  .top { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
  h3 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; }
  .top p { margin: 4px 0 0; font-size: 12.5px; color: var(--text-3); }
  .timeline { list-style: none; margin: 0; padding: 0 0 0 18px; position: relative; display: flex; flex-direction: column; gap: 10px; }
  .timeline::before { content: ''; position: absolute; left: 5px; top: 10px; bottom: 10px; width: 2px; background: var(--surface-3); border-radius: 2px; }
  li { position: relative; }
  .dot { position: absolute; left: -18px; top: 22px; width: 12px; height: 12px; border-radius: 50%; background: var(--surface-3); border: 2px solid var(--bg); }
  li.current .dot { background: var(--accent); box-shadow: 0 0 0 4px color-mix(in srgb, var(--accent) 25%, transparent); }
  .item { display: flex; align-items: center; gap: 12px; padding: 14px 16px; }
  li.current .item { border-color: color-mix(in srgb, var(--accent) 40%, var(--border)); }
  .main { flex: 1; min-width: 0; }
  .name { font-weight: 600; font-family: ui-monospace, monospace; font-size: 13.5px; display: flex; align-items: center; gap: 8px; }
  .badge { font-family: Inter, system-ui, sans-serif; font-size: 10.5px; font-weight: 500; padding: 1px 7px; border-radius: 99px; background: var(--accent); color: #fff; }
  .meta { display: flex; align-items: center; gap: 5px; font-size: 12px; color: var(--text-3); margin-top: 3px; flex-wrap: wrap; }
  .desc { font-size: 12.5px; color: var(--text-2); margin-top: 6px; }
  .empty { display: flex; flex-direction: column; align-items: center; gap: 6px; padding: 40px; color: var(--text-3); text-align: center; }
  .empty b { color: var(--text); margin-top: 6px; }
  .note { display: flex; align-items: center; gap: 6px; margin: 0; font-size: 12px; color: var(--text-3); }
</style>
