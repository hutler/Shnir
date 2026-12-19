<script lang="ts">
  const paths = {
    back: 'M20 12H4m7-7-7 7 7 7',
    next: 'M4 12h16m-7-7 7 7-7 7',
    filters: 'M3 7h3m4 0h11M3 17h11m4 0h3M6 5h4v4H6zm8 10h4v4h-4z',
    search: 'M16.5 16.5 22 22M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0',
    plus: 'M12 4v16M4 12h16',
    close: 'M5 5l14 14m0-14L5 19',
    refresh: 'M4 10a8 8 0 1 1 1 7M4 4v6h6',
    exit: 'M10 4H4v16h6m-1-8h12m-5-5 5 5-5 5',
    lock: 'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3M12 15v2',
    project: 'm12 2 9 5v10l-9 5-9-5V7zm-9 5 9 5 9-5m-9 5v10',
    issue: 'M12 7v6m0 4h.01M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0',
    empty: 'M2 14 6 5h12l4 9v5H2zm0 0h6l1 2h6l1-2h6',
    stack: 'M2 7l10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5',
    folder: 'M3 5h7l2 3h9v12H3z',
    download:'M4 16v4h16v-4M12 3v12m-5-5 5 5 5-5'
  };
  let { name, size = 17 }: { name: keyof typeof paths; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
     stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d={paths[name]} />
</svg>
