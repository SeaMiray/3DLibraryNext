<script lang="ts">
  import { RotateCcw } from '@lucide/svelte';
  import type { AssetSummary } from './api';
  import { formatNumber, formatCount } from './format';
  import OrbitStage from './OrbitStage.svelte';

  let { models }: { models: [AssetSummary, AssetSummary] } = $props();
  let frame = $state(3);
  let leftReady = $state(false);
  let rightReady = $state(false);
  const dimensions = ['幅', '奥行', '高さ'];

  function difference(left: number | null | undefined, right: number | null | undefined, decimals: number) {
    if (left == null || right == null) return '—';
    const raw = right - left;
    const rounded = Math.sign(raw) * Math.round(Math.abs(raw) * 10 ** decimals) / 10 ** decimals;
    return `${rounded > 0 ? '+' : ''}${formatNumber(rounded === 0 ? 0 : rounded)}`;
  }
</script>

<div class="comparison-models">
  {#each models as asset, index (asset.assetId)}
    <section class="comparison-model" aria-label={asset.displayName}>
      <h3 title={asset.displayName}>{asset.displayName}</h3>
      <OrbitStage {asset} {frame} onFrame={(angle) => frame = angle} descriptionId="compare-orbit-help"
        onReady={(ready) => { if (index === 0) leftReady = ready; else rightReady = ready; }} />
    </section>
  {/each}
</div>
{#if leftReady || rightReady}
  <div class="comparison-orbit">
    <div class="model-orbit-tools">
      <output class="number" for="compare-angle">{frame * 15}°</output>
      <input id="compare-angle" type="range" min="0" max="23" step="1" bind:value={frame}
        aria-label="比較するモデルの回転角度" aria-valuetext={`${frame * 15}度`} />
      <button type="button" class="icon-button" aria-label="比較角度をリセット" title="比較角度をリセット" onclick={() => frame = 3}>
        <RotateCcw size={16} strokeWidth={1.5} />
      </button>
    </div>
    <p id="compare-orbit-help" class="model-orbit-help">ドラッグまたは矢印キーで回転{leftReady && rightReady ? '。左右の角度は連動します。' : '。'}</p>
  </div>
{/if}

<table class="comparison-metrics">
  <caption class="sr-only">寸法と三角形数の比較</caption>
  <thead><tr><th scope="col">項目</th><th scope="col">左のモデル</th><th scope="col">右のモデル</th><th scope="col">差（右 − 左）</th></tr></thead>
  <tbody>
    {#each dimensions as name, axis (name)}
      <tr>
        <th scope="row">{name} <span>cm</span></th>
        <td>{formatNumber(models[0].sizeCm?.[axis])}</td><td>{formatNumber(models[1].sizeCm?.[axis])}</td>
        <td>{difference(models[0].sizeCm?.[axis], models[1].sizeCm?.[axis], 2)}</td>
      </tr>
    {/each}
    <tr>
      <th scope="row">三角形</th><td>{formatCount(models[0].triangles)}</td><td>{formatCount(models[1].triangles)}</td>
      <td>{difference(models[0].triangles, models[1].triangles, 0)}</td>
    </tr>
  </tbody>
</table>
