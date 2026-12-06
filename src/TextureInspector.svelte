<script lang="ts">
  import { Dialog } from 'bits-ui';
  import { ImageIcon, X } from '@lucide/svelte';
  import { onMount } from 'svelte';
  import { api, messageOf, type AssetMeta, type EmbeddedTexture, type TextureSource } from './api';
  import { formatCount } from './format';

  let { meta }: { meta: AssetMeta } = $props();
  type Entry = {
    key: string;
    name: string;
    note: string;
    dimensions?: string;
    texture?: TextureSource;
    orm?: boolean;
  };
  const channels = ['カラー', 'R', 'G', 'B', 'アルファ'];
  const ormChannels = ['カラー', 'R 遮蔽', 'G 粗さ', 'B 金属度', 'アルファ'];
  const supportedFile = /\.(png|jpe?g|webp|bmp|tga|tiff?)$/i;
  const ormName = /(?:^|[_. -])orm(?:[_. -]|$)/i;
  let embeds = $state<EmbeddedTexture[]>([]);
  let embedsLoading = $state(false);
  let embedsProblem = $state('');
  let open = $state(false);
  let active = $state<Entry>();
  let pixels = $state.raw<ImageData>();
  let loading = $state(false);
  let problem = $state('');
  let channel = $state(0);
  let zoom = $state('fit');
  let canvas = $state<HTMLCanvasElement>();
  let stageWidth = $state(0);
  let stageHeight = $state(0);
  let opener: HTMLButtonElement | undefined;
  let grayscale: ImageData | undefined;
  let request = 0;

  let entries = $derived.by((): Entry[] => {
    const byPath = new Map(meta.analysis.textures.map((item) => [item.path, item]));
    const managed = meta.source.files.filter((file) => file.role === 'texture').map(({ path }): Entry => {
      const item = byPath.get(path);
      return {
        key: path,
        name: path,
        note: item ? `${item.semantic} / ${item.color_space}` : '同梱ファイル',
        dimensions: item?.width_px && item.height_px ? `${item.width_px} × ${item.height_px}` : undefined,
        texture: supportedFile.test(path) ? { kind: 'file', path } : undefined,
        orm: item?.semantic === 'orm' || ormName.test(path),
      };
    });
    const internal = embeds.map(({ index, name, orm }): Entry => ({
      key: `embedded:${index}`,
      name: name ?? `画像 ${index + 1}`,
      note: orm ? 'モデル内 / ORM' : 'モデル内',
      texture: { kind: 'embedded', index },
      orm: orm || Boolean(name && ormName.test(name)),
    }));
    const listed = new Set(managed.map((item) => item.key));
    const other = meta.analysis.textures.filter((item) =>
      (!item.path || !listed.has(item.path)) && !(internal.length && item.ref.startsWith('embedded:'))
    ).map((item, index): Entry => ({
      key: `analysis:${index}`,
      name: item.path ?? item.ref,
      note: `${item.semantic} / ${item.color_space}`,
      dimensions: item.width_px && item.height_px ? `${item.width_px} × ${item.height_px}` : undefined,
    }));
    return [...managed, ...internal, ...other];
  });
  let scale = $derived(pixels && zoom === 'fit'
    ? Math.max(0.01, Math.min(1, (stageWidth - 28) / pixels.width, (stageHeight - 28) / pixels.height))
    : Number(zoom) || 1);

  onMount(() => {
    let unmounted = false;
    if (/\.(glb|gltf)$/i.test(meta.source.entrypoint)) {
      embedsLoading = true;
      void api.embeddedTextures(meta.asset_id, meta.source_rev).then((result) => {
        if (!unmounted) embeds = result;
      }).catch((error) => {
        if (!unmounted) embedsProblem = messageOf(error);
      }).finally(() => {
        if (!unmounted) embedsLoading = false;
      });
    }
    return () => { unmounted = true; ++request; };
  });

  async function inspect(entry: Entry, trigger: HTMLButtonElement) {
    if (!entry.texture) return;
    opener = trigger;
    active = entry;
    channel = 0;
    zoom = 'fit';
    pixels = undefined;
    grayscale = undefined;
    problem = '';
    loading = true;
    open = true;
    const version = ++request;
    try {
      const buffer = await api.texturePreview(meta.asset_id, meta.source_rev, entry.texture);
      if (version !== request) return;
      if (!(buffer instanceof ArrayBuffer) || buffer.byteLength <= 8) throw new Error('画像データが不正です');
      const sizeOffset = buffer.byteLength - 8;
      const sizes = new DataView(buffer, sizeOffset);
      const width = sizes.getUint32(0, true);
      const height = sizes.getUint32(4, true);
      if (!width || !height || width * height * 4 !== sizeOffset) throw new Error('画像の寸法が不正です');
      pixels = new ImageData(new Uint8ClampedArray(buffer, 0, sizeOffset), width, height);
    } catch (error) {
      if (version === request) problem = messageOf(error);
    } finally {
      if (version === request) loading = false;
    }
  }

  $effect(() => {
    const target = canvas;
    const image = pixels;
    const selected = channel;
    if (!target || !image) return;
    const context = target.getContext('2d');
    if (!context) return;
    if (!selected) {
      context.putImageData(image, 0, 0);
      return;
    }
    const single = grayscale ??= context.createImageData(image.width, image.height);
    const source = image.data;
    const output = single.data;
    for (let index = 0; index < source.length; index += 4) {
      const value = source[index + selected - 1];
      output[index] = value;
      output[index + 1] = value;
      output[index + 2] = value;
      output[index + 3] = 255;
    }
    context.putImageData(single, 0, 0);
  });
