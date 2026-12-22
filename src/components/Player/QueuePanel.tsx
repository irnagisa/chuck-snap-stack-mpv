import { memo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { useShallow } from 'zustand/shallow';
import { useVirtualizer } from '@tanstack/react-virtual';
import { convertFileSrc } from '@tauri-apps/api/core';
import { usePlayerStore } from '../../store/usePlayerStore';
import { useModalStore } from '../../store/useModalStore';
import type { Video } from '../../types';
import { X } from "lucide-react";
import { Button } from "../ui";
import styles from "./QueuePanel.module.css";

function formatTime(sec: number | null): string {
  if (!sec) return '--:--';
  const s = Math.floor(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = s % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(ss).padStart(2, '0')}`;
  return `${m}:${String(ss).padStart(2, '0')}`;
}

// playerControls の高さ分だけ bottom をずらす (約 80px)
const PLAYER_HEIGHT = 84;
/** 1 行の高さ (px)。2 行の文字 (12px × 1.5 × 2) + 上下の余白 (6px × 2) */
const ROW_HEIGHT = 48;

interface QueueRowProps {
  video: Video;
  index: number;
  total: number;
  /** 一覧の中での縦の位置 (px) */
  top: number;
  isCurrent: boolean;
  onJump: (index: number) => void;
  onRemove: (videoId: number) => void;
}

const QueueRow = memo(function QueueRow({ video, index, total, top, isCurrent, onJump, onRemove }: QueueRowProps) {
  const { t } = useTranslation();
  return (
    <li
      className={styles.item}
      style={{ top, height: ROW_HEIGHT }}
      data-current={isCurrent || undefined}
      aria-current={isCurrent || undefined}
      // 見えている行しか無いので、全体の中の位置を伝える
      aria-setsize={total}
      aria-posinset={index + 1}
      onClick={() => onJump(index)}
    >
      {/* サムネイル */}
      <div className={styles.thumb}>
        {video.thumbnail ? (
          <img src={convertFileSrc(video.thumbnail)} alt="" />
        ) : (
          <span aria-hidden>▶</span>
        )}
      </div>

      {/* タイトル + 時間 */}
      <div className={styles.text}>
        <p className={styles.name}>
          {video.title ?? video.path.split('/').pop()}
        </p>
        <p className={styles.duration}>
          {formatTime(video.duration)}
        </p>
      </div>

      {/* 削除ボタン (非現在曲のみ) */}
      {!isCurrent && (
        <Button
          variant="danger-soft"
          size="icon-sm"
          className={styles.remove}
          aria-label={t('queue.remove')}
          onClick={(e) => {
            e.stopPropagation();
            onRemove(video.id);
          }}
          title={t('queue.remove')}
        >
          <X aria-hidden />
        </Button>
      )}
      {isCurrent && (
        <span className={styles.playing} aria-hidden>▶</span>
      )}
    </li>
  );
});

/** キューの一覧。何千件にもなるので、見えている行だけを描画する */
function QueueList() {
  const { queue, queueIndex, jumpToQueue, removeFromQueue } = usePlayerStore(
    useShallow((s) => ({
      queue: s.queue,
      queueIndex: s.queueIndex,
      jumpToQueue: s.jumpToQueue,
      removeFromQueue: s.removeFromQueue,
    }))
  );
  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: queue.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 5,
  });

  return (
    <div ref={scrollRef} className={styles.scroller}>
      <ul className={styles.list} style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map(({ index, start }) => {
          const video = queue[index];
          return (
            <QueueRow
              key={`${video.id}-${index}`}
              video={video}
              index={index}
              total={queue.length}
              top={start}
              isCurrent={index === queueIndex}
              onJump={jumpToQueue}
              onRemove={removeFromQueue}
            />
          );
        })}
      </ul>
    </div>
  );
}

export function QueuePanel() {
  const { t } = useTranslation();
  const count = usePlayerStore((s) => s.queue.length);
  const { showQueuePanel, closeQueuePanel } = useModalStore(
    useShallow((s) => ({
      showQueuePanel: s.showQueuePanel,
      closeQueuePanel: s.closeQueuePanel,
    }))
  );

  if (!showQueuePanel || count === 0) return null;

  return (
    <div
      className={styles.panel}
      style={{ bottom: PLAYER_HEIGHT }}
    >
      <div className={styles.header}>
        <span className={styles.title}>{t('queue.title', { count })}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={t('queue.close')}
          onClick={closeQueuePanel}
          title={t('queue.close')}
        >
          <X aria-hidden />
        </Button>
      </div>
      <QueueList />
    </div>
  );
}
