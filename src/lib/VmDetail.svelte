<script>
  import { t } from './i18n.svelte.js';
  import { ask } from './dialog.svelte.js';
  import { Cpu, MemoryStick, Monitor, FileCode, LayoutGrid, Trash2, ServerCog, History, Copy, Send, HardDrive, Network, Pencil, SquareTerminal } from '@lucide/svelte';
  import { app, fmtMem, fmtRate, act, refresh, toast, friendlyError } from './store.svelte.js';
  import { api } from './api.js';
  import Sparkline from './Sparkline.svelte';
  import StatePill from './StatePill.svelte';
  import Actions from './Actions.svelte';
  import Console from './Console.svelte';
  import XmlEditor from './XmlEditor.svelte';
  import MediaCard from './MediaCard.svelte';
  import GuestCard from './GuestCard.svelte';
  import HardwareTab from './HardwareTab.svelte';
  import SerialConsole from './SerialConsole.svelte';
  import SnapshotsTab from './SnapshotsTab.svelte';
  import MigrateDialog from './MigrateDialog.svelte';
  let { connId, dom } = $props();
  let migrating = $state(false);

  // free-text notes (libvirt <description>); saved when the field loses focus
  let notes = $state('');
  let notesOrig = $state('');
  $effect(() => {
    const cid = connId, uuid = dom.uuid;
    notes = notesOrig = '';
    api.getDescription(cid, uuid).then((v) => { if (dom.uuid === uuid) notes = notesOrig = v; }).catch(() => {});
  });
  async function saveNotes() {
    if (notes === notesOrig) return;
    try {
      await api.setDescription(connId, dom.uuid, notes);
      notesOrig = notes;
    } catch (e) {
      toast(friendlyError(String(e)));
    }
  }

  let io = $derived(dom.io_bps ?? [0, 0, 0, 0]);
  let hist = $derived(app.history[`${connId}|${dom.uuid}`] ?? { cpu: [], mem: [], disk: [], net: [] });
  let host = $derived(app.hosts.find((h) => h.id === connId));
  let on = $derived(dom.state === 'running');
  let memUsed = $derived(dom.used_mem_kib ?? dom.mem_kib);

  const tabs = [['overview', 'tab.overview', LayoutGrid], ['console', 'tab.console', Monitor], ['serial', 'tab.serial', SquareTerminal], ['hardware', 'tab.hardware', ServerCog], ['snapshots', 'tab.snapshots', History], ['xml', 'tab.xml', FileCode]];

  async function undefine() {
    const r = await ask({ title: t('vm.removeTitle', { name: dom.name }), message: t('vm.removeMsg'), danger: true,
      confirmLabel: t('vm.remove'), checkbox: { label: t('vm.deleteDisks') } });
    if (!r) return;
    // props go undefined once the selection is cleared: keep our own copy
    const cid = connId;
    try {
      const kept = await api.deleteVm(cid, dom.uuid, r.checked);
      await refresh(cid);
      app.selected = null;
      toast(kept.length ? t('vm.removedKept', { v: kept.join('\n') }) : t('vm.removed'), kept.length ? 'error' : 'ok');
    } catch (e) {
      toast(friendlyError(String(e)));
    }
  }

  async function renameVm() {
    const r = await ask({ title: t('vm.renameTitle'), input: { label: t('wiz.name'), value: dom.name }, confirmLabel: t('vm.rename') });
    const name = r?.value?.trim();
    if (!name || name === dom.name) return;
    try {
      await api.renameVm(connId, dom.uuid, name);
      await refresh(connId);
      toast(t('vm.renamed', { n: name }), 'ok');
    } catch (e) {
      toast(friendlyError(String(e)));
    }
  }

  async function cloneVm() {
    const r = await ask({ title: t('vm.cloneTitle', { name: dom.name }), message: t('vm.cloneMsg'),
      input: { label: t('vm.cloneName'), value: `${dom.name}-clone` }, confirmLabel: t('vm.clone') });
    if (!r?.value) return;
    const name = r.value.trim();
    app.busy[dom.uuid] = 'clone';
    try {
      const uuid = await api.cloneVm(connId, dom.uuid, name);
      await refresh(connId);
      app.selected = { connId, uuid };
      app.tab = 'overview';
      toast(t('vm.cloned', { n: name }), 'ok');
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      delete app.busy[dom.uuid];
    }
  }
