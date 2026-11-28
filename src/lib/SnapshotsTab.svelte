<script>
  import { untrack } from 'svelte';
  import { Camera, History, Trash2, Power, Play, Info } from '@lucide/svelte';
  import { snapApi } from './api.js';
  import { toast, friendlyError, refresh } from './store.svelte.js';
  import { ask, confirmAsk } from './dialog.svelte.js';

  let { connId, dom } = $props();
  let uuid = $derived(dom.uuid);
  let running = $derived(dom.state === 'running' || dom.state === 'paused');
  let snaps = $state([]);
  let busy = $state('');

  async function load() {
    try { snaps = await snapApi.list(connId, uuid); } catch (e) { toast(e); }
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
      title: 'Novo snapshot',
      message: running
        ? 'A VM está ligada: o snapshot salva discos e memória, e ao restaurar ela volta exatamente neste ponto. Ela pausa por alguns segundos durante a captura.'
        : 'A VM está desligada: o snapshot salva o estado dos discos.',
      input: { label: 'Nome', value: stamp() },
      confirmLabel: 'Criar snapshot',
    });
    if (!r?.value) return;
    const name = r.value.trim().replace(/\s+/g, '-');
    run('create', () => snapApi.create(connId, uuid, { name, description: null }), `Snapshot "${name}" criado.`);
  }

  async function revert(s) {
    const msg = running
      ? `A VM será desligada à força e voltará ao estado de "${s.name}". Tudo o que aconteceu depois será perdido.`
      : `Os discos voltarão ao estado de "${s.name}". Tudo o que aconteceu depois será perdido.`;
    if (await confirmAsk(`Restaurar "${s.name}"?`, msg, { danger: true, confirmLabel: 'Restaurar' }))
      run(s.name, () => snapApi.revert(connId, uuid, s.name), `Restaurado para "${s.name}".`);
  }

  async function remove(s) {
    if (await confirmAsk(`Apagar "${s.name}"?`, 'O estado atual da VM não muda; só não será mais possível voltar a este ponto.', { danger: true, confirmLabel: 'Apagar' }))
      run(s.name, () => snapApi.remove(connId, uuid, s.name), `Snapshot "${s.name}" apagado.`);
  }

  const fmt = (t) => new Date(t * 1000).toLocaleString('pt-BR', { dateStyle: 'medium', timeStyle: 'short' });
  function ago(t) {
    const s = Date.now() / 1000 - t;
    if (s < 60) return 'agora';
    if (s < 3600) return `há ${Math.floor(s / 60)} min`;
    if (s < 86400) return `há ${Math.floor(s / 3600)} h`;
    return `há ${Math.floor(s / 86400)} d`;
  }
</script>

<div class="snaps">
  <div class="top">
    <div>
      <h3><History size={16} /> Snapshots</h3>
      <p>Pontos de restauração da VM. Snapshots externos: funcionam também com UEFI.</p>
    </div>
    <button class="btn primary" disabled={!!busy} onclick={create}><Camera size={16} /> {busy === 'create' ? 'Criando…' : 'Criar snapshot'}</button>
  </div>

  {#if snaps.length}
    <ol class="timeline">
      {#each snaps as s (s.name)}
        <li class:current={s.current}>
          <span class="dot"></span>
          <div class="card item">
            <div class="main">
              <div class="name">{s.name} {#if s.current}<span class="badge">atual</span>{/if}</div>
              <div class="meta">
                {fmt(s.created)} · {ago(s.created)} ·
                {#if s.with_memory}<Play size={12} /> ligada (com memória){:else}<Power size={12} /> desligada (só discos){/if}
              </div>
              {#if s.description}<div class="desc">{s.description}</div>{/if}
            </div>
            <button class="btn sm" disabled={!!busy} onclick={() => revert(s)}><History size={14} /> {busy === s.name ? '…' : 'Restaurar'}</button>
            <button class="btn ghost sm danger" disabled={!!busy} onclick={() => remove(s)} title="Apagar"><Trash2 size={14} /></button>
          </div>
        </li>
      {/each}
    </ol>
  {:else}
    <div class="empty card">
      <Camera size={34} />
      <b>Nenhum snapshot ainda</b>
      <span>Crie um antes de atualizar o sistema ou testar algo arriscado.</span>
    </div>
  {/if}

  <p class="note"><Info size={13} /> Os snapshots ficam como arquivos ao lado do disco da VM e crescem conforme ela muda. Apagar um snapshot mescla os dados de volta, sem perder o estado atual.</p>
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
