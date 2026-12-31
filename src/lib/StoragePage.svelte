<script>
  import { untrack } from 'svelte';
  import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
  import { listen } from '@tauri-apps/api/event';
  import { Database, HardDrive, Plus, Play, Square, RefreshCw, Trash2, FolderOpen, FileBox, Search, Copy, Upload, Download } from '@lucide/svelte';
  import { storageApi } from './api.js';
  import { app, toast, friendlyError, fmtMem } from './store.svelte.js';
  import { confirmAsk, ask } from './dialog.svelte.js';
  import { t } from './i18n.svelte.js';

  let { connId } = $props();
  let host = $derived(app.hosts.find((h) => h.id === connId));
  let local = $derived(connId.split('://')[1]?.startsWith('/') ?? false);

  let pools = $state([]);
  let sel = $state(null); // pool name
  let vols = $state([]);
  let busy = $state(false);
  let newPool = $state(null);
  let newVol = $state(null);
  let q = $state('');
  let shown = $derived(q ? vols.filter((v) => v.name.toLowerCase().includes(q.toLowerCase())) : vols);

  let pool = $derived(pools.find((p) => p.name === sel));
  const gib = (b) => fmtMem(b / 1024);

  async function loadPools() {
    try {
      pools = await storageApi.pools(connId);
      if (!pools.find((p) => p.name === sel)) sel = pools.find((p) => p.active)?.name ?? pools[0]?.name ?? null;
    } catch (e) { toast(friendlyError(String(e))); }
  }
  async function loadVols() {
    vols = [];
    if (!pool?.active) return;
    try { vols = await storageApi.volumes(connId, pool.name); } catch (e) { toast(friendlyError(String(e))); }
  }
  $effect(() => { connId; untrack(loadPools); });
  $effect(() => { sel; pool?.active; q = ''; untrack(loadVols); });

  async function run(fn, ok) {
    busy = true;
    try {
      await fn();
      if (ok) toast(ok, 'ok');
      await loadPools();
      await loadVols();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = false;
    }
  }

  const act = (p, a) => run(() => storageApi.poolAction(connId, p.name, a), t('st.done'));
  async function removePool(p) {
    if (await confirmAsk(t('st.removePoolTitle', { n: p.name }), t('st.removePoolMsg', { p: p.path ?? '' }), { danger: true, confirmLabel: t('st.removePool') }))
      run(() => storageApi.poolAction(connId, p.name, 'undefine'), t('st.poolRemoved'));
  }
  async function browsePool() {
    const d = await openDialog({ directory: true, multiple: false });
    if (d) newPool.path = d;
  }
  let poolReady = $derived(!!newPool && ({
    dir: !!newPool.path,
    nfs: !!newPool.path && !!newPool.host && !!newPool.export,
    lvm: !!newPool.device,
    zfs: !!newPool.device,
    iscsi: !!newPool.host && !!newPool.device,
  }[newPool.kind] ?? false));
  const createPool = () => run(async () => { await storageApi.createPool(connId, newPool); sel = newPool.name; newPool = null; }, t('st.poolCreated', { n: newPool.name }));
  const createVol = () => run(async () => { await storageApi.createVolume(connId, pool.name, newVol); newVol = null; }, t('st.volCreated', { n: newVol.name }));
  // progress of an upload/download (events come from the backend every ~32 MiB)
  let xfer = $state(null); // { name, done, total }
  $effect(() => {
    const un = listen('vol-progress', (ev) => { if (xfer && ev.payload.name === xfer.name) xfer = { ...xfer, done: ev.payload.done, total: ev.payload.total }; });
    return () => { un.then((f) => f()); };
  });
  async function uploadVol() {
    const f = await openDialog({ multiple: false });
    if (!f) return;
    const name = f.split(/[\\/]/).pop();
    xfer = { name, done: 0, total: 0 };
    try { await run(() => storageApi.uploadVolume(connId, pool.name, f), t('st.volUploaded', { n: name })); } finally { xfer = null; }
  }
  async function downloadVol(v) {
    const dest = await saveDialog({ defaultPath: v.name });
    if (!dest) return;
    xfer = { name: v.name, done: 0, total: v.capacity };
    try { await run(() => storageApi.downloadVolume(connId, pool.name, v.name, dest), t('st.volDownloaded', { n: v.name })); } finally { xfer = null; }
  }
  async function cloneVol(v) {
    const r = await ask({ title: t('st.cloneVolTitle', { n: v.name }), input: { label: t('st.volName'), value: v.name.replace(/(\.[^.]+)?$/, '-copy$1') }, confirmLabel: t('st.cloneVol') });
    const name = r?.value?.trim();
    if (name) run(() => storageApi.cloneVolume(connId, pool.name, v.name, name), t('st.volCloned', { n: name }));
  }
  async function deleteVol(v) {
    if (await confirmAsk(t('st.deleteVolTitle', { n: v.name }), t('st.deleteVolMsg', { p: v.path }), { danger: true, confirmLabel: t('st.delete') }))
      run(() => storageApi.deleteVolume(connId, pool.name, v.name), t('st.volDeleted'));
  }
  const pct = (a, b) => (b ? Math.min(100, (a / b) * 100) : 0);
