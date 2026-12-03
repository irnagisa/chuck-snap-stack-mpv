import { memo, useState, useEffect, useRef, useMemo } from 'react';
import { useShallow } from 'zustand/shallow';
import { useTranslation } from 'react-i18next';
import { useTagStore, buildCategoryTree, flattenCategoryTree, getCategoryPath } from '../../store/useTagStore';
import { useLibraryStore } from '../../store/useLibraryStore';
import { useSettingsStore } from '../../store/useSettingsStore';
import { usePlayerStore } from '../../store/usePlayerStore';
import { toast } from '../../store/useToastStore';
import { TagBadge, tagColorStyle } from '../Library/TagBadge';
import { ColorSwatches, TAXONOMY_COLORS } from '../Library/ColorSwatches';
import { IconPicker, MediaIcon } from '../../lib/mediaIcons';
import type { Video, Tag } from '../../types';
import { ChevronDown, Plus, Search, Star, X } from "lucide-react";
import { Button, Input } from "../ui";
import styles from './VideoOrganizerPanel.module.css';

function findWatchDir(filePath: string, watchDirs: string[]): string | null {
  const normalized = filePath.replace(/\\/g, '/');
  for (const dir of watchDirs) {
    const d = dir.replace(/\\/g, '/').replace(/\/$/, '');
    if (normalized.startsWith(d + '/')) return d;
  }
  return null;
}

interface Props {
  video: Video;
  /** 狭い場所 (ミニプレイヤー) 向けに説明文を省いて詰める */
  dense?: boolean;
}

/**
 * 評価・カテゴリ・タグの編集欄。
 * ミニプレイヤーでは再生位置が変わるたび (約 200ms ごと) に親が描画し直されるので、
 * memo で包み、ストアも使う値だけを購読して余計な描画をしない (重い処理の最中にクリックを取りこぼさないため)。
 */
