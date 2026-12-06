<script lang="ts">
  import { Dialog } from 'bits-ui';
  import { FolderDown, History, RotateCcw, X } from '@lucide/svelte';
  import { api, chooseExportFolder, messageOf } from './api';
  import type { AssetDetail, InputRevision, RevisionDiff } from './api';
  import { fileBytes, formatCount, formatDate } from './format';

  let { assetId, name, headRevision, onRestore }: {
    assetId: string;
    name: string;
    headRevision: number;
    onRestore: (detail: AssetDetail) => void;
  } = $props();
  let open = $state(false);
  let versions = $state<InputRevision[]>([]);
  let selected = $state<number | null>(null);
  let current = $state<number | null>(null);
  let nextBefore = $state<number | null>(null);
  let loading = $state(false);
  let loadError = $state('');
  let diff = $state<RevisionDiff | null>(null);
  let comparing = $state(false);
  let diffError = $state('');
  let visibleChanges = $state(60);
  let compareRequest = 0;
  let historyRequest = 0;
  let exporting = $state(false);
  let exported = $state('');
  let exportError = $state('');
  let restoring = $state(false);
  let restored = $state('');
  let restoreError = $state('');
  let choice = $derived(versions.find((item) => item.revision === selected));
  let canRestore = $derived(Boolean(
    choice && current === headRevision && choice.revision < current &&
      diff && (diff.changes.length || diff.fromEntrypoint !== diff.toEntrypoint)
  ));
  const changeLabels = { added: '追加', modified: '変更', removed: '削除' };

  async function loadHistory(append = false) {
    if (append && (loading || nextBefore === null)) return;
    const request = ++historyRequest;
    loading = true;
    loadError = '';
    if (!append) {
      ++compareRequest;
      versions = [];
      selected = null;
      current = null;
      nextBefore = null;
      diff = null;
      diffError = '';
      comparing = false;
    }
    try {
      const page = await api.revisionHistory(assetId, append ? nextBefore : null);
      if (request !== historyRequest) return;
      versions = append ? [...versions, ...page.items] : page.items;
      nextBefore = page.nextBefore;
      if (!append) {
        current = page.currentRevision;
        selected = page.currentRevision;
      }
    } catch (error) {
      if (request === historyRequest) loadError = messageOf(error);
    } finally {
      if (request === historyRequest) loading = false;
    }
  }

  async function compare(revision: number) {
    selected = revision;
    diff = null;
    diffError = '';
    visibleChanges = 60;
    restoreError = '';
    const request = ++compareRequest;
    const latest = current;
    comparing = latest !== null && revision !== latest;
    if (!comparing || latest === null) return;
    try {
      const result = await api.compareRevisions(assetId, revision, latest);
      if (request === compareRequest) diff = result;
    } catch (error) {
      if (request === compareRequest) diffError = messageOf(error);
    } finally {
      if (request === compareRequest) comparing = false;
    }
  }

  async function exportSelected() {
    const revision = selected;
    if (revision === null || exporting) return;
    exporting = true;
    exported = '';
    exportError = '';
    try {
      const parent = await chooseExportFolder();
      if (parent) {
        const result = await api.exportRevision(assetId, revision, parent);
        exported = `v${revision} の ${formatCount(result.fileCount)} ファイルを書き出しました。\n${result.directory}`;
      }
    } catch (error) { exportError = messageOf(error); }
    finally { exporting = false; }
  }

  async function restoreSelected() {
    const from = choice?.revision;
    const expected = current;
    if (from === undefined || expected === null || !canRestore || restoring || exporting) return;
    restoring = true;
    restored = '';
    restoreError = '';
    try {
      const revision = await api.restoreRevision(assetId, from, expected);
      restored = `v${from} から v${revision} を登録しました。`;
      const updated = await api.asset(assetId).catch(() => null);
      if (updated) onRestore(updated);
      if (open) await loadHistory();
    } catch (error) { restoreError = messageOf(error); }
    finally { restoring = false; }
  }
</script>