</script>

<h3>テクスチャ <span class="number">{formatCount(entries.length)}</span></h3>
{#if entries.length}
  <ul class="texture-list">
    {#each entries as entry (entry.key)}
      <li>
        <span class="texture-name" title={entry.name}>{entry.name}</span>
        <small class="texture-note">{entry.note}</small>
        {#if entry.dimensions}<small class="texture-size number">{entry.dimensions}</small>{/if}
        {#if entry.texture}
          <button type="button" class="secondary" aria-haspopup="dialog" aria-label={`${entry.name}を表示`}
            onclick={(event) => void inspect(entry, event.currentTarget)}><ImageIcon size={15} strokeWidth={1.5} /> 表示</button>
        {/if}
      </li>
    {/each}
  </ul>
{:else if !embedsLoading && !embedsProblem}
  <p class="muted">{meta.analysis.status === 'pending' ? '解析結果を待っています' : 'テクスチャなし'}</p>
{/if}
{#if embedsLoading}<p class="muted" role="status">モデル内の画像を確認中…</p>{/if}
{#if embedsProblem}<p class="muted" role="status">モデル内の画像を読み込めませんでした。{embedsProblem}</p>{/if}

<Dialog.Root bind:open onOpenChange={(visible) => {
  if (!visible) {
    ++request;
    pixels = undefined;
    grayscale = undefined;
    loading = false;
  }
}}>
  <Dialog.Portal>
    <Dialog.Overlay class="modal-overlay" />
    <Dialog.Content class="modal-content texture-modal" onCloseAutoFocus={(event) => {
      if (opener?.isConnected) {
        event.preventDefault();
        opener.focus({ preventScroll: true });
      }
    }}>
      <div class="modal-heading">
        <Dialog.Title class="texture-title">{active?.name ?? 'テクスチャ'}</Dialog.Title>
        <Dialog.Close class="icon-button" aria-label="テクスチャを閉じる"><X size={19} strokeWidth={1.5} /></Dialog.Close>
      </div>
      <Dialog.Description class="sr-only">画像の拡大と成分表示</Dialog.Description>
      <div class="texture-toolbar">
        <div class="texture-channels" role="group" aria-label="チャンネル">
          {#each active?.orm ? ormChannels : channels as label, index}
            <button class="secondary" type="button" disabled={!pixels} aria-pressed={channel === index}
              onclick={() => channel = index}>{label}</button>
          {/each}
        </div>
        <label class="texture-zoom">倍率
          <select bind:value={zoom} disabled={!pixels}>
            <option value="fit">全体</option>
            <option value="0.5">50%</option>
            <option value="1">100%</option>
            <option value="2">200%</option>
            <option value="4">400%</option>
          </select>
        </label>
      </div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (the scrollable image must accept keyboard focus) -->
      <div class="texture-stage" role="region" aria-label="画像" tabindex="0" aria-busy={loading}
        bind:clientWidth={stageWidth} bind:clientHeight={stageHeight}>
        <div class="texture-image-layout">
          {#if pixels}
            <canvas bind:this={canvas} width={pixels.width} height={pixels.height}
              class:pixelated={scale >= 1} aria-label={active?.name}
              style:width={`${Math.max(1, pixels.width * scale)}px`}
              style:height={`${Math.max(1, pixels.height * scale)}px`}></canvas>
          {:else if problem}
            <span role="alert">{problem}</span>
          {:else if loading}
            <span role="status">画像を読み込み中…</span>
          {/if}
        </div>
      </div>
      {#if pixels}
        <div class="texture-footer number">{pixels.width} × {pixels.height} px <span>{Math.round(scale * 100)}%</span></div>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  .texture-list li { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; align-items: center; column-gap: 8px; padding: 6px 0; border-bottom: 1px solid var(--line); }
  .texture-name { grid-column: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .texture-note { grid-column: 1; grid-row: 2; color: var(--text-subtle); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .texture-size { grid-column: 2; grid-row: 1 / 3; color: var(--text-subtle); font-size: 11px; }
  .texture-list button { grid-column: 3; grid-row: 1 / 3; min-height: 36px; }
  :global(.modal-content.texture-modal) { width: min(920px, calc(100vw - 36px)); height: min(690px, calc(100dvh - 36px)); max-height: none; overflow: hidden; border-radius: var(--surface-radius); }
  :global(.texture-modal .texture-title) { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .texture-toolbar { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 6px 14px; padding: 8px 14px; border-bottom: 1px solid var(--line); }
  .texture-channels { display: flex; gap: 4px; flex-wrap: wrap; }
  .texture-channels button { min-height: 34px; }
  .texture-channels button[aria-pressed="true"] { color: var(--accent); background: var(--surface-active); border-color: var(--accent); }
  .texture-zoom { display: flex; align-items: center; gap: 8px; color: var(--text-subtle); }
  .texture-stage { flex: 1; min-height: 0; overflow: auto; background: var(--well); scrollbar-gutter: stable both-edges; }
  .texture-stage:focus-visible { outline-offset: -2px; }
  .texture-image-layout { min-height: 100%; min-width: 100%; width: max-content; display: grid; place-items: center; padding: 14px; }
  .texture-image-layout > span { width: min(42ch, 72vw); overflow-wrap: anywhere; text-align: center; }
  canvas { display: block; background: repeating-conic-gradient(var(--surface-active) 0% 25%, var(--surface) 0% 50%) 50% / 18px 18px; }
  canvas.pixelated { image-rendering: pixelated; }
  .texture-footer { display: flex; justify-content: space-between; padding: 7px 14px; border-top: 1px solid var(--line); color: var(--text-subtle); }
</style>
