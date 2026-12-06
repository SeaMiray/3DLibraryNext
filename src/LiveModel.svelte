<script lang="ts">
  import { Minus, Plus, RotateCcw, Ruler, Box } from '@lucide/svelte';
  import { messageOf, type Vector } from './api';
  import { formatNumber } from './format';
  import type { ModelViewer, ViewSelection, Viewpoint } from './modelViewer';

  let { assetId, revision, sizeCm, fallback }: {
    assetId: string;
    revision: number;
    sizeCm: Vector | null;
    fallback: (message: string) => void;
  } = $props();
  let canvas = $state<HTMLCanvasElement>();
  let viewer = $state<ModelViewer>();
  let view = $state<ViewSelection>('angled');
  let parallel = $state(false);
  let wireframe = $state(false);
  let boundsVisible = $state(false);
  const viewpoints: [Viewpoint, string][] = [
    ['angled', '斜め'], ['front', '正面'], ['back', '背面'], ['left', '左側面'],
    ['right', '右側面'], ['top', '上面'], ['bottom', '底面'],
  ];

  $effect(() => {
    const element = canvas;
    const id = assetId;
    const sourceRevision = revision;
    if (!element) return;
    const controller = new AbortController();
    const report = (error: unknown) => {
      if (!controller.signal.aborted) fallback(messageOf(error));
    };
    viewer = undefined;
    view = 'angled';
    parallel = false;
    wireframe = false;
    boundsVisible = false;
    void import('./modelViewer').then(({ openModelViewer }) =>
      openModelViewer(element, id, sourceRevision, controller.signal, () => report('3D描画との接続が切れました。'), (next) => { view = next; }),
    ).then((result) => {
      if (!controller.signal.aborted) viewer = result;
    }, report);
    return () => controller.abort();
  });

  function keys(event: KeyboardEvent) {
    if (!viewer || event.ctrlKey || event.metaKey || event.altKey) return;
    switch (event.key) {
      case 'ArrowLeft': viewer.orbit(.13, 0); break;
      case 'ArrowRight': viewer.orbit(-.13, 0); break;
      case 'ArrowUp': viewer.orbit(0, -.13); break;
      case 'ArrowDown': viewer.orbit(0, .13); break;
      case '+': case '=': viewer.zoom(true); break;
      case '-': viewer.zoom(false); break;
      case 'Home': viewer.reset(); break;
      default: return;
    }
    event.preventDefault();
  }
</script>

<div class="model-stage" aria-busy={!viewer}>
  <canvas class="model-canvas" bind:this={canvas} tabindex="0" aria-label="3Dモデルビュー"
    aria-describedby="model-live-help" onkeydown={keys}>
    3Dモデルのキャンバス
  </canvas>
  {#if !viewer}<div class="model-stage-empty" role="status">3Dモデルを読み込み中…</div>{/if}
  {#if boundsVisible}
    {#if sizeCm}
      <dl class="model-bounds-legend" aria-label="分析済みの外形寸法（cm）">
        {#each ['幅', '奥行', '高さ'] as axis, index (axis)}
          <div><dt>{axis}</dt><dd class="number">{formatNumber(sizeCm[index])} cm</dd></div>
        {/each}
      </dl>
    {:else}
      <p class="model-bounds-legend">外形寸法は未解析</p>
    {/if}
  {/if}
</div>
<div class="model-live-tools">
  <label class="sr-only" for="model-viewpoint">3Dモデルの視点</label>
  <select id="model-viewpoint" disabled={!viewer} value={view} onchange={(event) => {
    const next = viewpoints.find(([key]) => key === event.currentTarget.value)?.[0];
    if (next) viewer?.setView(next);
  }}>
    {#each viewpoints as [key, name] (key)}<option value={key}>{name}</option>{/each}
    {#if view === 'free'}<option value="free" disabled>自由視点</option>{/if}
  </select>
  <button type="button" class="secondary" aria-pressed={parallel} disabled={!viewer}
    onclick={() => { parallel = !parallel; viewer?.setParallel(parallel); }}>平行投影</button>
  <button type="button" class="icon-button" title="縮小" aria-label="縮小" disabled={!viewer} onclick={() => viewer?.zoom(false)}><Minus size={16} strokeWidth={1.5} /></button>
  <button type="button" class="icon-button" title="拡大" aria-label="拡大" disabled={!viewer} onclick={() => viewer?.zoom(true)}><Plus size={16} strokeWidth={1.5} /></button>
  <button type="button" class="icon-button" title="視点をリセット" aria-label="視点をリセット" disabled={!viewer} onclick={() => viewer?.reset()}><RotateCcw size={16} strokeWidth={1.5} /></button>
</div>
<div class="model-inspection-tools" role="group" aria-label="モデルの表示ガイド">
  <button type="button" class="secondary" aria-pressed={wireframe} disabled={!viewer}
    onclick={() => { wireframe = !wireframe; viewer?.setWireframe(wireframe); }}><Box size={14} strokeWidth={1.5} /> ワイヤーフレーム</button>
  <button type="button" class="secondary" aria-pressed={boundsVisible} disabled={!viewer}
    onclick={() => { boundsVisible = !boundsVisible; viewer?.setBoundsVisible(boundsVisible); }}><Ruler size={14} strokeWidth={1.5} /> 寸法ガイド</button>
</div>
<p class="model-orbit-help" id="model-live-help">ドラッグ・矢印キーで回転、ホイール・＋／−で拡大縮小</p>
