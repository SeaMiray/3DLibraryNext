<!-- Lucian UX/UI Prompt #416 · MIT License (c) 2026 Seokwoooo · https://lucianlabs.dev/uxui-prompt/#416 -->
<script module lang="ts">
  export type InspectorTab = 'preview' | 'info' | 'edit';
</script>

<script lang="ts">
  let { active, select }: { active: InspectorTab; select: (tab: InspectorTab) => void } = $props();

  const tabs: { id: InspectorTab; label: string }[] = [
    { id: 'preview', label: 'プレビュー' },
    { id: 'info', label: 'モデル情報' },
    { id: 'edit', label: '編集・送信' },
  ];
  let items: HTMLButtonElement[] = [];
  let index = $derived(tabs.findIndex((tab) => tab.id === active));
  function choose(next: number, focus = false) {
    if (next !== index) select(tabs[next].id);
    if (focus) items[next]?.focus({ preventScroll: true });
  }

  function keys(event: KeyboardEvent) {
    const { length } = tabs;
    switch (event.key) {
      case 'ArrowLeft': choose((index + length - 1) % length, true); break;
      case 'ArrowRight': choose((index + 1) % length, true); break;
      case 'Home': choose(0, true); break;
      case 'End': choose(length - 1, true); break;
      default: return;
    }
    event.preventDefault();
  }
</script>

<div class="u416-tl" role="tablist" aria-label="選択モデルの表示内容">
  {#each tabs as tab, i (tab.id)}
    <button class="u416-tab" type="button" role="tab" id={`inspector-tab-${tab.id}`} aria-controls={`inspector-${tab.id}`}
      aria-selected={active === tab.id} tabindex={active === tab.id ? 0 : -1} bind:this={items[i]}
      onclick={() => choose(i)} onkeydown={keys}>{tab.label}</button>
  {/each}
</div>

<style>
  .u416-tl { display: flex; gap: 12px; }
  .u416-tab { position: relative; flex: none; min-height: 32px; padding: 0 3px; color: var(--text-subtle); font-size: 12px; }
  .u416-tab:hover, .u416-tab[aria-selected="true"] { color: var(--text); }
  .u416-tab[aria-selected="true"]::after { content: ''; position: absolute; right: 0; bottom: 0; left: 0; height: 1px; background: var(--accent); }
</style>
