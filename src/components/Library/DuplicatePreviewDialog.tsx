import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ChevronLeft, ChevronRight, Play } from "lucide-react";
import { claimPreviewSlot, releasePreviewSlot } from "../../hooks/previewCoordinator";
import { usePlayerStore } from "../../store/usePlayerStore";
import { toast } from "../../store/useToastStore";
import type { Video } from "../../types";
import { formatFileSize, formatTime } from "../../utils/time";
import { Button, Checkbox, Dialog, useDialogClose } from "../ui";
import type { CleanupItem, DuplicateGroup } from "./storageTypes";
import modal from "./LibraryModal.module.css";
import styles from "./StorageModal.module.css";

/** 整理候補の 1 件を mpv で再生できる形にする (一覧に出ていない動画もあるので、ある情報から作る) */
function toVideo(item: CleanupItem): Video {
  return {
    id: item.id,
    path: item.path,
    title: item.title,
    duration: item.duration,
    thumbnail: item.thumbnail,
    watched_at: null,
    progress: 0,
    rating: item.rating,
    category_id: item.categoryId,
    has_audio: null,
    watch_count: item.watchCount,
    created_at: item.createdAt,
    media_type: item.mediaType as Video["media_type"],
    source_url: null,
    status: "active",
    source_type: null,
  };
}

interface Props {
  group: DuplicateGroup;
  /** 最初に出すファイル */
  initialId: number;
  selected: Set<number>;
  onToggle: (id: number, on: boolean) => void;
  disabled: boolean;
  onClose: () => void;
}

/**
 * 重複のグループの実際のファイルを見比べる。
 * 切り替えても再生位置・音量・一時停止を引き継ぐので、同じ場面どうしを比べられる
 */
export function DuplicatePreviewDialog({ group, initialId, selected, onToggle, disabled, onClose }: Props) {
  const { t } = useTranslation();
  const dialog = useDialogClose(onClose);
  const [index, setIndex] = useState(() => Math.max(0, group.items.findIndex((i) => i.id === initialId)));
  const [failed, setFailed] = useState(false);
  const [resolution, setResolution] = useState<string | null>(null);
  /** 次のファイルに引き継ぐ再生の状態。最初は音なしで再生する */
  const playback = useRef({ time: 0, muted: true, volume: 1, paused: false });
  const videoRef = useRef<HTMLVideoElement>(null);
  const audioRef = useRef<HTMLAudioElement>(null);
  const token = useRef(Symbol("duplicate-preview"));

  const item = group.items[index];
  const src = convertFileSrc(item.path);
  const checked = selected.has(item.id);
  // 選ばれていない最後の 1 つは選べない (一覧と同じ)
  const lastOne = !checked && group.items.filter((i) => !selected.has(i.id)).length === 1;

  useEffect(() => {
    const own = token.current;
    return () => releasePreviewSlot(own);
  }, []);

  const go = (next: number) => {
    const el = videoRef.current ?? audioRef.current;
    if (el && !failed) {
      playback.current = { time: el.currentTime, muted: el.muted, volume: el.volume, paused: el.paused && !el.ended };
    }
    setFailed(false);
    setResolution(null);
    setIndex(next);
  };

  const mediaProps = {
    src,
    controls: true,
    onLoadedMetadata: (e: React.SyntheticEvent<HTMLMediaElement>) => {
      const el = e.currentTarget;
      const p = playback.current;
      el.muted = p.muted;
      el.volume = p.volume;
      // 長さが違うファイルでは、終わりを超えるなら最初から
      if (p.time > 0 && p.time < el.duration) el.currentTime = p.time;
      if (!p.paused) el.play().catch(() => {});
      if (el instanceof HTMLVideoElement) {
        // 映像を読めない形式 (音声だけ再生できる) は、再生できないものとして扱う
        if (el.videoWidth === 0) setFailed(true);
        else {
          // 枠に収める大きさを映像の縦横比から決める (StorageModal.module.css の .previewStage video)
          el.style.setProperty("--aspect", `${el.videoWidth} / ${el.videoHeight}`);
          setResolution(`${el.videoWidth}×${el.videoHeight}`);
        }
      }
    },
    onPlay: (e: React.SyntheticEvent<HTMLMediaElement>) => {
      const el = e.currentTarget;
      claimPreviewSlot(token.current, () => el.pause());
    },
    onError: () => setFailed(true),
    // スペース・矢印は mpv の操作でなく、このプレビューの操作に使う
    onKeyDown: (e: React.KeyboardEvent) => e.nativeEvent.stopPropagation(),
  };

  const playInMpv = () => {
    usePlayerStore
      .getState()
      .play(toVideo(item))
      .catch((e: unknown) => {
        toast.error(t("storage.previewPlayError", { error: e instanceof Error ? e.message : String(e) }));
      });
  };

  const renderMedia = () => {
    if (failed) {
      return (
        <div className={styles.previewError}>
          <span>{t("storage.previewUnsupported")}</span>
          {item.mediaType !== "image" && (
            <Button variant="secondary" size="sm" onClick={playInMpv}>
              <Play aria-hidden />
              {t("storage.previewPlay")}
            </Button>
          )}
        </div>
      );
    }
    if (item.mediaType === "image") {
      return (
        <img
          key={item.id}
          src={src}
          alt={item.title ?? ""}
          onLoad={(e) => setResolution(`${e.currentTarget.naturalWidth}×${e.currentTarget.naturalHeight}`)}
          onError={() => setFailed(true)}
        />
      );
    }
    if (item.mediaType === "audio") return <audio key={item.id} ref={audioRef} {...mediaProps} />;
    return <video key={item.id} ref={videoRef} playsInline {...mediaProps} />;
  };

  return (
    <Dialog
      {...dialog.props}
      size="lg"
      title={item.title ?? item.path.split("/").pop() ?? t("storage.previewTitle")}
      closeLabel={t("confirm.close")}
      footer={
        <>
          <label className={`${modal.row} ${modal.footerLead}`} title={lastOne ? t("storage.dupKeepOne") : undefined}>
            <Checkbox
              checked={checked}
              disabled={disabled || lastOne}
              onCheckedChange={(v) => onToggle(item.id, v === true)}
            />
            {t("storage.previewSelect")}
          </label>
          <Button variant="secondary" onClick={() => dialog.close()}>
            {t("storage.close")}
          </Button>
        </>
      }
    >
      <div className={styles.preview}>
        <div className={styles.previewStage}>{renderMedia()}</div>
        <div className={styles.previewNav}>
          <Button variant="soft" size="sm" disabled={index === 0} onClick={() => go(index - 1)}>
            <ChevronLeft aria-hidden />
            {t("storage.previewPrev")}
          </Button>
          <span className={modal.row}>
            <span className={modal.muted}>
              {[
                `${index + 1} / ${group.items.length}`,
                formatFileSize(item.fileSize),
                resolution,
                item.duration ? formatTime(item.duration) : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
            {item.id === group.keepId && <span className={modal.badge}>{t("storage.dupKeep")}</span>}
          </span>
          <Button variant="soft" size="sm" disabled={index === group.items.length - 1} onClick={() => go(index + 1)}>
            {t("storage.previewNext")}
            <ChevronRight aria-hidden />
          </Button>
        </div>
        <p className={styles.previewPath}>{item.path}</p>
      </div>
    </Dialog>
  );
}
