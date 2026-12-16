<script>
  import { t } from './i18n.svelte.js';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { Disc, HardDrive, FolderOpen, Download, Cpu, MemoryStick, Check, ChevronLeft, ChevronRight, ShieldCheck, Sparkles, Network } from '@lucide/svelte';
  import { listen } from '@tauri-apps/api/event';
  import { createApi } from './api.js';
  import { app, refresh, toast, friendlyError, fmtMem } from './store.svelte.js';
  import { OS_PROFILES, detectOs, suggestName } from './osProfiles.js';
  const osLabel = (p) => (p.labelKey ? t(p.labelKey) : p.label);

  let { connId, onclose } = $props();

  let opts = $state(null);
  let step = $state(0);
  let busy = $state(false);

  // step 0 — source
  let source = $state('iso'); // iso | disk
  let path = $state('');
  let profile = $state(OS_PROFILES[0]);
  let match = $state(null);
  let detected = $state(false);
  // step 1 — resources
  let vcpus = $state(2);
  let memMib = $state(4096);
  let diskGib = $state(30);
  let pool = $state('default');
  // ISO download
  let catalog = $state([]);
  let isoId = $state('');
  let kUrl = $state('');
  let iUrl = $state('');
  let kCmd = $state('');
  let dlUrl = $state('');
  let dlSum = $state('');
  let dl = $state(null); // { done, total } while downloading
  // step 2 — finish
  let name = $state('');
  let nameTouched = $state(false);
  let network = $state('default');
  let efi = $state(true);
  let tpm = $state(false);
  let vnc = $state(false);
  let start = $state(true);

  const steps = ['wiz.stepSource', 'wiz.stepResources', 'wiz.stepFinish'];
  let taken = $derived(new Set((app.domains[connId] ?? []).map((d) => d.name)));
  let poolInfo = $derived(opts?.pools.find((p) => p.name === pool));
  let maxMem = $derived(opts ? Math.max(1024, Math.floor((opts.host_memory_mib * 0.9) / 512) * 512) : 16384);

  $effect(() => {
    createApi.options(connId).then((o) => {
      opts = o;
      // pick the active pool with the most free space
      pool = o.pools.filter((p) => p.active).sort((a, b) => b.available_bytes - a.available_bytes)[0]?.name ?? '';
      network = o.networks.find((n) => n.name === 'default' && n.active)?.name ?? o.networks.find((n) => n.active)?.name ?? '';
      if (!o.emulator) toast(t('wiz.noQemu'));
    }).catch((e) => toast(friendlyError(String(e))));
  });

  function applyProfile(p, m = null) {
    profile = p;
    match = m;
    vcpus = Math.min(p.cpus, opts?.host_cpus ?? p.cpus);
    memMib = Math.min(p.mem, maxMem);
    diskGib = p.disk;
    efi = p.efi && (opts?.efi ?? true);
    tpm = !!p.tpm && (opts?.tpm ?? false);
    if (!nameTouched) name = suggestName(p, m, taken);
  }

  $effect(() => {
    createApi.isoCatalog().then((c) => { catalog = c; isoId = c[0]?.id ?? ''; });
    const un = listen('iso-progress', (ev) => { if (dl && (ev.payload.id === isoId || ev.payload.id === dlUrl.split(/[?#]/)[0].split('/').pop())) dl = { done: ev.payload.done, total: ev.payload.total }; });
    return () => un.then((f) => f());
  });

  async function downloadIso() {
    dl = { done: 0, total: 0 };
    try {
      path = await createApi.downloadIso(connId, pool, isoId);
      onPath();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      dl = null;
    }
  }

  async function downloadUrl() {
    dl = { done: 0, total: 0 };
    try {
      path = await createApi.downloadIsoUrl(connId, pool, dlUrl.trim(), dlSum.trim() || null);
      onPath();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      dl = null;
    }
  }

  function onPath() {
    const d = detectOs(path);
    detected = !!d;
    if (d) applyProfile(d.profile, d.m);
  }

  async function browse() {
    const sel = await openDialog({
      multiple: false,
      filters: source === 'iso'
        ? [{ name: t('wiz.isoFilter'), extensions: ['iso'] }]
        : [{ name: t('wiz.diskFilter'), extensions: ['qcow2', 'img', 'raw', 'vmdk', 'vdi'] }],
    });
    if (sel) { path = sel; onPath(); }
  }

  let canNext = $derived(
    step === 0 ? source === 'pxe' || (source === 'kernel' ? /^https:\/\//.test(kUrl.trim()) : path.trim().length > 0) :
    step === 1 ? vcpus > 0 && memMib >= 256 && (source === 'disk' || (diskGib > 0 && !!pool)) :
    /^[A-Za-z0-9._-]{1,64}$/.test(name) && !taken.has(name) && !!opts?.emulator && (source !== 'pxe' || !!network) && (source !== 'kernel' || !!pool)
  );

  async function create() {
    busy = true;
    try {
      let kernel = null;
      if (source === 'kernel') {
        dl = { done: 0, total: 0 };
        const kp = await createApi.downloadBootFile(connId, pool, 'kernel', kUrl.trim());
        const ip = iUrl.trim() ? await createApi.downloadBootFile(connId, pool, 'initrd', iUrl.trim()) : null;
        dl = null;
        kernel = { kernel: kp, initrd: ip, cmdline: kCmd };
      }
      const spec = {
        name, family: profile.family, osinfo: profile.osinfo(match),
        vcpus, memory_mib: memMib,
        disk_gib: source !== 'disk' ? diskGib : null,
        existing_disk: source === 'disk' ? path : null,
        pool, iso: source === 'iso' ? path : null,
        network: network || null, efi, tpm, start, vnc, pxe: source === 'pxe', kernel,
      };
      const uuid = await createApi.create(connId, spec);
      await refresh(connId);
      app.selected = { connId, uuid };
      app.hostView = null;
      app.tab = start ? 'console' : 'overview';
      toast(t('wiz.created', { n: name }), 'ok');
      onclose();
    } catch (e) {
      toast(friendlyError(String(e)));
    } finally {
      busy = false;
    }
  }

  // first profile defaults once options arrive
  $effect(() => { if (opts && !path) applyProfile(profile); });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && !busy && onclose()}>
  <div class="wizard">
    <aside>
      <div class="title"><Sparkles size={18} /> {t('wiz.title')}</div>
      <ol>
        {#each steps as s, i}
          <li class:on={i === step} class:done={i < step}>
            <span class="dot">{#if i < step}<Check size={12} />{:else}{i + 1}{/if}</span>{t(s)}
          </li>
        {/each}
      </ol>
      <div class="hostline">{app.hosts.find((h) => h.id === connId)?.hostname ?? connId}</div>
    </aside>

    <section class="content">
      {#if step === 0}
        <h2>{t('wiz.whereFrom')}</h2>
        <div class="choices">
          <button class="choice" class:on={source === 'iso'} onclick={() => { source = 'iso'; path = ''; detected = false; }}>
            <Disc size={22} /><b>{t('wiz.iso')}</b><span>{t('wiz.isoHint')}</span>
          </button>
          <button class="choice" class:on={source === 'pxe'} onclick={() => { source = 'pxe'; path = ''; detected = false; }}>
            <Network size={22} /><b>{t('wiz.pxe')}</b><span>{t('wiz.pxeHint')}</span>
          </button>
          <button class="choice" class:on={source === 'kernel'} onclick={() => { source = 'kernel'; path = ''; detected = false; }}>
            <Download size={22} /><b>{t('wiz.kernel')}</b><span>{t('wiz.kernelHint')}</span>
          </button>
          <button class="choice" class:on={source === 'disk'} onclick={() => { source = 'disk'; path = ''; detected = false; }}>
            <HardDrive size={22} /><b>{t('wiz.import')}</b><span>{t('wiz.importHint')}</span>
          </button>
        </div>

        {#if source === 'kernel'}
          <label class="field">{t('wiz.kernelUrl')}<input bind:value={kUrl} placeholder="https://deb.example.org/…/netboot/debian-installer/amd64/linux" /></label>
          <label class="field">{t('wiz.initrdUrl')}<input bind:value={iUrl} placeholder="https://deb.example.org/…/netboot/debian-installer/amd64/initrd.gz" /></label>
          <label class="field">{t('wiz.cmdline')}<input bind:value={kCmd} placeholder="console=ttyS0,115200" /></label>
          <small>{t('wiz.kernelNote', { p: pool })}</small>
        {:else if source !== 'pxe'}<label class="field">{source === 'iso' ? t('wiz.isoFile') : t('wiz.diskFile')}
          <div class="pathrow">
            <input bind:value={path} oninput={onPath} placeholder={source === 'iso' ? '/path/to/system.iso' : '/path/to/disk.qcow2'} />
            {#if opts?.local}<button class="btn" onclick={browse}><FolderOpen size={15} /> {t('wiz.browse')}</button>{/if}
          </div>
          {#if opts && !opts.local}<small>{t('wiz.remotePath')}</small>{/if}
        </label>{:else}<p class="pxe">{t('wiz.pxeNote')}</p>{/if}

        {#if source === 'iso'}
          <div class="dl">
            <span class="lbl">{t('wiz.fromUrl')}</span>
            <div class="pathrow">
              <input aria-label={t('wiz.fromUrl')} bind:value={dlUrl} placeholder="https://mirror.example.org/distro.iso" disabled={!!dl} />
              <input aria-label={t('wiz.sha256')} bind:value={dlSum} placeholder={t('wiz.sha256')} disabled={!!dl} class="sum" />
              <button class="btn" disabled={!!dl || !pool || !dlUrl.trim()} onclick={downloadUrl}><Download size={15} /> {t('wiz.download')}</button>
            </div>
            <small>{t('wiz.urlHint')}</small>
          </div>
        {/if}
        {#if source === 'iso' && catalog.length}
          <div class="dl">
            <span class="lbl">{t('wiz.orDownload')}</span>
            <div class="pathrow">
              <select bind:value={isoId} disabled={!!dl}>
                {#each catalog as c}<option value={c.id}>{c.label}</option>{/each}
              </select>
              <button class="btn" disabled={!!dl || !pool} onclick={downloadIso}><Download size={15} /> {t('wiz.download')}</button>
            </div>
            {#if dl}
              <div class="bar"><i style="width:{dl.total ? (dl.done / dl.total) * 100 : 0}%"></i></div>
              <small>{dl.total ? t('wiz.downloading', { d: fmtMem(dl.done / 1024), t: fmtMem(dl.total / 1024), p: pool }) : t('wiz.dlStarting')}</small>
            {:else}
              <small>{t('wiz.dlHint', { p: pool })}</small>
            {/if}
          </div>
        {/if}

        <div class="field">
          <span class="lbl">{t('wiz.os')} {#if detected}<em class="det">{t('wiz.detected')}</em>{/if}</span>
          <div class="osgrid">
            {#each OS_PROFILES as p}
              <button class="os" class:on={profile.id === p.id} onclick={() => applyProfile(p, profile.id === p.id ? match : null)}>
                <i style="background:{p.color}">{osLabel(p)[0]}</i>{osLabel(p)}
              </button>
            {/each}
          </div>
        </div>
      {:else if step === 1}
        <h2>{t('wiz.resources')}</h2>
        <div class="res">
          <div class="rhead"><Cpu size={16} /> {t('wiz.processors')} <b>{vcpus} vCPU</b></div>
          <input type="range" aria-label={t('wiz.processors')} min="1" max={opts?.host_cpus ?? 16} bind:value={vcpus} />
          <small>{t('wiz.hostCpus', { n: opts?.host_cpus ?? '?' })}</small>
        </div>
        <div class="res">
          <div class="rhead"><MemoryStick size={16} /> {t('vm.memory')} <b>{fmtMem(memMib * 1024)}</b></div>
          <input type="range" aria-label={t('vm.memory')} min="512" max={maxMem} step="512" bind:value={memMib} />
          <small>{t('wiz.recommended', { os: osLabel(profile), v: fmtMem(profile.mem * 1024), h: fmtMem((opts?.host_memory_mib ?? 0) * 1024) })}</small>
        </div>
        {#if source !== 'disk'}
          <div class="res">
            <div class="rhead"><HardDrive size={16} /> {t('wiz.disk')} <b>{diskGib} GiB</b></div>
            <input type="range" aria-label={t('wiz.disk')} min="8" max={Math.max(64, Math.min(1024, Math.floor((poolInfo?.available_bytes ?? 0) / 2 ** 30)))} bind:value={diskGib} />
            <div class="row">
              <label class="field inline">{t('wiz.storagePool')}
                <select bind:value={pool}>
                  {#each opts?.pools ?? [] as p}
                    <option value={p.name} disabled={!p.active}>{p.name} — {t('hw.free', { v: fmtMem(p.available_bytes / 1024) })}{p.active ? '' : t('hw.inactive')}</option>
                  {/each}
                </select>
              </label>
            </div>
            {#if poolInfo && diskGib * 2 ** 30 > poolInfo.available_bytes * 0.9}
              <small class="err">{t('wiz.lowSpace', { p: pool, v: fmtMem(poolInfo.available_bytes / 1024) })}</small>
            {:else}
              <small>{t('wiz.thin')}</small>
            {/if}
          </div>
        {/if}
      {:else}
        <h2>{t('wiz.finish')}</h2>
        <label class="field">{t('wiz.name')}
          <input bind:value={name} oninput={() => (nameTouched = true)} />
          {#if taken.has(name)}<small class="err">{t('wiz.nameTaken')}</small>{/if}
        </label>
        <div class="row">
          <label class="field inline">{t('wiz.network')}
            <select bind:value={network}>
              {#each opts?.networks ?? [] as n}<option value={n.name} disabled={!n.active}>{n.name}{n.active ? '' : t('hw.stopped')}</option>{/each}
              <option value="">{t('wiz.noNetwork')}</option>
            </select>
          </label>
        </div>
        <div class="toggles">
          <label class="tg" class:disabled={!opts?.efi}>
            <input type="checkbox" bind:checked={efi} disabled={!opts?.efi} /><span class="sw"></span>
            <div><b>UEFI</b><small>{t('wiz.uefiHint')}</small></div>
          </label>
          <label class="tg" class:disabled={!opts?.tpm}>
            <input type="checkbox" bind:checked={tpm} disabled={!opts?.tpm} /><span class="sw"></span>
            <div><b><ShieldCheck size={14} /> TPM 2.0</b><small>{t('wiz.tpmHint')}</small></div>
          </label>
          <label class="tg">
            <input type="checkbox" bind:checked={vnc} /><span class="sw"></span>
            <div><b>{t('wiz.vnc')}</b><small>{t('wiz.vncHint')}</small></div>
          </label>
          <label class="tg">
            <input type="checkbox" bind:checked={start} /><span class="sw"></span>
            <div><b>{t('wiz.startConsole')}</b><small>{t('wiz.startConsoleHint')}</small></div>
          </label>
        </div>
        <div class="summary">
          <div><span>{t('wiz.sumSystem')}</span>{osLabel(profile)}</div>
          <div><span>{t('wiz.sumCpuRam')}</span>{vcpus} vCPU · {fmtMem(memMib * 1024)}</div>
          <div><span>{t('wiz.sumDisk')}</span>{source !== 'disk' ? t('wiz.newDiskIn', { n: diskGib, p: pool }) : path.split('/').pop()}</div>
          {#if source === 'iso'}<div><span>{t('wiz.sumInstaller')}</span>{path.split('/').pop()}</div>{/if}
          <div><span>{t('wiz.sumDisplay')}</span>SPICE · {profile.family === 'linux' || profile.family === 'other' ? t('wiz.virtioAll') : 'SATA / e1000e / QXL'}</div>
        </div>
      {/if}

      <footer>
        <button class="btn ghost" onclick={() => (step ? step-- : onclose())} disabled={busy}>
          {#if step}<ChevronLeft size={15} /> {t('common.back')}{:else}{t('common.cancel')}{/if}
        </button>
        {#if step < 2}
          <button class="btn primary" disabled={!canNext || !opts} onclick={() => step++}>{t('common.next')} <ChevronRight size={15} /></button>
        {:else}
          <button class="btn primary" disabled={!canNext || busy} onclick={create}>{busy ? t('wiz.creating') : t('wiz.create')}</button>
        {/if}
      </footer>
    </section>
  </div>
</div>

<style>
  .pxe { color: var(--text-2); font-size: 13.5px; margin: 0; }
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .55); backdrop-filter: blur(6px); display: grid; place-items: center; z-index: 50; }
  .wizard { width: min(880px, 94vw); height: min(620px, 92vh); display: flex; background: var(--surface); border: 1px solid var(--border);
    border-radius: 22px; overflow: hidden; box-shadow: var(--shadow-lg); }
  aside { width: 210px; padding: 24px 18px; display: flex; flex-direction: column; gap: 22px;
    background: linear-gradient(160deg, color-mix(in srgb, var(--accent) 22%, var(--surface)), var(--surface) 70%); border-right: 1px solid var(--border); }
  .title { display: flex; align-items: center; gap: 8px; font-weight: 650; font-size: 17px; }
  ol { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: 10px; color: var(--text-3); font-size: 14px; }
  li.on { background: var(--surface-2); color: var(--text); }
  li.done { color: var(--text-2); }
  .dot { width: 22px; height: 22px; border-radius: 50%; display: grid; place-items: center; font-size: 11px; font-weight: 600; background: var(--surface-3); }
  li.on .dot { background: var(--accent); color: #fff; }
  li.done .dot { background: var(--ok); color: #0a0c12; }
  .hostline { margin-top: auto; font-size: 11px; color: var(--text-3); text-transform: uppercase; letter-spacing: .08em; }
  .content { flex: 1; display: flex; flex-direction: column; padding: 26px 30px 0; gap: 16px; overflow: auto; }
  h2 { margin: 0; font-size: 22px; letter-spacing: -.01em; }
  .choices { display: grid; grid-template-columns: repeat(2, 1fr); gap: 12px; }
  .choice { display: flex; flex-direction: column; align-items: flex-start; gap: 6px; text-align: left; padding: 16px; border-radius: 14px;
    background: var(--surface-2); border: 1.5px solid transparent; color: var(--text-2); cursor: pointer; font: inherit; }
  .choice b { color: var(--text); font-size: 14px; } .choice span { font-size: 12px; color: var(--text-3); }
  .choice.on { border-color: var(--accent); background: color-mix(in srgb, var(--accent) 10%, var(--surface-2)); color: var(--accent); }
  .field { display: flex; flex-direction: column; gap: 8px; font-size: 12.5px; color: var(--text-2); }
  .field.inline { flex: 1; }
  .lbl { display: flex; align-items: center; gap: 8px; }
  .det { font-style: normal; font-size: 11px; color: var(--ok); background: color-mix(in srgb, var(--ok) 14%, transparent); padding: 1px 8px; border-radius: 99px; }
  .pathrow { display: flex; gap: 8px; } .pathrow input, .pathrow select { flex: 1; }
  .dl { display: flex; flex-direction: column; gap: 8px; font-size: 12.5px; color: var(--text-2); }
  .bar { height: 6px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .bar i { display: block; height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent-2)); transition: width .3s; }
  small { font-size: 11.5px; color: var(--text-3); } small.err { color: var(--danger); }
  .osgrid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; }
  .os { display: flex; align-items: center; gap: 9px; padding: 9px 10px; border-radius: 11px; background: var(--surface-2); border: 1.5px solid transparent;
    color: var(--text); font: inherit; font-size: 13px; cursor: pointer; text-align: left; }
  .os i { width: 22px; height: 22px; border-radius: 7px; display: grid; place-items: center; font-style: normal; font-weight: 700; font-size: 12px; color: #fff; flex-shrink: 0; }
  .os.on { border-color: var(--accent); }
  .res { display: flex; flex-direction: column; gap: 8px; padding: 14px 16px; border-radius: 14px; background: var(--surface-2); }
  .rhead { display: flex; align-items: center; gap: 8px; font-size: 14px; color: var(--text-2); }
  .rhead b { margin-left: auto; color: var(--text); font-size: 16px; }
  input[type=range] { width: 100%; accent-color: var(--accent); }
  .row { display: flex; gap: 12px; }
  select { background: var(--bg); color: var(--text); border: 1px solid var(--border-strong); border-radius: 10px; padding: 9px 11px; font: inherit; }
  .toggles { display: flex; flex-direction: column; gap: 8px; }
  .tg { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-radius: 12px; background: var(--surface-2); cursor: pointer; }
  .tg.disabled { opacity: .5; cursor: default; }
  .tg input { display: none; }
  .tg div { display: flex; flex-direction: column; gap: 2px; } .tg b { display: flex; align-items: center; gap: 6px; font-size: 13.5px; }
  .sw { width: 36px; height: 21px; border-radius: 99px; background: var(--surface-3); position: relative; flex-shrink: 0; transition: .2s; }
  .sw::before { content: ''; position: absolute; width: 15px; height: 15px; top: 3px; left: 3px; border-radius: 50%; background: #fff; transition: .2s; }
  .tg input:checked + .sw { background: var(--accent); }
  .tg input:checked + .sw::before { transform: translateX(15px); }
  .summary { display: grid; grid-template-columns: 1fr 1fr; gap: 8px 16px; padding: 14px 16px; border-radius: 12px; border: 1px dashed var(--border-strong); font-size: 13px; }
  .summary span { display: block; font-size: 11px; color: var(--text-3); text-transform: uppercase; letter-spacing: .06em; }
  footer { margin-top: auto; display: flex; justify-content: space-between; padding: 14px 0 0;
    position: sticky; bottom: 0; background: var(--surface); box-shadow: 0 -12px 16px -8px var(--surface); padding-bottom: 20px; }
  .sum { max-width: 220px; }
</style>
