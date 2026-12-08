<script>
  import { t } from './i18n.svelte.js';
  import { untrack } from 'svelte';
  import { Usb, CircuitBoard, Plus, Trash2, TriangleAlert, X, Search } from '@lucide/svelte';
  import { ptApi } from './api.js';
  import { toast, friendlyError } from './store.svelte.js';
  import { confirmAsk } from './dialog.svelte.js';

  let { connId, dom } = $props();
  let uuid = $derived(dom.uuid);
  let running = $derived(dom.state === 'running' || dom.state === 'paused');

  let attached = $state([]);
  let host = $state(null);
  let picker = $state(null); // 'usb' | 'pci'
  let q = $state('');
  let busy = $state(false);

  async function load() {
    try {
      [attached, host] = await Promise.all([ptApi.list(connId, uuid), ptApi.hostDevices(connId)]);
    } catch (e) { toast(friendlyError(String(e))); }
  }
  $effect(() => { uuid; untrack(load); });

  const usbId = (d) => `${d.vendor_id}:${d.product_id}`;
  function label(a) {
    if (a.kind === 'usb') {
      const d = host?.usb.find((u) => usbId(u) === a.id);
      return d ? `${d.vendor} ${d.product}` : t('pt.notPlugged');
    }
    const d = host?.pci.find((p) => p.address === a.id);
    return d ? `${d.vendor} ${d.product}` : t('pt.pciDevice');
  }

  let isAttached = (kind, id) => attached.some((a) => a.kind === kind && a.id === id);
  let filtered = $derived.by(() => {
    if (!host || !picker) return [];
    const term = q.toLowerCase();
    // hubs only fan out ports; passing one through is never what the user wants
    const list = picker === 'usb' ? host.usb.filter((u) => !/\bhub\b/i.test(u.product)) : host.pci;
    return list.filter((d) => `${d.vendor} ${d.product} ${d.address ?? ''} ${d.kind ?? ''}`.toLowerCase().includes(term));
  });

  async function add(d) {
    const kind = picker;
    const id = kind === 'usb' ? usbId(d) : d.address;
    if (kind === 'pci') {
      const msg = [
        `${d.vendor} ${d.product} (${d.address})`,
        d.risk ? `\n⚠ ${t('pt.risk.' + d.risk)}` : '',
        d.iommu_group != null ? `\n${t('pt.pciGroup', { n: d.iommu_group })}` : '',
        `\n${t('pt.pciRelease')}`,
      ].join('');
      if (!(await confirmAsk(t('pt.pciAskTitle'), msg, { danger: !!d.risk, confirmLabel: t('common.add') }))) return;
    }
    busy = true;
    try {
      await ptApi.attach(connId, uuid, kind, id);
      toast(kind === 'usb' && running ? t('pt.usbAttached') : t('pt.added'), 'ok');
      picker = null;
      await load();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = false;
    }
  }

  async function remove(a) {
    if (!(await confirmAsk(t('pt.removeTitle'), label(a), { confirmLabel: t('common.remove') }))) return;
    busy = true;
    try {
      await ptApi.detach(connId, uuid, a.kind, a.id);
      toast(t('pt.removed'), 'ok');
      await load();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = false;
    }
  }
</script>

