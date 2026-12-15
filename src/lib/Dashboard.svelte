<script>
  import { t } from './i18n.svelte.js';
  import { Server, Plus } from '@lucide/svelte';
  import { app, fmtMem } from './store.svelte.js';
  import Sparkline from './Sparkline.svelte';
  import StatePill from './StatePill.svelte';
  import Actions from './Actions.svelte';
  let { onconnect } = $props();

  let all = $derived(app.hosts.flatMap((h) => (app.domains[h.id] ?? []).map((d) => ({ h, d }))));
  let running = $derived(all.filter((x) => x.d.state === 'running'));
</script>

<section class="dash">
  <header>
    <h1>{t('nav.overview')}</h1>
    <p>{t('dash.summary', { hosts: t(app.hosts.length === 1 ? 'dash.host' : 'dash.hosts', { n: app.hosts.length }), running: running.length, total: all.length })}</p>
  </header>

  {#if !app.hosts.length}
    <div class="empty card">
      <Server size={40} />
      <h3>{t('dash.noConn')}</h3>
      <p>{t('dash.noConnHint')}</p>
      <button class="btn primary" onclick={onconnect}>{t('nav.newConnection')}</button>
    </div>
  {/if}

  {#each app.hosts as h (h.id)}
    {@const doms = app.domains[h.id] ?? []}
    <div class="host card">
      <div class="hhead">
        <div class="hicon"><Server size={18} /></div>
        <div>
          <div class="hname">{h.hostname}</div>
          <div class="hmeta">{h.uri} · {h.hypervisor}{h.hyp_version ? ' ' + h.hyp_version : ''} · libvirt {h.lib_version}</div>
          <div class="hmeta">{h.cpu_model} · {h.cpus} {t('dash.cpus')}{h.mhz ? ' · ' + (h.mhz / 1000).toFixed(1) + ' GHz' : ''}</div>
        </div>
        <div class="hstats">
          <div><b>{h.cpus}</b><span>{t('dash.cpus')}</span></div>
          <div><b>{fmtMem(h.used_memory_kib)}</b><span>{t('dash.of', { v: fmtMem(h.memory_kib) })}</span></div>
          <div class="bar"><i style="width:{((h.used_memory_kib) / h.memory_kib) * 100}%"></i></div>
          <button class="btn primary" onclick={() => (app.wizard = h.id)}><Plus size={16} /> {t('nav.newVm')}</button>
        </div>
      </div>
    </div>
    <div class="grid">
      {#each doms as d (d.uuid)}
        {@const hist = app.history[`${h.id}|${d.uuid}`]}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="vm card" class:off={d.state !== 'running'}
          onclick={(e) => { if (!e.target.closest('button')) { app.selected = { connId: h.id, uuid: d.uuid }; app.tab = 'overview'; } }}>
          <div class="vtop">
            <div class="vname">{d.name}</div>
            <StatePill state={d.state} />
          </div>
          <Sparkline values={hist?.cpu ?? []} height={44} />
          <div class="vfoot">
            <span>{d.vcpus} vCPU · {fmtMem(d.max_mem_kib)}</span>
            <span class="cpu">{d.state === 'running' ? d.cpu_pct.toFixed(0) + '%' : ''}</span>
          </div>
          <Actions connId={h.id} dom={d} compact />
        </div>
      {:else}
        <div class="none">{t('dash.noVms')}</div>
      {/each}
    </div>
  {/each}
</section>

<style>
  .dash { padding: 28px 32px; display: flex; flex-direction: column; gap: 18px; overflow: auto; height: 100%; }
  h1 { margin: 0; font-size: 30px; font-weight: 650; letter-spacing: -.02em; }
  header p { margin: 6px 0 0; color: var(--text-3); }
  .empty { display: flex; flex-direction: column; align-items: center; padding: 56px; gap: 6px; color: var(--text-2); text-align: center; }
  .empty h3 { margin: 10px 0 0; color: var(--text); }
  .empty p { margin: 0 0 14px; }
  .hhead { display: flex; align-items: center; gap: 14px; }
  .hicon { width: 40px; height: 40px; border-radius: 12px; display: grid; place-items: center;
    background: linear-gradient(135deg, var(--accent), var(--accent-2)); color: #fff; }
  .hname { font-weight: 600; font-size: 16px; }
  .hmeta { font-size: 12px; color: var(--text-3); margin-top: 2px; }
  .hstats { margin-left: auto; display: flex; align-items: center; gap: 24px; }
  .hstats div:not(.bar) { display: flex; flex-direction: column; align-items: flex-end; }
  .hstats b { font-size: 16px; } .hstats span { font-size: 11px; color: var(--text-3); }
  .bar { width: 120px; height: 6px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .bar i { display: block; height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent-2)); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 14px; margin-bottom: 10px; }
  .vm { cursor: pointer; display: flex; flex-direction: column; gap: 12px; transition: transform .15s, border-color .15s; }
  .vm:hover { transform: translateY(-2px); border-color: var(--border-strong); }
  .vm.off :global(svg) { opacity: .35; }
  .vtop { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  .vname { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .vfoot { display: flex; justify-content: space-between; font-size: 12px; color: var(--text-3); }
  .cpu { color: var(--text); font-weight: 600; }
  .none { color: var(--text-3); font-size: 14px; padding: 8px 4px; }
</style>
