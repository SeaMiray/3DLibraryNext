<script lang="ts">
  import { onMount } from 'svelte';
  import { BookmarkPlus, Pencil, Trash2 } from '@lucide/svelte';
  import { api, messageOf } from './api';
  import type { AssetFilters, Category, SearchPreset, SearchSort } from './api';
  import { categoryOptions, formatCount, formatNumber } from './format';
  import { formatOptions, rangeFields } from './filterFields';

  let { filters, sort, categories, applyEnabled, onApply, onSaved, onDeleted }: {
    filters: AssetFilters;
    sort: SearchSort;
    categories: Category[];
    applyEnabled: boolean;
    onApply: (preset: SearchPreset) => void;
    onSaved: (preset: SearchPreset) => void;
    onDeleted: (id: string) => void;
  } = $props();

  let items = $state<SearchPreset[]>([]);
  let loaded = $state(false);
  let editing = $state<{ preset: SearchPreset | null; name: string; useCurrent: boolean } | null>(null);
  let deleting = $state<SearchPreset | null>(null);
  let busy = $state(false);
  let problem = $state('');
  let status = $state('');
  let options = $derived(categoryOptions(categories));
  let disposed = false;

  onMount(() => {
    void load();
    return () => { disposed = true; };
  });

  async function load() {
    busy = true;
    problem = '';
    try {
      items = await api.searchPresets();
      loaded = true;
      if (!items.length && !editing) begin(null);
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  function begin(preset: SearchPreset | null) {
    deleting = null;
    problem = '';
    status = '';
    editing = { preset, name: preset?.name ?? '', useCurrent: !preset };
  }

  function startDelete(preset: SearchPreset) {
    editing = null;
    problem = '';
    status = '';
    deleting = preset;
  }

  async function save() {
    const form = editing;
    if (!form || busy || !form.name.trim()) return;
    busy = true;
    problem = '';
    try {
      const source = form.useCurrent ? { filters, sort } : (form.preset ?? { filters, sort });
      const saved = await api.saveSearchPreset(form.preset?.id ?? null, form.name.trim(), source.filters, source.sort);
      if (disposed) return;
      items = [...items.filter((item) => item.id !== saved.id), saved].sort((a, b) => a.name.localeCompare(b.name, 'ja'));
      onSaved(saved);
      editing = null;
      status = `「${saved.name}」を保存しました。`;
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  async function remove() {
    const preset = deleting;
    if (!preset || busy) return;
    busy = true;
    problem = '';
    try {
      await api.deleteSearchPreset(preset.id);
      if (disposed) return;
      items = items.filter((item) => item.id !== preset.id);
      onDeleted(preset.id);
      deleting = null;
      status = `「${preset.name}」を削除しました。`;
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  function outline(value: AssetFilters, order: SearchSort) {
    const parts = [value.archived ? 'アーカイブ' : 'ライブラリ'];
    if (value.favoritesOnly) parts.push('お気に入り');
    if (value.exactSource) parts.push(`完全一致 ${value.exactSource.entrypoint}`);
    if (value.categoryId) parts.push(options.find((item) => item.id === value.categoryId)?.name ?? 'カテゴリ不明');
    if (value.query) parts.push(`「${value.query}」`);
    if (value.tags?.length) parts.push(`タグ ${value.tags.join('、')}`);
    if (value.modelFormat) parts.push(formatOptions[value.modelFormat]);
    for (const { label, unit, min, max } of rangeFields) {
      if (value[min] === undefined && value[max] === undefined) continue;
      const format = unit ? formatNumber : formatCount;
      parts.push(`${label} ${format(value[min])}〜${format(value[max])}${unit ? ` ${unit}` : ''}`);
    }
    parts.push(order === 'updated' ? '更新順' : '名前順');
    return parts.join(' · ');
  }
</script>

<div class="preset-panel">
  {#if problem}<p class="error-text" role="alert">{problem}</p>{/if}
  {#if status}<p class="muted" role="status">{status}</p>{/if}
  {#if !loaded}
    {#if busy}<p class="muted" role="status">検索プリセットを読み込み中…</p>
    {:else}<button class="secondary" type="button" onclick={() => void load()}>再試行</button>{/if}
  {:else}
    {#if !applyEnabled}<p class="muted">インスペクタの編集を保存するか取り消すとプリセットを適用できます。</p>{/if}
    {#if items.length}
      <ul class="preset-list" aria-label="保存した検索">
        {#each items as item (item.id)}
          {@const caption = outline(item.filters, item.sort)}
          <li>
            <button class="preset-apply" type="button" aria-label={`${item.name} を適用`} disabled={busy || !applyEnabled} onclick={() => onApply(item)}>
              <strong>{item.name}</strong><small class="muted" title={caption}>{caption}</small>
            </button>
            <button class="icon-button" type="button" aria-label={`${item.name} を編集`} disabled={busy} onclick={() => begin(item)}><Pencil size={14} strokeWidth={1.5} /></button>
            <button class="icon-button" type="button" aria-label={`${item.name} を削除`} disabled={busy} onclick={() => startDelete(item)}><Trash2 size={14} strokeWidth={1.5} /></button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if deleting}
      <div class="preset-edit">
        <p>「{deleting.name}」をプリセット一覧から削除しますか？</p>
        <div class="form-actions">
          <button class="secondary" type="button" disabled={busy} onclick={() => deleting = null}>取り消す</button>
          <button class="primary" type="button" disabled={busy} onclick={() => void remove()}>削除する</button>
        </div>
      </div>
    {:else if editing}
      <form class="preset-edit" onsubmit={(event) => { event.preventDefault(); void save(); }}>
        <label for="preset-name">プリセット名</label>
        <input id="preset-name" bind:value={editing.name} maxlength="255" disabled={busy} placeholder="例：小型の建築モデル" />
        {#if editing.preset}
          <label class="preset-checkbox"><input type="checkbox" bind:checked={editing.useCurrent} disabled={busy} /> 適用中の検索条件で更新</label>
        {/if}
        <p class="muted preset-summary">{editing.useCurrent ? outline(filters, sort) : outline(editing.preset!.filters, editing.preset!.sort)}</p>
        <div class="form-actions">
          <button type="button" class="secondary" disabled={busy} onclick={() => editing = null}>取り消す</button>
          <button class="primary" type="submit" disabled={busy || !editing.name.trim()}>{editing.preset ? '変更を保存' : '条件を保存'}</button>
        </div>
      </form>
    {:else}
      <button type="button" class="secondary preset-create" disabled={busy} onclick={() => begin(null)}><BookmarkPlus size={15} strokeWidth={1.5} /> 現在の検索条件を保存</button>
    {/if}
  {/if}
</div>
