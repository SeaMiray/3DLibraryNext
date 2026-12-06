<script lang="ts">
  import { ChevronDown, ChevronRight, FolderClosed, FolderOpen } from '@lucide/svelte';
  import type { Category } from './api';
  import { formatCount } from './format';

  let { categories, selected, counts, choose }: {
    categories: Category[];
    counts: Record<string, number>;
    selected: string | null;
    choose: (categoryId: string | null) => void;
  } = $props();

  let collapsed = $state<string[]>([]);
  let nodes = $derived.by(() => {
    const map = new Map<string | null, Category[]>();
    for (const category of categories) {
      const siblings = map.get(category.parentId) ?? [];
      siblings.push(category);
      map.set(category.parentId, siblings);
    }
    for (const siblings of map.values()) siblings.sort((a, b) => a.name.localeCompare(b.name, 'ja'));
    return map;
  });

  function toggle(id: string) {
    collapsed = collapsed.includes(id) ? collapsed.filter((value) => value !== id) : [...collapsed, id];
  }
</script>

<nav aria-label="カテゴリ">
  {@render children(null, new Set())}
</nav>

{#snippet children(parent: string | null, visited: Set<string>)}
  {@const items = nodes.get(parent) ?? []}
  {#if items.length}
    <ul class="tree-list">
      {#each items as category (category.id)}
        {#if !visited.has(category.id)}
          {@const hasChildren = Boolean(nodes.get(category.id)?.length)}
          {@const closed = collapsed.includes(category.id)}
          <li>
            <div class="tree-row" class:active={selected === category.id}>
              {#if hasChildren}
                <button type="button" class="tree-toggle" title={closed ? '展開' : '折りたたむ'} aria-label={`${category.name}を${closed ? '展開' : '折りたたむ'}`}
                  aria-expanded={!closed} onclick={() => toggle(category.id)}>
                  {#if closed}<ChevronRight size={13} />{:else}<ChevronDown size={13} />{/if}
                </button>
              {:else}
                <span class="tree-spacer"></span>
              {/if}
              <button class="tree-label" type="button" aria-current={selected === category.id ? 'true' : undefined}
                onclick={() => choose(category.id)} title={category.name}>
                {#if selected === category.id}<FolderOpen size={16} strokeWidth={1.45} />{:else}<FolderClosed size={16} strokeWidth={1.45} />{/if}
                <span>{category.name}</span>
                {#if counts[category.id] !== undefined}<small class="navigation-count number">{formatCount(counts[category.id])}<span class="sr-only">件</span></small>{/if}
              </button>
            </div>
            {#if !closed && hasChildren}{@render children(category.id, new Set([...visited, category.id]))}{/if}
          </li>
        {/if}
      {/each}
    </ul>
  {/if}
{/snippet}
