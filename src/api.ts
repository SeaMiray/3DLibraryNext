import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import { getCurrentWebview } from '@tauri-apps/api/webview';

export type Vector = [number, number, number];
export type PreviewStatus = 'pending' | 'ready' | 'failed' | 'updating';
export type PreviewCodec = 'webp' | 'avif';
export type PreviewEngine = 'auto' | 'eevee' | 'cycles_cpu';
export interface PreviewSettings {
  blenderPath: string | null;
  codec: PreviewCodec | null;
  previewEngine: PreviewEngine;
}
export type AnalysisStatus = 'pending' | 'ready' | 'partial' | 'failed';

export interface LibraryStatus {
  root: string | null;
  inbox: string | null;
}

export type BackupProgress = { phase: 'database' | 'finalizing' } | {
  phase: 'files'; completed: number; total: number; bytesDone: number; bytesTotal: number;
};
export interface BackupReport { directory: string; assets: number; revisions: number; files: number; bytes: number }
export type AssetExportProgress = { phase: 'preparing' | 'publishing' } | {
  phase: 'copying'; completed: number; total: number;
};
export interface ExportedAssets { directory: string; assetCount: number; fileCount: number }

export interface AssetSummary {
  favorite: boolean;
  assetId: string;
  displayName: string;
  categoryId: string | null;
  categoryPath: string[];
  tags: string[];
  sizeCm: Vector | null;
  triangles: number | null;
  sourceRev: number;
  editRev: number;
  updatedAt: string;
  posterKey: string | null;
  sheetKey: string | null;
  previewStatus: PreviewStatus;
}

export interface CatalogCounts { total: number; favorites: number; categories: Record<string, number> }
export type TextureSource = { kind: 'file'; path: string } | { kind: 'embedded'; index: number };
export interface EmbeddedTexture { index: number; name: string | null; orm: boolean }

export interface Placement {
  area_ids: string[];
  spawn_weight: number | null;
  max_slope_deg: number | null;
}

export interface Editorial {
  category_path: string[];
  tags: string[];
  era: string | null;
  style: string[];
  uses: string[];
  note: string;
  placement: Placement;
}

export interface Analysis {
  status: AnalysisStatus;
  unit_source: 'file' | 'profile' | 'user' | 'unknown';
  bounds_min_cm: Vector | null;
  bounds_max_cm: Vector | null;
  size_cm: Vector | null;
  vertices: number | null;
  triangles: number | null;
  meshes: { name: string; uv_sets: string[]; slots: string[] }[];
  textures: {
    ref: string;
    path: string | null;
    semantic: string;
    width_px: number | null;
    height_px: number | null;
    color_space: string;
  }[];
  diagnostics: { code: string; ref: string | null; message: string }[];
}

export interface AssetMeta {
  asset_id: string;
  display_name: string;
  updated_at: string;
  source_rev: number;
  edit_rev: number;
  source: {
    entrypoint: string;
    bundle_hash: string;
    files: { path: string; role: string; byte_length: number; blake3: string }[];
  };
  analysis: Analysis;
  editorial: Editorial;
  preview: { status: PreviewStatus; codec: 'webp' | 'avif' | null };
}

export interface AssetDetail { summary: AssetSummary; meta: AssetMeta }

export interface EditorialPatch {
  display_name?: string;
  category_id?: string | null;
  editorial?: Partial<Editorial>;
}

export type TagAction = 'add' | 'remove';

export type ModelFormat = 'glb' | 'gltf' | 'fbx' | 'obj' | 'blend';

export interface AssetFilters {
  modelFormat?: ModelFormat;
  minWidthCm?: number;
  maxWidthCm?: number;
  minDepthCm?: number;
  maxDepthCm?: number;
  favoritesOnly?: boolean;
  query: string;
  archived?: boolean;
  exactSource?: ExactSource;
  categoryId?: string;
  tags?: string[];
  minHeightCm?: number;
  maxHeightCm?: number;
  minTriangles?: number;
  maxTriangles?: number;
}

export interface ExactSource {
  bundleHash: string;
  entrypoint: string;
}

export interface DuplicateGroup {
  source: ExactSource;
  name: string;
  activeCount: number;
  archivedCount: number;
}

export interface DuplicateCursor {
  source: ExactSource;
  name: string;
}

export interface SearchResult {
  items: AssetSummary[];
  nextCursor: string | null;
  total?: number;
}

export type SearchSort = 'name' | 'updated';

export interface SearchPreset {
  id: string;
  name: string;
  filters: AssetFilters;
  sort: SearchSort;
}

export interface Category {
  id: string;
  parentId: string | null;
  name: string;
}

export interface Job {
  id: string;
  kind: string;
  state: 'queued' | 'running' | 'retry_wait' | 'blocked' | 'failed' | 'succeeded' | 'cancelled';
  attempt: number;
  error: string | null;
  detail: string | null;
  progress: JobProgress | null;
  priority: boolean;
}