<section class="card">
  <header>
    <h3><CircuitBoard size={16} /> {t('pt.title')}</h3>
    <div class="btns">
      <button class="btn sm" disabled={busy || !host} onclick={() => { picker = 'usb'; q = ''; }}><Usb size={14} /> USB</button>
      <button class="btn sm" disabled={busy || !host} onclick={() => { picker = 'pci'; q = ''; }}><Plus size={14} /> PCI</button>
    </div>
  </header>

  {#each attached as a (a.kind + a.id)}
    <div class="row">
      <span class="ic">{#if a.kind === 'usb'}<Usb size={16} />{:else}<CircuitBoard size={16} />{/if}</span>
      <div class="fill">
        <div class="name">{label(a)}</div>
        <small class="mono">{a.kind.toUpperCase()} {a.id}{a.optional ? t('pt.optional') : ''}</small>
      </div>
      {#if running}<span class="pill" class:on={a.live}>{a.live ? t('pt.live') : t('pt.nextBoot')}</span>{/if}
      <button class="btn ghost sm danger" disabled={busy} onclick={() => remove(a)} title={t('common.remove')}><Trash2 size={14} /></button>
    </div>
  {:else}
    <p class="empty">{t('pt.none')}</p>
  {/each}
</section>

<svelte:window onkeydown={(e) => { if (picker && e.key === 'Escape') picker = null; }} />

{#if picker}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={(e) => e.target === e.currentTarget && (picker = null)}>
    <div class="pick">
      <div class="phead">
        <h3>{#if picker === 'usb'}<Usb size={16} /> {t('pt.usbTitle')}{:else}<CircuitBoard size={16} /> {t('pt.pciTitle')}{/if}</h3>
        <button class="icon" onclick={() => (picker = null)}><X size={16} /></button>
      </div>
      <div class="search"><Search size={14} /><input bind:value={q} placeholder={t('pt.filter')} /></div>
      {#if picker === 'usb'}
        <p class="hint">{running ? t('pt.usbLive') : t('pt.usbOff')}</p>
      {/if}
      <div class="list">
        {#each filtered as d}
          {@const id = picker === 'usb' ? usbId(d) : d.address}
          <button class="dev" class:risk={d.risk} disabled={busy || isAttached(picker, id)} onclick={() => add(d)}>
            <div class="fill">
              <div class="name">{d.product || t('pt.unnamed')}</div>
              <small>{d.vendor}</small>
              {#if d.risk}<small class="warn"><TriangleAlert size={12} /> {t('pt.risk.' + d.risk)}</small>{/if}
            </div>
            <div class="meta">
              {#if picker === 'usb'}
                <span class="mono">{id}</span><span>{t('pt.busDev', { b: d.bus, d: d.device })}</span>
              {:else}
                <span class="mono">{d.address}</span><span>{t('pt.kind.' + d.kind)}{d.iommu_group != null ? t('pt.group', { n: d.iommu_group }) : ''}</span>
                {#if d.driver}<span>{t('pt.driver', { v: d.driver })}</span>{/if}
              {/if}
            </div>
            {#if isAttached(picker, id)}<span class="pill on">{t('pt.inVm')}</span>{/if}
          </button>
        {:else}
          <p class="empty">{t('pt.nothing')}</p>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  header { display: flex; align-items: center; justify-content: space-between; margin-bottom: 14px; }
  h3 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; }
  .btns { display: flex; gap: 6px; }
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-top: 1px solid var(--border); }
  .row:first-of-type { border-top: 0; }
  .ic { color: var(--text-2); display: flex; }
  .fill { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; text-align: left; }
  .name { font-size: 13.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  small { font-size: 11.5px; color: var(--text-3); }
  .mono { font-family: ui-monospace, monospace; }
  .pill { font-size: 11px; padding: 2px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-3); white-space: nowrap; }
  .pill.on { color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent); }
  .empty { margin: 0; font-size: 13px; color: var(--text-3); }
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .5); backdrop-filter: blur(5px); display: grid; place-items: center; z-index: 60; }
  .pick { width: min(720px, 92vw); max-height: 80vh; display: flex; flex-direction: column; gap: 12px; background: var(--surface);
    border: 1px solid var(--border); border-radius: 18px; padding: 20px; box-shadow: var(--shadow-lg); }
  .phead { display: flex; align-items: center; justify-content: space-between; }
  .icon { background: none; border: 0; color: var(--text-2); cursor: pointer; padding: 4px; border-radius: 8px; display: flex; }
  .icon:hover { background: var(--surface-2); }
  .search { display: flex; align-items: center; gap: 8px; padding: 0 12px; border-radius: 10px; background: var(--bg); border: 1px solid var(--border-strong); color: var(--text-3); }
  .search input { flex: 1; border: 0; background: none; padding: 9px 0; }
  .hint { margin: 0; font-size: 12.5px; color: var(--text-3); }
  .list { overflow: auto; display: flex; flex-direction: column; gap: 6px; }
  .dev { display: flex; align-items: center; gap: 14px; padding: 10px 12px; border-radius: 12px; background: var(--surface-2); border: 1px solid transparent;
    color: var(--text); font: inherit; cursor: pointer; }
  .dev:hover:not(:disabled) { border-color: var(--accent); }
  .dev:disabled { opacity: .55; cursor: default; }
  .dev.risk { border-left: 3px solid var(--warn); }
  .warn { display: flex; align-items: center; gap: 4px; color: var(--warn); margin-top: 2px; }
  .meta { display: flex; flex-direction: column; align-items: flex-end; gap: 2px; font-size: 11.5px; color: var(--text-3); white-space: nowrap; }
</style>
