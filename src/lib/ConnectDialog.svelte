<script>
  import { addConnection } from './store.svelte.js';
  let { onclose } = $props();
  let kind = $state('ssh');
  let user = $state('root');
  let host = $state('');
  let port = $state('');
  let session = $state(false);
  let custom = $state('');
  let busy = $state(false);

  let uri = $derived.by(() => {
    const path = session ? 'session' : 'system';
    if (kind === 'local') return `qemu:///${path}`;
    if (kind === 'custom') return custom.trim();
    if (!host) return '';
    return `qemu+ssh://${user ? user + '@' : ''}${host}${port ? ':' + port : ''}/${path}`;
  });

  async function submit(e) {
    e.preventDefault();
    if (!uri) return;
    busy = true;
    if (await addConnection(uri)) onclose();
    busy = false;
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <form class="dialog" onsubmit={submit}>
    <h2>Nova conexão</h2>
    <div class="seg">
      {#each [['ssh', 'Remoto (SSH)'], ['local', 'Local'], ['custom', 'URI']] as [k, l]}
        <button type="button" class:on={kind === k} onclick={() => (kind = k)}>{l}</button>
      {/each}
    </div>

    {#if kind === 'ssh'}
      <div class="row">
        <label>Usuário<input bind:value={user} placeholder="root" /></label>
        <label class="grow">Host<input bind:value={host} placeholder="servidor.lan" /></label>
        <label class="small">Porta<input bind:value={port} placeholder="22" /></label>
      </div>
      <p class="hint">Usa sua chave SSH (ssh-agent). Senha interativa ainda não é suportada.</p>
    {:else if kind === 'custom'}
      <label>URI libvirt<input bind:value={custom} placeholder="qemu+tls://host/system" /></label>
    {/if}
    {#if kind !== 'custom'}
      <label class="check"><input type="checkbox" bind:checked={session} /> Sessão do usuário (qemu:///session)</label>
    {/if}

    <code class="uri">{uri || '—'}</code>
    <div class="foot">
      <button type="button" class="btn ghost" onclick={onclose}>Cancelar</button>
      <button class="btn primary" disabled={!uri || busy}>{busy ? 'Conectando…' : 'Conectar'}</button>
    </div>
  </form>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .55); backdrop-filter: blur(6px);
    display: grid; place-items: center; z-index: 50; }
  .dialog { width: 520px; background: var(--surface); border: 1px solid var(--border); border-radius: 20px;
    padding: 28px; display: flex; flex-direction: column; gap: 16px; box-shadow: var(--shadow-lg); }
  h2 { margin: 0; font-size: 20px; }
  .seg { display: flex; background: var(--surface-2); border-radius: 12px; padding: 4px; }
  .seg button { flex: 1; border: 0; background: none; color: var(--text-2); padding: 8px; border-radius: 9px; cursor: pointer; font: inherit; }
  .seg button.on { background: var(--surface-3); color: var(--text); box-shadow: var(--shadow-sm); }
  .row { display: flex; gap: 10px; }
  .grow { flex: 1; } .small { width: 80px; }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--text-2); }
  label.check { flex-direction: row; align-items: center; font-size: 13px; }
  .hint { margin: 0; font-size: 12px; color: var(--text-3); }
  .uri { background: var(--bg); padding: 10px 12px; border-radius: 10px; font-size: 12px; color: var(--accent-2); }
  .foot { display: flex; justify-content: flex-end; gap: 8px; }
</style>
