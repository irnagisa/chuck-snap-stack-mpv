import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Play, Star, ZoomIn } from "lucide-react";
import { formatFileSize, parseSqliteDate } from "../../utils/time";
import { Checkbox } from "../ui";
import { ThumbImage } from "./MediaThumb";
import type { CleanupItem } from "./storageTypes";
import modal from "./LibraryModal.module.css";
import styles from "./StorageModal.module.css";

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

function formatDate(value: string | null): string | null {
  return parseSqliteDate(value)?.toLocaleDateString() ?? null;
}

interface Props {
  item: CleanupItem;
  checked: boolean;
  onToggle: (id: number, on: boolean) => void;
  disabled?: boolean;
  /** 名前の横に出すバッジ (重複の「残す」など) */
  badge?: ReactNode;
  /** 日付の後ろに足す情報 (ビットレートなど) */
  extraMeta?: ReactNode;
  /** 渡すと、サムネイルを押して実際のファイルを確認できる */
  onPreview?: (item: CleanupItem) => void;
  /** チェックボックスの説明 (選べない理由など) */
  checkboxTitle?: string;
}

/** 整理候補の 1 行 (選んでゴミ箱へ移動する) */
export function StorageCandidateRow({ item, checked, onToggle, disabled, badge, extraMeta, onPreview, checkboxTitle }: Props) {
  const { t } = useTranslation();
  const name = item.title ?? fileName(item.path);
  const seen = formatDate(item.lastSeenAt);
  const added = formatDate(item.createdAt);
  return (
    <label className={modal.panelRow} data-selected={checked || undefined} data-tone="danger">
      <Checkbox
        checked={checked}
        onCheckedChange={(v) => onToggle(item.id, v === true)}
        disabled={disabled}
        title={checkboxTitle}
      />
      {onPreview ? (
        <button
          type="button"
          className={`${modal.miniThumb} ${modal.thumbBox} ${styles.previewThumb}`}
          aria-label={t("storage.previewOpen", { name })}
          title={t("storage.previewOpenHint")}
          onClick={() => onPreview(item)}
        >
          {item.thumbnail && <ThumbImage src={item.thumbnail} alt="" />}
          <span className={styles.previewIcon} aria-hidden>
            {item.mediaType === "image" ? <ZoomIn /> : <Play fill="currentColor" />}
          </span>
        </button>
      ) : (
        <span className={`${modal.miniThumb} ${modal.thumbBox}`}>
          {item.thumbnail && <ThumbImage src={item.thumbnail} alt="" />}
        </span>
      )}
      <span className={modal.fileText}>
        <span className={modal.fileName}>{name}</span>
        <span className={modal.filePath}>{item.path}</span>
        <span className={styles.meta}>
          {item.rating > 0 && (
            <span className={styles.rating} aria-label={`★${item.rating}`}>
              <Star aria-hidden fill="currentColor" />
              {item.rating}
            </span>
          )}
          {seen ? t("storage.lastSeen", { date: seen }) : added && t("storage.addedAt", { date: added })}
          {extraMeta}
        </span>
      </span>
      {badge}
      <span className={styles.size}>{formatFileSize(item.fileSize)}</span>
    </label>
  );
}