export type JobProgress =
  | { phase: 'starting' | 'analysis'; engine: PreviewEngine }
  | { phase: 'frame'; engine: PreviewEngine; current: number; total: number }
  | { phase: 'encoding' };

export interface UeTarget {
  projectId: string;
  projectName: string;
  profileId: string;
  revision: number;
  online: boolean;
}

export interface Delivery {
  id: string;
  assetId: string;
  projectId: string;
  profileId: string;
  revision: number;
  sourceRev: number;
  state: string;
  error: string | null;
  savedAt: string | null;
}

export type ImportProblem =
  | { state: 'blocked'; message: string; missing: string[] }
  | { state: 'failed'; message: string };

export interface ImportResult {
  path: string;
  outcome:
    | { state: 'added' | 'updated' | 'unchanged'; assetId: string; sourceRev: number }
    | ImportProblem;
}

export interface ImportIssue {
  source: 'inbox' | 'selected';
  path: string;
  outcome: ImportProblem;
}

export interface InputRevision {
  revision: number;
  entrypoint: string;
  createdAt: string;
  fileCount: number;
  byteLength: number;
  restoredFrom: number | null;
}

export interface RevisionHistory {
  currentRevision: number;
  items: InputRevision[];
  nextBefore: number | null;
}

export interface FileChange {
  path: string;
  kind: 'added' | 'modified' | 'removed';
  previousBytes: number | null;
  currentBytes: number | null;
}

export interface RevisionDiff {
  fromEntrypoint: string;
  toEntrypoint: string;
  changes: FileChange[];
}

export const desktop = isTauri();
let previewFocusUpdate = Promise.resolve();

function focusPreview(token: string, id: string | null, revision: number | null) {
  previewFocusUpdate = previewFocusUpdate.catch(() => {}).then(() =>
    invoke<void>('set_preview_focus', { token, id, revision }));
  return previewFocusUpdate;
}

export const api = {
  status: () => invoke<LibraryStatus>('library_status'),
  open: (path: string) => invoke<LibraryStatus>('open_library', { path }),
  createBackup: (parent: string, progress: (event: BackupProgress) => void) =>
    invoke<BackupReport>('create_library_backup', { parent, onProgress: new Channel(progress) }),
  verifyBackup: (directory: string, progress: (event: BackupProgress) => void) =>
    invoke<BackupReport>('verify_library_backup', { directory, onProgress: new Channel(progress) }),
  search: (filters: AssetFilters, sort: SearchSort, cursor: string | null, limit = 84) =>
    invoke<SearchResult>('search_assets', { filters, sort, cursor, limit }),
  searchPresets: () => invoke<SearchPreset[]>('list_search_presets'),
  duplicateGroups: (includeArchived: boolean, after: DuplicateCursor | null = null) =>
    invoke<{ groups: DuplicateGroup[]; nextCursor: DuplicateCursor | null }>('list_duplicate_groups', { includeArchived, after }),
  saveSearchPreset: (id: string | null, name: string, filters: AssetFilters, sort: SearchSort) =>
    invoke<SearchPreset>('save_search_preset', { id, name, filters, sort }),
  deleteSearchPreset: (id: string) => invoke('delete_search_preset', { id }),
  asset: (id: string) => invoke<AssetDetail>('get_asset', { id }),
  revisionHistory: (id: string, before: number | null = null) =>
    invoke<RevisionHistory>('revision_history', { id, before }),
  compareRevisions: (id: string, from: number, to: number) =>
    invoke<RevisionDiff>('compare_revisions', { id, from, to }),
  exportRevision: (id: string, revision: number, parent: string) =>
    invoke<{ directory: string; fileCount: number }>('export_revision', { id, revision, parent }),
  restoreRevision: (id: string, revision: number, expectedRevision: number) =>
    invoke<number>('restore_revision', { id, revision, expectedRevision }),
  exportAssets: (ids: string[], parent: string, progress: (event: AssetExportProgress) => void) =>
    invoke<ExportedAssets>('export_assets', { ids, parent, onProgress: new Channel(progress) }),
  setArchived: (ids: string[], archived: boolean) => invoke<number>('set_archived', { ids, archived }),
  setFavorite: (ids: string[], favorite: boolean) => invoke<number>('set_favorite', { ids, favorite }),
  catalogCounts: () => invoke<CatalogCounts>('catalog_counts'),
  updateTags: (ids: string[], action: TagAction, tags: string[]) => invoke<number>('update_tags', { ids, action, tags }),
  edit: (id: string, expectedEditRev: number, changes: EditorialPatch) =>
    invoke<AssetDetail>('patch_editorial', { id, expectedEditRev, changes }),
  preview: async (key: string) => {
    const bytes = await invoke<ArrayBuffer>('get_preview', { key });
    return { bytes, mime: previewMime(bytes) };
  },
  modelPreview: (id: string, revision: number) => invoke<ArrayBuffer>('get_model_preview', { id, revision }),
  embeddedTextures: (id: string, revision: number) => invoke<EmbeddedTexture[]>('list_embedded_textures', { id, revision }),
  texturePreview: (id: string, revision: number, texture: TextureSource) =>
    invoke<ArrayBuffer>('get_texture_preview', { id, revision, texture }),
  rescan: () => invoke('rescan_inbox'),
  importPaths: (paths: string[]) => invoke<ImportResult[]>('import_paths', { paths }),
  importIssues: () => invoke<ImportIssue[]>('list_import_issues'),
  dismissSelectedImport: (path: string) => invoke<void>('dismiss_selected_import', { path }),
  jobs: () => invoke<Job[]>('list_jobs'),
  previewJob: (id: string, revision: number) => invoke<Job | null>('get_preview_job', { id, revision }),
  prioritizePreview: (id: string, priority: boolean) => invoke<boolean>('set_preview_priority', { id, priority }),
  focusPreview,
  retry: (id: string) => invoke('retry_job', { id }),
  cancel: (id: string) => invoke('cancel_job', { id }),
  setUnitScale: (id: string, scaleCm: number) => invoke('set_unit_scale', { id, scaleCm }),
  categories: () => invoke<Category[]>('list_categories'),
  saveCategory: (id: string | null, parentId: string | null, name: string) =>
    invoke('save_category', { id, parentId, name }),
  settings: () => invoke<PreviewSettings>('get_settings'),
  setPreviewSettings: (settings: PreviewSettings) => invoke('set_preview_settings', { settings }),
  ueTargets: () => invoke<UeTarget[]>('list_ue_targets'),
  sendToUe: (ids: string[], target: Pick<UeTarget, 'projectId' | 'profileId' | 'revision'>) =>
    invoke<Delivery[]>('send_to_ue', { ids, target }),
  deliveries: () => invoke<Delivery[]>('list_deliveries'),
  dragToOs: (ids: string[]) => invoke('drag_to_os', { ids }),
  onChange: (callback: () => void) => listen('library-changed', callback),
  onDragError: (callback: (error: string) => void) =>
    listen<string>('native-drag-error', (event) => callback(event.payload)),
  onFileDrop: (highlight: (entered: boolean) => void, drop: (paths: string[]) => void) =>
    getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'enter') highlight(true);
      if (payload.type === 'leave' || payload.type === 'drop') highlight(false);
      if (payload.type === 'drop') drop(payload.paths);
    }),
};

