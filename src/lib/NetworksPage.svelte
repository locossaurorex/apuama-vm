<script>
  import { untrack } from 'svelte';
  import { Network, Plus, Play, Square, Trash2, Globe, Lock, Copy, Settings2, Cable } from '@lucide/svelte';
  import { netApi } from './api.js';
  import { app, toast, friendlyError } from './store.svelte.js';
  import { confirmAsk } from './dialog.svelte.js';
  import { t, intlLocale } from './i18n.svelte.js';

  let { connId } = $props();
  let host = $derived(app.hosts.find((h) => h.id === connId));
  let nets = $state([]);
  let busy = $state(false);
  let form = $state(null);

  async function load() {
    try { nets = await netApi.list(connId); } catch (e) { toast(friendlyError(String(e))); }
  }
  $effect(() => {
    connId;
    untrack(load);
    const tm = setInterval(load, 10000);
    return () => clearInterval(tm);
  });

  async function run(fn, ok) {
    busy = true;
    try { await fn(); if (ok) toast(ok, 'ok'); await load(); }
    catch (e) { toast(friendlyError(String(e))); }
    finally { busy = false; }
  }
  const act = (n, a) => run(() => netApi.action(connId, n.name, a));

  // DHCP editing (one network at a time)
  let edit = $state(null); // { name, start, end, mac, ip, host }
  function openEdit(n) {
    edit = edit?.name === n.name ? null : { name: n.name, start: n.dhcp_start ?? '', end: n.dhcp_end ?? '', mac: '', ip: '', host: '' };
  }
  const saveRange = () => run(() => netApi.setRange(connId, edit.name, edit.start, edit.end), t('net.rangeSaved'));
  const addHost = () => run(async () => {
    await netApi.addHost(connId, edit.name, { mac: edit.mac, ip: edit.ip, name: edit.host || null });
    edit.mac = edit.ip = edit.host = '';
  }, t('net.hostAdded'));
  const removeHost = (n, h) => run(() => netApi.removeHost(connId, n.name, h.mac), t('net.hostRemoved'));
  // picking a MAC from a current lease pre-fills its IP and hostname
  function pickMac(n) {
    const l = n.leases.find((x) => x.mac === edit.mac.toLowerCase());
    if (l) { edit.ip ||= l.ip; edit.host ||= l.hostname ?? ''; }
  }
  async function remove(n) {
    if (await confirmAsk(t('net.removeTitle', { n: n.name }), t('net.removeMsg'), { danger: true, confirmLabel: t('net.remove') }))
      run(() => netApi.action(connId, n.name, 'undefine'), t('net.removed'));
  }

  function suggestSubnet() {
    const used = new Set(nets.map((n) => n.ip?.split('.').slice(0, 3).join('.')));
    for (let i = 100; i < 255; i++) if (!used.has(`192.168.${i}`)) return `192.168.${i}.0/24`;
    return '10.123.0.0/24';
  }
  function startForm() {
    let i = 1, name = 'net1';
    while (nets.some((n) => n.name === name)) name = `net${++i}`;
    form = { name, mode: 'nat', subnet: suggestSubnet(), dhcp: true, bridge: '', ipv6: '' };
  }
  const create = () => run(async () => { await netApi.create(connId, form); form = null; }, t('net.created', { n: form.name }));

  const modeKey = (m) => (['nat', 'isolated', 'route', 'open', 'bridge'].includes(m) ? `net.mode.${m}` : m);
  const expires = (ts) => new Date(ts * 1000).toLocaleString(intlLocale(), { dateStyle: 'short', timeStyle: 'short' });
  async function copy(s) { await navigator.clipboard.writeText(s); toast(t('common.copied', { v: s }), 'ok'); }
</script>

