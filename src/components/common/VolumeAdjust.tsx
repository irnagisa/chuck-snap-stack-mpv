import { useCallback, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { LoaderCircle, RotateCcw } from "lucide-react";
import { Button, Slider } from "../ui";
import { toast } from "../../store/useToastStore";
import styles from "./VolumeAdjust.module.css";

/** Rust の `loudness::VolumeInfo` */
export interface VolumeInfo {
  loudness: { lufs: number | null; peakDb: number | null; sampled: boolean } | null;
  offsetDb: number;
  autoGainDb: number;
  totalGainDb: number;
  normalize: boolean;
  targetLufs: number;
}

/** スライダーで動かせる手での補正の幅 (dB) */
const OFFSET_LIMIT = 12;

export function formatDb(db: number): string {
  const rounded = Math.round(db * 10) / 10;
  if (rounded === 0) return "0 dB";
  return `${rounded > 0 ? "+" : "−"}${Math.abs(rounded).toFixed(Number.isInteger(rounded) ? 0 : 1)} dB`;
}

/**
 * 動画ごとの音量の補正。自動で揃えた量 (測った音量と目標の差) を見せ、手での補正をスライダーで付ける。
 * 再生中の動画なら Rust 側ですぐ反映される
 */
export function VolumeAdjust({ videoId }: { videoId: number }) {
  const { t } = useTranslation();
  const [info, setInfo] = useState<VolumeInfo | null>(null);
  const [offset, setOffset] = useState(0);
  const [measuring, setMeasuring] = useState(false);

  const apply = useCallback((next: VolumeInfo) => {
    setInfo(next);
    setOffset(next.offsetDb);
  }, []);

  useEffect(() => {
    let cancelled = false;
    const load = () =>
      invoke<VolumeInfo>("get_volume_info", { videoId })
        .then((v) => {
          if (!cancelled) apply(v);
        })
        .catch((e: unknown) => console.debug("[VolumeAdjust] get_volume_info:", e));
    void load();
    // 再生を始めたときに裏で測り終えたら出し直す
    const unlisten = listen<number>("loudness://measured", (e) => {
      if (e.payload === videoId) void load();
    });
    return () => {
      cancelled = true;
      void unlisten.then((f) => f());
    };
  }, [videoId, apply]);

  const save = (value: number) => {
    invoke<VolumeInfo>("set_volume_offset", { videoId, offsetDb: value })
      .then(apply)
      .catch((e: unknown) => toast.error(t("volume.saveError", { error: String(e) })));
  };

  const measure = () => {
    setMeasuring(true);
    invoke<VolumeInfo>("measure_loudness", { videoId })
      .then(apply)
      .catch((e: unknown) => toast.error(t("volume.measureError", { error: String(e) })))
      .finally(() => setMeasuring(false));
  };

  if (!info) return null;

  const total = info.normalize ? info.autoGainDb + offset : offset;
  let status: ReactNode;
  if (!info.normalize) {
    status = t("volume.normalizeOff");
  } else if (!info.loudness) {
    status = (
      <>
        {t("volume.notMeasured")}
        <Button variant="ghost" size="xs" onClick={measure} disabled={measuring}>
          {measuring && <LoaderCircle aria-hidden className={styles.spin} />}
          {measuring ? t("volume.measuring") : t("volume.measure")}
        </Button>
      </>
    );
  } else if (info.loudness.lufs == null) {
    status = t("volume.noSound");
  } else {
    status = t("volume.measured", {
      lufs: info.loudness.lufs.toFixed(1),
      gain: formatDb(info.autoGainDb),
    });
  }

  return (
    <div className={styles.root}>
      <div className={styles.head}>
        <span className={styles.label}>{t("volume.offset")}</span>
        <span className={styles.value}>{formatDb(offset)}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={() => {
            setOffset(0);
            save(0);
          }}
          disabled={offset === 0}
          title={t("volume.reset")}
          aria-label={t("volume.reset")}
        >
          <RotateCcw aria-hidden />
        </Button>
      </div>
      <Slider
        min={-OFFSET_LIMIT}
        max={OFFSET_LIMIT}
        step={1}
        value={[Math.max(-OFFSET_LIMIT, Math.min(OFFSET_LIMIT, offset))]}
        onValueChange={([v]) => setOffset(v)}
        onValueCommit={([v]) => save(v)}
        thumbLabel={t("volume.offset")}
      />
      <p className={styles.note}>{status}</p>
      {total !== 0 && <p className={styles.note}>{t("volume.total", { gain: formatDb(total) })}</p>}
    </div>
  );
}
