<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import type { AssetSummary } from './api';
  import AssetCard from './AssetCard.svelte';
  import type { ViewMode } from './ViewSwitcher.svelte';

  let { assets, selected, inspected, resetKey, view, more, loading, loadMore, choose, inspect }: {
    assets: AssetSummary[];
    selected: string[];
    inspected: string | null;
    resetKey: number;
    view: ViewMode;
    more: boolean;
    loading: boolean;
    loadMore: () => void;
    choose: (id: string, event: MouseEvent) => void;
    inspect: (id: string) => void;
  } = $props();

  const gap = 14;
  const padding = 16;
  const metadataHeight = 60;
  const listRowHeight = 49;
  let scroller = $state<HTMLDivElement>();
  let scrollbar = $state(0);
  let gridColumns = $state(1);
  let cardWidth = $state(208);
  let columns = $derived(view === 'list' ? 1 : gridColumns);
  let rowGap = $derived(view === 'list' ? 0 : gap);
  let rowHeight = $derived(view === 'list' ? listRowHeight : cardWidth + metadataHeight + gap);
  let selection = $derived(new Set(selected));
  let measuredHeight = 0;
  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scroller ?? null,
    estimateSize: () => 270,
    overscan: 2,
  });

  $effect(() => {
    const count = Math.ceil(assets.length / columns);
    const height = rowHeight;
    const element = scroller;
    untrack(() => {
      const instance = $virtualizer;
      instance.setOptions({ count, estimateSize: () => height, getScrollElement: () => element ?? null });
      if (measuredHeight !== height) {
        measuredHeight = height;
        instance.measure();
      }
    });
  });

  function topIndex(columnCount: number, height: number, inset = padding) {
    return Math.max(0, Math.floor(((scroller?.scrollTop ?? 0) - inset) / height)) * columnCount;
  }

  function restoreTop(index: number) {
    if (scroller) scroller.scrollTop = (view === 'list' ? 0 : padding) + Math.floor(index / columns) * rowHeight;
  }

  // Lucian #308 uses the same thumbnail in both layouts. Snapshot only the visible virtual rows.
  let previousView: ViewMode | undefined;
  $effect.pre(() => {
    const next = view;
    untrack(() => {
      const previous = previousView;
      previousView = next;
      if (!scroller || !previous || previous === next) return;
      const index = previous === 'list' ? topIndex(1, listRowHeight, 0) : topIndex(gridColumns, cardWidth + metadataHeight + gap);
      const restore = scroller.scrollTop > padding;
      const motion = matchMedia('(prefers-reduced-motion: no-preference)').matches;
      const before = new Map<string, DOMRect>();
      if (motion) for (const card of scroller.querySelectorAll<HTMLElement>('[data-asset-id]')) {
        const thumbnail = card.querySelector<HTMLElement>('.card-preview');
        if (thumbnail && card.dataset.assetId) before.set(card.dataset.assetId, thumbnail.getBoundingClientRect());
      }
      void tick().then(() => {
        if (next !== view) return;
        if (restore) restoreTop(index);
        if (!motion) return;
        requestAnimationFrame(() => {
          if (next !== view || !scroller) return;
          for (const card of scroller.querySelectorAll<HTMLElement>('[data-asset-id]')) {
            const start = before.get(card.dataset.assetId ?? '');
            const thumbnail = card.querySelector<HTMLElement>('.card-preview');
            if (!start || !thumbnail) continue;
            const end = thumbnail.getBoundingClientRect();
            if (!end.width) continue;
            thumbnail.getAnimations().forEach((animation) => animation.cancel());
            thumbnail.animate([
              { transform: `translate(${start.x - end.x}px, ${start.y - end.y}px) scale(${start.width / end.width})` },
              { transform: 'none' },
            ], { duration: 220, easing: 'cubic-bezier(.3, .8, .4, 1)' });
          }
        });
      });
    });
  });

  $effect(() => {
    resetKey;
    if (scroller) scroller.scrollTop = 0;
  });

  let rows = $derived($virtualizer.getVirtualItems());
  let totalHeight = $derived($virtualizer.getTotalSize());
  let autoRequested: { count: number; reset: number } | undefined;

  $effect(() => {
    const end = rows.at(-1)?.index ?? 0;
    if (more && !loading && (end + 2) * columns >= assets.length &&
        (autoRequested?.count !== assets.length || autoRequested.reset !== resetKey)) {
      autoRequested = { count: assets.length, reset: resetKey };
      void untrack(loadMore);
    }
  });

  onMount(() => {
    if (!scroller) return;
    const element = scroller;
    const observer = new ResizeObserver(() => {
      scrollbar = element.offsetWidth - element.clientWidth;
      const width = Math.max(1, element.clientWidth - padding * 2);
      const nextColumns = Math.max(1, Math.floor((width + gap) / (186 + gap)));
      const nextCard = (width - gap * (nextColumns - 1)) / nextColumns;
      if (nextColumns === gridColumns && nextCard === cardWidth) return;
      const index = topIndex(columns, rowHeight);
      const restore = view === 'grid' && element.scrollTop > padding;
      gridColumns = nextColumns;
      cardWidth = nextCard;
      if (restore) void tick().then(() => { if (view === 'grid') restoreTop(index); });
    });
    observer.observe(element);
    return () => observer.disconnect();
  });
</script>

{#if view === 'list'}
  <div class="list-columns" aria-hidden="true" style:--list-scrollbar={`${scrollbar}px`}>
    <span>モデル名</span><span>カテゴリ</span><span>寸法（cm）</span><span>三角形</span>
  </div>
{/if}
<div class="gallery-scroll" class:list-view={view === 'list'} bind:this={scroller} aria-label="モデル一覧" aria-busy={loading} style:--tile-gap={`${gap}px`}>
  <span id="orbit-shortcut" class="sr-only">Rで回転を開始し、左右キーで向きを変えられます。</span>
  <span id="favorite-status" class="sr-only">お気に入りに登録済み</span>
  <div class="gallery-space" style:height={`${totalHeight}px`} style:--columns={columns}>
    {#each rows as row (row.key)}
      <div class="gallery-row" style:transform={`translateY(${row.start}px)`} style:height={`${rowHeight - rowGap}px`}>
        {#each assets.slice(row.index * columns, (row.index + 1) * columns) as asset (asset.assetId)}
          <AssetCard {asset} {view} selected={selection.has(asset.assetId)} inspected={inspected === asset.assetId}
            choose={(event) => choose(asset.assetId, event)} inspect={() => inspect(asset.assetId)} />
        {/each}
      </div>
    {/each}
  </div>
  {#if more}
    <div class="gallery-more">
      <button type="button" class="secondary" disabled={loading} onclick={loadMore}>{loading ? '読み込み中…' : 'さらに読み込む'}</button>
    </div>
  {/if}
</div>
