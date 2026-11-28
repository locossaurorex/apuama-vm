<script>
  let { values = [], max = 100, color = 'var(--accent)', height = 48, fill = true } = $props();
  const W = 240;
  const id = `g${Math.random().toString(36).slice(2)}`;
  let pts = $derived.by(() => {
    const n = 60;
    const v = values.length ? values : [0];
    const pad = Array(Math.max(0, n - v.length)).fill(null).concat(v.slice(-n));
    return pad
      .map((y, i) => (y == null ? null : [(i / (n - 1)) * W, height - (Math.min(y, max) / max) * (height - 4) - 2]))
      .filter(Boolean);
  });
  let line = $derived(pts.map((p, i) => `${i ? 'L' : 'M'}${p[0].toFixed(1)},${p[1].toFixed(1)}`).join(''));
  let area = $derived(pts.length ? `${line}L${pts.at(-1)[0]},${height}L${pts[0][0]},${height}Z` : '');
</script>

<svg viewBox="0 0 {W} {height}" preserveAspectRatio="none" style="height:{height}px">
  <defs>
    <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color={color} stop-opacity="0.35" />
      <stop offset="1" stop-color={color} stop-opacity="0" />
    </linearGradient>
  </defs>
  {#if fill}<path d={area} fill="url(#{id})" />{/if}
  <path d={line} fill="none" stroke={color} stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round" />
</svg>

<style>
  svg { width: 100%; display: block; overflow: visible; }
</style>