export const VideoOrganizerPanel = memo(function VideoOrganizerPanel({ video, dense = false }: Props) {
  const { t } = useTranslation();
  const { tags, categories, videoTags, addTagToVideo, removeTagFromVideo, setVideoCategory, fetchVideoTags, createTag } =
    useTagStore(useShallow((s) => ({
      tags: s.tags,
      categories: s.categories,
      videoTags: s.videoTags,
      addTagToVideo: s.addTagToVideo,
      removeTagFromVideo: s.removeTagFromVideo,
      setVideoCategory: s.setVideoCategory,
      fetchVideoTags: s.fetchVideoTags,
      createTag: s.createTag,
    })));
  const { fetchVideos, updateVideo, patchVideo, watchDirs, moveVideoFile } = useLibraryStore(useShallow((s) => ({
    fetchVideos: s.fetchVideos,
    updateVideo: s.updateVideo,
    patchVideo: s.patchVideo,
    watchDirs: s.watchDirs,
    moveVideoFile: s.moveVideoFile,
  })));
  const categoryMode = useSettingsStore((s) => s.categoryMode);

  const [localRating, setLocalRating] = useState(video.rating ?? 0);
  const [hoverRating, setHoverRating] = useState(0);
  const [categoryId, setCategoryId] = useState<string>(video.category_id?.toString() ?? '');
  const moveFile = categoryMode === 'sync';
  const [tagInput, setTagInput] = useState('');
  const [newTagColor, setNewTagColor] = useState(TAXONOMY_COLORS[5]);
  const [newTagIcon, setNewTagIcon] = useState<string | null>('tag');
  const [tagInputFocused, setTagInputFocused] = useState(false);
  const [categoryInput, setCategoryInput] = useState('');
  const [categoryInputFocused, setCategoryInputFocused] = useState(false);
  const categoryInputRef = useRef<HTMLInputElement>(null);
  const tagInputRef = useRef<HTMLInputElement>(null);
  // DB に書いている途中のタグ (画面には先に出している)
  const [pendingTagIds, setPendingTagIds] = useState<ReadonlySet<number>>(() => new Set());
  const [categoryPending, setCategoryPending] = useState(false);
  // カテゴリを続けて変えたとき、古い書き込みの失敗で新しい選択を巻き戻さないための番号
  const categoryRequestRef = useRef(0);

  const currentTags = videoTags[video.id] ?? [];

  useEffect(() => {
    fetchVideoTags(video.id);
    setLocalRating(video.rating ?? 0);
    setCategoryId(video.category_id?.toString() ?? '');
  }, [video.id]);

  useEffect(() => {
    if (categoryInputFocused) categoryInputRef.current?.focus();
  }, [categoryInputFocused]);

  const tagUsageCounts = useMemo(() => {
    const counts: Record<number, number> = {};
    for (const vtags of Object.values(videoTags)) {
      for (const tag of vtags) {
        counts[tag.id] = (counts[tag.id] ?? 0) + 1;
      }
    }
    return counts;
  }, [videoTags]);

  const selectedCategory = categoryId ? (categories.find((c) => c.id === Number(categoryId)) ?? null) : null;
  const flatCategories = useMemo(() => flattenCategoryTree(buildCategoryTree(categories)), [categories]);
  const filteredCategories = useMemo(() => {
    if (!categoryInput) return flatCategories;
    return flatCategories.filter(({ category }) =>
      category.name.toLowerCase().includes(categoryInput.toLowerCase())
    );
  }, [flatCategories, categoryInput]);
  const showCategorySuggestions = categoryInputFocused || categoryInput.length > 0;

  const filteredSuggestions = useMemo(() => {
    const unassigned = tags.filter((tag) => !currentTags.some((ct) => ct.id === tag.id));
    const filtered = tagInput
      ? unassigned.filter((tag) => tag.name.toLowerCase().includes(tagInput.toLowerCase()))
      : unassigned;
    return filtered.sort((a, b) => (tagUsageCounts[b.id] ?? 0) - (tagUsageCounts[a.id] ?? 0));
  }, [tags, currentTags, tagInput, tagUsageCounts]);

  const exactMatch = tags.some((tag) => tag.name.toLowerCase() === tagInput.toLowerCase());
  const showSuggestions = tagInputFocused || tagInput.length > 0;

  const handleRatingClick = async (star: number) => {
    const next = star === localRating ? 0 : star;
    setLocalRating(next);
    await updateVideo(video.id, { rating: next });
    // 再生中の動画ならプレイヤー側の値も合わせる
    usePlayerStore.getState().patchVideoFields(video.id, { rating: next });
  };

  const markTagPending = (tagId: number, pending: boolean) => {
    setPendingTagIds((prev) => {
      const next = new Set(prev);
      if (pending) next.add(tagId); else next.delete(tagId);
      return next;
    });
  };

  // ストアが先に画面へ出し、失敗したら元に戻す。ここでは保存中の印と失敗の知らせだけを受け持つ
  const saveTag = async (tagId: number, op: (videoId: number, tagId: number) => Promise<void>) => {
    markTagPending(tagId, true);
    try {
      await op(video.id, tagId);
    } catch (e) {
      console.error('[VideoOrganizerPanel] タグの保存に失敗:', e);
      toast.error(t('detail.tagSaveFailed'));
    } finally {
      markTagPending(tagId, false);
    }
  };

  const handleAddTag = async (tag: Tag) => {
    setTagInput('');
    // 候補の行は mousedown を止めて入力欄のフォーカスを保っているので、選んだら自分で閉じる
    tagInputRef.current?.blur();
    await saveTag(tag.id, addTagToVideo);
  };

  const handleCreateAndAdd = async () => {
    const name = tagInput.trim();
    if (!name) return;
    let tag: Tag;
    try {
      tag = await createTag(name, newTagColor, newTagIcon);
    } catch (e) {
      console.error('[VideoOrganizerPanel] タグの作成に失敗:', e);
      toast.error(t('detail.tagSaveFailed'));
      return;
    }
    setTagInput('');
    await saveTag(tag.id, addTagToVideo);
  };

  const handleRemoveTag = async (tagId: number) => {
    await saveTag(tagId, removeTagFromVideo);
  };

  const handleCategoryChange = async (value: string) => {
    const request = ++categoryRequestRef.current;
    const prevValue = categoryId;
    const prevCatId = prevValue ? Number(prevValue) : null;
    const catId = value ? Number(value) : null;

    // 先に画面 (この欄・ライブラリの一覧・プレイヤー) へ出す
    setCategoryId(value);
    setCategoryPending(true);
    patchVideo(video.id, { category_id: catId });
    usePlayerStore.getState().patchVideoFields(video.id, { category_id: catId });

    try {
      await setVideoCategory(video.id, catId);
    } catch (e) {
      console.error('[VideoOrganizerPanel] カテゴリの保存に失敗:', e);
      toast.error(t('detail.categorySaveFailed'));
      if (request === categoryRequestRef.current) {
        setCategoryId(prevValue);
        patchVideo(video.id, { category_id: prevCatId });
        usePlayerStore.getState().patchVideoFields(video.id, { category_id: prevCatId });
        setCategoryPending(false);
      }
      return;
    }
    if (request === categoryRequestRef.current) setCategoryPending(false);

    if (moveFile) {
      const watchDir = findWatchDir(video.path, watchDirs);
      if (watchDir) {
        const catPath = catId !== null ? getCategoryPath(catId, categories) : null;
        const destDir = catPath ? `${watchDir}/${catPath}` : `${watchDir}/Unsorted`;
        const result = await moveVideoFile(video.id, destDir, video.path);
        if (result === null) {
          toast.error(t('syncMode.moveFileFailed'));
        } else {
          usePlayerStore.getState().patchVideoFields(video.id, { path: result });
        }
      }
    }

    // 一覧はこの 1 件を書き換え済み。カテゴリで絞り込んでいるときだけ、出る・消えるが変わるので読み直す
    if (useLibraryStore.getState().filterCategoryId !== null) {
      await fetchVideos();
    }
  };

  const shownRating = hoverRating || localRating;

  return (
    <div className={styles.root} data-dense={dense || undefined}>
      {/* 評価 */}
      <div className={styles.field}>
        <span className={styles.label}>{t('detail.rating')}</span>
        <div className={styles.stars} onMouseLeave={() => setHoverRating(0)}>
          {[1, 2, 3, 4, 5].map((star) => (
            <button
              key={star}
              type="button"
              className={styles.star}
              data-active={star <= shownRating || undefined}
              aria-label={t('detail.ratingStar', { count: star })}
              aria-pressed={star <= localRating}
              onMouseEnter={() => setHoverRating(star)}
              onClick={() => handleRatingClick(star)}
            >
              <Star aria-hidden fill="currentColor" />
            </button>
          ))}
        </div>
      </div>

      {/* カテゴリ */}
      <div className={styles.field}>
        <span className={styles.label}>{t('detail.category')}</span>
        <div className={styles.combo}>
          <div
            className={styles.trigger}
            data-focused={categoryInputFocused || undefined}
            data-pending={categoryPending || undefined}
            aria-busy={categoryPending || undefined}
            onClick={() => setCategoryInputFocused(true)}
          >
            {selectedCategory && !categoryInputFocused ? (
              <>
                <span className={styles.iconBadge} style={tagColorStyle(selectedCategory.color)}>
                  <MediaIcon icon={selectedCategory.icon ?? 'folder'} className={styles.badgeIcon} />
                </span>
                <span className={styles.triggerText}>{selectedCategory.name}</span>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  title={t('detail.categoryClear')}
                  aria-label={t('detail.categoryClear')}
                  onClick={(e) => { e.stopPropagation(); void handleCategoryChange(''); }}
                >
                  <X aria-hidden />
                </Button>
              </>
            ) : (
              <>
                <Search className={styles.triggerIcon} aria-hidden />
                <input
                  ref={categoryInputRef}
                  className={styles.triggerInput}
                  placeholder={t('detail.categorySearchPlaceholder')}
                  aria-label={t('detail.categoryPick')}
                  autoCapitalize="off"
                  autoCorrect="off"
                  spellCheck={false}
                  value={categoryInput}
                  onChange={(e) => setCategoryInput(e.target.value)}
                  onFocus={() => setCategoryInputFocused(true)}
                  onBlur={() => setTimeout(() => { setCategoryInputFocused(false); setCategoryInput(''); }, 150)}
                  onKeyDown={(e) => {
                    if (e.key === 'Escape') { setCategoryInput(''); setCategoryInputFocused(false); }
                  }}
                />
              </>
            )}
            <ChevronDown className={styles.chevron} aria-hidden />
          </div>
          {showCategorySuggestions && (
            // mousedown を止めて入力欄のフォーカスを保つ。止めないと、重い処理で描画が遅れたときに
            // blur で閉じるのが click より先に来て、選んだはずの行が選ばれない
            <div className={styles.menu} role="listbox" onMouseDown={(e) => e.preventDefault()}>
              {filteredCategories.length === 0 ? (
                <p className={styles.menuEmpty}>{t('detail.noCategoryOptions')}</p>
              ) : (
                filteredCategories.map(({ category: cat, depth }) => (
                  <button
                    key={cat.id}
                    type="button"
                    role="option"
                    aria-selected={selectedCategory?.id === cat.id}
                    className={styles.menuItem}
                    data-selected={selectedCategory?.id === cat.id || undefined}
                    style={{ paddingInlineStart: `calc(var(--space-2) + ${depth * 14}px)` }}
                    onClick={() => {
                      setCategoryInput('');
                      setCategoryInputFocused(false);
                      categoryInputRef.current?.blur();
                      void handleCategoryChange(cat.id.toString());
                    }}
                  >
                    <span className={styles.iconBadge} style={tagColorStyle(cat.color)}>
                      <MediaIcon icon={cat.icon ?? 'folder'} className={styles.badgeIcon} />
                    </span>
                    <span className={styles.menuText}>{cat.name}</span>
                  </button>
                ))
              )}
            </div>
          )}
        </div>
        {!dense && (
          <p className={styles.help}>
            {categoryMode === 'sync'
              ? t('bulkCategory.syncModeNote')
              : t('bulkCategory.virtualModeNote')}
          </p>
        )}
      </div>

      {/* タグ */}
      <div className={styles.field}>
        <span className={styles.label}>{t('detail.tags')}</span>
        <div className={styles.chips}>
          {currentTags.length > 0 ? (
            currentTags.map((tag) => (
              <TagBadge
                key={tag.id}
                tag={tag}
                showIcon
                onRemove={() => handleRemoveTag(tag.id)}
                removeLabel={t('detail.removeTag', { name: tag.name })}
                pending={pendingTagIds.has(tag.id)}
                pendingLabel={t('detail.saving')}
              />
            ))
          ) : (
            <span className={styles.help}>{t('detail.noTags')}</span>
          )}
        </div>
        <div className={styles.combo}>
          <Input
            ref={tagInputRef}
            size="md"
            className={styles.fullWidth}
            icon={<Plus />}
            placeholder={t('detail.tagSearchPlaceholder')}
            value={tagInput}
            onChange={(e) => setTagInput(e.target.value)}
            onFocus={() => setTagInputFocused(true)}
            onBlur={() => setTimeout(() => setTagInputFocused(false), 150)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && tagInput && !exactMatch) handleCreateAndAdd();
              if (e.key === 'Escape') { setTagInput(''); setTagInputFocused(false); }
            }}
          />
          {showSuggestions && (
            // カテゴリと同じく mousedown を止めて、選ぶ前に閉じないようにする
            <div className={styles.menu} role="listbox" onMouseDown={(e) => e.preventDefault()}>
              {filteredSuggestions.length === 0 && !tagInput && (
                <p className={styles.menuEmpty}>{t('detail.noTagsAvailable')}</p>
              )}
              {filteredSuggestions.map((tag) => (
                <button
                  key={tag.id}
                  type="button"
                  role="option"
                  aria-selected={false}
                  className={styles.menuItem}
                  onClick={() => void handleAddTag(tag)}
                >
                  <span className={styles.iconBadge} style={tagColorStyle(tag.color)}>
                    <MediaIcon icon={tag.icon ?? 'tag'} className={styles.badgeIcon} />
                  </span>
                  <span className={styles.menuText}>{tag.name}</span>
                  {(tagUsageCounts[tag.id] ?? 0) > 0 && (
                    <span className={styles.count}>{t('detail.tagUsage', { count: tagUsageCounts[tag.id] })}</span>
                  )}
                </button>
              ))}
              {tagInput && !exactMatch && (
                // 新規作成: 色とアイコンを選んで作る (input の blur で閉じないよう mousedown を止める)
                <div className={styles.create}>
                  <div className={styles.createRow}>
                    <span className={styles.createLabel}>{t('detail.newTagColor')}</span>
                    <ColorSwatches value={newTagColor} onChange={setNewTagColor} label={t('detail.newTagColor')} />
                  </div>
                  <div className={styles.createRow}>
                    <span className={styles.createLabel}>{t('detail.newTagIcon')}</span>
                    <IconPicker value={newTagIcon} onChange={setNewTagIcon} />
                  </div>
                  <Button variant="soft" size="sm" fullWidth onClick={handleCreateAndAdd}>
                    <span className={styles.createPreview} style={tagColorStyle(newTagColor)}>
                      <MediaIcon icon={newTagIcon ?? 'tag'} className={styles.badgeIcon} />
                    </span>
                    {t('detail.createTag', { tag: tagInput })}
                  </Button>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
});
