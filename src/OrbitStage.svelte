<script lang="ts">
  import { Box } from '@lucide/svelte';
  import type { AssetSummary } from './api';
  import { posters, sheets, type PreviewLease } from './preview';

  let { asset, frame, onFrame, descriptionId, onReady, showStatus = true }: {
    asset: AssetSummary;
    frame: number;
    onFrame: (frame: number) => void;
    descriptionId: string;
    onReady?: (ready: boolean) => void;
    showStatus?: boolean;
  } = $props();

  const status = { pending: 'プレビュー生成待ち', ready: 'プレビュー画像なし', failed: 'プレビュー生成に失敗しました', updating: 'プレビュー更新中' };
  let poster = $state<string | null>(null);
  let sheet = $state<string | null>(null);
  let failed = $state(false);
  let drag = $state<{ id: number; start: number; frame: number }>();

  $effect(() => {
    const key = asset.posterKey;
    poster = null;
    if (!key) return;
    const controller = new AbortController();
    let lease: PreviewLease | undefined;
    void posters.load(key, controller.signal, false).then((result) => {
      if (controller.signal.aborted) result.release();
      else { lease = result; poster = result.url; }
    }, () => {});
    return () => { controller.abort(); lease?.release(); };
  });

  $effect(() => {
    const key = asset.sheetKey;
    sheet = null;
    failed = false;
    if (!key) return;
    const controller = new AbortController();
    let lease: PreviewLease | undefined;
    void sheets.load(key, controller.signal, true).then((result) => {
      if (controller.signal.aborted) result.release();
      else { lease = result; sheet = result.url; }
    }, () => { if (!controller.signal.aborted) failed = true; });
    return () => { controller.abort(); lease?.release(); };
  });

  $effect(() => { onReady?.(Boolean(sheet)); });

  function rotate(next: number) { onFrame(((next % 24) + 24) % 24); }

  function start(event: PointerEvent) {
    if (!event.isPrimary || event.button !== 0 || !(event.currentTarget instanceof HTMLElement)) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    drag = { id: event.pointerId, start: event.clientX, frame };
  }

  function move(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.id || !(event.currentTarget instanceof HTMLElement)) return;
    const width = event.currentTarget.clientWidth;
    if (width > 0) rotate(drag.frame + Math.round((event.clientX - drag.start) * 24 / width));
  }

  function stop(event: PointerEvent) { if (drag?.id === event.pointerId) drag = undefined; }

  function keys(event: KeyboardEvent) {
    if (event.key === 'ArrowLeft') rotate(frame - 1);
    else if (event.key === 'ArrowRight') rotate(frame + 1);
    else if (event.key === 'Home') onFrame(3);
    else return;
    event.preventDefault();
  }
</script>

<div class="model-stage" class:dragging={Boolean(drag)}>
  {#if sheet}
    <div class="model-sheet" aria-hidden="true" style:background-image={`url("${sheet}")`}
      style:background-position={`${(frame % 6) * 20}% ${Math.floor(frame / 6) * (100 / 3)}%`}></div>
    <button type="button" class="model-orbit" aria-label={`${asset.displayName}を回転`} aria-describedby={descriptionId}
      onpointerdown={start} onpointermove={move} onpointerup={stop} onpointercancel={stop} onlostpointercapture={stop} onkeydown={keys}></button>
  {:else if poster}
    <img src={poster} alt={asset.displayName} draggable="false" onerror={() => { poster = null; }} />
  {:else}
    <div class="model-stage-empty"><Box size={34} strokeWidth={1} />{#if showStatus}<span>{status[asset.previewStatus]}</span>{/if}</div>
  {/if}
</div>
{#if failed}
  <p class="model-orbit-help" role="status">360°画像を読み込めませんでした。</p>
{:else if !sheet && asset.sheetKey}
  <p class="model-orbit-help" role="status">360°画像を読み込み中…</p>
{/if}
