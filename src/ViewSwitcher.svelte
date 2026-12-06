<!-- Lucian UX/UI Prompt #308 · MIT License (c) 2026 Seokwoooo · https://lucianlabs.dev/uxui-prompt/#308 -->
<script module lang="ts">
  export type ViewMode = 'grid' | 'list';
</script>

<script lang="ts">
  import { LayoutGrid, List } from '@lucide/svelte';

  let { view, change }: { view: ViewMode; change: (view: ViewMode) => void } = $props();
</script>

<div class="u308-vs" role="group" aria-label="表示形式">
  <button class="u308-v" type="button" aria-pressed={view === 'grid'} aria-label="グリッド表示" title="グリッド表示" onclick={() => change('grid')}>
    <LayoutGrid size={17} strokeWidth={1.65} />
  </button>
  <button class="u308-v" type="button" aria-pressed={view === 'list'} aria-label="リスト表示" title="リスト表示" onclick={() => change('list')}>
    <List size={17} strokeWidth={1.65} />
  </button>
</div>

<style>
  .u308-vs { display: flex; gap: 2px; padding-inline-start: 6px; margin-inline-start: 3px; border-inline-start: 1px solid var(--line); }
  .u308-v { display: grid; place-items: center; width: 30px; min-height: 30px; border-radius: var(--radius); color: var(--text-subtle); }
  .u308-v:hover { background: var(--surface-hover); color: var(--text); }
  .u308-v[aria-pressed="true"] { background: var(--surface-active); color: var(--accent); }
</style>
