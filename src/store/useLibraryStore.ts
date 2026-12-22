import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import type { Video, Tag, VideoGroupInfo } from '../types';
import {
  generateThumbnailsWorker,
  rescanVideoWorker,
  rescanMultipleWorker,
} from './thumbnailUtils';
import { useSettingsStore } from './useSettingsStore';
import { useTagStore } from './useTagStore';
import { usePlaylistStore } from './usePlaylistStore';
import { useToastStore, toast } from './useToastStore';
import { RECENT_FOLDERS_SETTING_KEY, type RecentFolderEntry } from './useHomeStore';

const RECENT_FOLDERS_MAX = 8;

const COLLAPSE_GROUPS_KEY = 'collapseGroups';

/** グループをまとめて表示するか (既定はまとめる) */
function readCollapseGroups(): boolean {
  try {
    return localStorage.getItem(COLLAPSE_GROUPS_KEY) !== '0';
  } catch {
    return true;
  }
}

async function recordRecentFolder(dir: string): Promise<void> {
  const raw = await invoke<string | null>('db_get_setting', { key: RECENT_FOLDERS_SETTING_KEY });
  let list: RecentFolderEntry[] = [];
  if (raw) {
    try {
      list = JSON.parse(raw);
    } catch {
      list = [];
    }
  }
  list = list.filter((f) => f.path !== dir);
  list.unshift({ path: dir, openedAt: new Date().toISOString() });
  await invoke('db_set_setting', {
    key: RECENT_FOLDERS_SETTING_KEY,
    value: JSON.stringify(list.slice(0, RECENT_FOLDERS_MAX)),
  });
}

export type SortBy =
  | 'created_at' | 'duration' | 'rating' | 'file_size'
  | 'title' | 'last_viewed_at' | 'watch_count' | 'random';
export type SortOrder = 'desc' | 'asc';
export type WatchedStatus = 'all' | 'watched' | 'unwatched';
export type TagFilterMode = 'and' | 'or';
export type MediaTypeFilter = 'all' | 'video' | 'audio' | 'image';
export type Av1Filter = 'all' | 'only' | 'exclude';
export type RatingMode = 'gte' | 'lte' | 'eq';

interface ScanResult {
  newCount: number;
  scannedCount: number;
  errors: string[];
  truncated: boolean;
  skippedCount: number;
}

interface LibraryState {
  videos: Video[];
  totalCount: number;
  currentPage: number;
  pageSize: number;
  filterSearch: string;
  filterCategoryId: number | null;
  filterTagIds: number[];
  filterTagMode: TagFilterMode;
  filterMinRating: number;
  filterRatingMode: RatingMode;
  filterHasAudio: number | null;
  filterMinDuration: number;
  filterMaxDuration: number;
  filterWatchedStatus: WatchedStatus;
  /** 新着 (まだ詳細を開いても再生してもいない) だけにする */
  filterNewOnly: boolean;
  filterWatchDir: string | null;
  filterMediaType: MediaTypeFilter;
  filterAv1: Av1Filter;
  /** グループ (シリーズ・別パターン) を代表の 1 件にまとめて表示する */
  filterCollapseGroups: boolean;
  filterSortBy: SortBy;
  filterSortOrder: SortOrder;
  /** 並び順 random の種。選び直すたびに変わり、同じ種のあいだはページを送っても順が変わらない */
  filterSortSeed: number;
  /** 表示中の動画が入っているグループ (動画 ID → グループ) */
  videoGroups: Record<number, VideoGroupInfo>;
  watchDirs: string[];
  isScanning: boolean;
  isThumbnailGenerating: boolean;
  isThumbnailPaused: boolean;
  thumbnailProgress: { done: number; total: number } | null;
  isDbReady: boolean;
  dbError: string | null;
  pendingRemovedWatchDirs: string[];
}

