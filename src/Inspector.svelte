<script lang="ts">
  import { ChevronDown, MoveUpRight, PanelRightClose, Send } from '@lucide/svelte';
  import { tick } from 'svelte';
  import type { AssetDetail, Category, Delivery, Editorial, EditorialPatch, TagAction, UeTarget } from './api';
  import { api, messageOf } from './api';
  import { categoryOptions, fileBytes, formatCatalogSize, formatCount, formatDate, formatNumber, formatSize, stateName } from './format';
  import RevisionHistory from './RevisionHistory.svelte';
  import InspectorTabs, { type InspectorTab } from './InspectorTabs.svelte';
  import ModelPreview from './ModelPreview.svelte';
  import TextureInspector from './TextureInspector.svelte';

  let { ids, details, loading, archived, categories, targets, deliveries, onDirty, onUpdate, onSend, onDrag, onTagsUpdated, onClose }: {
    ids: string[];
    details: AssetDetail[];
    loading: boolean;
    archived: boolean;
    categories: Category[];
    targets: UeTarget[];
    deliveries: Delivery[];
    onDirty: (dirty: boolean) => void;
    onUpdate: (updated: AssetDetail[]) => void;
    onSend: (target: UeTarget) => void;
    onDrag: () => void;
    onTagsUpdated: () => Promise<void>;
    onClose: () => void;
  } = $props();

  type Field = 'name' | 'category' | 'tags' | 'era' | 'style' | 'uses' | 'note' | 'areas' | 'weight' | 'slope';
  const fields: { key: Field; label: string }[] = [
    { key: 'tags', label: 'タグ' },
    { key: 'era', label: '時代' },
    { key: 'style', label: 'テイスト' },
    { key: 'uses', label: '用途' },
    { key: 'note', label: 'メモ' },
    { key: 'areas', label: '所属エリア' },
    { key: 'weight', label: '出現重み' },
    { key: 'slope', label: '最大傾斜 °' },
  ];
  let draft = $state<Partial<Record<Field, string>>>({});
  let busy = $state(false);
  let message = $state('');
  let conflicts = $state<AssetDetail[]>([]);
  let applied = new Set<string>();
  let targetKey = $state('');
  let scroll = $state<HTMLDivElement>();
  let scaleCm = $state('');
  let scaleMessage = $state('');
  let settingScale = $state(false);
  let tagAction = $state<TagAction>('add');
  let tagText = $state('');
  let tagResult = $state<{ text: string; error?: boolean }>();
  let tagInput = $state<HTMLInputElement>();
  let tab = $state<InspectorTab>('preview');
  let only = $derived(ids.length === 1 ? details[0] : undefined);
  let changed = $derived(Object.keys(draft).length > 0);
  let bulkTagsPending = $derived(Boolean(tagText.trim()));
  let activeTarget = $derived(targets.find((target) => idOf(target) === targetKey) ?? targets[0]);
  let options = $derived(categoryOptions(categories));
  let lastDelivery = $derived(deliveries.find((delivery) => delivery.assetId === only?.summary.assetId &&
    delivery.projectId === activeTarget?.projectId && delivery.profileId === activeTarget?.profileId &&
    delivery.revision === activeTarget?.revision));
  const statuses = { pending: '解析待ち', ready: '解析済み', partial: '一部解析済み', failed: '解析失敗' };
  const units = { file: 'ファイル', profile: 'プロファイル', user: 'ユーザー指定', unknown: '不明' };

  $effect(() => onDirty(changed || busy || settingScale || bulkTagsPending));
  $effect(() => {
    ids;
    if (scroll) scroll.scrollTop = 0;
    scaleCm = '';
    scaleMessage = '';
    tagAction = 'add';
    tagText = '';
    tagResult = undefined;
    tab = 'preview';
  });

  function selectTab(next: InspectorTab) {
    tab = next;
    if (scroll) scroll.scrollTop = 0;
  }

  function idOf(target: UeTarget) {
    return `${target.projectId}:${target.profileId}:${target.revision}`;
  }

  function value(field: Field, detail: AssetDetail): string {
    const editorial = detail.meta.editorial;
    switch (field) {
      case 'name': return detail.summary.displayName;
      case 'category': return detail.summary.categoryId ?? '';
      case 'tags': return editorial.tags.join(', ');
      case 'era': return editorial.era ?? '';
      case 'style': return editorial.style.join(', ');
      case 'uses': return editorial.uses.join(', ');
      case 'note': return editorial.note;
      case 'areas': return editorial.placement.area_ids.join(', ');
      case 'weight': return String(editorial.placement.spawn_weight ?? '');
      case 'slope': return String(editorial.placement.max_slope_deg ?? '');
    }
  }

  function shared(field: Field) {
    const first = details[0] ? value(field, details[0]) : '';
    const mixed = details.some((detail) => value(field, detail) !== first);
    return { text: draft[field] ?? (mixed ? '' : first), mixed };
  }

  function write(field: Field, text: string) {
    draft[field] = text;
    applied.clear();
    message = '';
    conflicts = [];
  }

  function reset() {
    draft = {};
    applied.clear();
    conflicts = [];
    message = '';
  }

  function list(text: string) {
    return [...new Set(text.split(/[,、，\r\n]+/).map((part) => part.trim()).filter(Boolean))];
  }

  async function saveTags() {
    if (loading || busy || changed || ids.length < 2 || ids.length > 1000 || details.length !== ids.length) return;
    const tags = list(tagText);
    if (!tags.length) { tagResult = { text: 'タグを入力してください。', error: true }; return; }
    busy = true;
    tagResult = undefined;
    try {
      const count = await api.updateTags(ids, tagAction, tags);
      tagText = '';
      if (count) await onTagsUpdated();
      tagResult = { text: count ? `${formatCount(count)}件のアセットのタグを${tagAction === 'add' ? '追加' : '削除'}しました。` : 'タグの変更はありません。' };
    } catch (error) {
      tagResult = { text: messageOf(error), error: true };
    } finally {
      busy = false;
      await tick();
      tagInput?.focus();
    }
  }

  function numeric(text: string, max: number, label: string) {
    if (!text.trim()) return null;
    const number = Number(text);
    if (!Number.isFinite(number) || number < 0 || number > max) throw new Error(`${label}の範囲を確認してください`);
    return number;
  }

  function patchFor(detail: AssetDetail): EditorialPatch {
    const patch: EditorialPatch = {};
    const editorial: Partial<Editorial> = {};
    if (draft.name !== undefined) {
      patch.display_name = draft.name.trim();
      if (!patch.display_name) throw new Error('表示名を入力してください');
    }
    if (draft.category !== undefined) patch.category_id = draft.category || null;
    if (draft.tags !== undefined) editorial.tags = list(draft.tags);
    if (draft.era !== undefined) editorial.era = draft.era.trim() || null;
    if (draft.style !== undefined) editorial.style = list(draft.style);
    if (draft.uses !== undefined) editorial.uses = list(draft.uses);
    if (draft.note !== undefined) editorial.note = draft.note;
    if (draft.areas !== undefined || draft.weight !== undefined || draft.slope !== undefined) {
      const current = detail.meta.editorial.placement;
      editorial.placement = {
        area_ids: draft.areas === undefined ? current.area_ids : list(draft.areas),
        spawn_weight: draft.weight === undefined ? current.spawn_weight : numeric(draft.weight, Number.MAX_VALUE, '出現重み'),
        max_slope_deg: draft.slope === undefined ? current.max_slope_deg : numeric(draft.slope, 90, '最大傾斜'),
      };
    }
    if (Object.keys(editorial).length) patch.editorial = editorial;
    return patch;
  }

  async function save(reapply = false) {
    if (loading || busy || !changed || details.length !== ids.length || (!reapply && conflicts.length)) return;
    let updates: { detail: AssetDetail; patch: EditorialPatch }[];
    try {
      updates = details.filter((detail) => !applied.has(detail.summary.assetId))
        .map((detail) => ({ detail, patch: patchFor(detail) }));
    } catch (error) {
      message = messageOf(error);
      return;
    }

    busy = true;
    message = '';
    conflicts = [];
    const latest: AssetDetail[] = [];
    const errors: string[] = [];
    try {
      for (const { detail, patch } of updates) {
        const { assetId, editRev, displayName } = detail.summary;
        try {
          latest.push(await api.edit(assetId, editRev, patch));
          applied.add(assetId);
        } catch (error) {
          const current = await api.asset(assetId).catch(() => null);
          if (current && current.summary.editRev !== editRev) {
            conflicts = [...conflicts, current];
            latest.push(current);
          } else {
            errors.push(`${displayName} — ${messageOf(error)}`);
          }
        }
      }
      onUpdate(latest);
      if (!conflicts.length && !errors.length) reset();
      else message = [...(conflicts.length ? [`${conflicts.length}件が別の操作で更新されました。`] : []), ...errors].join('\n');
    } finally {
      busy = false;
    }
  }

  async function applyScale(id: string) {
    const scale = Number(scaleCm.trim());
    if (!Number.isFinite(scale) || scale <= 0) {
      scaleMessage = '0より大きい数値を入力してください。';
      return;
    }
    settingScale = true;
    scaleMessage = '';
    try {
      await api.setUnitScale(id, scale);
      onUpdate([await api.asset(id)]);
      scaleMessage = '再解析をキューに追加しました。';
    } catch (error) { scaleMessage = messageOf(error); }
    finally { settingScale = false; }
  }

  function fieldLabel(field: Field) {
    if (field === 'name') return '表示名';
    if (field === 'category') return 'カテゴリ';
    return fields.find((item) => item.key === field)?.label;
  }

  function displayConflict(field: Field, text: string) {
    if (field === 'category') return options.find((item) => item.id === text)?.name ?? '未分類';
    return text || '（空）';
  }
