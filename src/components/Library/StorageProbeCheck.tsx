import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { CircleStop, Gauge } from "lucide-react";
import { beginForegroundCheck } from "../../lib/foregroundChecks";
import { toast } from "../../store/useToastStore";
import { runPool } from "../../utils/runPool";
import { throttleProgress } from "../../utils/throttleProgress";
import { Button } from "../ui";
import type { UnprobedVideo } from "./storageTypes";
import modal from "./LibraryModal.module.css";
import styles from "./StorageModal.module.css";

/** 映像の情報 (ffprobe) を同時に調べる数。一覧の操作や再生の邪魔をしないよう控えめにする */
const PROBE_CONCURRENCY = 2;
/** 調べている間、一覧を読み直す間隔 */
const REFRESH_MS = 10_000;

/** 整理画面を開いている間、一覧を切り替えても覚えておくこと */
export interface ProbeSession {
  /** 映像の情報を読めなかった動画 (試し直さない) */
  failed: Set<number>;
  /** 止めるボタンを押した (自動では始めない) */
  stopped: boolean;
}

interface Props {
  /** 調べるフォルダ ("" = すべて)。変えるときは key も変えて作り直す */
  dir: string;
  uncheckedCount: number;
  disabled: boolean;
  session: ProbeSession;
  /** 調べた結果で一覧を読み直す */
  onChecked: () => void;
}

/**
 * 高ビットレートの一覧の上に出す、映像の情報の確認 (減る割合の見積もりに使う)。
 * まだ調べていない動画があれば自動で始め、別の一覧に切り替えたら止める (次に開いたときに続きから)。
 * 進み具合をここだけで持ち、更新のたびに一覧を描き直さないようにする
 */
export function StorageProbeCheck({ dir, uncheckedCount, disabled, session, onChecked }: Props) {
  const { t } = useTranslation();
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  /** 動いている確認。外れたら null になり、その確認は結果を画面に出さない */
  const current = useRef<{ stop: boolean } | null>(null);
  const autoStarted = useRef(false);

  useEffect(
    () => () => {
      if (current.current) current.current.stop = true;
      current.current = null;
      autoStarted.current = false;
    },
    [],
  );

  const start = useCallback(async () => {
    if (current.current) return;
    const run = { stop: false };
    current.current = run;
    const active = () => current.current === run;
    const end = beginForegroundCheck();
    let checked = 0;
    try {
      const pending = (await invoke<UnprobedVideo[]>("get_videos_without_probe", { limit: null, dir: dir || null })).filter(
        (v) => !session.failed.has(v.id),
      );
      if (pending.length === 0 || !active()) return;
      setProgress({ done: 0, total: pending.length });
      let lastRefresh = Date.now();
      const report = throttleProgress((done, total) => setProgress({ done, total }));
      checked = await runPool(
        pending,
        async (v) => {
          try {
            await invoke("probe_video_info", { videoId: v.id });
          } catch (e) {
            session.failed.add(v.id);
            console.debug("[StorageProbeCheck] probe_video_info:", v.id, e);
          }
        },
        {
          concurrency: PROBE_CONCURRENCY,
          isCancelled: () => run.stop,
          onProgress: (done, total) => {
            if (!active()) return;
            report(done, total);
            if (done < total && Date.now() - lastRefresh >= REFRESH_MS) {
              lastRefresh = Date.now();
              onChecked();
            }
          },
        },
      );
    } catch (e) {
      if (active()) toast.error(t("storage.candidatesError", { error: e instanceof Error ? e.message : String(e) }));
    } finally {
      end();
      if (active()) {
        current.current = null;
        setProgress(null);
        if (checked > 0) onChecked();
      }
    }
  }, [dir, session, onChecked, t]);

  useEffect(() => {
    if (uncheckedCount === 0 || autoStarted.current || session.stopped) return;
    autoStarted.current = true;
    void start();
  }, [uncheckedCount, session, start]);

  if (uncheckedCount === 0 && !progress) return null;
  return (
    <div className={modal.callout}>
      <div className={styles.calloutBody}>
        <span>{progress ? t("storage.probeProgress", progress) : t("storage.probeUnchecked", { count: uncheckedCount })}</span>
        {progress ? (
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              session.stopped = true;
              if (current.current) current.current.stop = true;
            }}
          >
            <CircleStop aria-hidden />
            {t("storage.silenceStop")}
          </Button>
        ) : (
          <Button
            variant="soft"
            size="sm"
            disabled={disabled}
            onClick={() => {
              session.stopped = false;
              void start();
            }}
          >
            <Gauge aria-hidden />
            {t("storage.probeCheck")}
          </Button>
        )}
      </div>
    </div>
  );
}