interface LibraryActions {
  initDb: () => Promise<void>;
  incrementWatchCount: (videoId: number) => Promise<void>;
  fetchVideos: () => Promise<void>;
  /** 絞り込みに合う全件。collapseGroups を省くと一覧の表示 (グループをまとめるか) に合わせる */
  fetchAllForShuffle: (opts?: { collapseGroups?: boolean }) => Promise<Video[]>;
  setSearch: (search: string) => Promise<void>;
  setCategoryFilter: (id: number | null) => Promise<void>;
  toggleTagFilter: (tagId: number) => Promise<void>;
  clearTagFilters: () => Promise<void>;
  /** サイドバーで選べる絞り込み (カテゴリ・フォルダ・タグ) をまとめて解除する */
  clearSidebarFilters: () => Promise<void>;
  setTagMode: (mode: TagFilterMode) => Promise<void>;
  setMinRating: (rating: number) => Promise<void>;
  setRatingMode: (mode: RatingMode) => Promise<void>;
  setHasAudio: (hasAudio: number | null) => Promise<void>;
  setMinDuration: (seconds: number) => Promise<void>;
  setMaxDuration: (seconds: number) => Promise<void>;
  setWatchedStatus: (status: WatchedStatus) => Promise<void>;
  setNewOnly: (newOnly: boolean) => Promise<void>;
  /** 詳細を開いた・再生した動画を一覧の上で新着から外す (DB はコマンド側で外している) */
  markSeen: (videoId: number) => void;
  setWatchDirFilter: (dir: string | null) => Promise<void>;
  setMediaType: (mediaType: MediaTypeFilter) => Promise<void>;
  setAv1Filter: (av1: Av1Filter) => Promise<void>;
  setCollapseGroups: (collapse: boolean) => Promise<void>;
  setSort: (sortBy: SortBy, sortOrder: SortOrder) => Promise<void>;
  setPage: (page: number) => Promise<void>;
  scanAndImport: (path: string, useDirectoryAsCategory?: boolean) => Promise<void>;
  rescanAllDirs: (targetDir?: string) => Promise<void>;
  removeWatchDir: (path: string) => Promise<void>;
  generateThumbnails: () => Promise<void>;
  rescanVideo: (videoId: number) => Promise<void>;
  rescanMultiple: (videoIds: number[]) => Promise<void>;
  pauseThumbnails: () => void;
  resumeThumbnails: () => void;
  updateProgress: (videoId: number, progress: number) => Promise<void>;
  updateVideo: (videoId: number, updates: Partial<Pick<Video, 'title' | 'rating' | 'path' | 'media_type' | 'source_url' | 'created_at'>>) => Promise<void>;
  /** 表示中の一覧の 1 件だけを書き換える (DB には書かない。一覧全体を読み直さずに済ませるため) */
  patchVideo: (videoId: number, updates: Partial<Video>) => void;
  deleteVideo: (videoId: number) => Promise<void>;
  removeVideo: (videoId: number) => Promise<void>;
  removeMultiple: (videoIds: number[]) => Promise<void>;
  assignCategoryFromPath: (videoIds: number[]) => Promise<void>;
  addVideoFromPath: (path: string, title: string, sourceUrl?: string, sourceType?: string) => Promise<number | null>;
  removeVideoByPath: (path: string) => Promise<void>;
  batchWatcherUpdate: (batch: { creates: { path: string; title: string }[]; removes: string[]; renames: { old_path: string; new_path: string; title: string }[] }) => Promise<void>;
  /** sourcePath は表示中の一覧に無い動画 (ミニプレイヤーで再生中など) を動かすときに渡す */
  moveVideoFile: (videoId: number, destDir: string, sourcePath?: string) => Promise<string | null>;
  renameVideoFile: (videoId: number, newPath: string) => Promise<void>;
  updateVideoPath: (oldPath: string, newPath: string) => Promise<void>;
  addPendingRemovedWatchDir: (dir: string) => void;
  confirmDirMissing: (dir: string) => Promise<void>;
  dismissDirRemoved: (dir: string) => void;
  handleWatchDirRenamed: (oldDir: string, newDir: string) => Promise<void>;
  /** 監視フォルダの中のフォルダの名前が変わった・フォルダが移された */
  handleDirRenamed: (oldDir: string, newDir: string) => Promise<void>;
  /** 監視フォルダの中のフォルダが外へ移された・ゴミ箱へ入れられた。中の動画を「見つからない」にする */
  handleDirRemoved: (dir: string) => Promise<void>;
}

