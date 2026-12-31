<script>
  import { t } from './i18n.svelte.js';
  import { Plus, LayoutGrid, Unplug, Languages, Database, Network, Info, Search, RefreshCw, Trash2 } from '@lucide/svelte';
  import AboutDialog from './AboutDialog.svelte';
  let showAbout = $state(false);
  import { i18n, setLocale, LOCALES } from './i18n.svelte.js';
  import { app, addConnection, offlineUris, removeConnection } from './store.svelte.js';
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

  <button class="nav find" onclick={() => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true }))}>
    <Search size={16} /> <span class="n">{t('pal.open')}</span> <kbd>Ctrl K</kbd>
  </button>
  <button class="nav" class:on={!app.selected && !app.hostView} onclick={() => { app.selected = null; app.hostView = null; }}>
    <LayoutGrid size={16} /> {t('nav.overview')}
  </button>

  <div class="scroll">
    {#each app.hosts as h (h.id)}
      <div class="group">
        <div class="ghead">
          <span title={h.uri}>{h.hostname}</span>
          <span class="gact">
            <button class="icon add-vm" title={t('nav.newVm')} onclick={() => (app.wizard = h.id)}><Plus size={14} /></button>
            <button class="icon" title={t('nav.disconnect')} onclick={() => removeConnection(h.id)}><Unplug size={13} /></button>
          </span>
        </div>
        {#each [['storage', 'nav.storage', Database], ['networks', 'nav.networks', Network]] as [page, label, Icon]}
          <button class="nav sub" class:on={app.hostView?.connId === h.id && app.hostView?.page === page}
            onclick={() => { app.hostView = { connId: h.id, page }; app.selected = null; }}>
            <Icon size={14} /> <span class="n">{t(label)}</span>
          </button>
        {/each}
        {#each app.domains[h.id] ?? [] as d (d.uuid)}
          <button class="nav vm" class:on={app.selected?.uuid === d.uuid && app.selected?.connId === h.id}
            onclick={() => { app.selected = { connId: h.id, uuid: d.uuid }; app.hostView = null; }}>
            <StatePill state={d.state} compact />
            <span class="n">{d.name}</span>
            {#if d.state === 'running'}<span class="pct">{d.cpu_pct.toFixed(0)}%</span>{/if}
          </button>
        {/each}
      </div>
    {/each}
    {#each offlineUris() as uri (uri)}
      <div class="off">
        <div class="offt">
          <div class="offuri" title={uri}>{uri}</div>
          <div role="status">{t(app.connecting[uri] ? 'conn.connecting' : 'conn.offline')}</div>
        </div>
        {#if !app.connecting[uri]}
          <button class="icon" title={t('conn.reconnect')} aria-label={`${t('conn.reconnect')}: ${uri}`} onclick={() => addConnection(uri, false)}><RefreshCw size={14} /></button>
          <button class="icon rm" title={t('conn.remove')} aria-label={`${t('conn.remove')}: ${uri}`} onclick={() => removeConnection(uri)}><Trash2 size={14} /></button>
        {/if}
      </div>
    {/each}
  </div>

  <button class="btn ghost add" onclick={onconnect}><Plus size={16} /> {t('nav.newConnection')}</button>
  <div class="foot">
  <label class="lang" title={t('common.language')}>
    <Languages size={14} />
    <select value={i18n.locale} onchange={(e) => setLocale(e.currentTarget.value)}>
      {#each Object.entries(LOCALES) as [code, name]}<option value={code}>{name}</option>{/each}
    </select>
  </label>
  <button class="icon about" title={t('about.open')} aria-label={t('about.open')} onclick={() => (showAbout = true)}><Info size={15} /></button>
  </div>
{#if showAbout}<AboutDialog onclose={() => (showAbout = false)} />{/if}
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
  .off { display: flex; align-items: center; gap: 4px; padding: 6px 10px; font-size: 12px; color: var(--text-3); }
  .offt { flex: 1; min-width: 0; }
  .offuri { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--text-2); }
  .off .icon { opacity: 1; padding: 4px; } .off .icon:hover { color: var(--accent); } .off .icon.rm:hover { color: var(--danger); }
  .find kbd { margin-left: auto; font: inherit; font-size: 11px; color: var(--text-3); border: 1px solid var(--border); border-radius: 6px; padding: 1px 6px; }
  .nav { display: flex; align-items: center; gap: 10px; width: 100%; background: none; border: 0; color: var(--text-2);
    font: inherit; font-size: 14px; padding: 9px 10px; border-radius: 10px; cursor: pointer; text-align: left; }
  .nav:hover { background: var(--surface-2); color: var(--text); }
  .nav.on { background: var(--surface-3); color: var(--text); }
  .nav.sub { color: var(--text-3); font-size: 13px; padding: 7px 10px; }
  .nav.sub.on, .nav.sub:hover { color: var(--text); }
  .vm .n { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pct { font-size: 11px; color: var(--text-3); font-variant-numeric: tabular-nums; }
  .add { justify-content: center; }
  .foot { display: flex; align-items: center; }
  .icon.about { opacity: 1; padding: 6px; margin-right: 4px; }
  .icon.about:hover { color: var(--text); background: var(--surface-2); }
  .lang { flex: 1; display: flex; align-items: center; gap: 8px; padding: 4px 10px; color: var(--text-3); font-size: 12px; }
  .lang select { flex: 1; appearance: none; -webkit-appearance: none; background: transparent; border: 0; color: var(--text-2); font: inherit; cursor: pointer; padding: 4px 0; outline: none; }
  .lang select option { background: var(--surface); color: var(--text); }
  .lang select:hover { color: var(--text); }
</style>
