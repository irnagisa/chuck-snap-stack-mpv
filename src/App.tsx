import { useEffect, useState, useMemo, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { Video, ScanResult } from "./types";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useLibraryStore } from "./store/useLibraryStore";
import { useShallow } from "zustand/shallow";
import { usePlayerStore } from "./store/usePlayerStore";
import { useKeyboardShortcuts } from "./hooks/useKeyboardShortcuts";
import { useDebouncedSearch } from "./hooks/useDebouncedSearch";
import { useWatcher } from "./hooks/useWatcher";
import { useBackgroundChecks } from "./hooks/useBackgroundChecks";
import { useDragDrop } from "./hooks/useDragDrop";
import { useTheme } from "./hooks/useTheme";
import { useModalStore } from "./store/useModalStore";
import { useLibraryViewStore } from "./store/useLibraryViewStore";
import { PlayerControls } from "./components/Player/PlayerControls";
import { LibraryGrid } from "./components/Library/LibraryGrid";
import type { LibraryViewHandle } from "./components/Library/LibraryGrid";
import { LibraryList } from "./components/Library/LibraryList";
import { AppModals } from "./components/AppModals";
import { VideoDetailModal } from "./components/Library/VideoDetailModal";
import { ToastContainer } from "./components/common/ToastContainer";
import { ImageViewerModal } from "./components/Library/ImageViewerModal";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { AppHeader } from "./components/AppHeader";
import { WatchDirRemovedAlert } from "./components/WatchDirRemovedAlert";
import { LibrarySidebar } from "./components/Library/LibrarySidebar";
import { useLatestCallback } from "./hooks/useLatestCallback";
import { useTransitionStore } from "./hooks/useTransitionStore";
import { LibraryFilterBar } from "./components/Library/LibraryFilterBar";
import { BatchActionBar } from "./components/Library/BatchActionBar";
import { HomeView } from "./components/Home/HomeView";
import {
  DetailPlaceholder,
  DropOverlay,
  MiniPlayerSwitch,
  Pagination,
  ThreePaneLayout,
  layoutStyles as styles,
} from "./components/Layout";
import { motion } from "motion/react";
import { Button, Collapse, ConfirmDialog, EmptyState, motionPresets } from "./components/ui";
import { FolderPlus, SearchX } from "lucide-react";

type MainView = "home" | "library";

const { viewEnter } = motionPresets;

function MainToasts() {
  const isMiniPlayer = usePlayerStore((s) => s.isMiniPlayer);
  return isMiniPlayer ? null : <ToastContainer />;
}

