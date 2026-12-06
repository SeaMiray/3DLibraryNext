<script lang="ts">
  import { Box, Rotate3d, RotateCcw } from '@lucide/svelte';
  import type { AssetSummary } from './api';
  import LiveModel from './LiveModel.svelte';
  import OrbitStage from './OrbitStage.svelte';
  import PreviewQueueStatus from './PreviewQueueStatus.svelte';

  let { asset, entrypoint, archived }: { asset: AssetSummary; entrypoint: string; archived: boolean } = $props();
  let frame = $state(3);
  let orbitReady = $state(false);
  let live = $state(false);
  let liveError = $state('');
  let queueStatus = $state(false);
  let canOpenLive = $derived(/\.(?:glb|gltf)$/i.test(entrypoint));
  let showLive = $derived(live && canOpenLive);

  function changeMode(next: boolean) {
    if (live !== next) orbitReady = false;
    liveError = '';
    live = next;
  }

  function fallBack(error: string) {
    changeMode(false);
    liveError = error;
  }
</script>

<div class="model-preview">
  {#if !showLive && !archived && asset.previewStatus !== 'ready'}
    {#key asset.sourceRev}<PreviewQueueStatus assetId={asset.assetId} revision={asset.sourceRev} onStatus={(visible) => queueStatus = visible} />{/key}
  {/if}
  <div class="model-preview-stage">
    {#if canOpenLive}
      <div class="model-preview-modes" role="group" aria-label="モデルのプレビュー形式">
        <button type="button" aria-pressed={!showLive} onclick={() => changeMode(false)}><Rotate3d size={14} strokeWidth={1.5} /> 360°画像</button>
        <button type="button" aria-pressed={showLive} onclick={() => changeMode(true)}><Box size={14} strokeWidth={1.5} /> 3Dモデル</button>
      </div>
    {/if}
    {#if showLive}
      {#key asset.sourceRev}
        <LiveModel assetId={asset.assetId} revision={asset.sourceRev} sizeCm={asset.sizeCm} fallback={fallBack} />
      {/key}
    {:else}
      <OrbitStage {asset} {frame} showStatus={!queueStatus} onFrame={(angle) => frame = angle} onReady={(ready) => orbitReady = ready} descriptionId="model-orbit-help" />
    {/if}
  </div>
  {#if !showLive}
    {#if orbitReady}
      <div class="model-orbit-tools">
        <output class="number" for="model-angle">{frame * 15}°</output>
        <input id="model-angle" type="range" min="0" max="23" step="1" bind:value={frame}
          aria-label="回転角度" aria-valuetext={`${frame * 15}度`} />
        <button type="button" class="icon-button" aria-label="回転角度をリセット" title="回転角度をリセット" onclick={() => frame = 3}>
          <RotateCcw size={16} strokeWidth={1.5} />
        </button>
      </div>
      <p class="sr-only" id="model-orbit-help">ドラッグまたは左右キーで回転</p>
    {/if}
    {#if liveError}<p class="model-live-error" role="status">{liveError} 360°画像に戻しました。</p>{/if}
  {/if}
</div>
