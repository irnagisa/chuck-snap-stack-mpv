import { memo } from "react";
import { useTranslation } from "react-i18next";
import { Play, Star, ZoomIn } from "lucide-react";
import { formatFileSize, parseSqliteDate } from "../../utils/time";
import { Checkbox } from "../ui";
import { ThumbImage } from "./MediaThumb";
import { bitrateKbps, roundedSavingPercent, type CleanupItem } from "./storageTypes";
import modal from "./LibraryModal.module.css";
import styles from "./StorageModal.module.css";

/** 減る割合の見積もりがこれ未満なら「あまり減らない」と出す (変換後に破棄される基準と同じ 15%) */
const LOW_SAVING_RATIO = 0.15;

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
  /** 重複のグループで残すもの */
  keep?: boolean;
  /** 日付の後ろに足す情報 (saving: ビットレートと減る割合、silent: 無音のトラック) */
  detail?: "saving" | "silent";
  /** 渡すと、サムネイルを押して実際のファイルを確認できる */
  onPreview?: (item: CleanupItem) => void;
  /** チェックボックスの説明 (選べない理由など) */
  checkboxTitle?: string;
}

function SavingDetail({ item }: { item: CleanupItem }) {
  const { t } = useTranslation();
  const kbps = bitrateKbps(item);
  const ratio = item.savingRatio;
  return (
    <>
      {kbps != null && <span>· {t("storage.bitrate", { mbps: (kbps / 1000).toFixed(1) })}</span>}
      {ratio != null && (
        <span className={ratio >= LOW_SAVING_RATIO ? styles.savingHigh : undefined}>
          ·{" "}
          {ratio >= LOW_SAVING_RATIO
            ? t("storage.savingEstimate", { percent: roundedSavingPercent(ratio) })
            : t("storage.savingLow")}
        </span>
      )}
    </>
  );
}

function SilentDetail({ item }: { item: CleanupItem }) {
  const { t } = useTranslation();
  const count = item.silentStreams?.length ?? 0;
  if (count === 0) return null;
  return (
    <span>
      · {t("storage.silentTracks", { count })}
      {item.silentSampled && <> ({t("storage.silentSampled")})</>}
      {(item.silentBytes ?? 0) > 0 && <> · {t("storage.silentFreed", { size: formatFileSize(item.silentBytes ?? 0) })}</>}
    </span>
  );
}

/**
 * 整理候補の 1 行 (選んでゴミ箱へ移動する)。
 * 数百行並ぶので、1 行の選択でほかの行を描き直さないようメモ化する (渡す関数は毎回同じものにする)
 */
export const StorageCandidateRow = memo(function StorageCandidateRow({
  item,
  checked,
  onToggle,
  disabled,
  keep,
  detail,
  onPreview,
  checkboxTitle,
}: Props) {
  const { t } = useTranslation();
  const name = item.title ?? fileName(item.path);
  const seen = formatDate(item.lastSeenAt);
  const added = formatDate(item.createdAt);
  return (
    <label className={`${modal.panelRow} ${styles.candidateRow}`} data-selected={checked || undefined} data-tone="danger">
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
          {detail === "saving" && <SavingDetail item={item} />}
          {detail === "silent" && <SilentDetail item={item} />}
        </span>
      </span>
      {item.cloneGroup != null && (
        <span className={modal.badge} data-tone="warning" title={t("storage.dupCloneHint")}>
          {t("storage.dupClone", { n: item.cloneGroup + 1 })}
        </span>
      )}
      {keep && <span className={modal.badge}>{t("storage.dupKeep")}</span>}
      <span className={styles.size}>{formatFileSize(item.fileSize)}</span>
    </label>
  );
});