function previewMime(bytes: ArrayBuffer) {
  const header = new Uint8Array(bytes, 0, Math.min(bytes.byteLength, 32));
  const text = (offset: number) => String.fromCharCode(...header.subarray(offset, offset + 4));
  if (text(0) === 'RIFF' && text(8) === 'WEBP') return 'image/webp';
  if (bytes.byteLength >= 16 && text(4) === 'ftyp') {
    const major = text(8);
    if (major === 'avif' || major === 'avis') return 'image/avif';
    const end = Math.min(new DataView(bytes).getUint32(0), bytes.byteLength);
    const brands = new Uint8Array(bytes, 16, Math.max(0, Math.min(end, 128) - 16));
    for (let offset = 0; offset + 4 <= brands.length; offset += 4) {
      const brand = String.fromCharCode(...brands.subarray(offset, offset + 4));
      if (brand === 'avif' || brand === 'avis') return 'image/avif';
    }
  }
  throw new Error('未対応の画像形式');
}

export async function chooseFolder(defaultPath?: string, title = 'ライブラリを選択') {
  const result = await open({ directory: true, multiple: false, defaultPath, title });
  return typeof result === 'string' ? result : null;
}

export async function chooseImportPaths(directory: boolean) {
  const result = await open({
    directory,
    multiple: true,
    title: directory ? '素材のフォルダを選択' : 'モデルを選択',
    filters: directory ? undefined : [{ name: '3D モデル', extensions: ['glb', 'gltf', 'fbx', 'obj', 'blend'] }],
  });
  return typeof result === 'string' ? [result] : result ?? [];
}

export async function chooseExportFolder() {
  const result = await open({ directory: true, title: '入力版を書き出す先を選択' });
  return typeof result === 'string' ? result : null;
}

export async function chooseBlender(defaultPath?: string) {
  const result = await open({
    multiple: false,
    defaultPath,
    title: 'Blenderの実行ファイルを選択',
    filters: [{ name: '実行ファイル', extensions: ['exe'] }],
  });
  return typeof result === 'string' ? result : null;
}

export function messageOf(error: unknown) {
  if (error instanceof Error) return error.message;
  if (typeof error === 'string') return error;
  if (error && typeof error === 'object' && 'message' in error) return String(error.message);
  return String(error);
}