<Dialog.Root bind:open onOpenChange={(visible) => {
  if (visible) void loadHistory();
  else {
    ++historyRequest;
    ++compareRequest;
  }
}}>
  <Dialog.Trigger class="secondary revision-trigger"><History size={14} strokeWidth={1.5} /> 入力版の履歴</Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Overlay class="modal-overlay" />
    <Dialog.Content class="modal-content revision-modal">
      <div class="modal-heading">
        <Dialog.Title>入力版の履歴</Dialog.Title>
        <Dialog.Close class="icon-button" aria-label="閉じる"><X size={19} strokeWidth={1.5} /></Dialog.Close>
      </div>
      <div class="modal-body">
        <Dialog.Description class="revision-asset-title">{name}</Dialog.Description>
        {#if versions.length}
          <div class="revision-filters">
            <label for="input-revision">表示する版</label>
            <select id="input-revision" value={selected ?? ''} disabled={restoring} onchange={(event) => void compare(Number(event.currentTarget.value))}>
              {#each versions as item (item.revision)}
                <option value={item.revision}>v{item.revision}{item.revision === current ? ' · 現在版' : ''} · {formatDate(item.createdAt)}</option>
              {/each}
            </select>
            {#if nextBefore !== null}
              <button class="secondary" type="button" disabled={loading || restoring} onclick={() => void loadHistory(true)}>以前の版を表示</button>
            {/if}
          </div>
          {#if choice}
            <div class="revision-summary">
              <strong>{choice.entrypoint}</strong>
              <span class="number muted">{formatCount(choice.fileCount)} ファイル · {fileBytes(choice.byteLength)}</span>
              {#if choice.restoredFrom !== null}<span class="muted">v{choice.restoredFrom} から復元</span>{/if}
            </div>
          {/if}
          {#if current !== headRevision && !restoring && !restoreError}
            <div class="revision-update">
              <span>入力版が更新されました。</span>
              <button type="button" class="secondary" onclick={() => void loadHistory()}>履歴を更新</button>
            </div>
          {/if}
        {/if}
        {#if loading}<p class="muted" role="status">入力版を読み込み中…</p>{/if}
        {#if loadError}
          <p class="error-text" role="alert">{loadError}</p>
          <button type="button" class="secondary" onclick={() => void loadHistory(versions.length > 0)}>再試行</button>
        {/if}
        {#if comparing}<p class="muted" role="status">ファイルを比較中…</p>{/if}
        {#if diffError}
          <p class="error-text" role="alert">{diffError}</p>
          <button type="button" class="secondary" onclick={() => { if (selected !== null) void compare(selected); }}>比較を再試行</button>
        {/if}
        {#if diff}
          <div class="revision-diff-heading">
            <h3>v{selected} → v{current} の差分</h3>
            <span class="number muted">{formatCount(diff.changes.length)} ファイル</span>
          </div>
          {#if diff.fromEntrypoint !== diff.toEntrypoint}
            <p class="muted revision-entrypoint">モデル入口 {diff.fromEntrypoint} → {diff.toEntrypoint}</p>
          {/if}
          {#if diff.changes.length}
            <ul class="revision-changes" aria-label="ファイルの差分">
              {#each diff.changes.slice(0, visibleChanges) as change (change.path)}
                <li>
                  <span class="revision-change-kind">{changeLabels[change.kind]}</span>
                  <div><strong>{change.path}</strong>
                    <small class="muted number">{change.previousBytes === null ? '—' : fileBytes(change.previousBytes)} → {change.currentBytes === null ? '—' : fileBytes(change.currentBytes)}</small>
                  </div>
                </li>
              {/each}
            </ul>
            {#if diff.changes.length > visibleChanges}
              <button type="button" class="secondary" onclick={() => visibleChanges += 60}>差分をさらに表示</button>
            {/if}
          {:else if diff.fromEntrypoint === diff.toEntrypoint}
            <p class="muted">構成ファイルに変更はありません。</p>
          {/if}
        {/if}
        {#if choice}
          <div class="revision-export">
            {#if canRestore || restoring}
              <button class="primary" type="button" disabled={restoring || exporting} onclick={() => void restoreSelected()}>
                <RotateCcw size={15} strokeWidth={1.5} /> {restoring ? '復元中…' : `v${choice.revision} を新版として登録`}
              </button>
              {#if !restoring}<p class="muted">モデル名やタグ、これまでの入力版は引き継がれます。</p>{/if}
            {/if}
            <button class={canRestore ? 'secondary' : 'primary'} type="button" disabled={exporting || restoring} onclick={() => void exportSelected()}>
              <FolderDown size={15} strokeWidth={1.5} /> {exporting ? '書き出し中…' : `v${choice.revision} を書き出す`}
            </button>
            {#if exported}<p class="revision-export-path" role="status">{exported}</p>{/if}
            {#if exportError}<p class="error-text" role="alert">{exportError}</p>{/if}
          </div>
        {/if}
        {#if restored}<p class="revision-export-path" role="status">{restored}</p>{/if}
        {#if restoreError}
          <p class="error-text" role="alert">{restoreError}</p>
          <button type="button" class="secondary" onclick={() => { restoreError = ''; void loadHistory(); }}>履歴を更新</button>
        {/if}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
