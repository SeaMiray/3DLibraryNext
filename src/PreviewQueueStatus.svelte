<script lang="ts">
  import { onMount } from 'svelte';
  import { api, messageOf, type Job } from './api';
  import { progressLabel } from './format';

  let { assetId, revision, onStatus }: { assetId: string; revision: number; onStatus: (visible: boolean) => void } = $props();
  let job = $state<Job | null>(null);
  let problem = $state('');
  let busy = $state(false);
  let active = false;
  let request = 0;
  let reading = false;
  let waiting = $derived(job?.state === 'queued' || job?.state === 'retry_wait');
  let canRetry = $derived(job?.state === 'failed' || job?.state === 'blocked' || job?.state === 'cancelled');
  let visible = $derived(Boolean(job && job.state !== 'succeeded'));
  const statusText: Record<Job['state'], string> = {
    queued: '撮影待ち', retry_wait: '撮影の再試行待ち', running: '撮影中',
    blocked: '撮影は保留中', failed: '撮影に失敗しました', cancelled: '撮影を中止しました', succeeded: '撮影済み',
  };

  $effect(() => { onStatus(visible); });

  async function refresh() {
    const version = ++request;
    try {
      const current = await api.previewJob(assetId, revision);
      if (active && request === version) job = current;
    } catch {
      // Keep the last information during a library change or a transient read failure.
    }
  }

  onMount(() => {
    const token = crypto.randomUUID();
    active = true;
    void api.focusPreview(token, assetId, revision).catch(() => {});
    const poll = () => {
      if (reading || busy) return;
      reading = true;
      void refresh().finally(() => reading = false);
    };
    poll();
    const interval = setInterval(poll, 1200);
    return () => {
      active = false;
      clearInterval(interval);
      onStatus(false);
      void api.focusPreview(token, null, null).catch(() => {});
    };
  });

  async function updateJob(retry = false) {
    if (!job || busy) return;
    const current = job;
    busy = true;
    problem = '';
    try {
      if (retry) await api.retry(current.id);
      else await api.prioritizePreview(current.id, !current.priority);
      if (active) await refresh();
    } catch (error) {
      if (active) problem = messageOf(error);
    } finally {
      busy = false;
    }
  }
</script>

{#if visible && job}
  <div class="preview-queue">
    <div class="preview-queue-header">
      <div>
        <span role="status">{statusText[job.state]}{job.priority ? ' · 優先指定済み' : ''}</span>
        {#if job.progress}<small class="number">{progressLabel(job.progress)}</small>{/if}
      </div>
      {#if waiting}
        <button class="secondary" type="button" disabled={busy} onclick={() => void updateJob()}>{job.priority ? '優先を解除' : '撮影を優先'}</button>
      {:else if canRetry}
        <button class="secondary" type="button" disabled={busy} onclick={() => void updateJob(true)}>再試行</button>
      {/if}
    </div>
    {#if job.progress?.phase === 'frame'}
      <progress aria-label="360°の撮影済みコマ" max={job.progress.total} value={job.progress.current - 1}></progress>
    {/if}
    {#if problem}<p role="alert">{problem}</p>{:else if job.error && !waiting}<p class="muted">{job.error}</p>{/if}
  </div>
{/if}

<style>
  .preview-queue { display: grid; gap: 6px; padding: 8px; background: var(--well); border: 1px solid var(--line); border-radius: var(--radius); }
  .preview-queue-header { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .preview-queue-header > div { display: grid; gap: 2px; min-width: 0; }
  .preview-queue small { color: var(--text-subtle); }
  .preview-queue button { flex: none; min-height: 34px; }
  .preview-queue p { overflow-wrap: anywhere; }
  progress { width: 100%; height: 4px; }
</style>
