import { memo, useDeferredValue, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useShallow } from "zustand/shallow";
import { LayoutGrid, Search } from "lucide-react";
import { useLibraryStore } from "../../store/useLibraryStore";
import { useModalStore } from "../../store/useModalStore";
import { Input } from "../ui";
import { CategorySection } from "./Sidebar/CategorySection";
import { FolderSection } from "./Sidebar/FolderSection";
import { PlaylistSection } from "./Sidebar/PlaylistSection";
import { TagSection } from "./Sidebar/TagSection";
import styles from "./Sidebar/Sidebar.module.css";

type SectionId = "playlist" | "category" | "folder" | "tag";
type SectionOpen = Record<SectionId, boolean>;

const SECTIONS_KEY = "librarySidebarSections";
const DEFAULT_OPEN: SectionOpen = { playlist: true, category: true, folder: true, tag: true };

function loadSectionOpen(): SectionOpen {
  try {
    const raw = localStorage.getItem(SECTIONS_KEY);
    return raw ? { ...DEFAULT_OPEN, ...JSON.parse(raw) } : DEFAULT_OPEN;
  } catch {
    return DEFAULT_OPEN;
  }
}

/** セクションの開閉状態 (次回起動時も保つ) */
function useSectionOpen() {
  const [state, setState] = useState(loadSectionOpen);
  // セクション (memo) に渡すので、セクションごとの関数は作り直さない
  const setters = useMemo(() => {
    const make = (id: SectionId) => (open: boolean) => setState((prev) => {
      const next = { ...prev, [id]: open };
      try {
        localStorage.setItem(SECTIONS_KEY, JSON.stringify(next));
      } catch {
        // 保存できなくても動作には影響しない
      }
      return next;
    });
    return { playlist: make("playlist"), category: make("category"), folder: make("folder"), tag: make("tag") };
  }, []);
  return [state, (id: SectionId) => setters[id]] as const;
}

/**
 * ライブラリの左カラム。
 * プレイリスト・カテゴリ・フォルダ・タグを折りたためるセクションとして 1 本のスクロールに並べる。
 * カテゴリ・フォルダ・タグの絞り込みは同時に効くので、すべて見える場所に選択状態を出す。
 */
export const LibrarySidebar = memo(function LibrarySidebar() {
  const { t } = useTranslation();
  const [search, setSearch] = useState("");
  // 絞り込みと一覧の描画は入力より後回しにして、タグ・カテゴリが多くても打鍵が詰まらないようにする
  const deferredSearch = useDeferredValue(search);
  const [open, setOpen] = useSectionOpen();

  const {
    filterCategoryId, filterTagIds, filterWatchDir,
    setCategoryFilter, toggleTagFilter, setWatchDirFilter, clearSidebarFilters,
  } = useLibraryStore(useShallow((s) => ({
    filterCategoryId: s.filterCategoryId,
    filterTagIds: s.filterTagIds,
    filterWatchDir: s.filterWatchDir,
    setCategoryFilter: s.setCategoryFilter,
    toggleTagFilter: s.toggleTagFilter,
    setWatchDirFilter: s.setWatchDirFilter,
    clearSidebarFilters: s.clearSidebarFilters,
  })));
  const openPlaylist = useModalStore((s) => s.openPlaylist);

  const noFilter = filterCategoryId === null && filterWatchDir === null && filterTagIds.length === 0;

  return (
    <div className={styles.root}>
      <Input
        size="xs"
        className={styles.search}
        icon={<Search />}
        placeholder={t("sidebar.searchPlaceholder")}
        aria-label={t("sidebar.searchPlaceholder")}
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        onClear={() => setSearch("")}
      />

      <nav className={styles.scroll} aria-label={t("sidebar.label")}>
        {!deferredSearch && (
          <div className={styles.allRow}>
            <div className={styles.rowWrap}>
              <button
                type="button"
                className={styles.row}
                data-selected={noFilter || undefined}
                aria-current={noFilter || undefined}
                title={t("sidebar.allHint")}
                onClick={() => clearSidebarFilters()}
              >
                <span className={styles.iconBadge} data-neutral="">
                  <LayoutGrid className={styles.badgeIcon} aria-hidden />
                </span>
                <span className={styles.rowText}>{t("category.all")}</span>
                {/* 絞り込み中は、押すと解除されることを行の右に示す */}
                {!noFilter && <span className={styles.rowHint} aria-hidden>{t("sidebar.clear")}</span>}
              </button>
            </div>
          </div>
        )}

        <PlaylistSection
          search={deferredSearch}
          open={open.playlist}
          onOpenChange={setOpen("playlist")}
          onOpenPlaylist={openPlaylist}
        />
        <CategorySection
          search={deferredSearch}
          open={open.category}
          onOpenChange={setOpen("category")}
          selectedId={filterCategoryId}
          onSelect={setCategoryFilter}
        />
        <FolderSection
          search={deferredSearch}
          open={open.folder}
          onOpenChange={setOpen("folder")}
          selectedDir={filterWatchDir}
          onSelect={setWatchDirFilter}
        />
        <TagSection
          search={deferredSearch}
          open={open.tag}
          onOpenChange={setOpen("tag")}
          selectedIds={filterTagIds}
          onToggle={toggleTagFilter}
        />
      </nav>
    </div>
  );
});
