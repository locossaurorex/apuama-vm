<script>
  import { t } from './i18n.svelte.js';
  import { ask, confirmAsk } from './dialog.svelte.js';
  import PassthroughCard from './PassthroughCard.svelte';
  import { untrack } from 'svelte';
  import { Cpu, MemoryStick, HardDrive, Disc, Network, ListOrdered, ChevronUp, ChevronDown, Plus, Trash2, Expand, Save, RotateCcw, Info, FolderOpen, FolderSync, Monitor, ShieldCheck, Volume2, Pencil, Usb } from '@lucide/svelte';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { hwApi, createApi } from './api.js';
  import { toast, friendlyError, fmtMem } from './store.svelte.js';

  let { connId, dom } = $props();
  let uuid = $derived(dom.uuid);
  let running = $derived(dom.state === 'running' || dom.state === 'paused');

  // a file by its name; a network disk whole, since its last part can be just the LUN number
  const diskName = (src) => (src.includes('://') ? src : src.split('/').pop());

  let hw = $state(null);
  let opts = $state(null);
  let busy = $state(false);

  // editable copies
  let vcpus = $state(1);
  let memMib = $state(1024);
  let boot = $state([]); // [{key, label, sub, on}]
  let bootMenu = $state(false);

  let cpuMode = $state('host-passthrough');
  let threads = $state(1);
  // an odd vCPU count cannot be split in 2 threads per core: falls back to 1
  let effThreads = $derived(vcpus % threads === 0 ? threads : 1);
  let resDirty = $derived(hw && (vcpus !== hw.vcpus || memMib !== hw.memory_mib || cpuMode !== (hw.cpu_mode ?? 'host-passthrough') || effThreads !== hw.cpu_threads));
  let bootDirty = $state(false);
  let video = $state('');
  let sound = $state('');
  let soundDirty = $derived(hw && sound !== hw.sound);
  let videoDirty = $derived(hw && hw.video && video !== hw.video);

  async function load() {
    try {
      hw = await hwApi.get(connId, uuid);
      vcpus = hw.vcpus;
      memMib = hw.memory_mib;
      cpuMode = hw.cpu_mode ?? 'host-passthrough';
      threads = hw.cpu_threads;
      bootMenu = hw.boot_menu;
      video = hw.video;
      sound = hw.sound;
      const items = [
        ...hw.disks.map((d) => ({ key: `disk:${d.target}`, kind: d.device, label: d.device === 'cdrom' ? 'media.cdrom' : d.device === 'floppy' ? 'media.floppy' : 'hw.disk', sub: `${d.target} · ${d.source ? diskName(d.source) : t('hw.empty')}`, order: d.boot_order })),
        ...hw.nics.map((n) => ({ key: `nic:${n.mac}`, kind: 'nic', label: 'hw.nicPxe', sub: `${n.source ?? n.kind} · ${n.mac}`, order: n.boot_order })),
      ];
      boot = [
        ...items.filter((i) => i.order).sort((a, b) => a.order - b.order).map((i) => ({ ...i, on: true })),
        ...items.filter((i) => !i.order).map((i) => ({ ...i, on: false })),
      ];
      bootDirty = false;
    } catch (e) {
      toast(friendlyError(String(e)));
    }
  }
  $effect(() => {
    uuid;
    running; // the live memory and the pending-restart flag depend on the VM state
    untrack(load);
    createApi.options(connId).then((o) => (opts = o)).catch(() => {});
  });

  async function run(fn, okMsg) {
    busy = true;
    try {
      await fn();
      if (okMsg) toast(okMsg, 'ok');
      await load();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = false;
    }
  }

  const nextBoot = () => (running ? t('hw.nextBootSuffix') : '');
  const saveRes = () => run(() => hwApi.setResources(connId, uuid, { vcpus, memory_mib: memMib, cpu_mode: cpuMode !== (hw.cpu_mode ?? 'host-passthrough') ? cpuMode : null, threads: effThreads !== hw.cpu_threads || (effThreads > 1 && vcpus !== hw.vcpus) ? effThreads : null }), t('hw.savedRes') + nextBoot());
  const saveVideo = () => run(() => hwApi.setVideo(connId, uuid, video), t('hw.savedVideo') + nextBoot());
  async function toggleExtra(k, box) {
    await run(() => hwApi.setExtra(connId, uuid, k, box.checked), t('hw.savedExtra') + nextBoot());
    box.checked = hw.extras.includes(k); // a refused change must not stay ticked
  }
  let online = $state(1);
  $effect(() => { if (hw) online = hw.vcpu_current; });
  const saveOnline = () => run(() => hwApi.setVcpuCurrent(connId, uuid, online), t('hw.onlineSaved'));
  let smb = $state({ manufacturer: '', product: '', version: '', serial: '' });
  $effect(() => { if (hw) smb = { ...hw.smbios }; });
  let smbDirty = $derived(hw && Object.keys(smb).some((k) => smb[k].trim() !== hw.smbios[k]));
  const saveSmbios = () => run(() => hwApi.setSmbios(connId, uuid, smb), t('hw.savedExtra'));
  let slots = $state(0);
  let hotMax = $state(0);
  let dimmMib = $state(512);
  $effect(() => { if (hw) { slots = hw.mem_slots; hotMax = hw.max_memory_mib || hw.memory_mib * 2; } });
  const saveHotplug = () => run(() => hwApi.setMaxMemory(connId, uuid, slots, hotMax), t('hw.savedRes') + nextBoot());
  const plugDimm = () => run(() => hwApi.addDimm(connId, uuid, dimmMib), t('hw.dimmAdded'));
  async function unplugDimm(mib) {
    if (!running || (await confirmAsk(t('hw.dimmTitle', { s: fmtMem(mib * 1024) }), t('hw.dimmMsg'), { danger: true, confirmLabel: t('common.remove') })))
      run(() => hwApi.removeDimm(connId, uuid, mib), t('hw.dimmRemoved'));
  }
  const HV = ['relaxed', 'vapic', 'spinlocks', 'vpindex', 'runtime', 'synic', 'stimer', 'reset', 'frequencies', 'tlbflush', 'ipi'];
  const HV_DEFAULT = ['relaxed', 'vapic', 'spinlocks', 'vpindex', 'synic', 'stimer'];
  const HV_DEPS = { stimer: 'synic', tlbflush: 'vpindex', ipi: 'vpindex' };
  let hvSel = $state([]);
  $effect(() => { if (hw) hvSel = [...hw.hyperv]; });
  let hvDirty = $derived(hw && hvSel.join() !== hw.hyperv.join());
  // keep the picks consistent: a flag brings what it needs; dropping that drops what depends on it
  function toggleHv(f, on) {
    let next = on ? [...hvSel, f, ...(HV_DEPS[f] ? [HV_DEPS[f]] : [])] : hvSel.filter((x) => x !== f);
    if (!on) next = next.filter((x) => HV_DEPS[x] !== f);
    hvSel = HV.filter((x) => next.includes(x));
  }
  const saveHv = () => run(() => hwApi.setHyperv(connId, uuid, hvSel), t('hw.savedExtra'));
  let numa = $state(1);
  $effect(() => { if (hw) numa = hw.numa_nodes; });
  const saveNuma = () => run(() => hwApi.setNuma(connId, uuid, numa), t('hw.savedRes') + nextBoot());
  let pins = $state([]);
  $effect(() => { if (hw) pins = [...hw.vcpu_pins]; });
  let pinsDirty = $derived(hw && pins.some((p, i) => p.trim() !== hw.vcpu_pins[i]));
  const savePins = () => run(() => hwApi.setVcpuPins(connId, uuid, pins.map((p) => p.trim())), t('hw.savedRes') + nextBoot());
  let cpuset = $state('');
  $effect(() => { if (hw) cpuset = hw.cpuset; });
  const saveCpuset = () => run(() => hwApi.setCpuset(connId, uuid, cpuset), t('hw.savedRes') + nextBoot());
  let balloon = $state(0);
  $effect(() => { if (hw?.balloon_mib != null) balloon = hw.balloon_mib; });
  const saveBalloon = () => run(() => hwApi.setBalloon(connId, uuid, balloon), t('hw.balloonSaved'));
  async function switchFirmware() {
    const toEfi = hw.firmware !== 'efi';
    if (await confirmAsk(t('hw.fwTitle', { to: toEfi ? 'UEFI' : 'BIOS' }), t('hw.fwMsg'), { danger: true, confirmLabel: t('hw.fwSwitch', { to: toEfi ? 'UEFI' : 'BIOS' }) }))
      run(() => hwApi.setFirmware(connId, uuid, toEfi), t('hw.fwSaved'));
  }
  const addTpm = () => run(() => hwApi.setTpm(connId, uuid, true), t('hw.tpmAdded') + nextBoot());
  async function removeTpm() {
    if (await confirmAsk(t('hw.tpmRemoveTitle'), t('hw.tpmRemoveBody'), { danger: true, confirmLabel: t('common.remove') }))
      run(() => hwApi.setTpm(connId, uuid, false), t('hw.tpmRemoved') + nextBoot());
  }
  const saveSound = () => run(() => hwApi.setSound(connId, uuid, sound), t('hw.savedSound') + nextBoot());
  // after a refused change the <select> would keep showing the refused value: put the saved one back
  async function pick(el, d, key, fn) {
    await fn();
    el.value = hw?.disks.find((x) => x.target === d.target)?.[key] ?? '';
  }
  const setCache = (d, mode) => run(() => hwApi.setDiskCache(connId, uuid, d.target, mode), t('hw.savedCache') + nextBoot());
  const setIo = (d, mode) => run(() => hwApi.setDiskIo(connId, uuid, d.target, mode), t('hw.savedIo') + nextBoot());
  const toggleTrim = (d) => run(() => hwApi.setDiskDiscard(connId, uuid, d.target, !d.discard), t('hw.savedTrim') + nextBoot());
  const saveBoot = () => run(() => hwApi.setBootOrder(connId, uuid, boot.filter((b) => b.on).map((b) => b.key), bootMenu), t('hw.savedBoot') + nextBoot());

  function move(i, delta) {
    const j = i + delta;
    if (j < 0 || j >= boot.length) return;
    [boot[i], boot[j]] = [boot[j], boot[i]];
    bootDirty = true;
  }

  // disks
  let newDisk = $state(null); // { size_gib, pool, bus }
  function startAddDisk() {
    const pool = opts?.pools.filter((p) => p.active).sort((a, b) => b.available_bytes - a.available_bytes)[0]?.name ?? 'default';
    newDisk = { size_gib: 20, pool, bus: 'virtio' };
  }
  let netDisk = $state(null); // { protocol, host, port, name, bus }
  const addNetDisk = () => run(async () => {
    const tg = await hwApi.addNetworkDisk(connId, uuid, { ...netDisk, port: netDisk.port ? Number(netDisk.port) : null });
    netDisk = null;
    return tg;
  }, t('hw.diskAdded'));
  const addDisk = () => run(async () => { const tg = await hwApi.addDisk(connId, uuid, newDisk); newDisk = null; return tg; }, t('hw.diskAdded'));
  async function resize(d) {
    const cur = Math.ceil(d.capacity_bytes / 2 ** 30);
    const r = await ask({ title: t('hw.expandTitle', { t: d.target }), message: t('hw.expandMsg', { n: cur }),
      input: { label: t('hw.newSize'), value: String(cur + 10), type: 'number', min: cur + 1 }, confirmLabel: t('hw.expand') });
    const n = parseInt(r?.value ?? '', 10);
    if (!n || n <= cur) return;
    run(() => hwApi.resizeDisk(connId, uuid, d.target, n),
      t('hw.expanded', { t: d.target, n }));
  }
  async function removeDisk(d) {
    const r = await ask({ title: t('hw.removeDiskTitle', { t: d.target }), message: d.source ?? '', danger: true, confirmLabel: t('common.remove'),
      checkbox: d.source ? { label: t('hw.deleteFile') } : undefined });
    if (!r) return;
    const del = r.checked;
    run(() => hwApi.removeDisk(connId, uuid, d.target, !!del), del ? t('hw.diskRemovedDeleted') : t('hw.diskRemovedKept'));
  }

  // nics
  let newNic = $state(null);
  function startAddNic() {
    editNic = null; newNic = { network: opts?.networks.find((n) => n.active)?.name ?? 'default', model: 'virtio' };
  }
  let editNic = $state(null);
  const startEditNic = (n) => { newNic = null; editNic = { mac: n.mac, network: n.source ?? 'default', model: n.model ?? 'virtio' }; };
  const saveNic = () => run(async () => { await hwApi.setNic(connId, uuid, editNic.mac, editNic.network, editNic.model); editNic = null; }, t('hw.nicSaved') + nextBoot());
  const addNic = () => run(async () => { await hwApi.addNic(connId, uuid, newNic); newNic = null; }, t('hw.nicAdded'));
  async function removeNic(n) {
    if (await confirmAsk(t('hw.removeNicTitle'), `${n.model ?? ''} ${n.mac} (${n.source ?? n.kind})`, { danger: true, confirmLabel: t('common.remove') }))
      run(() => hwApi.removeNic(connId, uuid, n.mac), t('hw.nicRemoved'));
  }
  const toggleLink = (n) => run(() => hwApi.setNicLink(connId, uuid, n.mac, !n.link_up), n.link_up ? t('hw.cableOff') + '.' : t('hw.cableOn') + '.');

  const pct = (d) => (d.capacity_bytes ? Math.min(100, (d.allocation_bytes / d.capacity_bytes) * 100) : 0);
  let maxMem = $derived(hw ? Math.floor(hw.host_memory_mib / 512) * 512 : 16384);
  // shared folders (virtiofs)
  let local = $derived(connId.split('://')[1]?.startsWith('/') ?? false);
  let newShare = $state(null); // { source, tag }
  async function pickFolder() {
    const d = await openDialog({ directory: true, multiple: false });
    if (d) {
      newShare.source = d;
      if (!newShare.tag) newShare.tag = d.split('/').filter(Boolean).pop()?.replace(/[^A-Za-z0-9._-]/g, '_').slice(0, 36) ?? '';
    }
  }
  const addShare = () => run(async () => { await hwApi.addShare(connId, uuid, newShare); newShare = null; }, t('hw.shareAdded') + nextBoot());
  async function removeShare(sh) {
    if (await confirmAsk(t('hw.removeShareTitle', { t: sh.tag }), sh.source, { danger: true, confirmLabel: t('common.remove') }))
      run(() => hwApi.removeShare(connId, uuid, sh.tag), t('hw.shareRemoved') + nextBoot());
  }
