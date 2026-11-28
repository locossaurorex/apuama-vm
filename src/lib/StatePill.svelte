<script>
  import { t } from './i18n.svelte.js';
  import { stateLabel } from './store.svelte.js';
  let { state, compact = false } = $props();
</script>

<span class="pill {state}" class:compact><i></i>{#if !compact}{stateLabel(state)}{/if}</span>

<style>
  .pill { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 500;
    padding: 3px 10px 3px 8px; border-radius: 999px; background: var(--surface-2); color: var(--text-2); }
  .pill.compact { padding: 0; background: none; }
  i { width: 8px; height: 8px; border-radius: 50%; background: var(--text-3); }
  .running i { background: var(--ok); box-shadow: 0 0 0 3px color-mix(in srgb, var(--ok) 25%, transparent); }
  .running { color: var(--ok); }
  .paused i, .suspended i, .shutting-down i { background: var(--warn); }
  .paused, .suspended, .shutting-down { color: var(--warn); }
  .crashed i { background: var(--danger); }
  .crashed { color: var(--danger); }
</style>