<section class="page">
  <header>
    <div>
      <h1>{t('net.title')}</h1>
      <p>{t('net.subtitle', { h: host?.hostname ?? connId })}</p>
    </div>
    <button class="btn primary" disabled={busy || !!form} onclick={startForm}><Plus size={16} /> {t('net.new')}</button>
  </header>

  {#if form}
    <div class="card form">
      <label>{t('net.name')}<input bind:value={form.name} /></label>
      <label>{t('net.mode')}
        <div class="seg">
          <button class:on={form.mode === 'nat'} onclick={() => (form.mode = 'nat')}><Globe size={14} /> {t('net.mode.nat')}</button>
          <button class:on={form.mode === 'route'} onclick={() => (form.mode = 'route')}><Network size={14} /> {t('net.mode.route')}</button>
          <button class:on={form.mode === 'isolated'} onclick={() => (form.mode = 'isolated')}><Lock size={14} /> {t('net.mode.isolated')}</button>
          <button class:on={form.mode === 'bridge'} onclick={() => (form.mode = 'bridge')}><Cable size={14} /> {t('net.mode.bridge')}</button>
        </div>
      </label>
      {#if form.mode === 'bridge'}
        <label>{t('net.hostBridge')}<input bind:value={form.bridge} placeholder="br0" /></label>
      {:else}
        <label>{t('net.subnet')}<input bind:value={form.subnet} placeholder={t('net.subnetHint')} /></label>
        <label>{t('net.ipv6')}<input bind:value={form.ipv6} placeholder="fd00:150::/64" /></label>
        <label class="chk"><input type="checkbox" bind:checked={form.dhcp} /> {t('net.enableDhcp')}</label>
      {/if}
      <small>{t({ nat: 'net.natHint', route: 'net.routeHint', bridge: 'net.bridgeHint' }[form.mode] ?? 'net.isoHint')}</small>
      <div class="fbtn">
        <button class="btn ghost sm" onclick={() => (form = null)}>{t('common.cancel')}</button>
        <button class="btn primary sm" disabled={busy || !form.name || (form.mode === 'bridge' ? !form.bridge : !form.subnet)} onclick={create}>{t('st.create')}</button>
      </div>
    </div>
  {/if}

  <div class="grid">
    {#each nets as n (n.name)}
      <div class="card net" class:off={!n.active}>
        <div class="top">
          <span class="ic" class:nat={n.mode === 'nat'}><Network size={17} /></span>
          <div class="nn"><b>{n.name}</b><small>{n.bridge ?? ''}</small></div>
          <span class="chip">{t(modeKey(n.mode))}</span>
          <span class="pill" class:ok={n.active}>{n.active ? t('st.active') : t('st.inactive')}</span>
        </div>
        <dl>
          <dt>{t('net.subnet')}</dt><dd class="mono">{n.ip ? `${n.ip}/${n.prefix ?? '?'}` : '—'}</dd>
          <dt>{t('net.dhcp')}</dt><dd class="mono">{n.dhcp_start ? `${n.dhcp_start} – ${n.dhcp_end}` : t('net.dhcpOff')}</dd>
        </dl>
        {#if n.active && n.dhcp_start}
          <div class="lh">{t('net.leases')} <span>{n.leases.length}</span></div>
          {#each n.leases as l (l.mac)}
            <button class="lease" onclick={() => copy(l.ip)} title={t('guest.copy')}>
              <span class="mono ip">{l.ip}</span>
              <span class="hn">{l.hostname ?? ''}</span>
              <span class="mono mac">{l.mac}</span>
              <Copy size={12} />
            </button>
          {:else}
            <p class="empty">{t('net.noLeases')}</p>
          {/each}
        {/if}
        {#if edit?.name === n.name}
          <div class="edit">
            <div class="lh">{t('net.dhcpRange')}</div>
            <div class="row">
              <input class="mono" bind:value={edit.start} placeholder={t('net.start')} />
              <span>–</span>
              <input class="mono" bind:value={edit.end} placeholder={t('net.end')} />
              <button class="btn sm" disabled={busy || !edit.start || !edit.end} onclick={saveRange}>{t('common.save')}</button>
            </div>
            <div class="lh">{t('net.reservations')} <span>{n.hosts.length}</span></div>
            {#each n.hosts as h (h.mac)}
              <div class="res">
                <span class="mono ip">{h.ip}</span><span class="hn">{h.name ?? ''}</span><span class="mono mac">{h.mac}</span>
                <button class="btn ghost sm danger" disabled={busy} onclick={() => removeHost(n, h)} title={t('common.remove')}><Trash2 size={13} /></button>
              </div>
            {:else}
              <p class="empty">{t('net.noReservations')}</p>
            {/each}
            <div class="row">
              <input class="mono" list="macs-{n.name}" bind:value={edit.mac} onchange={() => pickMac(n)} placeholder={t('net.mac')} />
              <datalist id="macs-{n.name}">{#each n.leases as l}<option value={l.mac}>{l.hostname ?? l.ip}</option>{/each}</datalist>
              <input class="mono" bind:value={edit.ip} placeholder={t('net.ip')} />
              <input bind:value={edit.host} placeholder={t('net.hostname')} />
              <button class="btn sm" disabled={busy || !edit.mac || !edit.ip} onclick={addHost}><Plus size={13} /> {t('common.add')}</button>
            </div>
            <small>{t('net.reserveHint')}</small>
          </div>
        {/if}
        <div class="acts">
          {#if n.active}
            <button class="btn ghost sm" disabled={busy} onclick={() => act(n, 'stop')}><Square size={14} /> {t('st.stop')}</button>
          {:else}
            <button class="btn sm" disabled={busy} onclick={() => act(n, 'start')}><Play size={14} /> {t('st.start')}</button>
          {/if}
          <label class="mini"><input type="checkbox" checked={n.autostart} disabled={busy}
            onchange={(e) => act(n, e.currentTarget.checked ? 'autostart-on' : 'autostart-off')} /> {t('st.autostart')}</label>
          <span class="sp"></span>
          {#if n.ip}<button class="btn ghost sm" class:on={edit?.name === n.name} disabled={busy} onclick={() => openEdit(n)}><Settings2 size={14} /> {t('net.dhcp')}</button>{/if}
          <button class="btn ghost sm danger" disabled={busy} onclick={() => remove(n)} title={t('net.remove')}><Trash2 size={14} /></button>
        </div>
      </div>
    {/each}
  </div>
</section>

<style>
  .page { padding: 28px 32px; display: flex; flex-direction: column; gap: 18px; height: 100%; overflow: auto; }
  header { display: flex; justify-content: space-between; align-items: flex-end; }
  h1 { margin: 0; font-size: 30px; font-weight: 650; letter-spacing: -.02em; }
  header p { margin: 6px 0 0; color: var(--text-3); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(380px, 1fr)); gap: 14px; align-items: start; }
  .net { display: flex; flex-direction: column; gap: 12px; }
  .net.off { opacity: .75; }
  .top { display: flex; align-items: center; gap: 10px; }
  .ic { width: 34px; height: 34px; border-radius: 10px; display: grid; place-items: center; background: var(--surface-2); color: var(--text-2); }
  .ic.nat { background: linear-gradient(135deg, var(--accent), var(--accent-2)); color: #fff; }
  .nn { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .nn b { font-size: 15px; } .nn small { font-size: 11.5px; color: var(--text-3); font-family: ui-monospace, monospace; }
  .chip { font-size: 11px; padding: 2px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-2); }
  .pill { font-size: 11px; padding: 2px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-3); }
  .pill.ok { color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent); }
  dl { display: grid; grid-template-columns: 90px 1fr; gap: 6px 12px; margin: 0; font-size: 13px; }
  dt { color: var(--text-3); } dd { margin: 0; }
  .mono { font-family: ui-monospace, monospace; font-size: 12.5px; }
  .lh { font-size: 11.5px; color: var(--text-3); text-transform: uppercase; letter-spacing: .06em; display: flex; gap: 6px; }
  .lh span { color: var(--text-2); }
  .lease { display: grid; grid-template-columns: 120px 1fr auto 14px; align-items: center; gap: 10px; padding: 7px 10px; border-radius: 9px;
    background: var(--surface-2); border: 1px solid transparent; color: var(--text-3); font: inherit; cursor: pointer; text-align: left; }
  .lease:hover { border-color: var(--accent); }
  .ip { color: var(--text); } .hn { font-size: 12.5px; color: var(--text-2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .mac { font-size: 11px; }
  .empty { margin: 0; font-size: 12.5px; color: var(--text-3); }
  .edit { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: 12px; border: 1px dashed var(--border-strong); }
  .edit .row { display: flex; align-items: center; gap: 8px; }
  .edit .row input { flex: 1; min-width: 0; }
  .edit small { font-size: 11.5px; color: var(--text-3); }
  .res { display: grid; grid-template-columns: 120px 1fr auto auto; align-items: center; gap: 10px; padding: 4px 6px 4px 10px; border-radius: 9px; background: var(--surface-2); color: var(--text-3); }
  .btn.on { background: var(--surface-3); }
  .acts { display: flex; align-items: center; gap: 6px; border-top: 1px solid var(--border); padding-top: 12px; }
  .sp { flex: 1; }
  .mini { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); cursor: pointer; }
  .form { display: flex; flex-wrap: wrap; gap: 14px; align-items: end; }
  .form label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  .form label.chk { flex-direction: row; align-items: center; font-size: 13px; color: var(--text); padding-bottom: 8px; }
  .form small { flex-basis: 100%; font-size: 11.5px; color: var(--text-3); }
  .fbtn { flex-basis: 100%; display: flex; justify-content: flex-end; gap: 8px; }
  .seg { display: flex; background: var(--surface-2); border-radius: 10px; padding: 3px; }
  .seg button { display: flex; align-items: center; gap: 6px; border: 0; background: none; color: var(--text-2); padding: 6px 12px; border-radius: 8px; cursor: pointer; font: inherit; font-size: 13px; }
  .seg button.on { background: var(--surface-3); color: var(--text); }
</style>
