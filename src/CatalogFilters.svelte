<script lang="ts">
  import { tick } from 'svelte';
  import { Popover } from 'bits-ui';
  import { SlidersHorizontal, X } from '@lucide/svelte';
  import type { ModelFormat } from './api';
  import { formatOptions, rangeFields, type CatalogFilterValues, type RangeKey } from './filterFields';

  let { applied, disabled, apply }: {
    applied: CatalogFilterValues;
    disabled: boolean;
    apply: (filters: CatalogFilterValues) => void;
  } = $props();

  let open = $state(false);
  let form = $state<HTMLFormElement>();
  let format = $state<ModelFormat | ''>('');
  let tags = $state('');
  let ranges = $state<Partial<Record<RangeKey, string>>>({});
  const errorText = { integer: '0以上の整数で入力してください。', number: '0以上の数値で入力してください。', range: '最小値以上にしてください。' };
  let errors = $state<Partial<Record<RangeKey, keyof typeof errorText>>>({});
  let count = $derived(
    Number(Boolean(applied.modelFormat)) + Number(Boolean(applied.tags?.length)) +
    rangeFields.filter(({ min, max }) => applied[min] !== undefined || applied[max] !== undefined).length,
  );

  function loadDraft() {
    format = applied.modelFormat ?? '';
    tags = applied.tags?.join(', ') ?? '';
    ranges = {};
    errors = {};
    for (const { min, max } of rangeFields) {
      ranges[min] = applied[min]?.toString() ?? '';
      ranges[max] = applied[max]?.toString() ?? '';
    }
  }

  function readValue(key: RangeKey, integer: boolean, issues: typeof errors) {
    const text = ranges[key]?.trim().normalize('NFKC');
    if (!text) return undefined;
    const value = Number(text);
    if (!Number.isFinite(value) || value < 0 || (integer && !Number.isSafeInteger(value))) {
      issues[key] = integer ? 'integer' : 'number';
      return undefined;
    }
    return value;
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const next: CatalogFilterValues = {};
    const issues: typeof errors = {};
    const parsedTags = tags.split(/[,、，]+/).map((tag) => tag.trim()).filter(Boolean);
    if (parsedTags.length) next.tags = parsedTags;
    if (format) next.modelFormat = format;
    for (const { unit, min, max } of rangeFields) {
      const lowest = readValue(min, !unit, issues);
      const highest = readValue(max, !unit, issues);
      if (lowest !== undefined) next[min] = lowest;
      if (highest !== undefined) next[max] = highest;
      if (lowest !== undefined && highest !== undefined && lowest > highest) {
        issues[max] = 'range';
      }
    }
    errors = issues;
    if (Object.keys(issues).length) {
      await tick();
      form?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
      return;
    }
    apply(next);
    open = false;
  }
</script>

<Popover.Root bind:open onOpenChange={(visible) => { if (visible) loadDraft(); }}>
  <Popover.Trigger class={`secondary filter-button${count ? ' filter-active' : ''}`} {disabled}
    aria-label={count ? `絞り込み（${count}項目を適用中）` : '絞り込み'}>
    <span class="filter-mark" class:number={count > 0} aria-hidden="true">
      {#if count}{count}{:else}<SlidersHorizontal size={15} strokeWidth={1.5} />{/if}
    </span>
    絞り込み
  </Popover.Trigger>
  <Popover.Portal>
    <Popover.Content class="filter-popover" side="bottom" align="start" sideOffset={8} collisionPadding={16} aria-labelledby="catalog-filter-heading">
      <div class="filter-heading">
        <h2 id="catalog-filter-heading">絞り込み条件</h2>
        <Popover.Close class="icon-button" aria-label="絞り込みを閉じる"><X size={17} strokeWidth={1.5} /></Popover.Close>
      </div>
      <form class="filter-form" bind:this={form} onsubmit={submit}>
        <div class="filter-fields">
          <div class="filter-metadata">
            <label>ファイル形式<select bind:value={format}>
              <option value="">すべての形式</option>
              {#each Object.entries(formatOptions) as [value, label] (value)}<option {value}>{label}</option>{/each}
            </select></label>
            <label>タグ<input bind:value={tags} placeholder="カンマ区切り" /></label>
          </div>
          <div class="filter-ranges">
            {#each rangeFields as { label, unit, min, max } (min)}
              <fieldset class="filter-range">
                <legend>{label}{unit ? `（${unit}）` : ''}</legend>
                {#each [min, max] as key (key)}
                  {@const bound = key === min ? '最小' : '最大'}
                  <label>
                    <span>{bound}</span>
                    <input aria-label={`${label}の${bound}値`} class="number" inputmode={unit ? 'decimal' : 'numeric'}
                      value={ranges[key] ?? ''} aria-invalid={errors[key] ? 'true' : undefined}
                      aria-describedby={errors[key] ? `filter-error-${key}` : undefined}
                      oninput={(event) => {
                        ranges[key] = event.currentTarget.value;
                        delete errors[key];
                        if (key === min && errors[max] === 'range') delete errors[max];
                      }} />
                  </label>
                {/each}
                {#each [min, max] as key (key)}
                  {@const issue = errors[key]}
                  {#if issue}<p class="filter-error" id={`filter-error-${key}`}>{key === min ? '最小' : '最大'}値は{errorText[issue]}</p>{/if}
                {/each}
              </fieldset>
            {/each}
          </div>
        </div>
        <div class="form-actions filter-actions">
          {#if count}
            <button class="toolbar-button" type="button" onclick={() => { apply({}); open = false; }}>条件を解除</button>
          {/if}
          <button class="primary" type="submit">絞り込む</button>
        </div>
      </form>
    </Popover.Content>
  </Popover.Portal>
</Popover.Root>
