<script>
  import { t } from './i18n.svelte.js';
  import { app } from './store.svelte.js';
  import { dialogState } from './dialog.svelte.js';
  import StatePill from './StatePill.svelte';
  import { Search, LayoutGrid, Database, Network, Plus } from '@lucide/svelte';

  let open = $state(false);
  let query = $state('');
  let idx = $state(0);
  let inputEl = $state();

  // everything reachable from the sidebar, flat: overview, per-host pages, VMs
  let items = $derived.by(() => {
    const out = [{ key: 'overview', label: t('nav.overview'), sub: '', Icon: LayoutGrid, go: () => { app.selected = null; app.hostView = null; } }];
    for (const h of app.hosts) {
      for (const [page, label, Icon] of [['storage', 'nav.storage', Database], ['networks', 'nav.networks', Network]]) {
        out.push({ key: `${h.id}|${page}`, label: t(label), sub: h.hostname, Icon, go: () => { app.hostView = { connId: h.id, page }; app.selected = null; } });
      }
      out.push({ key: `${h.id}|new`, label: t('nav.newVm'), sub: h.hostname, Icon: Plus, go: () => { app.wizard = h.id; } });
      for (const d of app.domains[h.id] ?? []) {
        out.push({ key: `${h.id}|${d.uuid}`, label: d.name, sub: h.hostname, state: d.state, go: () => { app.selected = { connId: h.id, uuid: d.uuid }; app.hostView = null; } });
      }
    }
    return out;
  });
  let shown = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return items.filter((i) => words.every((w) => `${i.label} ${i.sub}`.toLowerCase().includes(w))).slice(0, 12);
  });
  $effect(() => { if (idx >= shown.length) idx = Math.max(0, shown.length - 1); });

  function toggle(v) {
    open = v;
    if (v) {
      query = '';
      idx = 0;
      queueMicrotask(() => inputEl?.focus());
    }
  }
  function pick(i) {
    if (!i) return;
    toggle(false);
    i.go();
  }
  function onkey(e) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      if (dialogState.current || app.wizard) return;
      // keep Ctrl+K for the guest while the serial terminal or the display has focus
      if (!open && e.target instanceof Element && e.target.closest('.xterm, canvas')) return;
      e.preventDefault();
      toggle(!open);
    } else if (open && e.key === 'Escape') {
      e.stopPropagation();
      toggle(false);
    } else if (open && e.key === 'ArrowDown') {
      e.preventDefault();
      idx = (idx + 1) % Math.max(1, shown.length);
    } else if (open && e.key === 'ArrowUp') {
      e.preventDefault();
      idx = (idx - 1 + Math.max(1, shown.length)) % Math.max(1, shown.length);
    } else if (open && e.key === 'Enter') {
      e.preventDefault();
      pick(shown[idx]);
    }
  }
</script>

<svelte:window onkeydown={onkey} />

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={(e) => e.target === e.currentTarget && toggle(false)}>
    <div class="pal" role="dialog" aria-modal="true" aria-label={t('pal.title')}>
      <div class="q"><Search size={16} /><input aria-label={t('pal.title')} bind:this={inputEl} bind:value={query} oninput={() => (idx = 0)} placeholder={t('pal.placeholder')} /></div>
      <ul>
        {#each shown as i, n (i.key)}
          <li>
            <button class:on={n === idx} onmousemove={() => (idx = n)} onclick={() => pick(i)}>
              {#if i.state}<StatePill state={i.state} compact />{:else}<i.Icon size={15} />{/if}
              <span class="l">{i.label}</span>
              <span class="s">{i.sub}</span>
            </button>
          </li>
        {:else}
          <li class="none">{t('pal.none')}</li>
        {/each}
      </ul>
    </div>
  </div>
{/if}

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .45); backdrop-filter: blur(4px); display: flex; justify-content: center; align-items: flex-start; padding-top: 14vh; z-index: 90; }
  .pal { width: 520px; max-width: calc(100vw - 32px); background: var(--surface); border: 1px solid var(--border); border-radius: 16px; box-shadow: var(--shadow-lg); overflow: hidden; }
  .q { display: flex; align-items: center; gap: 10px; padding: 14px 16px; border-bottom: 1px solid var(--border); color: var(--text-3); }
  .q input { flex: 1; background: transparent; border: 0; outline: 0; color: var(--text); font: inherit; font-size: 15px; }
  ul { list-style: none; margin: 0; padding: 6px; max-height: 340px; overflow: auto; }
  li button { width: 100%; display: flex; align-items: center; gap: 10px; padding: 9px 10px; border: 0; border-radius: 10px; background: transparent; color: var(--text); font: inherit; font-size: 14px; text-align: left; cursor: pointer; }
  li button.on { background: color-mix(in srgb, var(--accent) 16%, transparent); }
  .l { flex: 1; } .s { color: var(--text-3); font-size: 12px; }
  .none { padding: 14px; color: var(--text-3); font-size: 13.5px; text-align: center; }
</style>
