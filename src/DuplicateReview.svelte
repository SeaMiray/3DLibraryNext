<script lang="ts">
  import { onMount } from 'svelte';
  import { Archive, LayoutGrid } from '@lucide/svelte';
  import { api, messageOf } from './api';
  import type { DuplicateCursor, DuplicateGroup, ExactSource } from './api';
  import { formatCount } from './format';

  let { browseEnabled, onBrowse }: {
    browseEnabled: boolean;
    onBrowse: (source: ExactSource, archived: boolean) => void;
  } = $props();

  let includeArchived = $state(false);
  let groups = $state<DuplicateGroup[]>([]);
  let nextCursor = $state<DuplicateCursor | null>(null);
  let loading = $state(false);
  let loaded = $state(false);
  let problem = $state('');
  let requestId = 0;

  onMount(() => {
    void load();
    return () => { ++requestId; };
  });

  async function load(append = false) {
    if (append && (loading || !nextCursor)) return;
    const id = ++requestId;
    const after = append ? nextCursor : null;
    if (!append) {
      groups = [];
      nextCursor = null;
      loaded = false;
    }
    loading = true;
    problem = '';
    try {
      const page = await api.duplicateGroups(includeArchived, after);
      if (requestId !== id) return;
      groups = append ? [...groups, ...page.groups] : page.groups;
      nextCursor = page.nextCursor;
      loaded = true;
    } catch (error) {
      if (requestId === id) problem = messageOf(error);
    } finally {
      if (requestId === id) loading = false;
    }
  }
</script>

<div class="duplicate-review">
  <label class="duplicate-toggle">
    <input type="checkbox" checked={includeArchived} onchange={(event) => {
      includeArchived = event.currentTarget.checked;
      void load();
    }} /> アーカイブ済みも照合する
  </label>
  {#if !browseEnabled}<p class="muted">インスペクタの編集を保存するか取り消すと、一覧を開けます。</p>{/if}
  {#if problem}
    <p class="error-text" role="alert">{problem}</p>
    <button class="secondary" type="button" onclick={() => void load(groups.length > 0)}>再試行</button>
  {/if}
  {#if groups.length}
    <ul class="duplicate-groups" aria-label="重複グループ">
      {#each groups as group (`${group.source.bundleHash}:${group.source.entrypoint}`)}
        <li>
          <div class="duplicate-group-name"><strong>{group.name}</strong><small class="muted">{group.source.entrypoint}</small></div>
          <div class="duplicate-group-actions">
            {#if group.activeCount}
              <button class="secondary" type="button" disabled={!browseEnabled}
                aria-label={`${group.name} のライブラリ ${group.activeCount} 件を表示`} onclick={() => onBrowse(group.source, false)}>
                <LayoutGrid size={14} strokeWidth={1.5} /> ライブラリ {formatCount(group.activeCount)} 件
              </button>
            {/if}
            {#if group.archivedCount}
              <button class="secondary" type="button" disabled={!browseEnabled}
                aria-label={`${group.name} のアーカイブ ${group.archivedCount} 件を表示`} onclick={() => onBrowse(group.source, true)}>
                <Archive size={14} strokeWidth={1.5} /> アーカイブ {formatCount(group.archivedCount)} 件
              </button>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
  {:else if loaded}
    <p class="muted">該当する重複はありません。</p>
  {/if}
  {#if loading}<p class="muted" role="status">現在版の構成ファイルを照合中…</p>{/if}
  {#if nextCursor && !problem}
    <button class="secondary duplicate-more" type="button" disabled={loading} onclick={() => void load(true)}>さらに表示</button>
  {/if}
</div>