</script>

<aside class="inspector pane" id="model-inspector" aria-label="選択モデル">
  <div class="inspector-head">
    <div>
      <h2 title={only?.summary.displayName}>{only?.summary.displayName ?? (ids.length > 1 ? `${formatCount(ids.length)}件を選択` : '選択モデル')}</h2>
      {#if only}
        <p title={only.meta.source.entrypoint}>{only.meta.source.entrypoint}</p>
      {/if}
    </div>
    <button class="icon-button" type="button" aria-label="モデル詳細を閉じる" title="モデル詳細を閉じる"
      disabled={busy || changed || bulkTagsPending || settingScale} onclick={onClose}><PanelRightClose size={18} strokeWidth={1.5} /></button>
  </div>
  {#if only && !loading}
    <div class="inspector-tabbar"><InspectorTabs active={tab} select={selectTab} /></div>
  {/if}
  <div class="inspector-scroll" bind:this={scroll}>
    {#if loading || !details.length}
      <p class="muted inspector-message">{loading ? '詳細を取得中…' : '詳細を取得できませんでした'}</p>
    {:else}
      {#if only}
        {@const a = only.meta.analysis}
        <div id="inspector-preview" role="tabpanel" aria-labelledby="inspector-tab-preview" hidden={tab !== 'preview'} class="inspector-panel">
          {#if tab === 'preview'}
            {#key only.summary.assetId}<ModelPreview asset={only.summary} entrypoint={only.meta.source.entrypoint} {archived} />{/key}
          {/if}
          <dl class="model-summary">
            <div><dt>寸法（cm）</dt><dd>{formatCatalogSize(a.size_cm)}</dd></div>
            <div><dt>三角形</dt><dd>{formatCount(a.triangles)}</dd></div>
          </dl>
        </div>
        <div id="inspector-info" role="tabpanel" aria-labelledby="inspector-tab-info" hidden={tab !== 'info'} class="inspector-panel">
          <section class="inspection-section inspection-identity">
            <div class="asset-revision"><span>{only.meta.source.entrypoint}</span><span class="number">v{only.meta.source_rev}</span></div>
            {#key only.summary.assetId}
              <RevisionHistory assetId={only.summary.assetId} name={only.summary.displayName} headRevision={only.summary.sourceRev}
                onRestore={(detail) => onUpdate([detail])} />
            {/key}
          </section>
          <section class="inspection-section">
            <h3>寸法・メッシュ</h3>
            <dl class="primary-metric">
              <dt>幅 × 奥行 × 高さ · cm</dt><dd>{formatSize(a.size_cm)}</dd>
            </dl>
            <dl class="metrics">
              <dt>最小 / 最大 Z · cm</dt><dd>{formatNumber(a.bounds_min_cm?.[2])} / {formatNumber(a.bounds_max_cm?.[2])}</dd>
              <dt>頂点</dt><dd>{formatCount(a.vertices)}</dd>
              <dt>三角形</dt><dd>{formatCount(a.triangles)}</dd>
              <dt>単位の出所</dt><dd>{units[a.unit_source]}</dd>
              <dt>解析</dt><dd>{statuses[a.status]}</dd>
            </dl>
            {#if a.diagnostics?.length}
              <ul class="diagnostics">
                {#each a.diagnostics as item}<li title={item.code}>{item.message}{item.ref ? ` — ${item.ref}` : ''}</li>{/each}
              </ul>
            {/if}
            <details class="inline-details" open={a.unit_source === 'unknown'}>
              <summary><ChevronDown size={13} /> 単位補正</summary>
              <form class="scale-form" onsubmit={(event) => {
                event.preventDefault();
                if (only) void applyScale(only.summary.assetId);
              }}>
                <label for="scale-cm">モデルの1単位に相当する長さ · cm</label>
                <div class="path-field">
                  <input id="scale-cm" inputmode="decimal" bind:value={scaleCm} />
                  <button class="secondary" type="submit" disabled={settingScale || busy || !scaleCm.trim()}>再解析</button>
                </div>
                {#if scaleMessage}<p class="muted" role="status">{scaleMessage}</p>{/if}
              </form>
            </details>
            {#if a.meshes.length}
              <details class="inline-details">
                <summary><ChevronDown size={13} /> メッシュ・UV・スロット <span class="number">{a.meshes.length}</span></summary>
                <ul>{#each a.meshes as mesh}<li><strong>{mesh.name}</strong><span>UV · {mesh.uv_sets.join(', ') || '—'}</span><span>材質 · {mesh.slots.join(', ') || '—'}</span></li>{/each}</ul>
              </details>
            {/if}
          </section>
          <section class="inspection-section">
            {#if tab === 'info'}
              {#key `${only.summary.assetId}:${only.meta.source_rev}`}
                <TextureInspector meta={only.meta} />
              {/key}
            {/if}
            <details class="inline-details">
              <summary><ChevronDown size={13} /> ソースファイル <span class="number">{only.meta.source.files.length}</span></summary>
              <ul class="file-list">{#each only.meta.source.files as file}<li><span title={file.blake3}>{file.path}</span><small>{file.role}</small><small class="number">{fileBytes(file.byte_length)}</small></li>{/each}</ul>
            </details>
            <p class="update-time number">{formatDate(only.meta.updated_at)}</p>
          </section>
        </div>
      {:else}
        <form class="inspection-section bulk-tags-form" onsubmit={(event) => { event.preventDefault(); void saveTags(); }}>
          <h3>タグの一括編集</h3>
          {#if ids.length > 1000}
            <p class="muted">一度に編集できるのは1,000件までです。</p>
          {:else}
            <fieldset disabled={busy || changed || details.length !== ids.length}>
              <label class="sr-only" for="bulk-tag-action">タグの操作</label>
              <select id="bulk-tag-action" bind:value={tagAction} onchange={() => { tagResult = undefined; }}>
                <option value="add">タグを追加</option>
                <option value="remove">指定したタグを削除</option>
              </select>
              <label class="sr-only" for="bulk-tag-text">変更するタグ</label>
              <input id="bulk-tag-text" bind:this={tagInput} bind:value={tagText} placeholder="タグをカンマで区切って入力"
                oninput={() => { tagResult = undefined; }} />
              {#if bulkTagsPending}
                <div class="form-actions">
                  <button class="secondary" type="button" onclick={() => { tagText = ''; tagResult = undefined; tagInput?.focus(); }}>取り消す</button>
                  <button class="primary" type="submit">{busy ? '処理中…' : tagAction === 'add' ? '追加' : '削除'}</button>
                </div>
              {/if}
            </fieldset>
            {#if tagResult}<p class:form-message={tagResult.error} class="bulk-tags-result" role={tagResult.error ? 'alert' : 'status'}>{tagResult.text}</p>{/if}
          {/if}
        </form>
      {/if}

      <div id={only ? 'inspector-edit' : undefined} role={only ? 'tabpanel' : undefined} aria-labelledby={only ? 'inspector-tab-edit' : undefined}
        hidden={Boolean(only) && tab !== 'edit'} class="inspector-panel">
        <form class="inspection-section edit-form" onsubmit={(event) => { event.preventDefault(); void save(); }}>
          <h3>アセット情報</h3>
          <fieldset disabled={busy || bulkTagsPending || details.length !== ids.length}>
            {#if only}
              <label for="asset-name">表示名</label>
              <input id="asset-name" value={shared('name').text} oninput={(event) => write('name', event.currentTarget.value)} />
            {/if}
            <label for="asset-category">カテゴリ</label>
            <select id="asset-category" value={shared('category').mixed && draft.category === undefined ? '__mixed' : shared('category').text}
              onchange={(event) => write('category', event.currentTarget.value)}>
              {#if shared('category').mixed}<option value="__mixed" disabled>複数の値</option>{/if}
              <option value="">未分類</option>
              {#each options as category (category.id)}<option value={category.id}>{category.name}</option>{/each}
            </select>
            {#each fields as field (field.key)}
              {@const entry = shared(field.key)}
              <label for={`edit-${field.key}`}>{field.key === 'tags' && !only ? 'タグの全置換' : field.label}</label>
              {#if field.key === 'note'}
                <textarea id={`edit-${field.key}`} rows="3" value={entry.text} placeholder={entry.mixed ? '複数の値' : ''}
                  oninput={(event) => write(field.key, event.currentTarget.value)}></textarea>
              {:else}
                <input id={`edit-${field.key}`} value={entry.text} placeholder={entry.mixed ? '複数の値' : ''}
                  inputmode={field.key === 'weight' || field.key === 'slope' ? 'decimal' : 'text'}
                  oninput={(event) => write(field.key, event.currentTarget.value)} />
              {/if}
            {/each}
            {#if message}<p class="form-message" role="alert">{message}</p>{/if}
            {#if conflicts.length}
              <div class="conflicts">
                {#each conflicts as conflict (conflict.summary.assetId)}
                  <strong>{conflict.summary.displayName}</strong>
                  {#each Object.entries(draft) as [property, desired]}
                    {@const field = property as Field}
                    <dl>
                      <dt>{fieldLabel(field)}</dt>
                      <dd>現在 {displayConflict(field, value(field, conflict))}</dd>
                      <dd>入力 {displayConflict(field, desired)}</dd>
                    </dl>
                  {/each}
                {/each}
              </div>
            {/if}
            {#if changed}
              <div class="form-actions">
                <button class="secondary" type="button" onclick={reset}>取り消す</button>
                {#if conflicts.length}
                  <button class="primary" type="button" onclick={() => void save(true)}>現在の版に再適用</button>
                {:else}
                  <button class="primary" type="submit">{busy ? '保存中…' : '保存'}</button>
                {/if}
              </div>
            {/if}
          </fieldset>
        </form>

        {#if !archived}<section class="inspection-section send-section">
          <h3>Unreal Engine 5</h3>
          {#if activeTarget}
            <label class="sr-only" for="ue-target">送信先プロファイル</label>
            <select id="ue-target" value={idOf(activeTarget)} onchange={(event) => targetKey = event.currentTarget.value}>
              {#each targets as target (idOf(target))}
                <option value={idOf(target)}>{target.projectName} / {target.profileId}{target.online ? '' : '（オフライン）'}</option>
              {/each}
            </select>
            <button class="primary" type="button" disabled={changed || busy || bulkTagsPending} onclick={() => activeTarget && onSend(activeTarget)}>
              <Send size={14} strokeWidth={1.5} /> Send to UE5
            </button>
          {:else}
            <p class="muted">送信先プロジェクトが登録されていません。</p>
          {/if}
          {#if lastDelivery}
            <div class="delivery-state">
              <span>{stateName(lastDelivery.state)} <span class="number">v{lastDelivery.sourceRev}</span></span>
              {#if lastDelivery.savedAt}<span class="number">{formatDate(lastDelivery.savedAt)}</span>{/if}
              {#if lastDelivery.error}<span class="error-text">{lastDelivery.error}</span>{/if}
            </div>
          {/if}
          <button class="secondary os-drag" type="button" title="このボタンからソースファイルをドラッグ"
            onpointerdown={(event) => { if (event.button === 0 && event.pointerType !== 'touch') onDrag(); }}>
            <MoveUpRight size={14} strokeWidth={1.5} /> ソースファイルをドラッグ
          </button>
        </section>{/if}
      </div>
    {/if}
  </div>
</aside>
