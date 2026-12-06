<script lang="ts">
  import { Dialog } from 'bits-ui';
  import { FolderDown, X } from '@lucide/svelte';
  import { untrack } from 'svelte';
  import { api, chooseFolder, messageOf, type AssetExportProgress, type ExportedAssets } from './api';
  import { formatCount } from './format';

  let { open = $bindable(false), selected, available, root, opener, onBackgroundResult }: {
    open: boolean;
    selected: string[];
    available: boolean;
    root: string | null;
    opener?: HTMLButtonElement;
    onBackgroundResult: (message: string, error?: boolean) => void;
  } = $props();
  let selection = $state<string[]>([]);
  let sourceRoot = $state<string | null>(null);
  let parent = $state('');
  let exporting = $state(false);
  let progress = $state<AssetExportProgress>();
  let report = $state<ExportedAssets>();
  let problem = $state('');
  let selectionChanged = $derived(!available || selected.length !== selection.length ||
    !selection.every((id, index) => id === selected[index]));

  $effect(() => {
    if (!open) return;
    untrack(() => {
      if (exporting) return;
      const same = sourceRoot === root && selection.length === selected.length &&
        selection.every((id, index) => id === selected[index]);
      if (same) return;
      selection = [...selected];
      sourceRoot = root;
      report = undefined;
      problem = '';
    });
  });

  async function browse() {
    try {
      const folder = await chooseFolder(parent.trim() || undefined, '書き出し先フォルダを選択');
      if (folder) parent = folder;
    } catch (error) { problem = messageOf(error); }
  }

  async function save() {
    const path = parent.trim();
    if (exporting || selectionChanged || !selection.length || selection.length > 1000 || !sourceRoot || root !== sourceRoot || !path) return;
    exporting = true;
    problem = '';
    report = undefined;
    progress = { phase: 'preparing' };
    try {
      const result = await api.exportAssets(selection, path, (event) => { if (exporting) progress = event; });
      report = result;
      if (!open) onBackgroundResult(`${formatCount(result.assetCount)}件のモデルを書き出しました。`);
    } catch (error) {
      problem = messageOf(error);
      if (!open) onBackgroundResult(problem, true);
    } finally {
      exporting = false;
      progress = undefined;
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay class="modal-overlay" />
    <Dialog.Content class="modal-content" onCloseAutoFocus={(event) => {
      if (opener?.isConnected && !opener.disabled) {
        event.preventDefault();
        opener.focus({ preventScroll: true });
      }
    }}>
      <div class="modal-heading">
        <Dialog.Title>選択モデルを書き出す</Dialog.Title>
        <Dialog.Close class="icon-button" aria-label="書き出しを閉じる"><X size={19} strokeWidth={1.5} /></Dialog.Close>
      </div>
      <div class="modal-body">
        <Dialog.Description><strong class="number">{formatCount(selection.length)} 件</strong>の現行版を、同梱ファイルと一緒にモデル別のフォルダへ書き出します。</Dialog.Description>
        <form class="modal-form" onsubmit={(event) => { event.preventDefault(); void save(); }}>
          <label for="asset-export-parent">書き出し先フォルダ</label>
          <div class="path-field">
            <input id="asset-export-parent" bind:value={parent} disabled={exporting} />
            <button class="secondary" type="button" disabled={exporting} onclick={() => void browse()}>参照</button>
          </div>
          <button class="primary" type="submit" disabled={exporting || selectionChanged || !parent.trim() || !selection.length || root !== sourceRoot}>
            <FolderDown size={16} strokeWidth={1.5} /> {exporting ? '書き出し中…' : '書き出す'}
          </button>
        </form>
        {#if progress}
          <div class="export-feedback">
            <span role="status">{progress.phase === 'preparing' ? '書き出す入力版を確認中…' : progress.phase === 'publishing' ? 'フォルダを公開中…' : 'ファイルをコピー・照合中…'}</span>
            {#if progress.phase === 'copying'}
              <progress aria-label="書き出しの進捗" max={Math.max(1, progress.total)} value={progress.completed}></progress>
              <span class="number muted">{formatCount(progress.completed)} / {formatCount(progress.total)} ファイル</span>
            {:else}<progress aria-label="書き出しの進捗"></progress>{/if}
          </div>
        {/if}
        {#if problem}<p class="form-message" role="alert">{problem}</p>{/if}
        {#if report}
          <div class="export-feedback" role="status">
            <strong class="number">{formatCount(report.assetCount)} 件・{formatCount(report.fileCount)} ファイルを書き出しました</strong>
            <code>{report.directory}</code>
          </div>
        {/if}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  .export-feedback { display: grid; gap: 6px; padding: 10px; background: var(--well); border: 1px solid var(--line); }
  .export-feedback code { color: var(--text); overflow-wrap: anywhere; }
  .export-feedback progress { width: 100%; height: 5px; }
</style>
