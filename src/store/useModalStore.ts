import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import type { Video, Playlist } from '../types';
import { useLibraryStore } from './useLibraryStore';

type BulkModal = 'delete' | 'tag' | 'category' | 'rename' | 'rating' | 'moveDir' | 'group' | null;

interface ModalStore {
  showSettings: boolean;
  showDownload: boolean;
  showGroupSuggestions: boolean;
  showMissingFiles: boolean;
  showStats: boolean;
  showStorage: boolean;
  /** 整理画面を重複の一覧から開く (ヘッダーの重複ボタン) */
  storageDuplicates: boolean;
  showQueuePanel: boolean;
  showExport: boolean;
  showSmartPlaylist: boolean;
  detailVideo: Video | null;
  activePlaylist: Playlist | null;
  addToPlaylistVideo: Video | null;
  bulkModal: BulkModal;
  dndPendingFiles: string[] | null;
  dndOnSelect: ((dir: string | null) => void) | null;

  openSettings: () => void;
  closeSettings: () => void;
  openDownload: () => void;
  closeDownload: () => void;
  openGroupSuggestions: () => void;
  closeGroupSuggestions: () => void;
  openMissingFiles: () => void;
  closeMissingFiles: () => void;
  openStats: () => void;
  closeStats: () => void;
  openStorage: () => void;
  /** 整理画面を重複の一覧から開く */
  openDuplicates: () => void;
  closeStorage: () => void;
  toggleQueuePanel: () => void;
  closeQueuePanel: () => void;
  openExport: () => void;
  closeExport: () => void;
  openSmartPlaylist: () => void;
  closeSmartPlaylist: () => void;
  openDetailVideo: (video: Video) => void;
  closeDetailVideo: () => void;
  openPlaylist: (playlist: Playlist) => void;
  closePlaylist: () => void;
  openAddToPlaylist: (video: Video) => void;
  closeAddToPlaylist: () => void;
  openBulkModal: (modal: Exclude<BulkModal, null>) => void;
  closeBulkModal: () => void;
  openDndDestDir: (files: string[], onSelect: (dir: string | null) => void) => void;
  closeDndDestDir: () => void;
  closeAll: () => void;
}

export const useModalStore = create<ModalStore>((set) => ({
  showSettings: false,
  showDownload: false,
  showGroupSuggestions: false,
  showMissingFiles: false,
  showStats: false,
  showStorage: false,
  storageDuplicates: false,
  showQueuePanel: false,
  showExport: false,
  showSmartPlaylist: false,
  detailVideo: null,
  activePlaylist: null,
  addToPlaylistVideo: null,
  bulkModal: null,
  dndPendingFiles: null,
  dndOnSelect: null,

  openSettings: () => set({ showSettings: true }),
  closeSettings: () => set({ showSettings: false }),
  openDownload: () => set({ showDownload: true }),
  closeDownload: () => set({ showDownload: false }),
  openGroupSuggestions: () => set({ showGroupSuggestions: true }),
  closeGroupSuggestions: () => set({ showGroupSuggestions: false }),
  openMissingFiles: () => set({ showMissingFiles: true }),
  closeMissingFiles: () => set({ showMissingFiles: false }),
  openStats: () => set({ showStats: true }),
  closeStats: () => set({ showStats: false }),
  openStorage: () => set({ showStorage: true, storageDuplicates: false }),
  openDuplicates: () => set({ showStorage: true, storageDuplicates: true }),
  closeStorage: () => set({ showStorage: false }),
  toggleQueuePanel: () => set((s) => ({ showQueuePanel: !s.showQueuePanel })),
  closeQueuePanel: () => set({ showQueuePanel: false }),
  openExport: () => set({ showExport: true }),
  closeExport: () => set({ showExport: false }),
  openSmartPlaylist: () => set({ showSmartPlaylist: true }),
  closeSmartPlaylist: () => set({ showSmartPlaylist: false }),
  openDetailVideo: (video) => {
    set({ detailVideo: video });
    // 開いたら新着から外す (DB は db_update_last_viewed が外す)
    useLibraryStore.getState().markSeen(video.id);
    invoke('db_update_last_viewed', { videoId: video.id }).catch((e: unknown) => {
      console.error('[useModalStore] db_update_last_viewed error:', e);
    });
  },
  closeDetailVideo: () => set({ detailVideo: null }),
  openPlaylist: (playlist) => set({ activePlaylist: playlist }),
  closePlaylist: () => set({ activePlaylist: null }),
  openAddToPlaylist: (video) => set({ addToPlaylistVideo: video }),
  closeAddToPlaylist: () => set({ addToPlaylistVideo: null }),
  openBulkModal: (modal) => set({ bulkModal: modal }),
  closeBulkModal: () => set({ bulkModal: null }),
  openDndDestDir: (files, onSelect) => set({ dndPendingFiles: files, dndOnSelect: onSelect }),
  closeDndDestDir: () => set({ dndPendingFiles: null, dndOnSelect: null }),
  closeAll: () => set({
    showSettings: false,
    showDownload: false,
      showGroupSuggestions: false,
    showMissingFiles: false,
    showStats: false,
    showStorage: false,
    storageDuplicates: false,
    showQueuePanel: false,
    showExport: false,
    showSmartPlaylist: false,
    detailVideo: null,
    activePlaylist: null,
    addToPlaylistVideo: null,
    bulkModal: null,
    dndPendingFiles: null,
    dndOnSelect: null,
  }),
}));
