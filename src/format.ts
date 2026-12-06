import type { Category, JobProgress } from './api';

const integer = new Intl.NumberFormat('ja-JP');
const decimal = new Intl.NumberFormat('ja-JP', { maximumFractionDigits: 2 });
const catalogDecimal = new Intl.NumberFormat('ja-JP', { minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: false });

export const formatCount = (value: number | null | undefined) => value == null ? '—' : integer.format(value);
export const formatNumber = (value: number | null | undefined) => value == null ? '—' : decimal.format(value);
export const formatSize = (value: readonly number[] | null | undefined) => value?.map(formatNumber).join(' × ') ?? '—';
export const formatCatalogSize = (value: readonly number[] | null | undefined) => value?.map((length) => catalogDecimal.format(length)).join('\u202f×\u202f') ?? '—';

export function fileBytes(bytes: number) {
  if (bytes >= 1_048_576) return `${decimal.format(bytes / 1_048_576)} MiB`;
  if (bytes >= 1024) return `${decimal.format(bytes / 1024)} KiB`;
  return `${bytes} B`;
}

export function formatDate(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? value : new Intl.DateTimeFormat('ja-JP', {
    dateStyle: 'short', timeStyle: 'short',
  }).format(date);
}

export const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

const stateNames: Record<string, string> = {
  queued: '待機中', running: '実行中', retry_wait: '再試行待ち', blocked: '保留', failed: '失敗',
  succeeded: '完了', cancelled: '中止', dispatched: 'キューに登録済み・Editor受付待ち',
  accepted: '受付済み', applying: '適用中', saved: '最終送信時に同期済み', conflict: '競合', superseded: '後続版に置換',
};

export const stateName = (state: string) => stateNames[state] ?? state;

export function progressLabel(progress: JobProgress) {
  if (progress.phase === 'encoding') return 'シートを圧縮中';
  const engine = progress.engine === 'cycles_cpu' ? 'Cycles CPU' : 'EEVEE';
  if (progress.phase === 'frame') return `${engine} · ${progress.current} / ${progress.total} コマ目`;
  return progress.phase === 'analysis' ? `${engine} · モデルを解析中` : `${engine} · Blenderを起動中`;
}

export function categoryOptions(categories: Category[]) {
  const lookup = new Map(categories.map((category) => [category.id, category]));
  return categories.map((category) => {
    const names = [category.name];
    const ancestors = new Set<string>([category.id]);
    let parent = category.parentId ? lookup.get(category.parentId) : undefined;
    while (parent && !ancestors.has(parent.id)) {
      names.unshift(parent.name);
      ancestors.add(parent.id);
      parent = parent.parentId ? lookup.get(parent.parentId) : undefined;
    }
    return { id: category.id, name: names.join(' / '), ancestors };
  }).sort((left, right) => left.name.localeCompare(right.name, 'ja'));
}