</script>

<section class="page">
  <header>
    <div>
      <h1>{t('st.title')}</h1>
      <p>{t('st.subtitle', { h: host?.hostname ?? connId })}</p>
    </div>
    <button class="btn primary" disabled={busy || !!newPool} onclick={() => (newPool = { name: '', path: '', kind: 'dir', host: '', export: '', device: '' })}><Plus size={16} /> {t('st.newPool')}</button>
  </header>

  {#if newPool}
    <div class="card form">
      <label>{t('st.poolName')}<input bind:value={newPool.name} placeholder="vms" /></label>
      <label>{t('st.poolKind')}<select bind:value={newPool.kind}>
        <option value="dir">{t('st.kindDir')}</option><option value="nfs">{t('st.kindNfs')}</option>
        <option value="lvm">{t('st.kindLvm')}</option><option value="iscsi">{t('st.kindIscsi')}</option><option value="zfs">{t('st.kindZfs')}</option>
      </select></label>
      {#if newPool.kind === 'nfs' || newPool.kind === 'iscsi'}
        <label>{newPool.kind === 'nfs' ? t('st.nfsHost') : t('st.iscsiHost')}<input bind:value={newPool.host} placeholder="192.168.1.5" /></label>
      {/if}
      {#if newPool.kind === 'nfs'}
        <label>{t('st.nfsExport')}<input bind:value={newPool.export} placeholder="/srv/vms" /></label>
      {:else if newPool.kind === 'zfs'}
        <label>{t('st.zpool')}<input bind:value={newPool.device} placeholder="tank" /></label>
      {:else if newPool.kind === 'lvm'}
        <label>{t('st.vgName')}<input bind:value={newPool.device} placeholder="vg0" /></label>
      {:else if newPool.kind === 'iscsi'}
        <label>{t('st.iqn')}<input bind:value={newPool.device} placeholder="iqn.2024-01.com.example:disk1" /></label>
      {/if}
      {#if newPool.kind === 'dir' || newPool.kind === 'nfs'}
        <label class="grow">{newPool.kind === 'nfs' ? t('st.nfsMount') : t('st.poolPath')}
          <div class="row"><input bind:value={newPool.path} placeholder={newPool.kind === 'nfs' ? '/mnt/nas' : '/srv/vms'} />
            {#if local && newPool.kind !== 'nfs'}<button class="btn" title={t('wiz.browse')} aria-label={t('wiz.browse')} onclick={browsePool}><FolderOpen size={15} /></button>{/if}</div>
        </label>
      {/if}
      <small>{t({ nfs: 'st.nfsHint', lvm: 'st.lvmHint', iscsi: 'st.iscsiHint', zfs: 'st.zfsHint' }[newPool.kind] ?? 'st.poolHint')}</small>
      <div class="fbtn">
        <button class="btn ghost sm" onclick={() => (newPool = null)}>{t('common.cancel')}</button>
        <button class="btn primary sm" disabled={busy || !newPool.name || !poolReady} onclick={createPool}>{t('st.create')}</button>
      </div>
    </div>
  {/if}

  <div class="cols">
    <div class="pools">
      {#each pools as p (p.name)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="card pool" class:on={p.name === sel} class:off={!p.active} onclick={() => (sel = p.name)}>
          <div class="ptop">
            <span class="ic"><Database size={16} /></span>
            <div class="pn"><b>{p.name}</b><small>{p.kind}{p.path ? ` · ${p.path}` : ''}</small></div>
            <span class="pill" class:ok={p.active}>{p.active ? t('st.active') : t('st.inactive')}</span>
          </div>
          {#if p.active}
            <div class="bar"><i style="width:{pct(p.allocation, p.capacity)}%" class:hot={pct(p.allocation, p.capacity) > 90}></i></div>
            <div class="pmeta"><span>{t('st.used', { u: gib(p.allocation), c: gib(p.capacity) })}</span><span>{t('st.vols', { n: p.volumes })}</span></div>
          {/if}
        </div>
      {/each}
    </div>

    {#if pool}
      <div class="card detail">
        <div class="dhead">
          <h3><HardDrive size={16} /> {t('st.volumes', { p: pool.name })}</h3>
          <div class="acts">
            {#if pool.active}
              <button class="btn ghost sm" disabled={busy} onclick={() => act(pool, 'refresh')} title={t('st.refresh')}><RefreshCw size={14} /></button>
              <button class="btn ghost sm" disabled={busy} onclick={() => act(pool, 'stop')}><Square size={14} /> {t('st.stop')}</button>
            {:else}
              <button class="btn sm" disabled={busy} onclick={() => act(pool, 'start')}><Play size={14} /> {t('st.start')}</button>
            {/if}
            <label class="mini"><input type="checkbox" checked={pool.autostart} disabled={busy}
              onchange={(e) => act(pool, e.currentTarget.checked ? 'autostart-on' : 'autostart-off')} /> {t('st.autostart')}</label>
            <button class="btn ghost sm danger" disabled={busy} onclick={() => removePool(pool)} title={t('st.removePool')}><Trash2 size={14} /></button>
          </div>
        </div>

        {#if !pool.active}
          <p class="empty">{t('st.inactiveHint')}</p>
        {:else}
          {#if vols.length > 8}
            <div class="search"><Search size={14} /><input bind:value={q} placeholder={t('pt.filter')} /></div>
          {/if}
          {#each shown as v (v.name)}
            <div class="vol">
              <span class="ic"><FileBox size={15} /></span>
              <div class="vn">
                <b title={v.path}>{v.name}</b>
                <small>{v.format ? `${v.format} · ` : ''}{gib(v.allocation)} / {gib(v.capacity)} · {v.used_by.length ? t('st.usedBy', { v: v.used_by.join(', ') }) : t('st.unused')}</small>
              </div>
              <button class="btn ghost sm" disabled={busy} title={t('st.download')} onclick={() => downloadVol(v)}><Download size={14} /></button>
              {#if pool.kind !== 'iscsi'}<!-- LUNs belong to the target: libvirt can neither copy into the pool nor delete them -->
              {#if pool.kind !== 'zfs'}<button class="btn ghost sm" disabled={busy} title={t('st.cloneVol')} onclick={() => cloneVol(v)}><Copy size={14} /></button>{/if}<!-- libvirt cannot copy zvols -->
              <button class="btn ghost sm danger" disabled={busy || v.used_by.length > 0} title={v.used_by.length ? t('st.inUse') : t('st.delete')} onclick={() => deleteVol(v)}><Trash2 size={14} /></button>
              {/if}
            </div>
          {:else}
            <p class="empty">{t('st.noVolumes')}</p>
          {/each}

          {#if newVol}
            <div class="vform">
              <label>{t('st.volName')}<input bind:value={newVol.name} /></label>
              <label>{t('st.volSize')}<input type="number" min="1" bind:value={newVol.size_gib} /></label>
              {#if pool.kind !== 'logical' && pool.kind !== 'zfs'}
                <label>{t('st.volFormat')}<select bind:value={newVol.format}>
                  <option value="qcow2">{t('st.qcow2')}</option><option value="raw">{t('st.raw')}</option>
                </select></label>
              {/if}
              <div class="fbtn">
                <button class="btn ghost sm" onclick={() => (newVol = null)}>{t('common.cancel')}</button>
                <button class="btn primary sm" disabled={busy || !newVol.name || !newVol.size_gib} onclick={createVol}>{t('st.create')}</button>
              </div>
            </div>
          {:else if pool.kind === 'iscsi'}
            <p class="empty">{t('st.iscsiVols')}</p>
          {:else}
            <button class="btn sm addvol" disabled={busy} onclick={() => (newVol = { name: pool.kind === 'logical' ? 'lv1' : pool.kind === 'zfs' ? 'zvol1' : 'disk.qcow2', size_gib: 20, format: 'qcow2' })}><Plus size={14} /> {t('st.newVolume')}</button>
            {#if pool.kind !== 'logical' && pool.kind !== 'zfs'}<button class="btn sm" disabled={busy} onclick={uploadVol}><Upload size={14} /> {t('st.upload')}</button>{/if}
            {#if xfer}<span class="xfer">{xfer.name} · {xfer.total ? Math.round((xfer.done / xfer.total) * 100) + '%' : '…'}</span>{/if}
          {/if}
        {/if}
      </div>
    {/if}
  </div>
</section>

<style>
  .xfer { font-size: 12.5px; color: var(--text-2); margin-left: 8px; }
  .page { padding: 28px 32px; display: flex; flex-direction: column; gap: 18px; height: 100%; overflow: auto; }
  header { display: flex; justify-content: space-between; align-items: flex-end; }
  h1 { margin: 0; font-size: 30px; font-weight: 650; letter-spacing: -.02em; }
  header p { margin: 6px 0 0; color: var(--text-3); }
  .cols { display: grid; grid-template-columns: minmax(280px, 360px) 1fr; gap: 16px; align-items: start; }
  .pools { display: flex; flex-direction: column; gap: 10px; }
  .pool { cursor: pointer; display: flex; flex-direction: column; gap: 10px; padding: 14px 16px; transition: border-color .15s; }
  .pool:hover { border-color: var(--border-strong); }
  .pool.on { border-color: color-mix(in srgb, var(--accent) 55%, var(--border)); }
  .pool.off { opacity: .7; }
  .ptop { display: flex; align-items: center; gap: 10px; }
  .ic { color: var(--text-2); display: flex; }
  .pn { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .pn b { font-size: 14px; } .pn small { font-size: 11.5px; color: var(--text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pill { font-size: 11px; padding: 2px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-3); }
  .pill.ok { color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent); }
  .bar { height: 6px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .bar i { display: block; height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent-2)); }
  .bar i.hot { background: var(--danger); }
  .pmeta { display: flex; justify-content: space-between; font-size: 11.5px; color: var(--text-3); }
  .dhead { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 10px; flex-wrap: wrap; }
  h3 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; }
  .acts { display: flex; align-items: center; gap: 6px; }
  .mini { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); margin: 0 6px; cursor: pointer; }
  .vol { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-top: 1px solid var(--border); }
  .vn { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .vn b { font-size: 13.5px; font-family: ui-monospace, monospace; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .vn small { font-size: 11.5px; color: var(--text-3); }
  .empty { color: var(--text-3); font-size: 13px; margin: 6px 0; }
  .addvol { margin-top: 10px; }
  .form { display: flex; flex-wrap: wrap; gap: 12px; align-items: end; }
  .form label, .vform label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  .form .grow { flex: 1; min-width: 260px; }
  .row { display: flex; gap: 8px; } .row input { flex: 1; }
  .form small { flex-basis: 100%; font-size: 11.5px; color: var(--text-3); }
  .fbtn { flex-basis: 100%; display: flex; justify-content: flex-end; gap: 8px; grid-column: 1 / -1; }
  .vform { display: grid; grid-template-columns: 1fr 120px 1fr; gap: 10px; align-items: end; margin-top: 10px; padding: 14px; border-radius: 12px; border: 1px dashed var(--border-strong); }
  .search { display: flex; align-items: center; gap: 8px; padding: 0 12px; margin-bottom: 6px; border-radius: 10px; background: var(--bg); border: 1px solid var(--border-strong); color: var(--text-3); }
  .search input { flex: 1; border: 0; background: none; padding: 8px 0; }
  select { background: var(--bg); color: var(--text); border: 1px solid var(--border-strong); border-radius: 10px; padding: 8px 10px; font: inherit; }
</style>