// Tag 配列の内容が同一かどうかを比較する (fetchVideos での参照正規化用)
function tagsEqual(a: Tag[], b: Tag[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const ta = a[i], tb = b[i];
    if (ta.id !== tb.id || ta.name !== tb.name || ta.color !== tb.color ||
        ta.icon !== tb.icon || ta.tag_category_id !== tb.tag_category_id) return false;
  }
  return true;
}

function notifyScanResult(result: ScanResult): void {
  if (result.errors.length > 0) {
    const count = result.errors.length;
    toast.error(
      `スキャンエラー ${count}件: ${result.errors[0]}${count > 1 ? ` 他${count - 1}件` : ''}`,
      8000
    );
  }
  if (result.truncated) {
    toast.info('50,000件の上限に達しました。一部ファイルが取り込まれていない可能性があります。', 8000);
  }
  if (result.scannedCount === 0 && result.skippedCount > 0) {
    toast.info(`対応するメディアファイルが見つかりませんでした（${result.skippedCount}件は非対応形式）`, 8000);
  }
  if (result.newCount > 0) {
    toast.success(`${result.newCount}件の新しいファイルを追加しました (スキャン: ${result.scannedCount}件)`, 5000);
  } else if (result.scannedCount > 0) {
    toast.info(`スキャン完了 (${result.scannedCount}件はすでにライブラリに登録済み)`, 5000);
  }
}

