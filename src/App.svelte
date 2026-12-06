<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Dialog, DropdownMenu } from 'bits-ui';
  import {
    Archive, ArchiveRestore, Bookmark, Box, Columns2, Copy, Ellipsis, FilePlus2, FolderDown, FolderOpen, HardDrive, Layers3, ListTodo, PanelLeftClose, PanelLeftOpen, PanelRightOpen, Pencil, Plus,
    RefreshCw, Search, Settings2, Star, StarOff, X,
  } from '@lucide/svelte';
  import { api, chooseBlender, chooseFolder, chooseImportPaths, desktop, messageOf } from './api';
  import type { AssetDetail, AssetFilters, AssetSummary, BackupProgress, BackupReport, CatalogCounts, Category, Delivery, ExactSource, ImportIssue, ImportResult, Job, LibraryStatus, PreviewCodec, PreviewEngine, SearchPreset, SearchSort, UeTarget } from './api';
  import { rangeFields, type CatalogFilterValues } from './filterFields';
  import { baseName, categoryOptions, fileBytes, formatCount, formatDate, progressLabel, stateName } from './format';
  import CategoryTree from './CategoryTree.svelte';
  import CatalogFilters from './CatalogFilters.svelte';
  import Gallery from './Gallery.svelte';
  import BatchExportDialog from './BatchExportDialog.svelte';
  import ImportIssues from './ImportIssues.svelte';
  import Inspector from './Inspector.svelte';
  import ModelComparison from './ModelComparison.svelte';
  import SearchPresets from './SearchPresets.svelte';
  import DuplicateReview from './DuplicateReview.svelte';
  import EmptyIllustration from './EmptyIllustration.svelte';
  import ViewSwitcher, { type ViewMode } from './ViewSwitcher.svelte';

  let library = $state<LibraryStatus>({ root: null, inbox: null });
  let assets = $state<AssetSummary[]>([]);
  let cursor = $state<string | null>(null);
  let total = $state<number | undefined>();
  let categories = $state<Category[]>([]);
  let counts = $state<CatalogCounts | null>(null);
  let jobs = $state<Job[]>([]);
  let targets = $state<UeTarget[]>([]);
  let deliveries = $state<Delivery[]>([]);
  let categoryId = $state<string | null>(null);
  let archiveView = $state(false);
  let favoritesOnly = $state(false);
  let exactSource = $state<ExactSource | null>(null);
  let archiveUndo = $state<{ ids: string[]; archived: boolean } | null>(null);
  let selected = $state<string[]>([]);
  let exportOpen = $state(false);
  let exportButton = $state<HTMLButtonElement | null>(null);
  let selectionAnchor: string | null = null;
  let details = $state<AssetDetail[]>([]);
  let detailsBusy = $state(false);
  let inspected = $state<string | null>(null);
  let directDetail = $state<AssetDetail | null>(null);
  let directBusy = $state(false);
  let directVersion = 0;
  let inspectionIds = $derived(inspected ? [inspected] : selected);
  let inspectionDetails = $derived(inspected ? (directDetail ? [directDetail] : []) : details);
  let dirty = $state(false);
  let searchText = $state('');
  let rangeFilters = $state<CatalogFilterValues>({});
  let searchSort = $state<SearchSort>('name');
  let activePreset = $state<SearchPreset | null>(null);
  let sideHidden = $state(false);
  let inspectorOpen = $state(false);
  let inspectorToggle = $state<HTMLButtonElement>();
  let view = $state<ViewMode>('grid');
  let busy = $state(false);
  let loading = $state(false);
  let refreshing = $state(false);
  let notice = $state('');
  let favoriteUndo = $state<{ ids: string[]; favorite: boolean } | null>(null);
  let toastHovered = $state(false);
  let toastFocused = $state(false);
  let problem = $state('');
  let resetKey = $state(0);
  let displayedScope = $state('');
  let searchVersion = 0;
  let detailVersion = 0;
  let refreshVersion = 0;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let eventTimer: ReturnType<typeof setTimeout> | undefined;
  let libraryPath = $state('');
  let blenderPath = $state('');
  let previewCodec = $state<PreviewCodec>('webp');
  let previewEngine = $state<PreviewEngine>('auto');
  let savingPreview = $state(false);
  let jobsReading = false;
  let priorityChanging = $state(false);
  let modal = $state<'settings' | 'category' | 'jobs' | 'send' | 'import' | 'search-presets' | 'duplicates' | 'compare' | 'backup'>('settings');
  let modalOpen = $state(false);
  type BackupAction = 'create' | 'verify';
  let backupParent = $state('');
  let backupDirectory = $state('');
  let backupAction = $state<BackupAction | null>(null);
  let backupProgress = $state<BackupProgress>();
  let backupError = $state('');
  let backupResult = $state<{ action: BackupAction; report: BackupReport }>();
  let settingsButton = $state<HTMLButtonElement | null>(null);
  let importButton = $state<HTMLButtonElement>();
  let comparison = $state<[AssetSummary, AssetSummary] | null>(null);
  let compareButton = $state<HTMLButtonElement>();
  let dropActive = $state(false);
  let importing = $state(false);
  let importResults = $state<ImportResult[]>([]);
  let importIssues = $state<ImportIssue[]>([]);
  let importIssuesVersion = 0;
  let successfulImports = $derived(importResults.filter(({ outcome }) => 'assetId' in outcome));
  let categoryName = $state('');
  let categoryParent = $state('');
  let categoryEditing = $state<Category | null>(null);
  let pendingTarget = $state<UeTarget | null>(null);
  let searchInput = $state<HTMLInputElement>();
  let jobCount = $derived(jobs.filter((job) => job.state !== 'succeeded' && job.state !== 'cancelled').length);
  let activeJobs = $derived(jobs.some((job) => job.state === 'queued' || job.state === 'running' || job.state === 'retry_wait'));
  let currentCategory = $derived(categories.find((category) => category.id === categoryId));
  let parentOptions = $derived(categoryOptions(categories).filter((category) => !categoryEditing || !category.ancestors.has(categoryEditing.id)));
  let activePresetName = $derived(activePreset && searchKey(activePreset.filters, activePreset.sort) === searchKey(filters(), searchSort) ? activePreset.name : null);
  let title = $derived(activePresetName ?? (exactSource ? '一致するモデル' : currentCategory?.name ?? (archiveView ? 'アーカイブ' : favoritesOnly ? 'お気に入り' : searchText.trim() ? '検索結果' : 'すべてのモデル')));
  let allSelectedFavorite = $derived(selected.length > 0 && details.length === selected.length && details.every(({ summary }) => summary.favorite));
  let searchScope = $derived(searchKey(filters(), 'name'));
  let visibleIds = $derived(new Set(assets.map(({ assetId }) => assetId)));
  let selectionReady = $derived(displayedScope === searchScope && selected.length > 0 && selected.every((id) => visibleIds.has(id)));
  let filtersActive = $derived(Object.keys(rangeFilters).length > 0);
  let emptySearch = $derived(Boolean(searchText || categoryId || filtersActive || exactSource));
  let sendable = $derived(inspectionDetails.filter((item) => item.meta.analysis.unit_source !== 'unknown'));
  let blockedSend = $derived(inspectionDetails.filter((item) => item.meta.analysis.unit_source === 'unknown'));
  const kindNames: Record<string, string> = { ingest: '取り込み', analysis: '解析', render: '撮影', preview: 'プレビュー', export: 'カタログ出力' };
  const importLabels = { added: '追加', updated: '新版を登録', unchanged: '登録済み', blocked: '依存ファイル待ち', failed: '要確認' };

  function dismissToast() {
    notice = '';
    archiveUndo = null;
    favoriteUndo = null;
    toastHovered = false;
    toastFocused = false;
  }

  $effect(() => {
    if (!notice || modalOpen || problem || toastHovered || toastFocused) return;
    const timer = setTimeout(dismissToast, archiveUndo || favoriteUndo ? 10000 : 6000);
    return () => clearTimeout(timer);
  });

  onMount(() => {
    try {
      view = localStorage.getItem('3dln.galleryView') === 'list' ? 'list' : 'grid';
      sideHidden = localStorage.getItem('3dln.navigationRail') === 'collapsed';
    } catch { /* Use the session defaults when storage is unavailable. */ }
    if (!desktop) return;
    const listeners: (() => void)[] = [];
    let disposed = false;
    const storeListener = (stop: () => void) => { if (disposed) stop(); else listeners.push(stop); };
    void api.onChange(() => {
      clearTimeout(eventTimer);
      eventTimer = setTimeout(() => void refresh(), 450);
    }).then(storeListener).catch(() => {});
    void api.onDragError((error) => { problem = error; }).then(storeListener).catch(() => {});
    void api.onFileDrop((entered) => { dropActive = entered && Boolean(library.root) && !busy && !modalOpen && !exportOpen; }, (paths) => {
      if (!library.root) {
        problem = '先にライブラリを開いてください。';
      } else if (!busy && !exportOpen && (!modalOpen || modal === 'import')) {
        void importAssets(paths);
      }
    }).then(storeListener).catch(() => {});
    void bootstrap();
    const timer = setInterval(() => {
      if (!library.root) return;
      void refreshActivity();
      if (activeJobs && !refreshing && !loading) void runSearch(false);
    }, 5000);
    const progressTimer = setInterval(() => {
      if (modalOpen && modal === 'jobs') void readJobs();
    }, 850);
    return () => {
      disposed = true;
      listeners.forEach((stop) => stop());
      clearInterval(timer);
      clearInterval(progressTimer);
      clearTimeout(searchTimer);
      clearTimeout(eventTimer);
    };
  });

  function changeView(next: ViewMode) {
    view = next;
    try { localStorage.setItem('3dln.galleryView', next); } catch { /* The session still uses the new layout. */ }
  }

  function toggleSidebar() {
    sideHidden = !sideHidden;
    try { localStorage.setItem('3dln.navigationRail', sideHidden ? 'collapsed' : 'expanded'); } catch { /* The session still uses the new layout. */ }
  }

  async function bootstrap() {
    try {
      library = await api.status();
      libraryPath = library.root ?? '';
      if (library.root) await Promise.all([refresh(true), readSettings()]);
    } catch (error) { problem = messageOf(error); }
  }

  async function readSettings() {
    const root = library.root;
    if (!root) return;
    blenderPath = '';
    previewCodec = 'webp';
    previewEngine = 'auto';
    try {
      const settings = await api.settings();
      if (library.root !== root) return;
      blenderPath = settings.blenderPath ?? '';
      previewCodec = settings.codec ?? 'webp';
      previewEngine = settings.previewEngine ?? 'auto';
    } catch (error) { if (library.root === root) problem = messageOf(error); }
  }

  function filters(): AssetFilters {
    return { query: searchText.trim(), categoryId: categoryId ?? undefined, ...rangeFilters, archived: archiveView, favoritesOnly, exactSource: exactSource ?? undefined };
  }

  function searchKey(current: AssetFilters, sort: SearchSort) {
    const tags = (current.tags ?? []).map((tag) => tag.trim().normalize('NFKC').toLowerCase()).sort();
    return JSON.stringify([current.query.trim(), current.categoryId, Boolean(current.archived), Boolean(current.favoritesOnly), tags, current.modelFormat,
      ...rangeFields.flatMap(({ min, max }) => [current[min], current[max]]),
      current.exactSource?.bundleHash, current.exactSource?.entrypoint, sort]);
  }

  function applyPreset(preset: SearchPreset) {
    if (dirty || busy) return;
    selection([]);
    selectionAnchor = null;
    const { query, categoryId: presetCategory, archived, favoritesOnly: presetFavorites, exactSource: presetSource, tags, ...limits } = preset.filters;
    searchText = query;
    categoryId = presetCategory ?? null;
    archiveView = Boolean(archived);
    favoritesOnly = Boolean(presetFavorites);
    exactSource = presetSource ?? null;
    searchSort = preset.sort;
    rangeFilters = { ...limits, ...(tags?.length ? { tags } : {}) };
    activePreset = preset;
    modalOpen = false;
    void runSearch(true);
  }

  function presetSaved(preset: SearchPreset) {
    if (activePreset?.id === preset.id || searchKey(preset.filters, preset.sort) === searchKey(filters(), searchSort))
      activePreset = preset;
  }

  function browseDuplicates(source: ExactSource, archived: boolean) {
    if (dirty || busy) return;
    selection([]);
    selectionAnchor = null;
    categoryId = null;
    searchText = '';
    rangeFilters = {};
    activePreset = null;
    archiveView = archived;
    favoritesOnly = false;
    exactSource = source;
    modalOpen = false;
    void runSearch(true);
  }

  async function runSearch(reset: boolean) {
    if (!library.root) return;
    reset ||= searchTimer !== undefined;
    clearTimeout(searchTimer);
    searchTimer = undefined;
    const version = ++searchVersion;
    const root = library.root;
    const args = filters();
    const scope = searchKey(args, 'name');
    if (scope !== displayedScope) resetScopeSelection();
    const sort = searchSort;
    const wanted = reset ? 84 : Math.max(84, assets.length);
    if (reset) loading = true;
    try {
      const page = await api.search(args, sort, null, Math.min(wanted, 200));
      const next = [...page.items];
      let nextCursor = page.nextCursor;
      while (nextCursor && next.length < wanted && version === searchVersion && root === library.root) {
        const part = await api.search(args, sort, nextCursor, Math.min(wanted - next.length, 200));
        if (part.nextCursor === nextCursor || part.items.length === 0) break;
        next.push(...part.items);
        nextCursor = part.nextCursor;
      }
      if (version !== searchVersion || root !== library.root) return;
      assets = next;
      displayedScope = scope;
      if (selected.length && !dirty) {
        const remaining = selected.filter((id) => visibleIds.has(id));
        if (remaining.length !== selected.length) selection(remaining);
        if (selectionAnchor && !visibleIds.has(selectionAnchor)) selectionAnchor = null;
      }
      cursor = nextCursor;
      total = page.total;
      if (reset) resetKey += 1;
    } catch (error) {
      if (version === searchVersion) problem = messageOf(error);
    } finally {
      if (version === searchVersion) loading = false;
    }
  }

  async function loadMore() {
    if (loading || refreshing || !cursor || !library.root || displayedScope !== searchScope) return;
    const version = searchVersion;
    loading = true;
    try {
      const page = await api.search(filters(), searchSort, cursor);
      if (version !== searchVersion) return;
      const previous = new Set(assets.map((asset) => asset.assetId));
      assets = [...assets, ...page.items.filter((asset) => !previous.has(asset.assetId))];
      cursor = page.nextCursor === cursor ? null : page.nextCursor;
      total = page.total ?? total;
    } catch (error) {
      if (version === searchVersion) problem = messageOf(error);
    } finally {
      if (version === searchVersion) loading = false;
    }
  }

  async function readJobs() {
    if (!library.root || jobsReading) return;
    const root = library.root;
    jobsReading = true;
    try {
      const next = await api.jobs();
      if (library.root === root) jobs = next;
    } catch { /* Keep the previous result until the next refresh. */ }
    finally { jobsReading = false; }
  }

  async function refreshActivity() {
    const root = library.root;
    const [, targetList, deliveryList] = await Promise.allSettled([readJobs(), api.ueTargets(), api.deliveries()]);
    if (library.root !== root) return;
    if (targetList.status === 'fulfilled') targets = targetList.value;
    if (deliveryList.status === 'fulfilled') deliveries = deliveryList.value;
  }

  async function readImportIssues() {
    const root = library.root;
    if (!root) return;
    const version = ++importIssuesVersion;
    try {
      const issues = await api.importIssues();
      if (library.root === root && version === importIssuesVersion) importIssues = issues;
    } catch { /* Keep the previous issues until the next refresh. */ }
  }

  async function refresh(reset = false) {
    if (!library.root) return;
    if (refreshing && !reset) {
      clearTimeout(eventTimer);
      eventTimer = setTimeout(() => void refresh(), 450);
      return;
    }
    const version = ++refreshVersion;
    const root = library.root;
    refreshing = true;
    try {
      const [categoryList, nextCounts] = await Promise.all([
        api.categories().catch((error) => { problem = messageOf(error); return undefined; }),
        api.catalogCounts().catch(() => null),
        refreshActivity(),
        readImportIssues(),
        runSearch(reset),
      ]);
      if (root !== library.root || version !== refreshVersion) return;
      if (categoryList) categories = categoryList;
      if (nextCounts) counts = nextCounts;
      if (selected.length && !dirty && !detailsBusy) await loadDetails(selected, true);
      if (inspected && !dirty && !directBusy) await loadInspection(inspected, true);
    } finally { if (version === refreshVersion) refreshing = false; }
  }

  async function loadDetails(ids: string[], background = false) {
    const version = ++detailVersion;
    if (!background) detailsBusy = true;
    const next: AssetDetail[] = [];
    try {
      for (let start = 0; start < ids.length; start += 16) {
        const batch = await Promise.all(ids.slice(start, start + 16).map(api.asset));
        if (version !== detailVersion) return;
        next.push(...batch);
      }
      if (version === detailVersion && (!background || !dirty)) details = next;
    } catch (error) {
      if (version === detailVersion) problem = messageOf(error);
    } finally { if (version === detailVersion) detailsBusy = false; }
  }

  function selection(ids: string[]) {
    if (dirty) {
      problem = 'インスペクタの変更を保存するか、取り消してください。';
      return;
    }
    if (selected.length === ids.length && selected.every((id, i) => id === ids[i])) return;
    problem = '';
    selected = ids;
    if (!ids.length && !inspected) inspectorOpen = false;
    details = [];
    void loadDetails(ids);
  }

  function resetScopeSelection() {
    selectionAnchor = null;
    if (!dirty && selected.length) selection([]);
  }

  async function clearSelection() {
    const previous = selected[0];
    selection([]);
    if (selected.length) return;
    selectionAnchor = null;
    await tick();
    const trigger = previous ? document.querySelector<HTMLButtonElement>(`[data-asset-id="${CSS.escape(previous)}"] .card-select`) : null;
    (trigger ?? searchInput)?.focus({ preventScroll: true });
  }

  async function loadInspection(id: string, background = false) {
    const version = ++directVersion;
    if (!background) directBusy = true;
    try {
      const result = await api.asset(id);
      if (directVersion === version && inspected === id && (!background || !dirty)) directDetail = result;
    } catch (error) { if (directVersion === version) problem = messageOf(error); }
    finally { if (directVersion === version) directBusy = false; }
  }

  function inspect(id: string) {
    if (busy || displayedScope !== searchScope || !visibleIds.has(id)) return;
    if (dirty && inspected !== id) { problem = 'インスペクタの変更を保存するか、取り消してください。'; return; }
    inspectorOpen = true;
    if (inspected === id) return;
    inspected = id;
    directDetail = null;
    problem = '';
    void loadInspection(id);
  }

  function clearInspection() {
    ++directVersion;
    inspected = null;
    directDetail = null;
    directBusy = false;
  }

  async function closeInspector() {
    if (dirty) return;
    const previous = inspected;
    inspectorOpen = false;
    clearInspection();
    await tick();
    const trigger = previous ? document.querySelector<HTMLButtonElement>(`[data-asset-id="${CSS.escape(previous)}"] .card-detail`) : inspectorToggle;
    (trigger ?? searchInput)?.focus({ preventScroll: true });
  }

  async function showInspector() {
    if (!selectionReady) return;
    if (dirty && inspected) { problem = 'インスペクタの変更を保存するか、取り消してください。'; return; }
    clearInspection();
    inspectorOpen = true;
    await tick();
    document.querySelector<HTMLButtonElement>('#model-inspector button')?.focus();
  }

  function pick(id: string, event: MouseEvent) {
    if (busy || displayedScope !== searchScope || !visibleIds.has(id)) return;
    if (dirty) return selection([id]);
    if (event.shiftKey && selectionAnchor) {
      const first = assets.findIndex((asset) => asset.assetId === selectionAnchor);
      const last = assets.findIndex((asset) => asset.assetId === id);
      if (first >= 0 && last >= 0) {
        const range = assets.slice(Math.min(first, last), Math.max(first, last) + 1).map((asset) => asset.assetId);
        return selection(event.ctrlKey || event.metaKey ? [...new Set([...selected, ...range])] : range);
      }
    }
    selectionAnchor = id;
    selection(selected.includes(id) ? selected.filter((value) => value !== id) : [...selected, id]);
  }

  function updated(items: AssetDetail[]) {
    const byId = new Map(items.map((item) => [item.summary.assetId, item]));
    details = details.map((item) => byId.get(item.summary.assetId) ?? item);
    if (directDetail) directDetail = byId.get(directDetail.summary.assetId) ?? directDetail;
    assets = assets.map((item) => byId.get(item.assetId)?.summary ?? item);
    void runSearch(false);
  }

  function toggleArchiveView() {
    if (dirty || busy) return;
    selection([]);
    clearInspection();
    inspectorOpen = false;
    selectionAnchor = null;
    archiveView = !archiveView;
    favoritesOnly = false;
    void runSearch(true);
  }

  function browseLibrary(showFavorites = false) {
    if (dirty || busy) return;
    if (archiveView) {
      selection([]);
      clearInspection();
      inspectorOpen = false;
      selectionAnchor = null;
    }
    archiveView = false;
    favoritesOnly = showFavorites;
    categoryId = null;
    exactSource = null;
    void runSearch(true);
  }

  async function toggleFavorites() {
    if (busy || !library.root || !selectionReady || selected.length > 1000 || detailsBusy || details.length !== selected.length) return;
    const favorite = !allSelectedFavorite;
    await changeFavorites(details.filter(({ summary }) => summary.favorite !== favorite).map(({ summary }) => summary.assetId), favorite);
  }

  async function changeFavorites(changedIds: string[], favorite: boolean, undo = false) {
    if (busy || !library.root || !changedIds.length) return;
    const root = library.root;
    const ids = new Set(changedIds);
    busy = true;
    problem = '';
    try {
      const count = await api.setFavorite([...ids], favorite);
      if (library.root !== root) return;
      ++detailVersion;
      assets = assets.map((asset) => ids.has(asset.assetId) ? { ...asset, favorite } : asset);
      details = details.map((item) => ids.has(item.summary.assetId) ? { ...item, summary: { ...item.summary, favorite } } : item);
      if (directDetail && ids.has(directDetail.summary.assetId)) directDetail = { ...directDetail, summary: { ...directDetail.summary, favorite } };
      dismissToast();
      favoriteUndo = count && !undo ? { ids: changedIds, favorite: !favorite } : null;
      notice = `${formatCount(count)}件をお気に入り${favorite ? 'に追加' : 'から削除'}しました。`;
      await Promise.all([runSearch(false), refreshCounts(root)]);
    } catch (error) { if (library.root === root) problem = messageOf(error); }
    finally { busy = false; }
  }

  async function refreshCounts(root: string) {
    const next = await api.catalogCounts().catch(() => null);
    if (root === library.root && next) counts = next;
  }

  async function moveArchived(ids: string[], archived: boolean, undo = false) {
    if (!ids.length || !library.root || dirty || busy || (!undo && !selectionReady)) return;
    const root = library.root;
    busy = true;
    problem = '';
    try {
      const count = await api.setArchived(ids, archived);
      if (library.root !== root) return;
      selection([]);
      selectionAnchor = null;
      if (inspected && ids.includes(inspected)) { clearInspection(); inspectorOpen = false; }
      dismissToast();
      archiveUndo = count && !undo ? { ids, archived: !archived } : null;
      notice = archived ? `${formatCount(count)}件をアーカイブしました。` : `${formatCount(count)}件をライブラリに戻しました。`;
      await Promise.all([runSearch(true), refreshCounts(root)]);
    } catch (error) { if (library.root === root) problem = messageOf(error); }
    finally { busy = false; }
  }

  function searchLater(value: string) {
    if (dirty) return;
    searchText = value;
    if (displayedScope !== searchScope) resetScopeSelection();
    ++searchVersion;
    loading = true;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => void runSearch(true), 125);
  }

  function applyCatalogFilters(next: CatalogFilterValues) {
    if (dirty) return;
    rangeFilters = next;
    problem = '';
    void runSearch(true);
  }

  function clearSearchConditions() {
    if (dirty) return;
    searchText = '';
    categoryId = null;
    exactSource = null;
    applyCatalogFilters({});
    searchInput?.focus();
  }

  function openModal(next: typeof modal) {
    problem = '';
    modal = next;
    modalOpen = true;
    if (next === 'jobs') void refreshActivity();
    if (next === 'import') void readImportIssues();
  }

  function compareSelected() {
    if (!selectionReady || selected.length !== 2 || detailsBusy) return;
    const [left, right] = selected.map((id) => details.find(({ summary }) => summary.assetId === id));
    if (!left || !right) return;
    comparison = [left.summary, right.summary];
    openModal('compare');
  }

  function restoreModalFocus(event: Event) {
    const opener = modal === 'compare' ? compareButton : modal === 'import' ? importButton :
      modal === 'backup' || modal === 'settings' || modal === 'jobs' ? settingsButton : undefined;
    if (!opener?.isConnected || opener.disabled) return;
    event.preventDefault();
    opener.focus();
  }

  async function pickBackupFolder(action: BackupAction) {
    const current = action === 'create' ? backupParent : backupDirectory;
    try {
      const folder = await chooseFolder(current.trim() || undefined, action === 'create' ? 'バックアップの保存先を選択' : '検証するバックアップを選択');
      if (!folder) return;
      if (action === 'create') backupParent = folder;
      else backupDirectory = folder;
    } catch (error) { backupError = messageOf(error); }
  }

  async function runBackup(action: BackupAction) {
    const path = (action === 'create' ? backupParent : backupDirectory).trim();
    if (backupAction || !path || (action === 'create' && !library.root)) return;
    backupAction = action;
    backupError = '';
    backupResult = undefined;
    backupProgress = { phase: 'database' };
    const onProgress = (progress: BackupProgress) => { if (backupAction === action) backupProgress = progress; };
    try {
      const report = action === 'create' ? await api.createBackup(path, onProgress) : await api.verifyBackup(path, onProgress);
      if (action === 'create') backupDirectory = report.directory;
      backupResult = { action, report };
      if ((!modalOpen || modal !== 'backup') && !notice && !problem) {
        notice = action === 'create' ? 'バックアップを作成しました。' : 'バックアップの検証が完了しました。';
      }
    } catch (error) {
      backupError = messageOf(error);
      if (!modalOpen && !problem) problem = backupError;
    } finally {
      backupAction = null;
      backupProgress = undefined;
    }
  }

  async function openLibrary(path: string) {
    if (!path.trim() || busy) return;
    if (dirty) { problem = 'ライブラリを切り替える前に、変更を保存するか取り消してください。'; return; }
    busy = true;
    problem = '';
    try {
      const result = await api.open(path.trim());
      library = result?.root ? result : await api.status();
      libraryPath = library.root ?? '';
      displayedScope = '';
      ++searchVersion;
      ++detailVersion;
      assets = [];
      selected = [];
      details = [];
      clearInspection();
      inspectorOpen = false;
      categories = [];
      counts = null;
      jobs = [];
      targets = [];
      deliveries = [];
      categoryId = null;
      archiveView = false;
      favoritesOnly = false;
      exactSource = null;
      activePreset = null;
      archiveUndo = null;
      dismissToast();
      importResults = [];
      importIssues = [];
      ++importIssuesVersion;
      cursor = null;
      total = undefined;
      modalOpen = false;
      await Promise.all([refresh(true), readSettings()]);
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  async function pickLibrary() {
    if (!desktop) return;
    try {
      const path = await chooseFolder(library.root ?? undefined);
      if (path) await openLibrary(path);
    } catch {
      openModal('settings');
    }
  }

  async function pickSources(directory: boolean) {
    try {
      const paths = await chooseImportPaths(directory);
      if (paths.length) await importAssets(paths);
    } catch (error) { problem = messageOf(error); }
  }

  async function importAssets(paths: string[], retry = false) {
    if (!paths.length || !library.root || busy) return;
    const root = library.root;
    openModal('import');
    importing = true;
    busy = true;
    dismissToast();
    try {
      const results = await api.importPaths([...new Set(paths)]);
      if (library.root !== root) return;
      const byPath = new Map((retry ? importResults : []).map((item) => [item.path, item]));
      for (const result of results) byPath.set(result.path, result);
      importResults = [...byPath.values()];
      const added = results.filter(({ outcome }) => outcome.state === 'added' || outcome.state === 'updated').length;
      if (!modalOpen) notice = `取り込み結果を更新しました。追加・更新 ${formatCount(added)} 件。`;
      await Promise.all([readImportIssues(), added ? runSearch(true) : Promise.resolve()]);
    } catch (error) { if (library.root === root) problem = messageOf(error); }
    finally { busy = false; importing = false; }
  }

  async function dismissImportIssue(path: string) {
    if (busy) return;
    busy = true;
    problem = '';
    try {
      await api.dismissSelectedImport(path);
      await readImportIssues();
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  async function pickBlender() {
    try {
      const path = await chooseBlender(blenderPath || undefined);
      if (path) blenderPath = path;
    } catch (error) { problem = messageOf(error); }
  }

  async function configurePreview() {
    if (savingPreview) return;
    problem = '';
    const root = library.root;
    savingPreview = true;
    try {
      await api.setPreviewSettings({ blenderPath: blenderPath.trim() || null, codec: previewCodec, previewEngine });
      if (library.root !== root) return;
      dismissToast();
      notice = 'プレビュー設定を保存しました。';
      await readJobs();
    } catch (error) { if (library.root === root) problem = messageOf(error); }
    finally { savingPreview = false; }
  }

  async function drag() {
    if (!inspected && !selectionReady) return;
    try { await api.dragToOs(inspectionIds); }
    catch (error) { problem = messageOf(error); }
  }

  async function scan() {
    if (!library.root || busy) return;
    busy = true;
    problem = '';
    try {
      await api.rescan();
      await refresh();
      dismissToast();
      notice = 'インボックスの再走査を実行しました。';
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  function startCategory(edit: Category | null) {
    categoryEditing = edit;
    categoryName = edit?.name ?? '';
    categoryParent = (edit ? edit.parentId : categoryId) ?? '';
    openModal('category');
  }

  async function saveCategory() {
    if (!categoryName.trim() || busy) return;
    busy = true;
    problem = '';
    try {
      await api.saveCategory(categoryEditing?.id ?? null, categoryParent || null, categoryName.trim());
      modalOpen = false;
      await refresh();
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  async function retry(id: string) {
    problem = '';
    try { await api.retry(id); await refreshActivity(); }
    catch (error) { problem = messageOf(error); }
  }

  async function cancel(id: string) {
    problem = '';
    try { await api.cancel(id); await refreshActivity(); }
    catch (error) { problem = messageOf(error); }
  }

  async function prioritize(job: Job) {
    if (priorityChanging) return;
    priorityChanging = true;
    problem = '';
    try {
      await api.prioritizePreview(job.id, !job.priority);
      await refreshActivity();
    } catch (error) { problem = messageOf(error); }
    finally { priorityChanging = false; }
  }

  function confirmSend(target: UeTarget) {
    if (!inspected && !selectionReady) return;
    pendingTarget = target;
    openModal('send');
  }

  async function send() {
    if (!pendingTarget || !sendable.length || busy) return;
    busy = true;
    problem = '';
    try {
      const { projectId, profileId, revision } = pendingTarget;
      const response = await api.sendToUe(sendable.map((asset) => asset.summary.assetId), { projectId, profileId, revision });
      await refreshActivity();
      if (response.some((entry) => entry.error)) { openModal('jobs'); }
      else {
        modalOpen = false;
        dismissToast();
        notice = `${response.length}件を ${pendingTarget.projectName} の配信キューに登録しました。`;
      }
    } catch (error) { problem = messageOf(error); }
    finally { busy = false; }
  }

  function shortcuts(event: KeyboardEvent) {
    if (event.isComposing || event.altKey || modalOpen || !searchInput || searchInput.disabled) return;
    if (event.target instanceof Element && event.target.closest('[role="dialog"]')) return;
    const editing = event.target instanceof HTMLElement && Boolean(event.target.closest('input,textarea,select,[contenteditable]'));
    if (((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') || (!event.ctrlKey && !event.metaKey && !editing && event.key === '/')) {
      event.preventDefault();
      searchInput.focus();
    }
  }
</script>

<svelte:window onkeydown={shortcuts} />

<div class="workstation" class:side-hidden={sideHidden}>
  <header class="titlebar">
    <button class="icon-button u417-tg" type="button" title={sideHidden ? '左ペインを展開' : '左ペインを折りたたむ'}
      aria-label={sideHidden ? '左ペインを展開' : '左ペインを折りたたむ'} aria-expanded={!sideHidden} aria-controls="category-pane" onclick={toggleSidebar}>
      {#if sideHidden}<PanelLeftOpen size={18} strokeWidth={1.5} />{:else}<PanelLeftClose size={18} strokeWidth={1.5} />{/if}
    </button>
    <label class="searchbox">
      <Search size={17} strokeWidth={1.5} />
      <input type="search" placeholder="モデル名・タグ・メモを検索" aria-label="モデルを検索" aria-keyshortcuts="Control+K Meta+K /" disabled={!library.root}
        title={dirty ? '検索する前に、詳細の変更を保存するか取り消してください。' : undefined}
        readonly={dirty} bind:this={searchInput} value={searchText} oninput={(event) => searchLater(event.currentTarget.value)} />
      {#if !searchText}<kbd>Ctrl K</kbd>{/if}
    </label>
    <div class="title-actions">
      <button class="primary toolbar-import" type="button" disabled={!library.root || busy} aria-label="インポート"
        aria-describedby={importIssues.length ? 'import-issue-summary' : undefined}
        bind:this={importButton} onclick={() => openModal('import')}><FilePlus2 size={17} strokeWidth={1.5} /> インポート
        {#if importIssues.length}
          <span class="import-issue-count number" aria-hidden="true">{formatCount(importIssues.length)}</span>
          <span id="import-issue-summary" class="sr-only">取り込み待ち {formatCount(importIssues.length)} 件</span>
        {/if}
      </button>
      <DropdownMenu.Root>
        <DropdownMenu.Trigger class="icon-button management-trigger" aria-label="ライブラリ管理" title="ライブラリ管理" bind:ref={settingsButton}>
          <Ellipsis size={19} strokeWidth={1.7} />
          {#if jobCount}<span class="activity-dot" aria-hidden="true"></span>{/if}
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content class="command-menu" align="end" sideOffset={6}>
            <DropdownMenu.Group>
              {#if library.root}<DropdownMenu.GroupHeading class="command-menu-path" title={library.root}>{baseName(library.root)}</DropdownMenu.GroupHeading>{/if}
              <DropdownMenu.Item class="command-item" disabled={!desktop || dirty || busy} onSelect={pickLibrary}>
                <FolderOpen size={16} strokeWidth={1.5} /> ライブラリを開く
              </DropdownMenu.Item>
              <DropdownMenu.Item class="command-item" disabled={!library.root || busy} onSelect={scan}>
                <RefreshCw size={16} strokeWidth={1.5} /> 監視フォルダを再走査
              </DropdownMenu.Item>
              <DropdownMenu.Item class="command-item" disabled={!library.root} onSelect={() => openModal('jobs')}>
                <ListTodo size={16} strokeWidth={1.5} /> ジョブと配信
                {#if jobCount}<span class="command-count number">{formatCount(jobCount)}</span>{/if}
              </DropdownMenu.Item>
              <DropdownMenu.Item class="command-item" disabled={!desktop} onSelect={() => openModal('settings')}>
                <Settings2 size={16} strokeWidth={1.5} /> 設定
              </DropdownMenu.Item>
            </DropdownMenu.Group>
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>
    </div>
  </header>

  <div class="library-layout" id="workspace">
    <!-- Lucian UX/UI Prompt #417 · MIT License (c) 2026 Seokwoooo · https://lucianlabs.dev/uxui-prompt/#417 -->
    <aside class="sidebar pane u417" aria-label="ライブラリ">
      <nav class="u417-nav" aria-label="ライブラリの表示範囲">
        <button class="u417-it" type="button" aria-label="すべてのモデル" title={counts ? `すべてのモデル ${formatCount(counts.total)}件` : 'すべてのモデル'}
          aria-current={library.root && !archiveView && !favoritesOnly && !categoryId && !exactSource ? 'page' : undefined}
          disabled={!library.root || dirty || busy} onclick={() => browseLibrary()}><Layers3 size={17} strokeWidth={1.5} /><span class="u417-lb">すべてのモデル</span>{#if counts}<span class="navigation-count u417-lb number">{formatCount(counts.total)}</span>{/if}</button>
        <button class="u417-it" type="button" aria-label="お気に入り" title={counts ? `お気に入り ${formatCount(counts.favorites)}件` : 'お気に入り'} aria-current={favoritesOnly && !archiveView ? 'page' : undefined}
          disabled={!library.root || dirty || busy} onclick={() => browseLibrary(true)}><Star size={17} strokeWidth={1.5} /><span class="u417-lb">お気に入り</span>{#if counts}<span class="navigation-count u417-lb number">{formatCount(counts.favorites)}</span>{/if}</button>
      </nav>
      <div class="category-pane" id="category-pane" hidden={sideHidden}>
        <div class="category-heading">
          <h2>カテゴリ</h2>
          <div>
            {#if currentCategory}<button class="icon-button small" type="button" title="カテゴリを編集" aria-label="カテゴリを編集" onclick={() => startCategory(currentCategory ?? null)}><Pencil size={13} strokeWidth={1.5} /></button>{/if}
            <button class="icon-button small" type="button" disabled={!library.root} title="カテゴリを追加" aria-label="カテゴリを追加" onclick={() => startCategory(null)}><Plus size={16} strokeWidth={1.5} /></button>
          </div>
        </div>
        <div class="tree-scroll">
          <CategoryTree {categories} selected={categoryId} counts={counts?.categories ?? {}} choose={(id) => {
            if (dirty || busy) return;
            categoryId = id;
            void runSearch(true);
          }} />
        </div>
      </div>
      <nav class="u417-nav sidebar-tools" aria-label="ライブラリ管理">
        <button class="u417-it" type="button" aria-label="アーカイブ" title="アーカイブ" aria-current={archiveView ? 'page' : undefined}
          disabled={!library.root || dirty || busy} onclick={() => { if (!archiveView) toggleArchiveView(); }}><Archive size={17} strokeWidth={1.5} /><span class="u417-lb">アーカイブ</span></button>
        <button class="u417-it" type="button" aria-label="重複の確認" title="重複の確認" aria-haspopup="dialog"
          disabled={!library.root || busy} onclick={() => openModal('duplicates')}><Copy size={17} strokeWidth={1.5} /><span class="u417-lb">重複の確認</span></button>
      </nav>
      {#if library.inbox}<div class="sidebar-inbox" title={library.inbox}><FolderOpen size={16} strokeWidth={1.5} /><span class="u417-lb">監視フォルダ</span></div>{/if}
    </aside>

    <div class="model-browser" class:inspecting={inspectionIds.length > 0 && inspectorOpen}>
      <main class="catalog pane">
        <div class="catalog-toolbar">
          {#if selected.length}
            <div class="selection-bar" role="group" aria-label="選択中のモデルを操作">
              <div class="selection-summary">
                <h1 class="sr-only">{title}</h1>
                <button type="button" class="icon-button" aria-label="選択解除" title="選択解除" disabled={dirty || busy} onclick={clearSelection}><X size={16} strokeWidth={1.5} /></button>
                <span class="selection-count" role="status"><strong class="number">{formatCount(selected.length)}</strong> 件選択</span>
              </div>
              <div class="selection-actions">
                {#if selected.length === 2}
                  <button class="toolbar-button" type="button" aria-label="選択したモデルを比較" aria-haspopup="dialog"
                    disabled={!selectionReady || detailsBusy || details.length !== 2} bind:this={compareButton} onclick={compareSelected}>
                    <Columns2 size={15} strokeWidth={1.5} /> 比較
                  </button>
                {/if}
                <button class="toolbar-button" type="button" disabled={!selectionReady || busy || detailsBusy || details.length !== selected.length || selected.length > 1000}
                  aria-label={allSelectedFavorite ? 'お気に入りから削除' : 'お気に入りに追加'}
                  title={allSelectedFavorite ? 'お気に入りから削除' : 'お気に入りに追加'} onclick={toggleFavorites}>
                  {#if allSelectedFavorite}<StarOff size={16} strokeWidth={1.5} />{:else}<Star size={16} strokeWidth={1.5} />{/if}
                  お気に入り
                </button>
                <button class="icon-button" type="button" aria-label="選択の詳細" title="選択の詳細" disabled={!selectionReady} bind:this={inspectorToggle} onclick={showInspector}>
                  <PanelRightOpen size={16} strokeWidth={1.5} />
                </button>
                <DropdownMenu.Root>
                  <DropdownMenu.Trigger class="icon-button" aria-label="選択したモデルの操作" title="選択したモデルの操作" disabled={!selectionReady || busy} bind:ref={exportButton}>
                    <Ellipsis size={18} strokeWidth={1.6} />
                  </DropdownMenu.Trigger>
                  <DropdownMenu.Portal>
                    <DropdownMenu.Content class="command-menu" align="end" sideOffset={6}>
                      <DropdownMenu.Item class="command-item" disabled={!selectionReady || selected.length > 1000}
                        onSelect={() => { if (selectionReady) exportOpen = true; }}>
                        <FolderDown size={16} strokeWidth={1.5} /> 書き出し
                      </DropdownMenu.Item>
                      <DropdownMenu.Item class="command-item" disabled={!selectionReady || dirty || selected.length > 1000}
                        onSelect={() => void moveArchived(selected, !archiveView)}>
                        {#if archiveView}<ArchiveRestore size={16} strokeWidth={1.5} /> 復元{:else}<Archive size={16} strokeWidth={1.5} /> アーカイブ{/if}
                      </DropdownMenu.Item>
                    </DropdownMenu.Content>
                  </DropdownMenu.Portal>
                </DropdownMenu.Root>
              </div>
            </div>
          {:else}
            <div class="catalog-title">
              <h1 title={title}>{title}</h1>
              {#if library.root}<span class="catalog-total number" aria-live="polite">{formatCount(total ?? assets.length)}{total === undefined && cursor ? '+' : ''} 件</span>{/if}
            </div>
            <div class="catalog-controls">
              <CatalogFilters applied={rangeFilters} disabled={!library.root || dirty} apply={applyCatalogFilters} />
              <button class="icon-button" class:filter-active={activePresetName !== null} type="button" disabled={!library.root || dirty || busy}
                aria-label="検索プリセット" title="検索プリセット" aria-haspopup="dialog" onclick={() => openModal('search-presets')}>
                <Bookmark size={16} strokeWidth={1.5} />
              </button>
              <label class="sr-only" for="search-sort">並べ替え</label>
              <select id="search-sort" value={searchSort} disabled={!library.root || dirty} onchange={(event) => {
                searchSort = event.currentTarget.value === 'updated' ? 'updated' : 'name';
                void runSearch(true);
              }}>
                <option value="name">名前順</option><option value="updated">更新順</option>
              </select>
              {#if library.root}<ViewSwitcher {view} change={changeView} />{/if}
            </div>
          {/if}
        </div>
        {#if exactSource}
          <div class="exact-scope">
            <span title={exactSource.entrypoint}>構成ファイルが一致するモデル（{exactSource.entrypoint}）</span>
            <button class="toolbar-button" type="button" disabled={dirty} aria-label="一致条件を解除" onclick={() => { exactSource = null; void runSearch(true); }}>解除</button>
          </div>
        {/if}
        {#if assets.length}
          <Gallery {assets} {selected} {inspected} {view} {resetKey} more={Boolean(cursor)} loading={loading || refreshing} {loadMore} choose={pick} {inspect} />
        {:else}
          <div class="empty-shelf" aria-busy={loading}>
            {#if desktop && (!library.root || (!loading && !emptySearch && !archiveView && !favoritesOnly))}
              <EmptyIllustration active={!busy} />
            {:else if !loading}
              <span class="empty-symbol" aria-hidden="true">
                {#if emptySearch}<Search size={24} strokeWidth={1.35} />{:else if archiveView}<Archive size={24} strokeWidth={1.35} />{:else if favoritesOnly}<Star size={24} strokeWidth={1.35} />{:else}<Box size={24} strokeWidth={1.35} />{/if}
              </span>
            {/if}
            {#if !desktop}
              <h2>デスクトップアプリで開く</h2>
              <p>ライブラリを操作するには、デスクトップアプリを起動してください。</p>
            {:else if !library.root}
              <h2>ライブラリを開く</h2>
              <p>アセットを保管するフォルダを選択してください。</p>
              <button class="primary" type="button" disabled={busy} onclick={pickLibrary}><FolderOpen size={16} strokeWidth={1.5} /> フォルダを選択</button>
            {:else if loading}
              <h2>アセットを読み込み中</h2>
            {:else if emptySearch}
              <h2>一致するアセットがありません</h2>
              <button class="secondary" type="button" disabled={dirty} onclick={clearSearchConditions}>検索条件をクリア</button>
            {:else if archiveView}
              <h2>アーカイブは空です</h2>
              <button class="secondary" type="button" onclick={toggleArchiveView}>ライブラリに戻る</button>
            {:else if favoritesOnly}
              <h2>お気に入りは空です</h2>
              <p>モデルのチェック欄を選び、一括操作からお気に入りに追加できます。</p>
              <button class="secondary" type="button" onclick={() => browseLibrary()}>すべてのモデル</button>
            {:else}
              <h2>ライブラリは空です</h2>
              <p>モデルや素材フォルダを選択するか、ここへドロップしてください。</p>
              <button class="primary" type="button" disabled={busy} onclick={() => openModal('import')}><FilePlus2 size={16} strokeWidth={1.5} /> インポート</button>
            {/if}
          </div>
        {/if}
      </main>

      {#if inspectionIds.length && inspectorOpen}
        {#key library.root}
          <Inspector ids={inspectionIds} details={inspectionDetails} archived={archiveView} loading={inspected ? directBusy : detailsBusy} {categories} {targets} {deliveries}
            onDirty={(value) => { dirty = value; }} onUpdate={updated} onSend={confirmSend} onDrag={drag} onClose={closeInspector}
            onTagsUpdated={async () => { await Promise.all([loadDetails(selected), runSearch(false)]); }} />
        {/key}
      {/if}
    </div>
  </div>

  {#if !modalOpen && (problem || notice)}
    <aside class="toast" aria-label="通知" onpointerenter={() => toastHovered = true} onpointerleave={() => toastHovered = false}
      onfocusin={() => toastFocused = true} onfocusout={(event) => { if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) toastFocused = false; }}>
      {#if problem}<span role="alert">{problem}</span>{:else}<span role="status">{notice}</span>{/if}
      {#if !problem && (archiveUndo || favoriteUndo)}
        <button class="secondary" type="button" disabled={busy || (Boolean(archiveUndo) && dirty)} onclick={() => {
          if (archiveUndo) void moveArchived(archiveUndo.ids, archiveUndo.archived, true);
          else if (favoriteUndo) void changeFavorites(favoriteUndo.ids, favoriteUndo.favorite, true);
        }}>元に戻す</button>
      {/if}
      <button class="icon-button" type="button" aria-label="通知を閉じる" onclick={() => { problem = ''; dismissToast(); }}><X size={16} /></button>
    </aside>
  {/if}
  {#if dropActive}
    <div class="drop-target" aria-hidden="true"><span><FilePlus2 size={20} strokeWidth={1.5} /> ドロップして取り込む</span></div>
  {/if}
</div>

<BatchExportDialog bind:open={exportOpen} {selected} available={selectionReady} root={library.root} opener={exportButton ?? undefined}
  onBackgroundResult={(message, error) => {
    if (error && !problem) problem = message;
    else if (!error && !notice && !problem) notice = message;
  }} />

<Dialog.Root bind:open={modalOpen}>
  <Dialog.Portal>
    <Dialog.Overlay class="modal-overlay" />
    <Dialog.Content class={`modal-content${modal === 'compare' ? ' comparison-modal' : modal === 'backup' ? ' backup-modal' : modal === 'import' ? ' import-modal' : ''}`} onCloseAutoFocus={restoreModalFocus}>
      <div class="modal-heading">
        <Dialog.Title>{modal === 'settings' ? '設定' : modal === 'category' ? (categoryEditing ? 'カテゴリを編集' : 'カテゴリを追加') : modal === 'jobs' ? 'ジョブと配信' : modal === 'import' ? 'アセットの取り込み' : modal === 'search-presets' ? '検索プリセット' : modal === 'duplicates' ? '重複の確認' : modal === 'compare' ? 'モデルを比較' : modal === 'backup' ? 'バックアップ' : 'Send to UE5'}</Dialog.Title>
        <Dialog.Close class="icon-button" aria-label="閉じる"><X size={19} strokeWidth={1.5} /></Dialog.Close>
      </div>
      <div class="modal-body">
        {#if problem}<p class="form-message" role="alert">{problem}</p>{/if}
        {#if modal === 'settings'}
          <Dialog.Description class="sr-only">ライブラリとBlenderの設定</Dialog.Description>
          <form class="modal-form" onsubmit={(event) => { event.preventDefault(); void openLibrary(libraryPath); }}>
            <label for="library-path">ライブラリのフォルダ</label>
            <div class="path-field"><input id="library-path" bind:value={libraryPath} /><button type="button" class="secondary" onclick={pickLibrary}>参照</button></div>
            <button type="submit" class="primary" disabled={!libraryPath.trim() || busy}>開く</button>
          </form>
          {#if library.inbox}
            <div class="modal-inbox"><strong>インボックス</strong><code>{library.inbox}</code></div>
          {/if}
          <div class="backup-settings-link">
            <button class="secondary" type="button" onclick={() => openModal('backup')}><HardDrive size={16} strokeWidth={1.5} /> バックアップ</button>
          </div>
          {#if library.root}
            <form class="modal-form" onsubmit={(event) => { event.preventDefault(); void configurePreview(); }}>
              <label for="blender-path">Blenderの実行ファイル</label>
              <div class="path-field"><input id="blender-path" placeholder="blender.exe のパス" bind:value={blenderPath} /><button type="button" class="secondary" onclick={pickBlender}>参照</button></div>
              <div class="preview-settings-fields">
                <label for="preview-engine">撮影方式
                  <select id="preview-engine" aria-describedby="preview-engine-hint" bind:value={previewEngine}>
                    <option value="auto">自動</option><option value="eevee">EEVEE</option><option value="cycles_cpu">Cycles CPU</option>
                  </select>
                </label>
                <label for="preview-codec">シートの圧縮形式
                  <select id="preview-codec" bind:value={previewCodec}><option value="webp">WebP · Q78</option><option value="avif">AVIF</option></select>
                </label>
              </div>
              <small class="muted" id="preview-engine-hint">自動では、EEVEEがGPUを初期化できない場合にCPUで撮影します。</small>
              <button type="submit" class="primary" disabled={savingPreview}>{savingPreview ? '保存中…' : 'プレビュー設定を保存'}</button>
            </form>
          {/if}
          {#if notice}<p class="muted" role="status">{notice}</p>{/if}
        {:else if modal === 'backup'}
          <Dialog.Description>元ファイル、入力版の履歴、保存済みの編集内容を別のフォルダに複製します。360°画像と公開カタログは再生成できます。</Dialog.Description>
          <form class="modal-form backup-form" onsubmit={(event) => { event.preventDefault(); void runBackup('create'); }}>
            <label for="backup-parent">保存先フォルダ</label>
            <div class="path-field">
              <input id="backup-parent" bind:value={backupParent} disabled={Boolean(backupAction) || !library.root} />
              <button class="secondary" type="button" disabled={Boolean(backupAction) || !library.root} aria-label="バックアップの保存先を参照" onclick={() => void pickBackupFolder('create')}>参照</button>
            </div>
            {#if !library.root}<p class="muted">作成するにはライブラリを開いてください。</p>{/if}
            <button class="primary" type="submit" disabled={Boolean(backupAction) || !library.root || !backupParent.trim()}>バックアップを作成</button>
          </form>
          <form class="modal-form backup-form" onsubmit={(event) => { event.preventDefault(); void runBackup('verify'); }}>
            <label for="backup-directory">検証するフォルダ</label>
            <div class="path-field">
              <input id="backup-directory" bind:value={backupDirectory} disabled={Boolean(backupAction)} />
              <button class="secondary" type="button" disabled={Boolean(backupAction)} aria-label="検証するバックアップを参照" onclick={() => void pickBackupFolder('verify')}>参照</button>
            </div>
            <button class="secondary" type="submit" disabled={Boolean(backupAction) || !backupDirectory.trim()}>バックアップを検証</button>
          </form>
          {#if backupProgress}
            <div class="backup-result">
              <p role="status">
                {#if backupProgress.phase === 'database'}{backupAction === 'create' ? 'データベースを複製中…' : 'データベースを検査中…'}
                {:else if backupProgress.phase === 'finalizing'}バックアップを確定中…
                {:else}{backupAction === 'create' ? '元ファイルをコピー・照合中…' : 'ファイルのハッシュを照合中…'}{/if}
              </p>
              {#if backupProgress.phase === 'files'}
                <progress aria-label="ファイルの処理状況" max={Math.max(1, backupProgress.total)} value={backupProgress.completed}></progress>
                <p class="muted number">{formatCount(backupProgress.completed)} / {formatCount(backupProgress.total)} ファイル · {fileBytes(backupProgress.bytesDone)} / {fileBytes(backupProgress.bytesTotal)}</p>
              {:else}<progress aria-label="バックアップの処理状況"></progress>{/if}
            </div>
          {/if}
          {#if backupError}<p class="form-message" role="alert">{backupError}</p>{/if}
          {#if backupResult}
            {@const report = backupResult.report}
            <div class="backup-result" role="status">
              <strong>{backupResult.action === 'create' ? 'バックアップを作成しました' : '検証が完了しました'}</strong>
              <code>{report.directory}</code>
              <p class="muted number">{formatCount(report.assets)} モデル · {formatCount(report.revisions)} 入力版 · {formatCount(report.files)} ファイル · {fileBytes(report.bytes)}</p>
              <p class="muted">復元するときは、このフォルダをライブラリとして開いてください。</p>
            </div>
          {/if}
        {:else if modal === 'import'}
          <Dialog.Description>GLB、glTF、FBX、OBJ、BLENDに対応しています。モデルとテクスチャをまとめて取り込む場合は素材フォルダを選択できます。</Dialog.Description>
          <div class="import-actions">
            <button type="button" class="primary" disabled={busy} onclick={() => void pickSources(false)}><FilePlus2 size={15} strokeWidth={1.5} /> モデルを選択</button>
            <button type="button" class="secondary" disabled={busy} onclick={() => void pickSources(true)}><FolderOpen size={15} strokeWidth={1.5} /> 素材フォルダを選択</button>
          </div>
          {#if importing}<p class="muted" role="status">元ファイルと依存関係を確認して取り込んでいます。</p>{/if}
          {#if importIssues.length}
            <ImportIssues issues={importIssues} {busy} retry={(paths) => void importAssets(paths, true)} scan={() => void scan()}
              dismiss={(path) => void dismissImportIssue(path)} />
          {/if}
          {#if successfulImports.length}
            <ul class="work-items import-results" aria-label="取り込み結果">
              {#each successfulImports as result (result.path)}
                <li>
                  <div><strong>{baseName(result.path)}</strong><small class="muted">{result.path}</small>
                  </div>
                  <span class="work-status">{importLabels[result.outcome.state]}{#if 'sourceRev' in result.outcome} · v{result.outcome.sourceRev}{/if}</span>
                </li>
              {/each}
            </ul>
          {/if}
        {:else if modal === 'compare'}
          <Dialog.Description class="sr-only">選択したモデルの外観と寸法を並べて比較できます。</Dialog.Description>
          {#if comparison}<ModelComparison models={comparison} />{/if}
        {:else if modal === 'duplicates'}
          <Dialog.Description>現在版のモデルと同梱ファイルが、相対パスと内容まで一致するアセットをまとめます。</Dialog.Description>
          <DuplicateReview browseEnabled={!dirty && !busy} onBrowse={browseDuplicates} />
        {:else if modal === 'search-presets'}
          <Dialog.Description class="sr-only">絞り込みと並べ替えを保存し、繰り返し使えます。</Dialog.Description>
          <SearchPresets filters={filters()} sort={searchSort} {categories} applyEnabled={!dirty && !busy}
            onApply={applyPreset} onSaved={presetSaved} onDeleted={(id) => { if (activePreset?.id === id) activePreset = null; }} />
        {:else if modal === 'category'}
          <Dialog.Description class="sr-only">カテゴリの名前と、ツリー内の位置を指定します。</Dialog.Description>
          <form class="modal-form" onsubmit={(event) => { event.preventDefault(); void saveCategory(); }}>
            <label for="category-name">カテゴリ名</label><input id="category-name" bind:value={categoryName} />
            <label for="category-parent">親カテゴリ</label>
            <select id="category-parent" bind:value={categoryParent}>
              <option value="">最上位</option>
              {#each parentOptions as category (category.id)}<option value={category.id}>{category.name}</option>{/each}
            </select>
            <div class="form-actions"><Dialog.Close class="secondary">閉じる</Dialog.Close><button class="primary" type="submit" disabled={!categoryName.trim() || busy}>保存</button></div>
          </form>
        {:else if modal === 'jobs'}
          <Dialog.Description class="sr-only">取り込み、プレビュー、UE5配信の状態</Dialog.Description>
          <h3 class="modal-section-heading">処理ジョブ</h3>
          {#if jobs.length}
            <ul class="work-items">
              {#each jobs as job (job.id)}
                <li><div><strong>{job.detail || kindNames[job.kind] || job.kind}</strong>
                    {#if job.detail}<small class="muted">{kindNames[job.kind] ?? job.kind}</small>{/if}
                    {#if job.progress}
                      <small class="number job-progress-label">{progressLabel(job.progress)}</small>
                      {#if job.progress.phase === 'frame'}
                        <progress class="job-progress" aria-label={`${job.detail ?? 'プレビュー'}の撮影済みコマ`} max={job.progress.total} value={job.progress.current - 1}></progress>
                      {/if}
                    {/if}
                    {#if job.error}<small class="error-text">{job.error}</small>{/if}
                  </div>
                  <div><span class="work-status">{stateName(job.state)}{job.priority ? ' · 優先' : ''}</span>
                    {#if job.kind === 'preview' && (job.state === 'queued' || job.state === 'retry_wait')}
                      <button class="secondary" type="button" disabled={priorityChanging}
                        aria-label={`${job.detail ?? 'このモデル'}の${job.priority ? '優先を解除' : '撮影を優先'}`}
                        onclick={() => void prioritize(job)}>{job.priority ? '優先を解除' : '撮影を優先'}</button>
                    {/if}
                    {#if job.state === 'blocked' || job.state === 'failed' || job.state === 'cancelled'}
                      <button class="secondary" type="button" onclick={() => void retry(job.id)}>再試行</button>
                    {:else if job.kind === 'preview' && ['queued', 'running', 'retry_wait'].includes(job.state)}
                      <button class="secondary" type="button" onclick={() => void cancel(job.id)}>中止</button>
                    {/if}</div>
                </li>
              {/each}
            </ul>
          {:else}<p class="muted">ジョブはありません。</p>{/if}
          <h3 class="modal-section-heading">UE5 配信</h3>
          {#if deliveries.length}
            <ul class="work-items">
              {#each deliveries as delivery (delivery.id)}
                <li><div><strong>{assets.find((asset) => asset.assetId === delivery.assetId)?.displayName ?? delivery.assetId}</strong>
                  {#if delivery.projectId}<small>{targets.find((target) => target.projectId === delivery.projectId)?.projectName ?? delivery.projectId} / {delivery.profileId}</small>{/if}
                  {#if delivery.savedAt}<small class="number">{formatDate(delivery.savedAt)}</small>{/if}
                  {#if delivery.error}<small class="error-text">{delivery.error}</small>{/if}</div>
                  <span class="work-status">{stateName(delivery.state)}</span>
                </li>
              {/each}
            </ul>
          {:else}<p class="muted">配信はありません。</p>{/if}
        {:else if pendingTarget}
          <Dialog.Description>{pendingTarget.projectName} / {pendingTarget.profileId} に {formatCount(sendable.length)} 件を送信します。</Dialog.Description>
          {#if !pendingTarget.online}<p class="muted">Editorがオフラインのため、次回起動時に処理します。</p>{/if}
          {#if blockedSend.length}
            <h3 class="modal-section-heading">保留 {blockedSend.length} 件</h3>
            <ul class="diagnostics">{#each blockedSend as item}<li>{item.summary.displayName} — 単位未確定</li>{/each}</ul>
          {/if}
          <div class="form-actions"><Dialog.Close class="secondary">キャンセル</Dialog.Close>
            <button type="button" class="primary" disabled={!sendable.length || busy} onclick={() => void send()}>{busy ? '登録中…' : '送信'}</button>
          </div>
        {/if}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
