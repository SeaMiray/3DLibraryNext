<script lang="ts">
  import type { ImportIssue } from './api';
  import { baseName, formatCount } from './format';

  let { issues, busy, retry, scan, dismiss }: {
    issues: ImportIssue[];
    busy: boolean;
    retry: (paths: string[]) => void;
    scan: () => void;
    dismiss: (path: string) => void;
  } = $props();
  let groups = $derived([
    { key: 'inbox', title: '監視フォルダ', items: issues.filter((issue) => issue.source === 'inbox') },
    { key: 'selected', title: '手動インポート', items: issues.filter((issue) => issue.source === 'selected') },
  ]);
</script>

{#each groups as group (group.key)}
  {#if group.items.length}
    <section class="import-issue-group" aria-labelledby={`import-issues-${group.key}`}>
      <div class="import-issue-heading">
        <h3 id={`import-issues-${group.key}`}>{group.title} <span class="number muted">{formatCount(group.items.length)} 件</span></h3>
        {#if group.key === 'inbox'}
          <button type="button" class="secondary" disabled={busy} onclick={scan}>再走査</button>
        {:else if group.items.length > 1}
          <button type="button" class="secondary" disabled={busy} onclick={() => retry(group.items.map(({ path }) => path))}>まとめて再試行</button>
        {/if}
      </div>
      <ul class="work-items">
        {#each group.items as issue (issue.path)}
          <li>
            <div>
              <strong>{baseName(issue.path)}</strong>
              <small class="muted">{issue.path}</small>
              {#if issue.outcome.state === 'blocked' && issue.outcome.missing.length}
                <small class="muted">不足ファイル</small>
                <ul class="missing-files">
                  {#each issue.outcome.missing as path (path)}<li><code>{path}</code></li>{/each}
                </ul>
                {#if issue.outcome.missing.length === 1 && issue.outcome.missing[0] === 'bundle.ready.json'}
                  <small class="muted">書き出しツールで素材の保存を完了してください。</small>
                {/if}
              {:else}
                <small class="error-text">{issue.outcome.message}</small>
              {/if}
            </div>
            <div class="issue-actions">
              <span class="work-status">{issue.outcome.state === 'blocked' ? '依存ファイル待ち' : '確認が必要'}</span>
              {#if group.key === 'selected'}
                <button type="button" class="secondary" disabled={busy} aria-label={`${baseName(issue.path)}を再試行`}
                  onclick={() => retry([issue.path])}>再試行</button>
                <button type="button" class="toolbar-button" disabled={busy} aria-label={`${baseName(issue.path)}を取り込み待ちから外す`}
                  onclick={() => dismiss(issue.path)}>一覧から外す</button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
{/each}

<style>
  .import-issue-group { display: grid; gap: 6px; min-width: 0; }
  .import-issue-heading { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .import-issue-heading h3 { font-weight: 650; }
  .import-issue-heading h3 span { margin-left: 3px; font-size: 12px; }
  .import-issue-group li > div > strong, .missing-files { overflow-wrap: anywhere; }
  .missing-files { padding-left: 10px; font-size: 12px; }
  .issue-actions { flex: none; justify-items: end; }
  .issue-actions .toolbar-button { padding-inline: 4px; }
</style>
