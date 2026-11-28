<script>
  import { t } from './i18n.svelte.js';
  import { dialogState } from './dialog.svelte.js';
  import { TriangleAlert } from '@lucide/svelte';

  let d = $derived(dialogState.current);
  let value = $state('');
  let checked = $state(false);
  let inputEl = $state();

  $effect(() => {
    if (d) {
      value = d.input?.value ?? '';
      checked = d.checkbox?.checked ?? false;
      queueMicrotask(() => (inputEl ?? document.querySelector('.dlg .primary, .dlg .danger-btn'))?.focus());
    }
  });

  function close(ok) {
    const cur = dialogState.current;
    dialogState.current = null;
    cur?.resolve(ok ? { value, checked } : null);
  }
  function onkey(e) {
    if (!d) return;
    if (e.key === 'Escape') close(false);
    if (e.key === 'Enter' && e.target.tagName !== 'BUTTON') close(true);
  }
</script>

<svelte:window onkeydown={onkey} />

{#if d}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={(e) => e.target === e.currentTarget && close(false)}>
    <div class="dlg" role="dialog" aria-modal="true">
      <div class="top">
        {#if d.danger}<span class="ic"><TriangleAlert size={18} /></span>{/if}
        <h3>{d.title}</h3>
      </div>
      {#if d.message}<p>{d.message}</p>{/if}
      {#if d.input}
        <label>{d.input.label}
          <input bind:this={inputEl} bind:value type={d.input.type ?? 'text'} min={d.input.min} />
        </label>
      {/if}
      {#if d.checkbox}
        <label class="chk"><input type="checkbox" bind:checked /> {d.checkbox.label}</label>
      {/if}
      <div class="foot">
        <button class="btn ghost" onclick={() => close(false)}>{t('common.cancel')}</button>
        <button class="btn {d.danger ? 'danger-btn' : 'primary'}" onclick={() => close(true)}>{d.confirmLabel ?? t('common.ok')}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .5); backdrop-filter: blur(5px); display: grid; place-items: center; z-index: 80; }
  .dlg { width: 440px; background: var(--surface); border: 1px solid var(--border); border-radius: 18px; padding: 22px; box-shadow: var(--shadow-lg);
    display: flex; flex-direction: column; gap: 14px; }
  .top { display: flex; align-items: center; gap: 10px; }
  .ic { width: 32px; height: 32px; border-radius: 10px; display: grid; place-items: center; color: var(--danger);
    background: color-mix(in srgb, var(--danger) 14%, transparent); flex-shrink: 0; }
  h3 { margin: 0; font-size: 17px; }
  p { margin: 0; color: var(--text-2); font-size: 13.5px; white-space: pre-wrap; word-break: break-word; }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 12.5px; color: var(--text-2); }
  label.chk { flex-direction: row; align-items: center; gap: 8px; font-size: 13.5px; color: var(--text); cursor: pointer; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; margin-top: 4px; }
  .danger-btn { background: var(--danger); border-color: transparent; color: #fff; }
  .danger-btn:hover { filter: brightness(1.08); background: var(--danger) !important; }
</style>
