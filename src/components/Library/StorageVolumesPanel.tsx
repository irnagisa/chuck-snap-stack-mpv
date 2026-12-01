import { useTranslation } from "react-i18next";
import { HardDrive, Unplug, Usb } from "lucide-react";
import { formatFileSize } from "../../utils/time";
import type { LibraryUsage, VolumeUsage } from "./storageTypes";
import modal from "./LibraryModal.module.css";
import styles from "./StorageModal.module.css";

type Segment = "library" | "appData" | "other";

const SEGMENT_LABEL: Record<Segment | "free", string> = {
  library: "storage.volumeLibrary",
  appData: "storage.volumeAppData",
  other: "storage.volumeOther",
  free: "storage.volumeFree",
};

function VolumeRow({ volume }: { volume: VolumeUsage }) {
  const { t } = useTranslation();
  const total = Math.max(volume.totalBytes, 1);
  // APFS のクローンなどで合計が使用量を超えることがあるので、使用量に収める
  const library = Math.min(volume.library.bytes, volume.usedBytes);
  const appData = Math.min(volume.appDataBytes, volume.usedBytes - library);
  const segments: { key: Segment; bytes: number }[] = [
    { key: "library", bytes: library },
    { key: "appData", bytes: appData },
    { key: "other", bytes: volume.usedBytes - library - appData },
  ];
  const Icon = volume.removable ? Usb : HardDrive;
  return (
    <li className={styles.volume}>
      <div className={styles.volumeHead}>
        <span className={styles.volumeName} title={volume.mountPoint}>
          <Icon aria-hidden />
          <span>{volume.name}</span>
        </span>
        <span className={styles.volumeTotal}>
          {t("storage.volumeUsed", { used: formatFileSize(volume.usedBytes), total: formatFileSize(volume.totalBytes) })}
        </span>
      </div>
      <div className={styles.volumeTrack} role="presentation">
        {segments.map(
          (s) =>
            s.bytes > 0 && (
              <div
                key={s.key}
                className={styles.volumeSegment}
                data-kind={s.key}
                style={{ width: `${(s.bytes / total) * 100}%` }}
              />
            ),
        )}
      </div>
      <ul className={styles.volumeLegend}>
        {segments
          .filter((s) => s.bytes > 0 || s.key === "library")
          .map((s) => (
            <li key={s.key}>
              <span className={styles.volumeSwatch} data-kind={s.key} aria-hidden />
              {t(SEGMENT_LABEL[s.key])} {formatFileSize(s.bytes)}
              {s.key === "library" && volume.library.count > 0 && (
                <span className={styles.volumeCount}>{t("storage.itemsCount", { count: volume.library.count })}</span>
              )}
            </li>
          ))}
        <li>
          <span className={styles.volumeSwatch} data-kind="free" aria-hidden />
          {t(SEGMENT_LABEL.free)} {formatFileSize(volume.availableBytes)}
        </li>
      </ul>
    </li>
  );
}

/** ドライブ (ボリューム) ごとの使用量と、そのうちライブラリ・アプリのデータが占める分 */
export function StorageVolumesPanel({ volumes, offline }: { volumes: VolumeUsage[]; offline: LibraryUsage }) {
  const { t } = useTranslation();
  if (volumes.length === 0) return null;
  return (
    <section>
      <h3 className={styles.heading}>{t("storage.byVolume")}</h3>
      <ul className={styles.volumes}>
        {volumes.map((v) => (
          <VolumeRow key={v.mountPoint} volume={v} />
        ))}
      </ul>
      {offline.count + offline.unknownSizeCount > 0 && (
        <p className={`${modal.note} ${styles.volumeOffline}`}>
          <Unplug aria-hidden />
          {t("storage.volumeOffline", {
            count: offline.count + offline.unknownSizeCount,
            size: formatFileSize(offline.bytes),
          })}
        </p>
      )}
    </section>
  );
}
