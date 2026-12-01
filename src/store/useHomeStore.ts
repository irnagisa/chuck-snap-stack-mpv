import { invoke } from '@tauri-apps/api/core';
import { create } from 'zustand';
import type { Video } from '../types';
import { toast } from './useToastStore';

export interface HomeLibraryStats {
  totalVideos: number;
  imageCount: number;
  videoCount: number;
  watchedCount: number;
  todayAdded: number;
  todayWatched: number;
}

export interface DiskInfo {
  /** ボリューム名 (Macintosh HD など) */
  name: string;
  mountPoint: string;
  totalBytes: number;
  availableBytes: number;
  usedBytes: number;
  /** 外付け・取り外せるドライブ */
  removable: boolean;
  /** ホームフォルダのあるボリューム */
  isHome: boolean;
  /** このボリュームにあるライブラリのファイルの合計 */
  libraryBytes: number;
  libraryCount: number;
}

export interface LastViewedItem {
  video: Video;
  lastViewedAt: string;
}

export interface RecentFolderEntry {
  path: string;
  openedAt: string;
}

export const RECENT_FOLDERS_SETTING_KEY = 'recent_folders';
const RECENT_FOLDERS_MAX = 8;

interface HomeState {
  recentVideos: Video[];
  libraryStats: HomeLibraryStats | null;
  /** ホームのボリュームと、ライブラリのファイル・監視フォルダがあるボリューム */
  disks: DiskInfo[];
  watchingPaths: string[];
  lastViewed: LastViewedItem | null;
  recentFolders: RecentFolderEntry[];
  /** 新着 (まだ詳細を開いても再生してもいない) の件数 */
  newCount: number;
  isLoading: boolean;
}

interface HomeActions {
  fetchHomeData: () => Promise<void>;
}

export const useHomeStore = create<HomeState & HomeActions>((set) => ({
  recentVideos: [],
  libraryStats: null,
  disks: [],
  watchingPaths: [],
  lastViewed: null,
  recentFolders: [],
  newCount: 0,
  isLoading: false,

  fetchHomeData: async () => {
    set({ isLoading: true });
    try {
      const [recentVideos, libraryStats, lastViewed, recentFoldersRaw, disks, watchingPaths, newCount] = await Promise.all([
        invoke<Video[]>('db_get_recent_videos', { limit: 20 }),
        invoke<HomeLibraryStats>('db_get_library_stats'),
        invoke<LastViewedItem | null>('db_get_last_viewed_video'),
        invoke<string | null>('db_get_setting', { key: RECENT_FOLDERS_SETTING_KEY }),
        invoke<DiskInfo[]>('get_disk_info').catch(() => [] as DiskInfo[]),
        invoke<string[]>('get_watching_paths').catch(() => []),
        invoke<number>('db_count_new_videos'),
      ]);
      let recentFolders: RecentFolderEntry[] = [];
      if (recentFoldersRaw) {
        try {
          recentFolders = JSON.parse(recentFoldersRaw);
        } catch {
          recentFolders = [];
        }
      }
      set({ recentVideos, libraryStats, disks, watchingPaths, lastViewed, recentFolders: recentFolders.slice(0, RECENT_FOLDERS_MAX), newCount, isLoading: false });
    } catch (e) {
      console.error('[useHomeStore] fetchHomeData error:', e);
      toast.error(`ホーム画面の読み込みに失敗しました: ${e instanceof Error ? e.message : String(e)}`);
      set({ isLoading: false });
    }
  },
}));