function App() {
  const { t } = useTranslation();

  const {
    videos, totalCount, currentPage, pageSize,
    filterSearch, filterCategoryId, filterTagIds, filterTagMode,
    filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration, filterMaxDuration,
    filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups, filterSortBy, filterSortOrder, filterSortSeed,
    isThumbnailGenerating, isDbReady, dbError,
  } = useLibraryStore(useShallow((s) => ({
    videos: s.videos,
    totalCount: s.totalCount,
    currentPage: s.currentPage,
    pageSize: s.pageSize,
    filterSearch: s.filterSearch,
    filterCategoryId: s.filterCategoryId,
    filterTagIds: s.filterTagIds,
    filterTagMode: s.filterTagMode,
    filterMinRating: s.filterMinRating,
    filterRatingMode: s.filterRatingMode,
    filterHasAudio: s.filterHasAudio,
    filterMinDuration: s.filterMinDuration,
    filterMaxDuration: s.filterMaxDuration,
    filterWatchedStatus: s.filterWatchedStatus,
    filterNewOnly: s.filterNewOnly,
    filterWatchDir: s.filterWatchDir,
    filterMediaType: s.filterMediaType,
    filterAv1: s.filterAv1,
    filterCollapseGroups: s.filterCollapseGroups,
    filterSortBy: s.filterSortBy,
    filterSortOrder: s.filterSortOrder,
    filterSortSeed: s.filterSortSeed,
    isThumbnailGenerating: s.isThumbnailGenerating,
    isDbReady: s.isDbReady,
    dbError: s.dbError,
  })));

  const { initDb, scanAndImport, setPage, fetchVideos } =
    useLibraryStore(useShallow((s) => ({
      initDb: s.initDb,
      scanAndImport: s.scanAndImport,
      setPage: s.setPage,
      fetchVideos: s.fetchVideos,
    })));

  // 再生中の動画・詳細の動画が替わると広い範囲を描き直すので、急がない更新にして再生バーの反応を先に出す
  const currentVideoId = useTransitionStore(usePlayerStore, (s) => s.currentVideo?.id ?? null);
  const detailVideo = useTransitionStore(useModalStore, (s) => s.detailVideo);
  const playWithQueue = usePlayerStore((s) => s.playWithQueue);

  const { openBulkModal, openAddToPlaylist, openDetailVideo, closeDetailVideo, closeAll } =
    useModalStore(useShallow((s) => ({
      openBulkModal: s.openBulkModal,
      openAddToPlaylist: s.openAddToPlaylist,
      openDetailVideo: s.openDetailVideo,
      closeDetailVideo: s.closeDetailVideo,
      closeAll: s.closeAll,
    })));

  const viewMode = useLibraryViewStore((s) => s.viewMode);

  useTheme();
  useKeyboardShortcuts({ onEscape: () => { setViewingImage(null); closeAll(); } });
  useWatcher();
  useBackgroundChecks();
  const { isDragging } = useDragDrop();

  const [mainView, setMainView] = useState<MainView>(() => {
    const hasLaunched = localStorage.getItem("hasLaunched");
    if (!hasLaunched) {
      localStorage.setItem("hasLaunched", "true");
      return "home";
    }
    return "library";
  });
  const [searchInput, setSearchInput] = useState(filterSearch);
  const [selectedVideoIds, setSelectedVideoIds] = useState<Set<number>>(new Set());
  const [useDirAsCategory, setUseDirAsCategory] = useState(false);
  const [viewingImage, setViewingImage] = useState<Video | null>(null);

  // 画像はビューアで見たら (前後へ送った分も) 詳細を開いたのと同じく新着から外す
  const viewingImageId = viewingImage?.id;
  useEffect(() => {
    if (viewingImageId == null) return;
    useLibraryStore.getState().markSeen(viewingImageId);
    invoke("db_update_last_viewed", { videoId: viewingImageId }).catch((e: unknown) => {
      console.error("[App] db_update_last_viewed error:", e);
    });
  }, [viewingImageId]);
  const [pendingImport, setPendingImport] = useState<{
    path: string;
    fileCount: number;
    useDirAsCategory: boolean;
  } | null>(null);

  const libraryRef = useRef<LibraryViewHandle>(null);
  const pendingScrollRef = useRef<{ id: number; delay: number } | null>(null);

  const [searchComposing, setSearchComposing] = useState(false);
  useDebouncedSearch(searchInput, searchComposing);

  useEffect(() => { initDb(); }, []);

  // 再生中の動画が変わったら詳細パネルも追従
  const syncDetailToCurrent = useCallback(() => {
    const { currentVideo } = usePlayerStore.getState();
    const { detailVideo: shown } = useModalStore.getState();
    if (currentVideo && shown && shown.id !== currentVideo.id) openDetailVideo(currentVideo);
  }, [openDetailVideo]);
  useEffect(() => {
    // ミニプレイヤーの間は見えないので作り直さず、戻ったときに合わせる
    if (currentVideoId !== null && !usePlayerStore.getState().isMiniPlayer) syncDetailToCurrent();
  }, [currentVideoId, syncDetailToCurrent]);

  // 指定の動画が載っているページへ移ってスクロールする (今のページにあればスクロールだけ)
  const revealVideo = (targetId: number, scrollDelay = 80) => {
    if (useLibraryStore.getState().videos.some((v) => v.id === targetId)) {
      setTimeout(() => libraryRef.current?.scrollToId(targetId), scrollDelay);
      return;
    }
    const {
      filterSearch, filterCategoryId, filterTagIds, filterTagMode,
      filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration, filterMaxDuration,
      filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups,
      filterSortBy, filterSortOrder, filterSortSeed,
    } = useLibraryStore.getState();
    invoke<number | null>('db_find_video_page', {
      videoId: targetId,
      filter: {
        filterSearch, filterCategoryId, filterTagIds, filterTagMode,
        filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration,
        filterMaxDuration: filterMaxDuration > 0 ? filterMaxDuration : null,
        filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups,
        filterSortBy, filterSortOrder, filterSortSeed,
        currentPage: 1, pageSize,
      },
    }).then((page) => {
      if (page == null) return;
      pendingScrollRef.current = { id: targetId, delay: scrollDelay };
      handleSetPage(page);
    }).catch(() => {});
  };

  // 詳細パネル対象が変わったらライブラリをスクロール
  useEffect(() => {
    const targetId = detailVideo?.id;
    if (!targetId) return;
    revealVideo(targetId);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detailVideo?.id]);

  // ミニプレイヤーから戻ったら、最後に再生していた動画のページ・位置に合わせる
  const handleReturnFromMini = () => {
    syncDetailToCurrent();
    const targetId = usePlayerStore.getState().currentVideo?.id;
    if (targetId != null) revealVideo(targetId);
  };

  // ページ移動後に pendingScroll を消化
  useEffect(() => {
    const pending = pendingScrollRef.current;
    if (!pending) return;
    if (videos.find((v) => v.id === pending.id)) {
      pendingScrollRef.current = null;
      setTimeout(() => libraryRef.current?.scrollToId(pending.id), pending.delay);
    }
  }, [videos]);

  const IMPORT_CONFIRM_THRESHOLD = 300;

  // 確認ダイアログの退場アニメーション中も件数を表示し続けるため、最後の値を保持する
  const lastPendingImport = useRef(pendingImport);
  if (pendingImport) lastPendingImport.current = pendingImport;
  const shownImport = pendingImport ?? lastPendingImport.current;

  const handlePickDir = async () => {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected !== "string") return;
    const previewResult = await invoke<ScanResult>("scan_directory", { path: selected }).catch(() => null);
    if (!previewResult || previewResult.files.length < IMPORT_CONFIRM_THRESHOLD) {
      scanAndImport(selected, useDirAsCategory);
      return;
    }
    setPendingImport({ path: selected, fileCount: previewResult.files.length, useDirAsCategory });
  };

  // memo した子に渡すので参照を変えない
  const pickDir = useLatestCallback(handlePickDir);
  const handleSearchClear = useCallback(() => setSearchInput(""), []);
  const handleCloseDetail = useCallback(() => {
    closeDetailVideo();
    fetchVideos();
  }, [closeDetailVideo, fetchVideos]);

  const handleSetPage = (page: number) => {
    setSelectedVideoIds(new Set());
    setPage(page);
  };

  const totalPages = Math.max(1, Math.ceil(totalCount / pageSize));

  // 検索・絞り込み・サイドバーの選択のどれかが効いているか (空のときの表示を出し分ける)
  const isFiltered =
    filterSearch !== "" ||
    filterCategoryId !== null ||
    filterTagIds.length > 0 ||
    filterMinRating !== 0 ||
    filterHasAudio !== null ||
    filterMinDuration > 0 ||
    filterMaxDuration > 0 ||
    filterWatchedStatus !== "all" ||
    filterNewOnly ||
    filterWatchDir !== null ||
    filterMediaType !== "all" ||
    filterAv1 !== "all";

  const libraryEmptyState = isFiltered ? (
    <EmptyState
      icon={<SearchX />}
      title={t("library.noMatchTitle")}
      description={t("library.noMatchDescription")}
    />
  ) : (
    <EmptyState
      icon={<FolderPlus />}
      title={t("library.emptyTitle")}
      description={t("library.emptyDescription")}
      action={
        <Button variant="primary" onClick={handlePickDir}>
          <FolderPlus aria-hidden />
          {t("app.addFolder")}
        </Button>
      }
    />
  );

  const selectedVideos = useMemo(
    () => videos.filter((v) => selectedVideoIds.has(v.id)),
    [videos, selectedVideoIds]
  );

  const scrollResetKey = useMemo(
    () =>
      [
        filterSearch, filterCategoryId, filterTagIds.join(","), filterTagMode,
        filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration, filterMaxDuration,
        filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups,
        filterSortBy, filterSortOrder, filterSortSeed, currentPage,
      ].join("|"),
    [
      filterSearch, filterCategoryId, filterTagIds, filterTagMode,
      filterMinRating, filterRatingMode, filterHasAudio, filterMinDuration, filterMaxDuration,
      filterWatchedStatus, filterNewOnly, filterWatchDir, filterMediaType, filterAv1, filterCollapseGroups,
      filterSortBy, filterSortOrder, filterSortSeed, currentPage,
    ]
  );

  const handlePlay = useCallback(
    (v: Video) => {
      if (v.media_type === "image") { setViewingImage(v); return; }
      // キューは表示中のページ (100 件) だけでなく、今の絞り込み・並び順の全件で作る。
      // ページの最後まで再生したら次のページの動画へ進めるように
      const start = async () => {
        // videos を依存に入れると一覧が変わるたびに全カードが描き直されるので、押したときに読む
        let all: Video[] = useLibraryStore.getState().videos;
        try {
          const fetched = await useLibraryStore.getState().fetchAllForShuffle();
          if (fetched.some((x) => x.id === v.id)) all = fetched;
        } catch (e) {
          console.error("[handlePlay] 全件の取得に失敗、表示中のページで再生:", e);
        }
        await playWithQueue(all, all.findIndex((x) => x.id === v.id));
      };
      start().catch(console.error);
    },
    [playWithQueue]
  );

  const handleContextSetTag = useCallback(
    (v: Video) => { setSelectedVideoIds(new Set([v.id])); openBulkModal("tag"); },
    [openBulkModal]
  );

  const handleContextSetCategory = useCallback(
    (v: Video) => { setSelectedVideoIds(new Set([v.id])); openBulkModal("category"); },
    [openBulkModal]
  );

  const handleContextMoveDir = useCallback(
    (v: Video) => { setSelectedVideoIds(new Set([v.id])); openBulkModal("moveDir"); },
    [openBulkModal]
  );

  const imageList = useMemo(() => videos.filter((v) => v.media_type === "image"), [videos]);

  const handleHomeOpenVideo = useCallback(
    (v: Video) => {
      setMainView("library");
      openDetailVideo(v);
    },
    [openDetailVideo]
  );

  const handleHomeShowNew = useCallback(() => {
    setMainView("library");
    useLibraryStore.getState().setNewOnly(true);
  }, []);

  const handleHomeOpenFolder = useCallback(
    (dir: string) => {
      setMainView("library");
      useLibraryStore.getState().setWatchDirFilter(dir);
    },
    []
  );

  return (
    <main className={styles.app}>
      <MiniPlayerSwitch onReturn={handleReturnFromMini}>
        <motion.div className={styles.shell} {...viewEnter}>
          <AppHeader
            mainView={mainView}
            searchInput={searchInput}
            useDirAsCategory={useDirAsCategory}
            onMainViewChange={setMainView}
            onSearchChange={setSearchInput}
            onSearchCompositionChange={setSearchComposing}
            onSearchClear={handleSearchClear}
            onPickDir={pickDir}
            onUseDirAsCategoryChange={setUseDirAsCategory}
          />

          <WatchDirRemovedAlert />

          {/* ボディ */}
          <div className={styles.body}>
            {/* ビュー切替: key が変わるたびに新しいビューをフェードインさせる */}
            <motion.div key={mainView} className={styles.fill} {...viewEnter}>
              {mainView === "home" ? (
                <ErrorBoundary>
                  <HomeView
                    onShowNew={handleHomeShowNew}
                    onOpenVideo={handleHomeOpenVideo}
                    onOpenFolder={handleHomeOpenFolder}
                  />
                </ErrorBoundary>
              ) : (
                <ThreePaneLayout
                  sidebar={isDbReady ? <LibrarySidebar /> : null}
                  detailKey={detailVideo?.id ?? "empty"}
                  detail={
                    detailVideo ? (
                      <VideoDetailModal
                        key={detailVideo.id}
                        video={detailVideo}
                        onClose={handleCloseDetail}
                        onViewImage={setViewingImage}
                      />
                    ) : (
                      <DetailPlaceholder />
                    )
                  }
                >
                  {!isDbReady && !dbError && (
                    <p className={styles.status}>{t("app.dbInitializing")}</p>
                  )}
                  {dbError && (
                    <p className={styles.status} data-tone="error">
                      {t("app.dbError", { error: dbError })}
                    </p>
                  )}

                  {isDbReady && (
                    <ErrorBoundary>
                      <div className={styles.libraryColumn}>
                        <LibraryFilterBar />

                        <Collapse show={selectedVideoIds.size > 0} data={selectedVideoIds}>
                          {(ids) => (
                            <BatchActionBar
                              selectedVideoIds={ids}
                              isThumbnailGenerating={isThumbnailGenerating}
                              onClearSelection={() => setSelectedVideoIds(new Set())}
                            />
                          )}
                        </Collapse>

                        <div className={styles.libraryView}>
                          <motion.div key={viewMode} className={styles.viewSwap} {...viewEnter}>
                            {viewMode === "list" ? (
                              <LibraryList
                                ref={libraryRef}
                                videos={videos}
                                emptyState={libraryEmptyState}
                                currentVideoId={currentVideoId}
                                detailVideoId={detailVideo?.id ?? null}
                                scrollResetKey={scrollResetKey}
                                onPlay={handlePlay}
                                onShowDetail={openDetailVideo}
                                onAddToPlaylist={openAddToPlaylist}
                                onSetTag={handleContextSetTag}
                                onSetCategory={handleContextSetCategory}
                                onMoveDir={handleContextMoveDir}
                                selectedIds={selectedVideoIds}
                                onSelectionChange={setSelectedVideoIds}
                              />
                            ) : (
                              <LibraryGrid
                                ref={libraryRef}
                                videos={videos}
                                emptyState={libraryEmptyState}
                                currentVideoId={currentVideoId}
                                detailVideoId={detailVideo?.id ?? null}
                                scrollResetKey={scrollResetKey}
                                onPlay={handlePlay}
                                onShowDetail={openDetailVideo}
                                onAddToPlaylist={openAddToPlaylist}
                                onSetTag={handleContextSetTag}
                                onSetCategory={handleContextSetCategory}
                                onMoveDir={handleContextMoveDir}
                                selectedIds={selectedVideoIds}
                                onSelectionChange={setSelectedVideoIds}
                              />
                            )}
                          </motion.div>
                        </div>

                        <Pagination
                          currentPage={currentPage}
                          totalPages={totalPages}
                          totalCount={totalCount}
                          onPageChange={handleSetPage}
                        />
                      </div>
                    </ErrorBoundary>
                  )}
                </ThreePaneLayout>
              )}
            </motion.div>
          </div>

          <PlayerControls />
        </motion.div>
      </MiniPlayerSwitch>

      {viewingImage && (
        <ImageViewerModal
          video={viewingImage}
          allImages={imageList}
          onClose={() => setViewingImage(null)}
          onNavigate={setViewingImage}
        />
      )}

      <AppModals
        selectedVideoIds={selectedVideoIds}
        selectedVideos={selectedVideos}
        onClearSelection={() => setSelectedVideoIds(new Set())}
      />

      {/* ミニプレイヤーは狭いので toast を出さない (ストアには残るので、消えずに残る toast は元に戻すと出る) */}
      <MainToasts />

      <ConfirmDialog
        open={pendingImport !== null}
        onOpenChange={(open) => {
          if (!open) setPendingImport(null);
        }}
        title={t("app.confirmImportTitle")}
        description={t("app.confirmImport", { count: (shownImport?.fileCount ?? 0).toLocaleString() })}
        confirmLabel={t("app.confirmImportButton")}
        cancelLabel={t("confirm.cancel")}
        onConfirm={() => {
          if (!pendingImport) return;
          const { path, useDirAsCategory: udc } = pendingImport;
          setPendingImport(null);
          scanAndImport(path, udc);
        }}
      />

      <DropOverlay visible={isDragging} />
    </main>
  );
}

export default App;