</script>

<section class="detail">
  <header>
    <div>
      <div class="crumb">{host?.hostname ?? connId}</div>
      <h1>{dom.name}
        {#if dom.state === 'shutoff'}<button class="icon rename" title={t('vm.rename')} aria-label={t('vm.rename')} onclick={renameVm}><Pencil size={16} /></button>{/if}
      </h1>
      <StatePill state={dom.state} />
    </div>
    <Actions {connId} {dom} />
  </header>

  <nav class="tabs">
    {#each tabs as [k, label, Icon]}
      <button class:on={app.tab === k} onclick={() => (app.tab = k)}><Icon size={15} /> {t(label)}</button>
    {/each}
  </nav>

  <div class="body">
    {#if app.tab === 'overview'}
      <div class="cards">
        <div class="card stat">
          <div class="head"><Cpu size={16} /> {t('vm.cpu')} <span class="val">{on ? dom.cpu_pct.toFixed(1) : '—'}<small>%</small></span></div>
          <Sparkline values={hist.cpu} color="var(--accent)" height={90} />
          <div class="sub">{t('vm.vcpu', { n: dom.vcpus })}</div>
        </div>
        <div class="card stat">
          <div class="head"><MemoryStick size={16} /> {t('vm.memory')}
            <span class="val">{on ? fmtMem(memUsed) : '—'}</span></div>
          <Sparkline values={hist.mem} color="var(--accent-2)" height={90} />
          <div class="sub">{t('vm.allocated', { v: fmtMem(dom.max_mem_kib) })}{dom.used_mem_kib == null && on ? t('vm.balloonHint') : ''}</div>
        </div>
        <div class="card stat">
          <div class="head"><HardDrive size={16} /> {t('vm.diskIo')}
            <span class="val">{on ? fmtRate(io[0] + io[1]) : '—'}</span></div>
          <Sparkline values={hist.disk ?? []} max={Math.max(1, ...(hist.disk ?? []))} color="var(--warn)" height={90} />
          <div class="sub">{t('vm.readWrite', { r: fmtRate(io[0]), w: fmtRate(io[1]) })}</div>
        </div>
        <div class="card stat">
          <div class="head"><Network size={16} /> {t('vm.netIo')}
            <span class="val">{on ? fmtRate(io[2] + io[3]) : '—'}</span></div>
          <Sparkline values={hist.net ?? []} max={Math.max(1, ...(hist.net ?? []))} color="var(--ok)" height={90} />
          <div class="sub">{t('vm.rxTx', { r: fmtRate(io[2]), w: fmtRate(io[3]) })}</div>
        </div>
      </div>

      <GuestCard {connId} {dom} />

      <div class="card info">
        <h3>{t('vm.details')}</h3>
        <dl>
          <dt>UUID</dt><dd class="mono">{dom.uuid}</dd>
          <dt>vCPUs</dt><dd>{dom.vcpus}</dd>
          <dt>{t('vm.maxMemory')}</dt><dd>{fmtMem(dom.max_mem_kib)}</dd>
          <dt>{t('vm.persistent')}</dt><dd>{dom.persistent ? t('common.yes') : t('vm.transient')}</dd>
          <dt>{t('vm.autostart')}</dt>
          <dd><label class="switch"><input type="checkbox" checked={dom.autostart}
            onchange={(e) => act(connId, dom.uuid, e.currentTarget.checked ? 'autostart-on' : 'autostart-off')} /><span></span></label></dd>
        </dl>
        <label class="notes">{t('vm.notes')}
          <textarea rows="3" bind:value={notes} onblur={saveNotes} placeholder={t('vm.notesHint')}></textarea>
        </label>
      </div>

      <MediaCard {connId} {dom} />

      {#if dom.state === 'shutoff'}
        <div class="danger-zone">
          {#if app.hosts.length > 1}
            <button class="btn ghost" disabled={!!app.busy[dom.uuid]} onclick={() => (migrating = true)}><Send size={15} /> {t('vm.migrate')}</button>
          {/if}
          <button class="btn ghost" disabled={!!app.busy[dom.uuid]} onclick={cloneVm}><Copy size={15} /> {app.busy[dom.uuid] === 'clone' ? t('vm.cloning') : t('vm.clone')}</button>
          <button class="btn danger ghost" disabled={!!app.busy[dom.uuid]} onclick={undefine}><Trash2 size={15} /> {t('vm.remove')}</button>
        </div>
      {/if}
    {:else if app.tab === 'console'}
      <Console {connId} {dom} />
    {:else if app.tab === 'serial'}
      <SerialConsole {connId} {dom} />
    {:else if app.tab === 'hardware'}
      <HardwareTab {connId} {dom} />
    {:else if app.tab === 'snapshots'}
      <SnapshotsTab {connId} {dom} />
    {:else}
      <XmlEditor {connId} {dom} />
    {/if}
  </div>
</section>

{#if migrating}<MigrateDialog {connId} {dom} onclose={() => (migrating = false)} />{/if}

<style>
  .detail { display: flex; flex-direction: column; height: 100%; padding: 28px 32px; gap: 20px; }
  header { display: flex; justify-content: space-between; align-items: flex-end; gap: 16px; }
  .crumb { font-size: 12px; color: var(--text-3); text-transform: uppercase; letter-spacing: .08em; }
  .rename { background: none; border: 0; color: var(--text-3); cursor: pointer; padding: 4px; border-radius: 8px; vertical-align: middle; }
  .rename:hover { color: var(--text); background: var(--surface-2); }
  h1 { margin: 4px 0 10px; font-size: 30px; font-weight: 650; letter-spacing: -.02em; }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--border); }
  .tabs button { display: flex; align-items: center; gap: 7px; background: none; border: 0; color: var(--text-2);
    padding: 10px 14px; font: inherit; font-size: 14px; cursor: pointer; border-bottom: 2px solid transparent; margin-bottom: -1px; }
  .tabs button:hover { color: var(--text); }
  .tabs button.on { color: var(--text); border-color: var(--accent); }
  .body { flex: 1; min-height: 0; overflow: auto; display: flex; flex-direction: column; gap: 16px; }
  .cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(420px, 1fr)); gap: 16px; }
  .stat .head { display: flex; align-items: center; gap: 8px; color: var(--text-2); font-size: 14px; margin-bottom: 14px; }
  .stat .val { margin-left: auto; font-size: 26px; color: var(--text); font-weight: 600; letter-spacing: -.02em; }
  .stat .val small { font-size: 14px; color: var(--text-3); margin-left: 2px; }
  .stat .sub { margin-top: 10px; font-size: 12px; color: var(--text-3); }
  .info h3 { margin: 0 0 14px; font-size: 15px; }
  dl { display: grid; grid-template-columns: 180px 1fr; gap: 12px 16px; margin: 0; font-size: 14px; }
  dt { color: var(--text-3); } dd { margin: 0; }
  .notes { display: flex; flex-direction: column; gap: 6px; margin-top: 16px; font-size: 14px; color: var(--text-3); }
  .notes textarea { resize: vertical; background: var(--bg); color: var(--text); border: 1px solid var(--border-strong); border-radius: 10px; padding: 8px 10px; font: inherit; }
  .mono { font-family: ui-monospace, monospace; font-size: 12.5px; }
  .danger-zone { display: flex; justify-content: flex-end; gap: 8px; }
  .switch { position: relative; display: inline-block; width: 38px; height: 22px; }
  .switch input { opacity: 0; width: 0; height: 0; }
  .switch span { position: absolute; inset: 0; background: var(--surface-3); border-radius: 99px; cursor: pointer; transition: .2s; }
  .switch span::before { content: ''; position: absolute; width: 16px; height: 16px; left: 3px; top: 3px; background: #fff; border-radius: 50%; transition: .2s; }
  .switch input:checked + span { background: var(--accent); }
  .switch input:checked + span::before { transform: translateX(16px); }
</style>
