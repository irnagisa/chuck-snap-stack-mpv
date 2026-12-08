import { useEffect } from 'react';
import { listen } from '@tauri-apps/api/event';
import { useLibraryStore } from '../store/useLibraryStore';
import { toast } from '../store/useToastStore';

type WatcherBatch = {
  creates: { path: string; title: string }[];
  removes: string[];
  renames: { old_path: string; new_path: string; title: string }[];
};

const DEBOUNCE_MS = 500;
/** 大量のコピーでイベントが途切れなくても、最初のイベントからこれだけたったら一度反映する */
const MAX_WAIT_MS = 3000;

export function useWatcher() {
  useEffect(() => {
    let cancelled = false;
    let u1: (() => void) | undefined;
    let u2: (() => void) | undefined;
    let u3: (() => void) | undefined;
    let u4: (() => void) | undefined;
    let u5: (() => void) | undefined;
    let u6: (() => void) | undefined;
    let u7: (() => void) | undefined;

    // ライブラリへの反映は届いた順に 1 つずつ行う。フォルダの付け替えとファイルの付け替えが前後すると
    // パスが合わなくなる (フォルダへ移してからフォルダの名前を変えたときなど)
    let queue: Promise<void> = Promise.resolve();
    const enqueue = (job: () => Promise<void>) => {
      queue = queue.then(job).catch((e: unknown) => {
        console.error('[useWatcher] ファイル変更の反映に失敗しました:', e);
      });
    };

    const batch: WatcherBatch = { creates: [], removes: [], renames: [] };
    let timer: ReturnType<typeof setTimeout> | null = null;
    /** まだ反映していないイベントのうち最初のものが届いた時刻 */
    let batchStartedAt: number | null = null;

    const flush = () => {
      timer = null;
      batchStartedAt = null;
      // splice(0) でバッチをスナップショットして空にする
      const snap: WatcherBatch = {
        creates: batch.creates.splice(0),
        removes: batch.removes.splice(0),
        renames: batch.renames.splice(0),
      };
      if (snap.creates.length > 0 || snap.removes.length > 0 || snap.renames.length > 0) {
        enqueue(() => useLibraryStore.getState().batchWatcherUpdate(snap));
      }
    };

    const schedule = () => {
      const now = Date.now();
      batchStartedAt ??= now;
      if (timer) clearTimeout(timer);
      const untilMax = MAX_WAIT_MS - (now - batchStartedAt);
      timer = setTimeout(flush, Math.max(0, Math.min(DEBOUNCE_MS, untilMax)));
    };

    (async () => {
      try {
        u1 = await listen<{ path: string; title: string }>(
          'video-file-created',
          (e) => { batch.creates.push(e.payload); schedule(); }
        );
        u2 = await listen<string>(
          'video-file-removed',
          (e) => { batch.removes.push(e.payload); schedule(); }
        );
        u3 = await listen<{ old_path: string; new_path: string; title: string }>(
          'video-file-renamed',
          (e) => { batch.renames.push(e.payload); schedule(); }
        );
        u4 = await listen<string>(
          'watch-dir-removed',
          (e) => { useLibraryStore.getState().addPendingRemovedWatchDir(e.payload); }
        );
        u5 = await listen<{ old_dir: string; new_dir: string }>(
          'watch-dir-renamed',
          (e) => { useLibraryStore.getState().handleWatchDirRenamed(e.payload.old_dir, e.payload.new_dir); }
        );
        u6 = await listen<{ old_dir: string; new_dir: string }>(
          'video-dir-renamed',
          (e) => {
            // それまでに届いた分を先に反映してから、フォルダの中のパスを付け替える
            if (timer) clearTimeout(timer);
            flush();
            const { old_dir, new_dir } = e.payload;
            enqueue(() => useLibraryStore.getState().handleDirRenamed(old_dir, new_dir));
          }
        );
        u7 = await listen<string>(
          'video-dir-removed',
          (e) => {
            // フォルダを外へ移した・ゴミ箱へ入れた: 中の動画を「見つからない」にする (消さない)
            if (timer) clearTimeout(timer);
            flush();
            const dir = e.payload;
            enqueue(() => useLibraryStore.getState().handleDirRemoved(dir));
          }
        );
        if (cancelled) { u1?.(); u2?.(); u3?.(); u4?.(); u5?.(); u6?.(); u7?.(); }
      } catch (e) {
        console.error('[useWatcher] ファイル変更イベントのリスナー登録に失敗しました:', e);
        toast.error('フォルダ監視の初期化に失敗しました。アプリを再起動してください。');
      }
    })();

    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
      u1?.();
      u2?.();
      u3?.();
      u4?.();
      u5?.();
      u6?.();
      u7?.();
    };
  }, []);
}
