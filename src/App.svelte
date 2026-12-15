<script>
  import { onMount } from 'svelte';
  import { i18n } from './lib/i18n.svelte.js';
  import { app, start, selectedDomain } from './lib/store.svelte.js';
  import Sidebar from './lib/Sidebar.svelte';
  import Dashboard from './lib/Dashboard.svelte';
  import VmDetail from './lib/VmDetail.svelte';
  import ConnectDialog from './lib/ConnectDialog.svelte';
  import Dialog from './lib/Dialog.svelte';
  import CommandPalette from './lib/CommandPalette.svelte';
  import StoragePage from './lib/StoragePage.svelte';
  import NetworksPage from './lib/NetworksPage.svelte';
  import CreateWizard from './lib/CreateWizard.svelte';

  let showConnect = $state(false);
  let dom = $derived(selectedDomain());
  onMount(() => { document.documentElement.lang = i18n.locale; start(); });
</script>

<div class="shell">
  <Sidebar onconnect={() => (showConnect = true)} />
  <main>
    {#if app.hostView}
      {#key `${app.hostView.connId}|${app.hostView.page}`}
        {#if app.hostView.page === 'storage'}<StoragePage connId={app.hostView.connId} />{:else}<NetworksPage connId={app.hostView.connId} />{/if}
      {/key}
    {:else if dom && app.selected}
      {#key `${app.selected?.connId}|${dom.uuid}`}
        <VmDetail connId={app.selected?.connId} {dom} />
      {/key}
    {:else}
      <Dashboard onconnect={() => (showConnect = true)} />
    {/if}
  </main>
</div>

{#if showConnect}<ConnectDialog onclose={() => (showConnect = false)} />{/if}
<Dialog />
<CommandPalette />
{#if app.wizard}<CreateWizard connId={app.wizard} onclose={() => (app.wizard = null)} />{/if}

<div class="toasts">
  {#each app.toasts as t (t.id)}<div class="toast {t.kind}">{t.msg}</div>{/each}
</div>

<style>
  .shell { display: flex; height: 100vh; }
  main { flex: 1; min-width: 0; overflow: hidden;
    background: radial-gradient(1200px 600px at 100% -10%, color-mix(in srgb, var(--accent) 10%, transparent), transparent 60%), var(--bg); }
  .toasts { position: fixed; right: 20px; bottom: 20px; display: flex; flex-direction: column; gap: 8px; z-index: 100; max-width: 420px; }
  .toast { background: var(--surface-2); border: 1px solid var(--border); border-left: 3px solid var(--danger);
    padding: 12px 14px; border-radius: 12px; font-size: 13px; box-shadow: var(--shadow-lg); white-space: pre-wrap; }
  .toast.ok { border-left-color: var(--ok); }
</style>