export const useLibraryStore = create<LibraryState & LibraryActions>((set, get) => ({
  videos: [],
  totalCount: 0,
  currentPage: 1,
  pageSize: 100,
  filterSearch: '',
  filterCategoryId: null,
  filterTagIds: [],
  filterTagMode: 'and',
  filterMinRating: 0,
  filterRatingMode: 'gte',
  filterHasAudio: null,
  filterMinDuration: 0,
  filterMaxDuration: 0,
  filterWatchedStatus: 'all',
  filterNewOnly: false,
  filterWatchDir: null,
  filterMediaType: 'all',
  filterAv1: 'all',
  filterCollapseGroups: readCollapseGroups(),
  filterSortBy: 'created_at',
  filterSortOrder: 'desc',
  filterSortSeed: 0,
  videoGroups: {},
  watchDirs: [],
  isScanning: false,
  isThumbnailGenerating: false,
  isThumbnailPaused: false,
  thumbnailProgress: null,
  isDbReady: false,
  dbError: null,
  pendingRemovedWatchDirs: [],

  initDb: async () => {
    try {
      set({ isDbReady: true });
      await useSettingsStore.getState().loadSettings();
      await get().fetchVideos();
      await useTagStore.getState().init();
      await usePlaylistStore.getState().init();
      const watchDirRows = await invoke<{ path: string; useDirAsCategory: number }[]>('db_get_watch_dirs');
      const canonicalDirs: string[] = [];
      for (const d of watchDirRows) {
        const canonical = await invoke<string>('canonicalize_path', { path: d.path }).catch(() => d.path);
        canonicalDirs.push(canonical);
      }
      set({ watchDirs: canonicalDirs });
      for (const dir of canonicalDirs) {
        invoke('start_watching', { path: dir }).catch((e: unknown) => {
          console.error(`[initDb] フォルダ監視の開始に失敗しました (${dir}):`, e);
          toast.error(`フォルダ監視の開始に失敗しました: ${e instanceof Error ? e.message : String(e)}`);
        });
      }
      get().generateThumbnails().catch((e: unknown) => {
        console.error('[initDb] サムネイル生成エラー:', e);
        toast.error(`サムネイル生成でエラーが発生しました: ${String(e)}`);
      });
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      console.error('initDb failed:', msg);
      set({ dbError: msg });
    }
  },

  fetchVideos: async () => {
    const {
      currentPage, pageSize, filterSortBy, filterSortOrder, filterSortSeed,
      filterSearch, filterCategoryId, filterTagIds, filterTagMode,
      filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration, filterMaxDuration,
      filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups,
    } = get();

    const result = await invoke<{
      videos: Video[];
      totalCount: number;
      videoTags: { videoId: number; id: number; name: string; color: string; icon: string | null; tagCategoryId: number | null; createdAt: string }[];
      videoGroups: ({ videoId: number } & VideoGroupInfo)[];
    }>('db_fetch_videos', {
      filter: {
        filterSearch,
        filterCategoryId,
        filterTagIds,
        filterTagMode,
        filterMinRating,
        filterRatingMode,
        filterHasAudio,
        filterMinDuration,
        filterMaxDuration: filterMaxDuration > 0 ? filterMaxDuration : null,
        filterWatchedStatus,
        filterNewOnly,
        filterWatchDir,
        filterMediaType,
        filterAv1,
        filterCollapseGroups,
        filterSortBy,
        filterSortOrder,
        filterSortSeed,
        currentPage,
        pageSize,
      },
    });

    const { videos, totalCount, videoTags: videoTagRows } = result;
    const maxPage = Math.max(1, Math.ceil(totalCount / pageSize));
    const page = Math.min(currentPage, maxPage);
    const videoGroups: Record<number, VideoGroupInfo> = {};
    for (const { videoId, ...info } of result.videoGroups ?? []) videoGroups[videoId] = info;
    set({ videos, totalCount, currentPage: page, videoGroups });

    const prevVideoTags = useTagStore.getState().videoTags;
    const videoTagsMap: Record<number, Tag[]> = {};
    for (const row of videoTagRows) {
      if (!videoTagsMap[row.videoId]) videoTagsMap[row.videoId] = [];
      videoTagsMap[row.videoId].push({
        id: row.id,
        name: row.name,
        color: row.color,
        icon: row.icon,
        tag_category_id: row.tagCategoryId,
        created_at: row.createdAt,
      });
    }
    // 内容が変わっていない動画のタグ配列は既存の参照を維持する。
    // これにより useShallow が差分なしと判定し、LibraryGrid の不要な再レンダリングを防ぐ。
    const normalizedVideoTags: Record<number, Tag[]> = {};
    for (const [key, newTags] of Object.entries(videoTagsMap)) {
      const videoId = Number(key);
      const prev = prevVideoTags[videoId];
      normalizedVideoTags[videoId] = prev && tagsEqual(prev, newTags) ? prev : newTags;
    }
    useTagStore.setState({ videoTags: normalizedVideoTags });
  },

  fetchAllForShuffle: async (opts) => {
    const { filterSortBy, filterSortOrder, filterSortSeed } = get();
    return invoke<Video[]>('db_fetch_all_for_shuffle', {
      filter: {
        filterSearch: get().filterSearch,
        filterCategoryId: get().filterCategoryId,
        filterTagIds: get().filterTagIds,
        filterTagMode: get().filterTagMode,
        filterMinRating: get().filterMinRating,
        filterRatingMode: get().filterRatingMode,
        filterHasAudio: get().filterHasAudio,
        filterMinDuration: get().filterMinDuration,
        filterMaxDuration: get().filterMaxDuration > 0 ? get().filterMaxDuration : null,
        filterWatchedStatus: get().filterWatchedStatus,
        filterNewOnly: get().filterNewOnly,
        filterWatchDir: get().filterWatchDir,
        filterMediaType: get().filterMediaType,
        filterAv1: get().filterAv1,
        filterCollapseGroups: opts?.collapseGroups ?? get().filterCollapseGroups,
        filterSortBy,
        filterSortOrder,
        filterSortSeed,
        currentPage: 1,
        pageSize: 999999,
      },
    });
  },

  setSearch: async (search: string) => {
    set({ filterSearch: search, currentPage: 1 });
    await get().fetchVideos();
  },

  setCategoryFilter: async (id: number | null) => {
    set({ filterCategoryId: id, currentPage: 1 });
    await get().fetchVideos();
  },

  toggleTagFilter: async (tagId: number) => {
    const { filterTagIds } = get();
    const next = filterTagIds.includes(tagId)
      ? filterTagIds.filter((id) => id !== tagId)
      : [...filterTagIds, tagId];
    set({ filterTagIds: next, currentPage: 1 });
    await get().fetchVideos();
  },

  clearTagFilters: async () => {
    set({ filterTagIds: [], currentPage: 1 });
    await get().fetchVideos();
  },

  clearSidebarFilters: async () => {
    set({ filterCategoryId: null, filterWatchDir: null, filterTagIds: [], currentPage: 1 });
    await get().fetchVideos();
  },

  setTagMode: async (mode: TagFilterMode) => {
    set({ filterTagMode: mode, currentPage: 1 });
    await get().fetchVideos();
  },

  setMinRating: async (rating: number) => {
    set({ filterMinRating: rating, currentPage: 1 });
    await get().fetchVideos();
  },

  setRatingMode: async (mode: RatingMode) => {
    set({ filterRatingMode: mode, currentPage: 1 });
    await get().fetchVideos();
  },

  setHasAudio: async (hasAudio: number | null) => {
    set({ filterHasAudio: hasAudio, currentPage: 1 });
    await get().fetchVideos();
  },

  setMinDuration: async (seconds: number) => {
    set({ filterMinDuration: seconds, currentPage: 1 });
    await get().fetchVideos();
  },

  setMaxDuration: async (seconds: number) => {
    set({ filterMaxDuration: seconds, currentPage: 1 });
    await get().fetchVideos();
  },

  setWatchedStatus: async (status: WatchedStatus) => {
    set({ filterWatchedStatus: status, currentPage: 1 });
    await get().fetchVideos();
  },

  setNewOnly: async (newOnly: boolean) => {
    set({ filterNewOnly: newOnly, currentPage: 1 });
    await get().fetchVideos();
  },

  markSeen: (videoId: number) => {
    // 新着だけの絞り込み中でも一覧からは外さない (見ている最中に消えないように。次に読み直すと外れる)
    set((state) => {
      // 新着でなければ videos の参照を変えない (詳細を開くたびに一覧を描き直さないように)
      if (!state.videos.some((v) => v.id === videoId && v.status === 'inbox')) return state;
      return { videos: state.videos.map((v) => (v.id === videoId ? { ...v, status: 'active' } : v)) };
    });
  },

  setWatchDirFilter: async (dir: string | null) => {
    set({ filterWatchDir: dir, currentPage: 1 });
    if (dir) {
      recordRecentFolder(dir).catch((e: unknown) => {
        console.error('[useLibraryStore] recordRecentFolder error:', e);
      });
    }
    await get().fetchVideos();
  },

  setMediaType: async (mediaType: MediaTypeFilter) => {
    set({ filterMediaType: mediaType, currentPage: 1 });
    await get().fetchVideos();
  },

  setAv1Filter: async (av1: Av1Filter) => {
    set({ filterAv1: av1, currentPage: 1 });
    await get().fetchVideos();
  },

  setCollapseGroups: async (collapse: boolean) => {
    try {
      localStorage.setItem(COLLAPSE_GROUPS_KEY, collapse ? '1' : '0');
    } catch {
      // 保存できなくてもこの起動中は効く
    }
    set({ filterCollapseGroups: collapse, currentPage: 1 });
    await get().fetchVideos();
  },

  setSort: async (sortBy: SortBy, sortOrder: SortOrder) => {
    // random は選ぶたびに混ぜ直す (もう一度選ぶ・「並べ直す」で別の順になる)
    const filterSortSeed = sortBy === 'random' ? Math.floor(Math.random() * 2147483647) : get().filterSortSeed;
    set({ filterSortBy: sortBy, filterSortOrder: sortOrder, filterSortSeed, currentPage: 1 });
    await get().fetchVideos();
  },

  setPage: async (page: number) => {
    set({ currentPage: page });
    await get().fetchVideos();
  },

  scanAndImport: async (path: string, useDirectoryAsCategory = false) => {
    set({ isScanning: true });
    try {
      const canonicalPath = await invoke<string>('canonicalize_path', { path }).catch(() => path);
      // Register as watch dir
      await invoke('db_add_watch_dir', { path: canonicalPath, useDirAsCategory: useDirectoryAsCategory });
      set((state) => ({
        watchDirs: state.watchDirs.includes(canonicalPath)
          ? state.watchDirs
          : [...state.watchDirs, canonicalPath],
      }));
      invoke('start_watching', { path: canonicalPath }).catch((e: unknown) => {
        console.error(`[scanAndImport] フォルダ監視の開始に失敗しました (${canonicalPath}):`, e);
        toast.error(`フォルダ監視の開始に失敗しました: ${e instanceof Error ? e.message : String(e)}`);
      });

      const result = await invoke<ScanResult>('db_scan_and_import', {
        path: canonicalPath,
        useDirAsCategory: useDirectoryAsCategory,
      });

      notifyScanResult(result);

      set({ currentPage: 1 });
      await get().fetchVideos();
      await useTagStore.getState().fetchCategories();
      get().generateThumbnails().catch((e: unknown) => {
        console.error('[scanAndImport] サムネイル生成エラー:', e);
        toast.error(`サムネイル生成でエラーが発生しました: ${String(e)}`);
      });
    } finally {
      set({ isScanning: false });
    }
  },

  rescanAllDirs: async (targetDir?: string) => {
    set({ isScanning: true });
    try {
      const { downloadDir, categoryMode } = useSettingsStore.getState();

      // Sync モード: ルート直下ファイルを Unsorted サブフォルダへ移行
      if (categoryMode === 'sync') {
        const dirsToMigrate = targetDir ? [targetDir] : get().watchDirs;
        for (const dir of dirsToMigrate) {
          try {
            const migrateResult = await invoke<{ moved: number; skipped: number; errors: string[] }>(
              'migrate_root_files_to_inbox',
              { watchDir: dir }
            );
            if (migrateResult.moved > 0) {
              toast.success(`${migrateResult.moved}件のファイルを Unsorted フォルダに移動しました`);
            }
            for (const err of migrateResult.errors) {
              console.error('[migrateRootToInbox]', err);
              toast.error(`Unsorted フォルダへの移動エラー: ${err}`, 8000);
            }
          } catch (migrateErr) {
            console.error('[migrateRootToInbox] 失敗:', migrateErr);
            toast.error(`Unsorted フォルダへの移動に失敗しました: ${String(migrateErr)}`, 8000);
          }
        }
      }

      const result = await invoke<ScanResult>('db_rescan_all_dirs', {
        targetDir: targetDir ?? null,
        downloadDir: downloadDir || null,
      });

      notifyScanResult(result);

      set({ currentPage: 1 });
      await get().fetchVideos();
      get().generateThumbnails().catch((e: unknown) => {
        console.error('[rescanAllDirs] サムネイル生成エラー:', e);
        toast.error(`サムネイル生成でエラーが発生しました: ${String(e)}`);
      });
    } catch (e) {
      console.error('rescanAllDirs failed:', e);
      toast.error(`スキャン中にエラーが発生しました: ${String(e)}`, 8000);
    } finally {
      set({ isScanning: false });
    }
  },

  removeWatchDir: async (path: string) => {
    await invoke('db_remove_watch_dir', { path });
    await invoke('stop_watching', { path }).catch((e: unknown) => {
      console.error(`[removeWatchDir] ウォッチャー停止に失敗しました (${path}):`, e);
      toast.error(`フォルダ監視の停止に失敗しました: ${e instanceof Error ? e.message : String(e)}`);
    });
    set((state) => ({
      watchDirs: state.watchDirs.filter((d) => d !== path),
      filterWatchDir: state.filterWatchDir === path ? null : state.filterWatchDir,
    }));
    await get().fetchVideos();
  },

  pauseThumbnails: () => {
    set({ isThumbnailPaused: true });
  },

  resumeThumbnails: () => {
    set({ isThumbnailPaused: false });
  },

  generateThumbnails: async () => {
    // 取り込んだ項目のファイルの同一性を記録しておく (名前の変更・移動のあとも同じ項目として追えるように)。
    // 起動時と取り込みのたびに呼ばれるので、ここでまとめて埋める
    invoke('db_fill_file_identities').catch((e: unknown) => {
      console.error('[generateThumbnails] ファイルの同一性の記録に失敗しました:', e);
    });
    await generateThumbnailsWorker(get, set, async () => { await get().fetchVideos(); });
  },

  rescanVideo: async (videoId: number) => {
    const video = get().videos.find((v) => v.id === videoId);
    if (!video) return;
    await rescanVideoWorker(video, async () => { await get().fetchVideos(); });
  },

  rescanMultiple: async (videoIds: number[]) => {
    if (videoIds.length === 0) return;
    const rows = get().videos.filter((v) => videoIds.includes(v.id));
    set({ isThumbnailGenerating: true, isThumbnailPaused: false, thumbnailProgress: { done: 0, total: rows.length } });
    try {
      await rescanMultipleWorker(
        rows,
        (done, total) => set({ thumbnailProgress: { done, total } }),
        async () => { await get().fetchVideos(); }
      );
    } finally {
      set({ isThumbnailGenerating: false, isThumbnailPaused: false, thumbnailProgress: null });
    }
  },


  updateProgress: async (videoId: number, progress: number) => {
    await invoke('db_update_progress', { videoId, progress });
    set((state) => ({
      videos: state.videos.map((v) => v.id === videoId ? { ...v, progress } : v),
    }));
  },

  updateVideo: async (videoId: number, updates: Partial<Pick<Video, 'title' | 'rating' | 'path' | 'media_type' | 'source_url' | 'created_at'>>) => {
    await invoke('db_update_video', {
      videoId,
      title: updates.title ?? null,
      rating: updates.rating ?? null,
      path: updates.path ?? null,
      mediaType: updates.media_type ?? null,
      sourceUrl: updates.source_url ?? null,
      createdAt: updates.created_at ?? null,
    });
    set((state) => ({
      videos: state.videos.map((v) => v.id === videoId ? { ...v, ...updates } : v),
    }));
  },

  patchVideo: (videoId, updates) => {
    set((state) => {
      if (!state.videos.some((v) => v.id === videoId)) return state;
      return { videos: state.videos.map((v) => (v.id === videoId ? { ...v, ...updates } : v)) };
    });
  },

  deleteVideo: async (videoId: number) => {
    await invoke('db_delete_video', { videoId });
    await get().fetchVideos();
  },

  removeVideo: async (videoId: number) => {
    await invoke('db_remove_video', { videoId });
    await get().fetchVideos();
  },

  removeMultiple: async (videoIds: number[]) => {
    if (videoIds.length === 0) return;
    await invoke('db_remove_multiple', { videoIds });
    await get().fetchVideos();
  },

  assignCategoryFromPath: async (videoIds: number[]) => {
    if (videoIds.length === 0) return;

    const total = videoIds.length;
    const { addToast, removeToast } = useToastStore.getState();
    const toastId = addToast(`カテゴリ割り当て中... 0 / ${total}`, 'info', 0);
    try {
      const assigned = await invoke<number>('db_assign_category_from_path', { videoIds });
      await useTagStore.getState().fetchCategories();
      await get().fetchVideos();
      removeToast(toastId);
      addToast(
        assigned > 0 ? `カテゴリを割り当てました（${assigned} 件）` : 'カテゴリ割り当て完了',
        'success'
      );
    } catch (e) {
      removeToast(toastId);
      throw e;
    }
  },

  addVideoFromPath: async (path: string, title: string, sourceUrl?: string, sourceType?: string) => {
    const newId = await invoke<number | null>('db_add_video_from_path', {
      path,
      title,
      sourceUrl: sourceUrl ?? null,
      sourceType: sourceType ?? null,
    });
    await get().fetchVideos();
    get().generateThumbnails().catch((e: unknown) => {
      console.error('[addVideoFromPath] サムネイル生成エラー:', e);
    });
    return newId;
  },

  removeVideoByPath: async (path: string) => {
    await invoke('db_remove_video_by_path', { path });
    await get().fetchVideos();
  },

  batchWatcherUpdate: async ({ creates, removes, renames }) => {
    await invoke('db_batch_watcher_update', {
      creates,
      removes,
      renames: renames.map((r) => ({ oldPath: r.old_path, newPath: r.new_path, title: r.title })),
    });
    await get().fetchVideos();
    get().generateThumbnails().catch((e: unknown) => {
      console.error('[batchWatcherUpdate] サムネイル生成エラー:', e);
    });
  },

  moveVideoFile: async (videoId: number, destDir: string, sourcePath?: string) => {
    const path = get().videos.find((v) => v.id === videoId)?.path ?? sourcePath;
    if (!path) return null;
    try {
      const newPath = await invoke<string>('move_video_file', {
        sourcePath: path,
        destDir,
      });
      try {
        await invoke('db_move_video_file_db', { videoId, newPath });
      } catch (dbErr) {
        // ファイルは移動済みだがDB更新が失敗した場合: ユーザーに再スキャンを促す
        const dbMsg = dbErr instanceof Error ? dbErr.message : String(dbErr);
        console.error('[moveVideoFile] DB更新失敗 (ファイルは移動済み):', dbMsg);
        toast.error(
          `ファイルは移動しましたがデータベースの更新に失敗しました。\nライブラリを再スキャンしてください。\n詳細: ${dbMsg}`,
          8000
        );
        return null;
      }
      set((state) => ({
        videos: state.videos.map((v) => v.id === videoId ? { ...v, path: newPath } : v),
      }));
      // 移動後はサムネイル再生成をトリガーする (移動中に生成が失敗した場合に備えて)
      get().generateThumbnails().catch((e: unknown) => {
        console.error('[moveVideoFile] サムネイル再生成トリガー失敗:', e);
        toast.error(`サムネイル生成でエラーが発生しました: ${String(e)}`);
      });
      return newPath;
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      console.error('[moveVideoFile] ファイル移動に失敗しました:', msg);
      toast.error(`ファイルの移動に失敗しました: ${msg}`);
      return null;
    }
  },

  renameVideoFile: async (videoId: number, newPath: string) => {
    await invoke('db_rename_video_file', { videoId, newPath });
    await get().fetchVideos();
    // リネーム後はサムネイル再生成をトリガーする (リネーム中に生成が失敗した場合に備えて)
    get().generateThumbnails().catch((e: unknown) => {
      console.error('[renameVideoFile] サムネイル再生成トリガー失敗:', e);
    });
  },

  updateVideoPath: async (oldPath: string, newPath: string) => {
    await invoke('db_update_video_path', { oldPath, newPath });
    await get().fetchVideos();
  },

  addPendingRemovedWatchDir: (dir: string) => {
    set((state) => {
      if (state.pendingRemovedWatchDirs.includes(dir)) return state;
      return { pendingRemovedWatchDirs: [...state.pendingRemovedWatchDirs, dir] };
    });
  },

  confirmDirMissing: async (dir: string) => {
    await invoke('db_mark_dir_missing', { dirPath: dir });
    await invoke('stop_watching', { path: dir }).catch((e: unknown) => {
      console.error(`[confirmDirMissing] ウォッチャー停止に失敗しました (${dir}):`, e);
    });
    set((state) => ({
      pendingRemovedWatchDirs: state.pendingRemovedWatchDirs.filter((d) => d !== dir),
      watchDirs: state.watchDirs.filter((d) => d !== dir),
      filterWatchDir: state.filterWatchDir === dir ? null : state.filterWatchDir,
    }));
    await get().fetchVideos();
  },

  dismissDirRemoved: (dir: string) => {
    set((state) => ({
      pendingRemovedWatchDirs: state.pendingRemovedWatchDirs.filter((d) => d !== dir),
    }));
  },

  handleDirRenamed: async (oldDir: string, newDir: string) => {
    await invoke('db_rename_dir_paths', { oldDir, newDir });
    await get().fetchVideos();
  },

  handleDirRemoved: async (dir: string) => {
    const changed = await invoke<number>('db_mark_dir_paths_missing', { dir });
    if (changed > 0) await get().fetchVideos();
  },

  handleWatchDirRenamed: async (oldDir: string, newDir: string) => {
    await invoke('db_rename_watch_dir', { oldPath: oldDir, newPath: newDir });
    await invoke('stop_watching', { path: oldDir }).catch((e: unknown) => {
      console.error(`[handleWatchDirRenamed] ウォッチャー停止に失敗しました (${oldDir}):`, e);
    });
    await invoke('start_watching', { path: newDir }).catch((e: unknown) => {
      console.error(`[handleWatchDirRenamed] ウォッチャー開始に失敗しました (${newDir}):`, e);
    });
    set((state) => ({
      watchDirs: state.watchDirs.map((d) => (d === oldDir ? newDir : d)),
      filterWatchDir: state.filterWatchDir === oldDir ? newDir : state.filterWatchDir,
    }));
    await get().fetchVideos();
    const { t } = (await import('i18next')).default;
    toast.success(t('app.watchDirRenamed', { old: oldDir, new: newDir }));
  },

  incrementWatchCount: async (videoId: number) => {
    await invoke('db_increment_watch_count', { videoId });
    set((state) => ({
      videos: state.videos.map((v) =>
        v.id === videoId
          ? { ...v, watch_count: (v.watch_count ?? 0) + 1, status: v.status === 'inbox' ? 'active' : v.status }
          : v
      ),
    }));
  },
}));