</script>

{#if hw}
  <div class="hw">
    {#if hw.pending_restart}
      <div class="notice"><Info size={15} /> {t('hw.pending')}</div>
    {/if}

    <section class="card">
      <header><h3><Cpu size={16} /> {t('hw.cpuMem')}</h3>
        <div class="chips">
          <span class="chip">{hw.firmware === 'efi' ? 'UEFI' : 'BIOS'}</span>
          <span class="chip">{hw.machine}</span>
          {#if hw.cpu_mode}<span class="chip">CPU {hw.cpu_mode}</span>{/if}
        </div>
      </header>
      <div class="grid2">
        <div class="res">
          <div class="rhead"><Cpu size={15} /> {t('hw.vcpus')} <b>{vcpus}</b></div>
          <input type="range" aria-label={t('hw.vcpus')} min="1" max={hw.host_cpus} bind:value={vcpus} />
          <small>{t('hw.hostCpus', { n: hw.host_cpus })}</small>
        </div>
        <div class="res">
          <div class="rhead"><MemoryStick size={15} /> {t('vm.memory')} <b>{fmtMem(memMib * 1024)}</b></div>
          <input type="range" aria-label={t('vm.memory')} min="512" max={maxMem} step="256" bind:value={memMib} />
          <small>{t('hw.hostMem', { v: fmtMem(hw.host_memory_mib * 1024) })}</small>
        </div>
      </div>
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.cpuMode')}</div>
        <select bind:value={cpuMode} disabled={busy}>
          {#if !['host-passthrough', 'host-model', 'maximum'].includes(cpuMode)}<option value={cpuMode}>{cpuMode}</option>{/if}
          <option value="host-passthrough">host-passthrough</option>
          <option value="host-model">host-model</option>
          <option value="maximum">maximum</option>
        </select>
        <small>{t('hw.cpuModeHint')}</small>
      </div>
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.threads')}</div>
        <select bind:value={threads} disabled={busy}>
          <option value={1}>1</option>
          <option value={2} disabled={vcpus % 2 !== 0}>2 (SMT)</option>
        </select>
        <small>{t('hw.threadsHint')}</small>
      </div>
      {#if hw.vcpus > 1}
        <div class="res modebox">
          <div class="rhead"><Cpu size={15} /> {t('hw.numa')}</div>
          <div class="row">
            <select aria-label={t('hw.numa')} bind:value={numa} disabled={busy}>
              {#each [1, 2, 3, 4, 6, 8].filter((n) => n <= hw.vcpus) as n}<option value={n}>{n === 1 ? t('hw.numaNone') : n}</option>{/each}
            </select>
            <button class="btn sm" disabled={busy || numa === hw.numa_nodes} onclick={saveNuma}><Save size={14} /> {t('common.save')}</button>
          </div>
          <small>{t('hw.numaHint')}</small>
        </div>
        <div class="res modebox">
          <div class="rhead"><Cpu size={15} /> {t('hw.online')} <span class="chip">{online} / {hw.vcpus}</span></div>
          <div class="row"><input type="range" aria-label={t('hw.online')} min="1" max={hw.vcpus} step="1" bind:value={online} disabled={busy} />
            <button class="btn sm" disabled={busy || online === hw.vcpu_current} onclick={saveOnline}><Save size={14} /> {running ? t('hw.balloonApply') : t('common.save')}</button></div>
          <small>{t('hw.onlineHint')}</small>
        </div>
      {/if}
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.pin')}</div>
        <div class="row"><input aria-label={t('hw.pin')} bind:value={cpuset} placeholder="0-3,8" disabled={busy} />
          <button class="btn sm" disabled={busy || cpuset.trim() === hw.cpuset} onclick={saveCpuset}><Save size={14} /> {t('common.save')}</button></div>
        <small>{t('hw.pinHint', { v: hw.host_cpus })}</small>
      </div>
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.pinEach')}</div>
        <div class="pins">
          {#each pins as _, i}
            <label>vCPU {i}<input bind:value={pins[i]} placeholder={t('hw.pinAny')} disabled={busy} /></label>
          {/each}
        </div>
        <div class="row"><button class="btn sm" disabled={busy || !pinsDirty} onclick={savePins}><Save size={14} /> {t('common.save')}</button></div>
        <small>{t('hw.pinEachHint')}</small>
      </div>
      <footer>
        {#if running && resDirty}<span class="warn">{t('hw.nextBoot')}</span>{/if}
        <button class="btn ghost sm" disabled={!resDirty || busy} onclick={() => { vcpus = hw.vcpus; memMib = hw.memory_mib; cpuMode = hw.cpu_mode ?? 'host-passthrough'; threads = hw.cpu_threads; }}><RotateCcw size={14} /> {t('common.undo')}</button>
        <button class="btn primary sm" disabled={!resDirty || busy} onclick={saveRes}><Save size={14} /> {t('common.save')}</button>
      </footer>
    </section>

    <section class="card">
      <header><h3><Monitor size={16} /> {t('hw.video')}</h3></header>
      <div class="res">
        <select bind:value={video} disabled={busy}>
          {#if !['virtio', 'qxl', 'vga', 'bochs'].includes(video)}<option value={video}>{video || '—'}</option>{/if}
          <option value="virtio">virtio</option>
          <option value="qxl">qxl</option>
          <option value="vga">vga</option>
          <option value="bochs">bochs</option>
        </select>
        <small>{t('hw.videoHint')}</small>
      </div>
      <footer>
        {#if running && videoDirty}<span class="warn">{t('hw.nextBoot')}</span>{/if}
        <button class="btn ghost sm" disabled={!videoDirty || busy} onclick={() => (video = hw.video)}><RotateCcw size={14} /> {t('common.undo')}</button>
        <button class="btn primary sm" disabled={!videoDirty || busy} onclick={saveVideo}><Save size={14} /> {t('common.save')}</button>
      </footer>
    </section>

    <section class="card">
      <header><h3><Volume2 size={16} /> {t('hw.sound')}</h3></header>
      <div class="res">
        <select bind:value={sound} disabled={busy}>
          {#if !['', 'ich9', 'ac97', 'ich6'].includes(sound)}<option value={sound}>{sound}</option>{/if}
          <option value="">{t('hw.soundNone')}</option>
          <option value="ich9">ich9 (HD Audio)</option>
          <option value="ich6">ich6 (HD Audio)</option>
          <option value="ac97">ac97</option>
        </select>
        <small>{t('hw.soundHint')}</small>
      </div>
      <footer>
        {#if running && soundDirty}<span class="warn">{t('hw.nextBoot')}</span>{/if}
        <button class="btn ghost sm" disabled={!soundDirty || busy} onclick={() => (sound = hw.sound)}><RotateCcw size={14} /> {t('common.undo')}</button>
        <button class="btn primary sm" disabled={!soundDirty || busy} onclick={saveSound}><Save size={14} /> {t('common.save')}</button>
      </footer>
    </section>

    <section class="card">
      <header><h3><MemoryStick size={16} /> {t('hw.hotplug')}</h3>{#if hw.mem_slots}<span class="chip">{hw.dimms.length} / {hw.mem_slots} · {fmtMem(hw.max_memory_mib * 1024)}</span>{/if}</header>
      <div class="row hp">
        <label>{t('hw.slots')}<input type="number" min="0" max="32" bind:value={slots} disabled={busy || running} /></label>
        <label>{t('hw.maxMem')} (MiB)<input type="number" min="256" step="128" bind:value={hotMax} disabled={busy || running || !slots} /></label>
        <button class="btn sm" disabled={busy || running || (slots === hw.mem_slots && (!slots || hotMax === hw.max_memory_mib))} onclick={saveHotplug}><Save size={14} /> {t('common.save')}</button>
      </div>
      {#if hw.mem_slots}
        {#each hw.dimms as d}
          <div class="row">
            <span style="flex: 1">DIMM · {fmtMem(d * 1024)}</span>
            <button class="btn ghost sm danger" disabled={busy} title={t('hw.removeDimm')} aria-label={t('hw.removeDimm')} onclick={() => unplugDimm(d)}><Trash2 size={14} /></button>
          </div>
        {/each}
        <div class="row hp">
          <label>{t('hw.dimmSize')} (MiB)<input type="number" min="128" step="128" bind:value={dimmMib} disabled={busy} /></label>
          <button class="btn primary sm" disabled={busy || hw.dimms.length >= hw.mem_slots} onclick={plugDimm}><Plus size={14} /> {t('hw.addDimm')}</button>
        </div>
      {/if}
      <small>{t('hw.hotplugHint')}</small>
    </section>

    {#if running && hw.balloon_mib != null}
      <section class="card">
        <header><h3><Cpu size={16} /> {t('hw.balloon')}</h3>
          <span class="chip">{fmtMem(balloon * 1024)} / {fmtMem(hw.memory_mib * 1024)}</span>
        </header>
        <input type="range" aria-label={t('hw.balloon')} min={Math.min(256, hw.memory_mib)} max={hw.memory_mib} step="128" bind:value={balloon} disabled={busy} />
        <small>{t('hw.balloonHint')}</small>
        <footer>
          <button class="btn primary sm" disabled={busy || balloon === hw.balloon_mib} onclick={saveBalloon}><Save size={14} /> {t('hw.balloonApply')}</button>
        </footer>
      </section>
    {/if}

    <section class="card">
      <header><h3><Cpu size={16} /> {t('hw.firmware')}</h3>
        <span class="chip">{hw.firmware === 'efi' ? 'UEFI' : 'BIOS'}</span>
      </header>
      <small>{t('hw.fwHint')}</small>
      <footer>
        <button class="btn ghost sm" disabled={busy || running} title={running ? t('hw.fwOff') : ''} onclick={switchFirmware}>{t('hw.fwSwitch', { to: hw.firmware === 'efi' ? 'BIOS' : 'UEFI' })}</button>
      </footer>
    </section>

    {#if hw.tpm || opts?.tpm}
      <section class="card">
        <header><h3><ShieldCheck size={16} /> {t('hw.tpm')}</h3>
          <span class="chip">{hw.tpm ? t('hw.tpmOn') : t('hw.tpmOff')}</span>
        </header>
        <small>{t('hw.tpmHint')}</small>
        <footer>
          {#if hw.tpm}
            <button class="btn ghost sm" disabled={busy} onclick={removeTpm}><Trash2 size={14} /> {t('common.remove')}</button>
          {:else}
            <button class="btn primary sm" disabled={busy} onclick={addTpm}><Plus size={14} /> {t('hw.tpmAdd')}</button>
          {/if}
        </footer>
      </section>
    {/if}

    {#if hw.direct_kernel}
      <section class="card">
        <header><h3><ListOrdered size={16} /> {t('hw.directKernel')}</h3></header>
        <small>{t('hw.directKernelHint', { k: hw.direct_kernel })}</small>
        <footer>
          <button class="btn primary sm" disabled={busy || running} title={running ? t('hw.fwOff') : ''} onclick={() => run(() => hwApi.clearDirectKernel(connId, uuid), t('hw.savedExtra'))}>{t('hw.clearKernel')}</button>
        </footer>
      </section>
    {/if}

    <section class="card">
      <header><h3><Cpu size={16} /> {t('hw.smbios')}</h3></header>
      <div class="form smbios">
        {#each ['manufacturer', 'product', 'version', 'serial'] as k}
          <label>{t('hw.smb.' + k)}<input bind:value={smb[k]} maxlength="64" disabled={busy} /></label>
        {/each}
      </div>
      <small>{t('hw.smbiosHint')}</small>
      <footer>
        <button class="btn ghost sm" disabled={!smbDirty || busy} onclick={() => (smb = { ...hw.smbios })}><RotateCcw size={14} /> {t('common.undo')}</button>
        <button class="btn primary sm" disabled={!smbDirty || busy} onclick={saveSmbios}><Save size={14} /> {t('common.save')}</button>
      </footer>
    </section>

    <section class="card">
      <header><h3><Cpu size={16} /> {t('hw.extras')}</h3></header>
      {#each [['tablet', 'hw.xTablet'], ['keyboard', 'hw.xKeyboard'], ['mouse', 'hw.xMouse'], ['rng', 'hw.xRng'], ['watchdog', 'hw.xWatchdog'], ['panic', 'hw.xPanic'], ['guest-agent', 'hw.xGuestAgent'], ['spice-agent', 'hw.xSpiceAgent']] as [k, label]}
        <label class="tg xrow">
          <input type="checkbox" checked={hw.extras.includes(k)} disabled={busy} onchange={(e) => toggleExtra(k, e.currentTarget)} /><span class="sw"></span>
          <div><b>{t(label)}</b><small>{t(label + 'Hint')}</small></div>
        </label>
      {/each}
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.hyperv')} <span class="chip">{hw.hyperv.length} / {HV.length}</span></div>
        <div class="hv">
          {#each HV as f}
            <label><input type="checkbox" checked={hvSel.includes(f)} disabled={busy || running} onchange={(e) => toggleHv(f, e.currentTarget.checked)} /> {f}</label>
          {/each}
        </div>
        <div class="row">
          <button class="btn sm" disabled={busy || running} onclick={() => (hvSel = [...HV_DEFAULT])}>{t('hw.hvRecommended')}</button>
          <button class="btn sm" disabled={busy || running} onclick={() => (hvSel = [])}>{t('hw.hvNone')}</button>
          <button class="btn primary sm" disabled={busy || running || !hvDirty} onclick={saveHv}><Save size={14} /> {t('common.save')}</button>
        </div>
        <small>{t('hw.hypervHint')}</small>
      </div>
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.onCrash')}</div>
        <select value={hw.on_crash} disabled={busy} onchange={(e) => run(() => hwApi.setOnCrash(connId, uuid, e.currentTarget.value), t('hw.savedExtra'))}>
          {#each ['destroy', 'restart', 'preserve', 'coredump-destroy', 'coredump-restart'] as a}<option value={a}>{t('hw.crash.' + a)}</option>{/each}
        </select>
        <small>{t('hw.onCrashHint')}</small>
      </div>
      <div class="res modebox">
        <div class="rhead"><Cpu size={15} /> {t('hw.clock')}</div>
        <select value={hw.clock} disabled={busy || running} title={running ? t('hw.fwOff') : ''} onchange={(e) => run(() => hwApi.setClock(connId, uuid, e.currentTarget.value), t('hw.clockSaved'))}>
          {#if !['utc', 'localtime'].includes(hw.clock)}<option value={hw.clock}>{hw.clock}</option>{/if}
          <option value="utc">{t('hw.clockUtc')}</option>
          <option value="localtime">{t('hw.clockLocal')}</option>
        </select>
        <small>{t('hw.clockHint')}</small>
      </div>
      <div class="res modebox">
        <div class="rhead"><Usb size={15} /> {t('hw.usbCtl')}</div>
        <select value={hw.usb} disabled={busy || running} title={running ? t('hw.fwOff') : ''} onchange={(e) => run(() => hwApi.setUsbController(connId, uuid, e.currentTarget.value), t('hw.usbSaved'))}>
          {#if !['qemu-xhci', 'nec-xhci', 'ich9-ehci1', 'none'].includes(hw.usb)}<option value={hw.usb}>{hw.usb}</option>{/if}
          <option value="qemu-xhci">USB 3 (qemu-xhci)</option>
          <option value="nec-xhci">USB 3 (nec-xhci)</option>
          <option value="ich9-ehci1">USB 2 (ich9-ehci1)</option>
          <option value="none">{t('hw.usbNone')}</option>
        </select>
        <small>{t('hw.usbHint')}</small>
      </div>
    </section>

    <section class="card">
      <header><h3><ListOrdered size={16} /> {t('hw.bootOrder')}</h3>
        <label class="mini"><input type="checkbox" bind:checked={bootMenu} onchange={() => (bootDirty = true)} /> {t('hw.bootMenu')}</label>
      </header>
      <ol class="boot">
        {#each boot as b, i (b.key)}
          <li class:off={!b.on}>
            <input type="checkbox" aria-label={t(b.label)} bind:checked={b.on} onchange={() => (bootDirty = true)} />
            <span class="idx">{b.on ? boot.slice(0, i + 1).filter((x) => x.on).length : '–'}</span>
            <span class="ic">{#if b.kind === 'cdrom'}<Disc size={15} />{:else if b.kind === 'nic'}<Network size={15} />{:else}<HardDrive size={15} />{/if}</span>
            <div class="bl"><b>{t(b.label)}</b><span>{b.sub}</span></div>
            <button class="icon" disabled={i === 0} onclick={() => move(i, -1)} title={t('hw.up')}><ChevronUp size={16} /></button>
            <button class="icon" disabled={i === boot.length - 1} onclick={() => move(i, 1)} title={t('hw.down')}><ChevronDown size={16} /></button>
          </li>
        {/each}
      </ol>
      <footer>
        <button class="btn ghost sm" disabled={!bootDirty || busy} onclick={load}><RotateCcw size={14} /> {t('common.undo')}</button>
        <button class="btn primary sm" disabled={!bootDirty || busy} onclick={saveBoot}><Save size={14} /> {t('common.save')}</button>
      </footer>
    </section>

    <section class="card">
      <header><h3><HardDrive size={16} /> {t('hw.disks')}</h3>
        <span class="hbtns">
          <button class="btn sm" disabled={busy || !!newDisk || !!netDisk} onclick={() => (netDisk = { protocol: 'nbd', host: '', port: '', name: '', bus: 'virtio' })}><Network size={14} /> {t('hw.netDisk')}</button>
          <button class="btn sm" disabled={busy || !!newDisk || !!netDisk} onclick={startAddDisk}><Plus size={14} /> {t('hw.addDisk')}</button>
        </span>
      </header>
      {#each hw.disks.filter((d) => d.device === 'disk') as d (d.target)}
        <div class="row">
          <div class="dev"><b>{d.target}</b><span>{d.bus.toUpperCase()} · {d.format ?? '?'}</span></div>
          <div class="fill">
            <div class="file" title={d.source}>{d.source ? diskName(d.source) : '—'}</div>
            {#if d.capacity_bytes}
              <div class="bar"><i style="width:{pct(d)}%"></i></div>
              <small>{t('hw.usedHost', { a: fmtMem(d.allocation_bytes / 1024), c: fmtMem(d.capacity_bytes / 1024) })}</small>
            {/if}
          </div>
          <select class="cache" title={t('hw.ioHint')} disabled={busy} value={d.io} onchange={(e) => pick(e.currentTarget, d, 'io', () => setIo(d, e.currentTarget.value))}>
            <option value="">{t('hw.ioDefault')}</option>
            {#each ['native', 'threads', 'io_uring'] as m}<option value={m}>{m}</option>{/each}
          </select>
          <select class="cache" title={t('hw.cacheHint')} disabled={busy} value={d.cache} onchange={(e) => pick(e.currentTarget, d, 'cache', () => setCache(d, e.currentTarget.value))}>
            <option value="">{t('hw.cacheDefault')}</option>
            {#each ['none', 'writeback', 'writethrough', 'directsync', 'unsafe'] as m}<option value={m}>{m}</option>{/each}
          </select>
          <label class="mini" title={t(d.bus === 'ide' ? 'hw.trimIde' : 'hw.trimHint')}><input type="checkbox" checked={d.discard} disabled={busy || d.bus === 'ide'} onchange={() => toggleTrim(d)} /> TRIM</label>
          <button class="btn ghost sm" disabled={busy || !d.capacity_bytes} onclick={() => resize(d)}><Expand size={14} /> {t('hw.expand')}</button>
          <button class="btn ghost sm danger" disabled={busy} onclick={() => removeDisk(d)} title={t('common.remove')}><Trash2 size={14} /></button>
        </div>
      {/each}
      {#if netDisk}
        <div class="form">
          <label>{t('hw.netProto')}<select bind:value={netDisk.protocol}><option value="nbd">NBD</option><option value="iscsi">iSCSI</option></select></label>
          <label>{t('hw.netHost')}<input bind:value={netDisk.host} placeholder="nas.lan" /></label>
          <label>{t('hw.netPort')}<input type="number" min="1" max="65535" bind:value={netDisk.port} placeholder={netDisk.protocol === 'nbd' ? '10809' : '3260'} /></label>
          <label>{netDisk.protocol === 'nbd' ? t('hw.netExport') : t('hw.netLun')}<input bind:value={netDisk.name} placeholder={netDisk.protocol === 'nbd' ? 'export' : 'iqn.2024-01.com.example:disk/1'} /></label>
          <label>{t('hw.bus')}<select bind:value={netDisk.bus}>
            <option value="virtio">{t('hw.busVirtio')}</option><option value="sata">{t('hw.busSata')}</option><option value="scsi">{t('hw.busScsi')}</option>
          </select></label>
          <small>{t('hw.netHint')}</small>
          <div class="fbtn">
            <button class="btn ghost sm" onclick={() => (netDisk = null)}>{t('common.cancel')}</button>
            <button class="btn primary sm" disabled={busy || !netDisk.host || (netDisk.protocol === 'iscsi' && !netDisk.name)} onclick={addNetDisk}>{t('hw.attach')}</button>
          </div>
        </div>
      {/if}
      {#if newDisk}
        <div class="form">
          <label>{t('hw.size')}<input type="number" min="1" bind:value={newDisk.size_gib} /></label>
          <label>{t('hw.pool')}<select bind:value={newDisk.pool}>
            {#each opts?.pools ?? [] as p}<option value={p.name} disabled={!p.active}>{p.name} — {t('hw.free', { v: fmtMem(p.available_bytes / 1024) })}</option>{/each}
          </select></label>
          <label>{t('hw.bus')}<select bind:value={newDisk.bus}>
            <option value="virtio">{t('hw.busVirtio')}</option><option value="sata">{t('hw.busSata')}</option><option value="scsi">{t('hw.busScsi')}</option>
          </select></label>
          <div class="fbtn">
            <button class="btn ghost sm" onclick={() => (newDisk = null)}>{t('common.cancel')}</button>
            <button class="btn primary sm" disabled={busy || !newDisk.size_gib} onclick={addDisk}>{t('hw.createAttach')}</button>
          </div>
        </div>
      {/if}
    </section>

    <section class="card">
      <header><h3><Network size={16} /> {t('hw.network')}</h3>
        <button class="btn sm" disabled={busy || !!newNic} onclick={startAddNic}><Plus size={14} /> {t('hw.addNic')}</button>
      </header>
      {#each hw.nics as n (n.mac)}
        <div class="row">
          <div class="dev"><b>{n.model ?? 'nic'}</b><span>{n.kind}</span></div>
          <div class="fill">
            <div class="file">{n.source ?? '—'}</div>
            <small class="mono">{n.mac}</small>
          </div>
          <label class="tg" title={n.link_up ? t('hw.cableOn') : t('hw.cableOff')}>
            <input type="checkbox" checked={n.link_up} disabled={busy} onchange={() => toggleLink(n)} /><span class="sw"></span>
            <span class="tl">{n.link_up ? t('hw.linkUp') : t('hw.linkDown')}</span>
          </label>
          {#if n.kind === 'network'}<button class="btn ghost sm" disabled={busy} onclick={() => startEditNic(n)} title={t('hw.editNic')}><Pencil size={14} /></button>{/if}
          <button class="btn ghost sm danger" disabled={busy} onclick={() => removeNic(n)} title={t('common.remove')}><Trash2 size={14} /></button>
        </div>
      {:else}
        <p class="empty">{t('hw.noNics')}</p>
      {/each}
      {#if editNic}
        <div class="form">
          <label>{t('hw.net')}<select bind:value={editNic.network}>
            {#each opts?.networks ?? [] as nw}<option value={nw.name} disabled={!nw.active && nw.name !== editNic.network}>{nw.name}{nw.active ? '' : t('hw.stopped')}</option>{/each}
          </select></label>
          <label>{t('hw.model')}<select bind:value={editNic.model}>
            <option value="virtio">{t('hw.nicVirtio')}</option><option value="e1000e">{t('hw.nicE1000')}</option><option value="e1000">e1000</option><option value="rtl8139">{t('hw.nicRtl')}</option>
          </select></label>
          <div class="fbtn">
            <button class="btn ghost sm" onclick={() => (editNic = null)}>{t('common.cancel')}</button>
            <button class="btn primary sm" disabled={busy} onclick={saveNic}>{t('common.save')}</button>
          </div>
        </div>
      {/if}
      {#if newNic}
        <div class="form">
          <label>{t('hw.net')}<select bind:value={newNic.network}>
            {#each opts?.networks ?? [] as nw}<option value={nw.name} disabled={!nw.active}>{nw.name}{nw.active ? '' : t('hw.stopped')}</option>{/each}
          </select></label>
          <label>{t('hw.model')}<select bind:value={newNic.model}>
            <option value="virtio">{t('hw.nicVirtio')}</option><option value="e1000e">{t('hw.nicE1000')}</option><option value="rtl8139">{t('hw.nicRtl')}</option>
          </select></label>
          <div class="fbtn">
            <button class="btn ghost sm" onclick={() => (newNic = null)}>{t('common.cancel')}</button>
            <button class="btn primary sm" disabled={busy} onclick={addNic}>{t('common.add')}</button>
          </div>
        </div>
      {/if}
    </section>

    <section class="card">
      <header><h3><FolderSync size={16} /> {t('hw.shares')}</h3>
        <button class="btn sm" disabled={busy || !!newShare} onclick={() => (newShare = { source: '', tag: '' })}><Plus size={14} /> {t('hw.addShare')}</button>
      </header>
      {#each hw.shares as sh (sh.tag)}
        <div class="row">
          <div class="dev"><b>{sh.tag}</b><span>virtiofs</span></div>
          <div class="fill"><div class="file" title={sh.source}>{sh.source}</div>
            <small class="mono">mount -t virtiofs {sh.tag} /mnt</small></div>
          <button class="btn ghost sm danger" disabled={busy} onclick={() => removeShare(sh)} title={t('common.remove')}><Trash2 size={14} /></button>
        </div>
      {:else}
        <p class="empty">{t('hw.noShares')}</p>
      {/each}
      {#if newShare}
        <div class="form">
          <label class="wide">{t('hw.shareFolder')}
            <div class="prow"><input bind:value={newShare.source} placeholder="/srv/data" />
              {#if local}<button class="btn" title={t('wiz.browse')} aria-label={t('wiz.browse')} onclick={pickFolder}><FolderOpen size={15} /></button>{/if}</div>
          </label>
          <label>{t('hw.shareTag')}<input bind:value={newShare.tag} placeholder="data" /></label>
          <div class="fbtn">
            <button class="btn ghost sm" onclick={() => (newShare = null)}>{t('common.cancel')}</button>
            <button class="btn primary sm" disabled={busy || !newShare.source || !newShare.tag} onclick={addShare}>{t('common.add')}</button>
          </div>
        </div>
        <small>{t('hw.shareHint')}</small>
      {/if}
    </section>

    <PassthroughCard {connId} {dom} />
  </div>
{/if}

<style>
  .hw { display: flex; flex-direction: column; gap: 16px; padding-bottom: 8px; }
  .notice { display: flex; align-items: center; gap: 8px; padding: 10px 14px; border-radius: 12px; font-size: 13px;
    background: color-mix(in srgb, var(--warn) 12%, transparent); color: var(--warn); }
  header { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 14px; }
  h3 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; }
  .chips { display: flex; gap: 6px; }
  .chip { font-size: 11px; padding: 3px 8px; border-radius: 99px; background: var(--surface-2); color: var(--text-2); }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 14px; }
  .modebox { margin-top: 14px; }
  .res { display: flex; flex-direction: column; gap: 8px; padding: 14px; border-radius: 12px; background: var(--surface-2); }
  .rhead { display: flex; align-items: center; gap: 8px; font-size: 13.5px; color: var(--text-2); }
  .rhead b { margin-left: auto; color: var(--text); font-size: 15px; }
  input[type=range] { width: 100%; accent-color: var(--accent); }
  small { font-size: 11.5px; color: var(--text-3); }
  footer { display: flex; justify-content: flex-end; align-items: center; gap: 8px; margin-top: 14px; }
  .warn { font-size: 12px; color: var(--warn); margin-right: auto; }
  .cache { width: 130px; font-size: 12.5px; padding: 4px 6px; }
  .mini { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--text-2); cursor: pointer; }
  .boot { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .boot li { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: 10px; background: var(--surface-2); }
  .boot li.off { opacity: .55; }
  .idx { width: 18px; text-align: center; font-weight: 600; color: var(--accent); font-size: 13px; }
  .ic { color: var(--text-2); display: flex; }
  .bl { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .bl b { font-size: 13.5px; } .bl span { font-size: 11.5px; color: var(--text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .icon { background: none; border: 0; color: var(--text-2); cursor: pointer; padding: 4px; border-radius: 6px; display: flex; }
  .icon:hover:not(:disabled) { background: var(--surface-3); color: var(--text); }
  .icon:disabled { opacity: .3; cursor: default; }
  .row { display: flex; align-items: center; gap: 14px; padding: 12px 0; border-top: 1px solid var(--border); }
  .row:first-of-type { border-top: 0; }
  .dev { width: 90px; display: flex; flex-direction: column; }
  .dev b { font-size: 13.5px; font-family: ui-monospace, monospace; } .dev span { font-size: 11px; color: var(--text-3); }
  .fill { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 5px; }
  .file { font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mono { font-family: ui-monospace, monospace; }
  .bar { height: 5px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .bar i { display: block; height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent-2)); }
  .form { display: grid; grid-template-columns: 140px 1fr 1fr; gap: 10px; align-items: end; margin-top: 10px; padding: 14px; border-radius: 12px;
    border: 1px dashed var(--border-strong); }
  .form label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  .form .wide { grid-column: span 2; }
  .prow { display: flex; gap: 8px; } .prow input { flex: 1; }
  .fbtn { grid-column: 1 / -1; display: flex; justify-content: flex-end; gap: 8px; }
  select { background: var(--bg); color: var(--text); border: 1px solid var(--border-strong); border-radius: 10px; padding: 8px 10px; font: inherit; }
  .xrow { padding: 8px 0; }
  .xrow div { display: flex; flex-direction: column; gap: 2px; }
  .tg { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .tg input { display: none; }
  .tl { font-size: 12px; color: var(--text-2); width: 86px; }
  .sw { width: 34px; height: 20px; border-radius: 99px; background: var(--surface-3); position: relative; flex-shrink: 0; transition: .2s; }
  .sw::before { content: ''; position: absolute; width: 14px; height: 14px; top: 3px; left: 3px; border-radius: 50%; background: #fff; transition: .2s; }
  .tg input:checked + .sw { background: var(--ok); }
  .tg input:checked + .sw::before { transform: translateX(14px); }
  .empty { color: var(--text-3); font-size: 13px; margin: 0; }
  .hbtns { display: flex; gap: 8px; }
  .smbios { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .hv { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px 12px; font-size: 13px; }
  .hv label { display: flex; align-items: center; gap: 6px; }
  .hp { align-items: flex-end; }
  .hp label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--text-2); }
  .pins { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; max-height: 220px; overflow: auto; }
  .pins label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--text-2); }
</style>
