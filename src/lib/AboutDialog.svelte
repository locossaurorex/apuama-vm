<script>
  import { onMount } from 'svelte';
  import { getVersion } from '@tauri-apps/api/app';
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { X, Code, BookOpen } from '@lucide/svelte';
  import { t, i18n } from './i18n.svelte.js';

  let { onclose } = $props();
  let version = $state('');
  onMount(() => { getVersion().then((v) => (version = v)).catch(() => {}); });

  const REPO = 'https://github.com/locossaurorex/apuama-vm';
  let wiki = $derived(i18n.locale.startsWith('pt')
    ? 'https://pt.wikipedia.org/wiki/L%C3%ADnguas_tupi-guaranis'
    : 'https://en.wikipedia.org/wiki/Tupi%E2%80%93Guarani_languages');
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="about" role="dialog" aria-modal="true" aria-label={t('about.title')}>
    <button class="close" onclick={onclose} aria-label={t('common.cancel')}><X size={16} /></button>

    <div class="hero">
      <svg viewBox="0 0 32 32" width="64" height="64" aria-hidden="true">
        <defs><linearGradient id="ab" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="#7c5cff" /><stop offset="1" stop-color="#22d3ee" /></linearGradient></defs>
        <rect width="32" height="32" rx="9" fill="url(#ab)" />
        <path d="M6 13c3-3 6-3 10 0s7 3 10 0M6 19c3-3 6-3 10 0s7 3 10 0" stroke="#fff" stroke-width="2.4" fill="none" stroke-linecap="round" />
      </svg>
      <h2>Apuama</h2>
      {#if version}<span class="ver">{t('about.version', { v: version })}</span>{/if}
      <p class="tag">{t('about.tagline')}</p>
    </div>

    <section class="name">
      <h3>{t('about.nameTitle')}</h3>
      <blockquote>{t('about.meaning')}</blockquote>
      <p>{t('about.origin')}</p>
      <p>{t('about.tribute')}</p>
    </section>

    <div class="links">
      <button class="btn sm" onclick={() => openUrl(REPO)}><Code size={14} /> {t('about.source')}</button>
      <button class="btn ghost sm" onclick={() => openUrl(wiki)}><BookOpen size={14} /> {t('about.learn')}</button>
    </div>

    <footer>
      <span>{t('about.license')}</span>
      <span>{t('about.credits')}</span>
    </footer>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / .55); backdrop-filter: blur(6px); display: grid; place-items: center; z-index: 70; }
  .about { position: relative; width: min(520px, 92vw); max-height: 90vh; overflow: auto; background: var(--surface); border: 1px solid var(--border);
    border-radius: 22px; box-shadow: var(--shadow-lg); padding: 0 28px 22px; }
  .close { position: absolute; top: 14px; right: 14px; background: none; border: 0; color: var(--text-2); cursor: pointer; padding: 6px; border-radius: 8px; display: flex; }
  .close:hover { background: var(--surface-2); color: var(--text); }
  .hero { display: flex; flex-direction: column; align-items: center; text-align: center; padding: 30px 0 18px; margin: 0 -28px;
    background: radial-gradient(420px 160px at 50% 0%, color-mix(in srgb, var(--accent) 22%, transparent), transparent 70%); }
  h2 { margin: 12px 0 2px; font-size: 26px; letter-spacing: -.02em; }
  .ver { font-size: 12px; color: var(--text-3); }
  .tag { margin: 8px 0 0; color: var(--text-2); font-size: 14px; }
  .name { border-top: 1px solid var(--border); padding-top: 16px; }
  h3 { margin: 0 0 10px; font-size: 12px; text-transform: uppercase; letter-spacing: .08em; color: var(--text-3); }
  blockquote { margin: 0 0 12px; padding: 12px 16px; border-left: 3px solid var(--accent); border-radius: 0 12px 12px 0;
    background: var(--surface-2); font-size: 15.5px; font-style: italic; color: var(--text); }
  .name p { margin: 0 0 10px; font-size: 13.5px; line-height: 1.55; color: var(--text-2); }
  .links { display: flex; gap: 8px; margin: 6px 0 16px; }
  footer { display: flex; flex-direction: column; gap: 3px; border-top: 1px solid var(--border); padding-top: 12px; font-size: 11.5px; color: var(--text-3); }
</style>
