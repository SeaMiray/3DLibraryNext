<script lang="ts">
  import { Box, Check, Star } from '@lucide/svelte';
  import type { AssetSummary } from './api';
  import { formatCount, formatCatalogSize } from './format';
  import { posters, sheets, type PreviewLease } from './preview';
  import type { ViewMode } from './ViewSwitcher.svelte';

  let { asset, view, selected, inspected, choose, inspect }: {
    asset: AssetSummary;
    view: ViewMode;
    selected: boolean;
    inspected: boolean;
    choose: (event: MouseEvent) => void;
    inspect: () => void;
  } = $props();

  let image = $state<HTMLSpanElement>();
  let poster = $state<string | null>(null);
  let sheet = $state<string | null>(null);
  let hovering = $state(false);
  let focused = $state(false);
  let rotating = $state(false);
  let posterFailed = $state(false);
  let sheetFailed = $state(false);
  let frame = 3;
  let pointerX = 0;
  let animation = 0;

  const status = { pending: 'プレビュー待ち', ready: '画像なし', failed: '生成失敗', updating: 'プレビュー更新中' };
  const showSheet = $derived(sheet && (hovering || rotating));
  const category = $derived(asset.categoryPath.at(-1) ?? '未分類');
  const size = $derived(asset.sizeCm ? `${formatCatalogSize(asset.sizeCm)} cm` : '—');

  $effect(() => {
    const key = asset.posterKey;
    poster = null;
    posterFailed = false;
    if (!key) return;
    const controller = new AbortController();
    let lease: PreviewLease | undefined;
    void posters.load(key, controller.signal, false).then((result) => {
      if (controller.signal.aborted) result.release();
      else {
        lease = result;
        poster = result.url;
      }
    }, () => { if (!controller.signal.aborted) posterFailed = true; });
    return () => {
      controller.abort();
      lease?.release();
    };
  });

  $effect(() => {
    const key = asset.sheetKey;
    const active = hovering || focused;
    sheet = null;
    sheetFailed = false;
    if (!key || !active) return;
    const controller = new AbortController();
    let lease: PreviewLease | undefined;
    void sheets.load(key, controller.signal, true).then((result) => {
      if (controller.signal.aborted) result.release();
      else {
        lease = result;
        sheet = result.url;
      }
    }, () => { if (!controller.signal.aborted) sheetFailed = true; });
    return () => {
      controller.abort();
      lease?.release();
    };
  });

  $effect(() => {
    if (showSheet) paint(frame);
  });

  $effect(() => () => cancelAnimationFrame(animation));

  function paint(next: number) {
    frame = next;
    image?.style.setProperty('--frame-x', `${(frame % 6) * 20}%`);
    image?.style.setProperty('--frame-y', `${Math.floor(frame / 6) * (100 / 3)}%`);
  }

  function move(event: PointerEvent) {
    if (event.pointerType === 'touch') return;
    const area = image?.getBoundingClientRect();
    if (!area || event.clientY >= area.bottom || event.clientY < area.top) {
      leave();
      return;
    }
    hovering = true;
    pointerX = event.clientX;
    if (animation) return;
    animation = requestAnimationFrame(() => {
      animation = 0;
      if (!hovering || !image) return;
      const bounds = image.getBoundingClientRect();
      if (bounds.width > 0) paint(Math.max(0, Math.min(23, Math.floor(24 * (pointerX - bounds.left) / bounds.width))));
    });
  }

  function leave() {
    hovering = false;
    if (!rotating) paint(3);
  }

  function keys(event: KeyboardEvent) {
    if ((event.key === 'r' || event.key === 'R') && asset.sheetKey && !event.repeat) {
      rotating = !rotating;
      if (!rotating) paint(3);
      event.preventDefault();
      return;
    }
    if (!rotating) return;
    if (event.key === 'Escape') {
      rotating = false;
      paint(3);
    } else if (event.key === 'ArrowLeft') paint((frame + 23) % 24);
    else if (event.key === 'ArrowRight') paint((frame + 1) % 24);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<div class="asset-card" class:selected class:inspected data-asset-id={asset.assetId}>
  <button type="button" class="card-select" role="checkbox" aria-checked={selected} aria-label={`${asset.displayName}を選択`} onclick={choose}>
    {#if selected}<Check size={14} strokeWidth={2.2} />{/if}
  </button>
  <button type="button" class="card-detail" aria-expanded={inspected} aria-controls={inspected ? 'model-inspector' : undefined}
  aria-label={view === 'list' ? `${asset.displayName}の詳細、${category}、寸法 ${size}、三角形 ${formatCount(asset.triangles)}` : `${asset.displayName}の詳細`}
  aria-keyshortcuts={asset.sheetKey ? 'R' : undefined}
  aria-describedby={[asset.sheetKey && 'orbit-shortcut', asset.favorite && 'favorite-status'].filter(Boolean).join(' ') || undefined}
  onclick={(event) => { if (event.ctrlKey || event.metaKey || event.shiftKey) choose(event); else inspect(); }}
  onfocus={() => focused = true}
  onblur={() => { focused = false; rotating = false; if (!hovering) paint(3); }}
  onkeydown={keys}
  onpointerenter={move} onpointermove={move} onpointerleave={leave}
>
  <span class="card-preview" bind:this={image}>
    {#if poster && !posterFailed}
      <img src={poster} alt="" draggable="false" decoding="async" onerror={() => posterFailed = true} />
    {:else}
      <span class="card-placeholder"><Box size={view === 'list' ? 18 : 26} strokeWidth={1} />
        <span>{posterFailed ? '画像を読み込めません' : status[asset.previewStatus] ?? '画像なし'}</span>
      </span>
    {/if}
    {#if showSheet}
      <span class="card-sheet" style:background-image={`url("${sheet}")`}></span>
    {/if}
    {#if sheetFailed}
      <span class="card-orbit-error">360°画像を読み込めません</span>
    {:else if poster && (asset.previewStatus === 'updating' || asset.previewStatus === 'failed')}
      <span class="card-preview-status">{status[asset.previewStatus]}</span>
    {/if}
  </span>
  <span class="card-info">
    <span class="card-name">
      <strong title={asset.displayName}>{asset.displayName}</strong>
      {#if view === 'list' && asset.favorite}<Star class="list-favorite" size={12} fill="currentColor" aria-hidden="true" />{/if}
      {#if inspected && view === 'grid'}<span class="card-inspected" aria-hidden="true">表示中</span>{/if}
    </span>
    {#if view === 'grid'}
      <span class="card-meta"><span title={asset.categoryPath.join(' / ')}>{category}</span><span class="number" title={size}>{size}</span></span>
    {:else if sheetFailed || posterFailed || asset.previewStatus !== 'ready'}
      {@const previewMessage = sheetFailed ? '360°画像を読み込めません' : posterFailed ? '画像を読み込めません' : status[asset.previewStatus]}
      <span class="list-preview-state" title={previewMessage}>{previewMessage}</span>
    {/if}
  </span>
  {#if view === 'list'}
    <span class="list-category" title={asset.categoryPath.join(' / ')}>{category}</span>
    <span class="list-value list-dimensions number" title={size}>{asset.sizeCm ? formatCatalogSize(asset.sizeCm) : '—'}</span>
    <span class="list-value list-triangles number">{formatCount(asset.triangles)}</span>
  {/if}
  </button>
  {#if asset.favorite && view === 'grid'}<span class="card-favorite" aria-hidden="true" title="お気に入り"><Star size={13} fill="currentColor" strokeWidth={1.5} /></span>{/if}
</div>
