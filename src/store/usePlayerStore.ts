import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Video, Chapter } from '../types';
import { useLibraryStore } from './useLibraryStore';
import { useSettingsStore } from './useSettingsStore';
import { toast } from './useToastStore';

export type MiniPlayerSize = 'compact' | 'medium';

const MINI_PLAYER_SIZE_KEY = 'miniPlayerSize';

// 前回のミニプレイヤーの大きさを覚えておく (ストレージが使えないときは compact)
function loadMiniPlayerSize(): MiniPlayerSize {
  try {
    return localStorage.getItem(MINI_PLAYER_SIZE_KEY) === 'medium' ? 'medium' : 'compact';
  } catch {
    return 'compact';
  }
}

function saveMiniPlayerSize(size: MiniPlayerSize) {
  try {
    localStorage.setItem(MINI_PLAYER_SIZE_KEY, size);
  } catch {
    // 保存できなくても動作には影響しない
  }
}

interface PlayerState {
  currentVideo: Video | null;
  /** mpv の起動を待っている動画。何も再生していないところから始めるときだけ入り、再生バーを先に出すのに使う */
  startingVideo: Video | null;
  playbackTime: number;
  duration: number;
  isPaused: boolean;
  isLooping: boolean;
  isShuffle: boolean;
  isMiniPlayer: boolean;
  /** ミニプレイヤーの大きさ。medium は評価・カテゴリ・タグを編集できる */
  miniPlayerSize: MiniPlayerSize;
  queue: Video[];
  queueIndex: number;
  originalQueue: Video[];
  speed: number;
  abLoopA: number | null;
  abLoopB: number | null;
  chapters: Chapter[];
}

interface PlayerActions {
  play: (video: Video) => Promise<void>;
  playWithQueue: (videos: Video[], startIndex?: number) => Promise<void>;
  playNext: () => Promise<void>;
  playPrev: () => Promise<void>;
  quit: () => Promise<void>;
  pauseResume: () => Promise<void>;
  seekTo: (seconds: number) => Promise<void>;
  toggleLoop: () => Promise<void>;
  toggleShuffle: () => Promise<void>;
  toggleMiniPlayer: () => void;
  setMiniPlayerSize: (size: MiniPlayerSize) => void;
  playShuffleAll: () => Promise<void>;
  setSpeed: (speed: number) => Promise<void>;
  setAbLoopA: () => Promise<void>;
  setAbLoopB: () => Promise<void>;
  clearAbLoop: () => Promise<void>;
  setChapters: (chapters: Chapter[]) => void;
  reorderQueue: (newQueue: Video[]) => void;
  removeFromQueue: (videoId: number) => void;
  jumpToQueue: (index: number) => Promise<void>;
  /** ライブラリから消した動画をキューから外す。再生中のものなら次へ進み、次がなければ再生を終える */
  dropRemovedVideo: (videoId: number) => Promise<void>;
  patchVideoFields: (videoId: number, updates: Partial<Video>) => void;
}

// モジュールレベルで一度だけリスナーを登録する
let listenersInitialized = false;

/** 窓を元の大きさに戻してから、画面に resize が届くのを待つ上限 */
const RESIZE_WAIT_MS = 150;
let leavingMiniPlayer: Promise<void> | null = null;

/**
 * ミニプレイヤーの窓を元の大きさに戻し、画面に届くまで待つ。
 * 小さい窓のまま通常の画面を作ると、広がったあとに全部配置し直すことになって重いので、先に窓を広げる。
 * 戻している途中にもう一度呼ばれたら同じ処理を待つ (2 度戻すと覚えていた元の大きさが失われる)
 */
function restoreWindowFromMini(): Promise<void> {
  leavingMiniPlayer ??= (async () => {
    const resized = new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timer);
        window.removeEventListener('resize', done);
        resolve();
      };
      const timer = setTimeout(done, RESIZE_WAIT_MS);
      window.addEventListener('resize', done);
    });
    await invoke('exit_mini_player');
    await resized;
  })().finally(() => {
    leavingMiniPlayer = null;
  });
  return leavingMiniPlayer;
}

// シークしてから mpv がその位置を返すまでのあいだ、シーク前の位置のイベントでシークバーが戻らないようにする。
// 変換中など CPU が混んでいると mpv の返事が遅れ、古い位置のイベントが後から届く
const SEEK_SETTLE_TOLERANCE = 1.5; // 秒。この範囲の位置が届いたら mpv が追いついたとみなす
const SEEK_SETTLE_TIMEOUT_MS = 2000; // 届かなくてもこれだけ経ったら mpv の値に戻す
let pendingSeek: { target: number; until: number } | null = null;

// 動画を切り替えるたびに増やす番号。続けて押されたとき、最後の動画だけを mpv に送るのに使う
let switchSeq = 0;
// mpv への切り替えの送信。前の送信が終わってから次を送る (順番が入れ替わらないように)
let switchChain: Promise<void> = Promise.resolve();
// キューで切り替えてから新しいファイルの長さが届くまでの期限。それまでに届く位置・終了は前の動画のものなので使わない
// (先に表示を替えるので、使うと前の動画の位置を次の動画の進捗として保存してしまう)
const NEW_FILE_TIMEOUT_MS = 3000; // 長さが分からないファイルでも、これだけ経ったら受け取る
let ignorePreviousFileUntil = 0;
const isPreviousFileEvent = () => Date.now() < ignorePreviousFileUntil;

// HMR 時の重複登録防止: unlisten 関数を保持しておきモジュール破棄時に解除する
const unlistenFns: Promise<() => void>[] = [];

function initListeners(
  set: (s: Partial<PlayerState>) => void,
  get: () => PlayerState & PlayerActions,
) {
  if (listenersInitialized) return;
  listenersInitialized = true;

  // listen() 失敗時はログを出してノーオペレーションを返す
  const safeListen = <T>(event: string, handler: Parameters<typeof listen<T>>[1]) => {
    const p = listen<T>(event, handler).catch((e: unknown) => {
      console.error(`[initListeners] "${event}" リスナー登録失敗:`, e);
      return () => {};
    });
    unlistenFns.push(p);
  };

  // mpv のプロパティ変化をリアルタイムで受信
  safeListen<number>('mpv://playback-time', (e) => {
    if (isPreviousFileEvent()) return;
    if (pendingSeek) {
      const settled = Math.abs(e.payload - pendingSeek.target) <= SEEK_SETTLE_TOLERANCE;
      if (!settled && Date.now() < pendingSeek.until) return;
      pendingSeek = null;
    }
    set({ playbackTime: e.payload });
  });

  safeListen<boolean>('mpv://pause', (e) => {
    set({ isPaused: e.payload });
  });

  safeListen<number>('mpv://duration', (e) => {
    ignorePreviousFileUntil = 0;
    set({ duration: e.payload });
  });

  // ファイルが自然終了した場合 → ループ中はスキップ、自動再生ON かつキューがあれば次へ、なければ終了
  safeListen<string>('mpv://end-file', async (e) => {
    if (e.payload !== 'eof' || isPreviousFileEvent()) return;
    const { queue, queueIndex, isLooping } = get();
    if (isLooping) return;
    const { autoPlayNext } = useSettingsStore.getState();
    if (autoPlayNext && queue.length > 0 && queueIndex < queue.length - 1) {
      await get().playNext();
    } else {
      await get().quit();
    }
  });

  // mpv プロセスが終了した場合 → 進捗を保存してステートをリセット
  safeListen('mpv://closed', async () => {
    switchSeq++;
    ignorePreviousFileUntil = 0;
    const { currentVideo, playbackTime, isMiniPlayer } = get();
    if (currentVideo && playbackTime > 0) {
      await useLibraryStore.getState().updateProgress(currentVideo.id, playbackTime);
    }
    if (isMiniPlayer) await restoreWindowFromMini().catch(console.error);
    set({
      currentVideo: null,
      playbackTime: 0,
      duration: 0,
      isPaused: false,
      isMiniPlayer: false,
      queue: [],
      queueIndex: -1,
      originalQueue: [],
      abLoopA: null,
      abLoopB: null,
      chapters: [],
    });
  });
}

export const usePlayerStore = create<PlayerState & PlayerActions>((set, get) => {
  // ストア生成時にリスナーを登録（一度だけ）
  initListeners(set, get);

  // mpv が動いていないと起動に 1 秒ほどかかることがあるので、待つ間は startingVideo で再生バーを出しておく。
  // currentVideo は「再生中」の印として進捗の保存などに使われるので、再生が始まるまで入れない
  const invokePlay = async (video: Video) => {
    if (!get().currentVideo) set({ startingVideo: video });
    try {
      await invoke('play', { path: video.path, videoId: video.id });
    } catch (e) {
      console.error('play failed:', e);
      // 待っている間に別の動画を始めていたら、そちらの表示は消さない
      if (get().startingVideo === video) set({ startingVideo: null });
      throw e;
    }
  };

  /** 再生位置を裏で保存する (書き込みの順番待ちで再生の操作を遅らせない) */
  const saveProgress = (video: Video | null, time: number) => {
    if (!video || time <= 0) return;
    useLibraryStore.getState().updateProgress(video.id, time).catch((e: unknown) => {
      console.error('[saveProgress] 再生位置を保存できません:', e);
    });
  };

  /**
   * キューの `index` 番目に切り替える。表示は mpv を待たずに先に替え、失敗したら元に戻す。
   * 続けて押されたら途中の動画は飛ばし、最後のものだけを再生する
   */
  const switchTo = async (index: number) => {
    const prev = get();
    const video = prev.queue[index];
    if (!video) return;
    // 前の切り替えの途中なら位置はまだ 0 なので保存されない
    saveProgress(prev.currentVideo, prev.playbackTime);
    const seq = ++switchSeq;
    pendingSeek = null;
    ignorePreviousFileUntil = Date.now() + NEW_FILE_TIMEOUT_MS;
    set({
      currentVideo: video,
      startingVideo: null,
      isPaused: false,
      queueIndex: index,
      playbackTime: 0,
      duration: 0,
      abLoopA: null,
      abLoopB: null,
      chapters: [],
    });

    const sent = switchChain.then(() => (seq === switchSeq ? invokePlay(video) : undefined));
    switchChain = sent.catch(() => {});
    try {
      await sent;
    } catch (e) {
      if (seq === switchSeq) {
        ignorePreviousFileUntil = 0;
        set({
          currentVideo: prev.currentVideo,
          queueIndex: prev.queueIndex,
          isPaused: prev.isPaused,
          playbackTime: prev.playbackTime,
          duration: prev.duration,
          abLoopA: prev.abLoopA,
          abLoopB: prev.abLoopB,
          chapters: prev.chapters,
        });
      }
      throw e;
    }
    if (seq !== switchSeq) return;
    useLibraryStore.getState().incrementWatchCount(video.id).catch(() => {});
    invoke<Chapter[]>('get_chapters', { videoPath: video.path })
      .then((chapters) => { if (seq === switchSeq) set({ chapters }); })
      .catch(() => {});
  };

  return {
    currentVideo: null,
    startingVideo: null,
    playbackTime: 0,
    duration: 0,
    isPaused: false,
    isLooping: false,
    isShuffle: false,
    isMiniPlayer: false,
    miniPlayerSize: loadMiniPlayerSize(),
    queue: [],
    queueIndex: -1,
    originalQueue: [],
    speed: 1.0,
    abLoopA: null,
    abLoopB: null,
    chapters: [],

    play: async (video: Video) => {
      switchSeq++;
      ignorePreviousFileUntil = 0;
      const { isLooping } = get();
      // duration/playbackTime は invokePlay の前にリセットする。
      // await 中に mpv から duration イベントが届く場合があり、後でリセットすると上書きしてしまう。
      set({ playbackTime: 0, duration: 0, abLoopA: null, abLoopB: null, chapters: [] });
      await invokePlay(video);
      if (isLooping) {
        try { await invoke('set_loop', { enabled: true }); } catch { /* mpv not ready */ }
      }
      set({
        currentVideo: video,
        startingVideo: null,
        isPaused: false,
        queue: [],
        queueIndex: -1,
      });
      useLibraryStore.getState().incrementWatchCount(video.id).catch(() => {});
      invoke<Chapter[]>('get_chapters', { videoPath: video.path })
        .then((chapters) => set({ chapters }))
        .catch(() => { set({ chapters: [] }); });
    },

    playWithQueue: async (videos: Video[], startIndex = 0) => {
      switchSeq++;
      ignorePreviousFileUntil = 0;
      // 画像は mpv 非対応のためキューから除外する
      const playable = videos.filter((v) => v.media_type !== 'image');
      if (playable.length === 0) return;
      const { isShuffle, isLooping } = get();

      // startIndex が指す動画を playable 内で再探索する
      const targetId = videos[Math.max(0, Math.min(startIndex, videos.length - 1))]?.id;
      const playableIdx = targetId != null ? playable.findIndex((v) => v.id === targetId) : -1;

      let queue = [...playable];
      let idx = Math.max(0, playableIdx >= 0 ? playableIdx : 0);
      let originalQueue: Video[] = [];

      if (isShuffle && videos.length > 1) {
        const current = queue[idx];
        const rest = queue.filter((_, i) => i !== idx);
        for (let i = rest.length - 1; i > 0; i--) {
          const j = Math.floor(Math.random() * (i + 1));
          [rest[i], rest[j]] = [rest[j], rest[i]];
        }
        originalQueue = [...videos];
        queue = [current, ...rest];
        idx = 0;
      }

      set({ playbackTime: 0, duration: 0, abLoopA: null, abLoopB: null, chapters: [] });
      await invokePlay(queue[idx]);
      if (isLooping) {
        try { await invoke('set_loop', { enabled: true }); } catch { /* mpv not ready */ }
      }
      set({
        currentVideo: queue[idx],
        startingVideo: null,
        isPaused: false,
        queue,
        queueIndex: idx,
        originalQueue,
      });
      useLibraryStore.getState().incrementWatchCount(queue[idx].id).catch(() => {});
      invoke<Chapter[]>('get_chapters', { videoPath: queue[idx].path })
        .then((chapters) => set({ chapters }))
        .catch(() => { set({ chapters: [] }); });
    },

    playNext: async () => {
      const { queue, queueIndex, currentVideo, playbackTime } = get();
      if (queueIndex >= queue.length - 1) {
        // 次が無くても、いまの位置は保存しておく
        saveProgress(currentVideo, playbackTime);
        return;
      }
      await switchTo(queueIndex + 1);
    },

    playPrev: async () => {
      const { queueIndex, currentVideo, playbackTime } = get();
      if (queueIndex <= 0) {
        saveProgress(currentVideo, playbackTime);
        return;
      }
      await switchTo(queueIndex - 1);
    },

    quit: async () => {
      switchSeq++;
      ignorePreviousFileUntil = 0;
      const { currentVideo, playbackTime, isMiniPlayer } = get();
      if (currentVideo && playbackTime > 0) {
        await useLibraryStore.getState().updateProgress(currentVideo.id, playbackTime);
      }
      const restored = isMiniPlayer ? restoreWindowFromMini().catch(console.error) : null;
      try {
        await invoke('quit_mpv');
      } catch {
        // mpv が既に終了していても続行
      }
      await restored;
      set({
        currentVideo: null,
        playbackTime: 0,
        duration: 0,
        isPaused: false,
        isMiniPlayer: false,
        queue: [],
        queueIndex: -1,
        originalQueue: [],
        abLoopA: null,
        abLoopB: null,
        chapters: [],
      });
    },

    // 一時停止・シークは mpv の返事 (mpv://pause・mpv://playback-time) を待たずに先に表示を変える。
    // CPU が混んでいると返事が遅れ、押しても反応しないように見えるため
    pauseResume: async () => {
      const prev = get().isPaused;
      set({ isPaused: !prev });
      try {
        await invoke('pause_resume');
      } catch {
        set({ isPaused: prev });
      }
    },

    seekTo: async (seconds: number) => {
      const prev = get().playbackTime;
      pendingSeek = { target: seconds, until: Date.now() + SEEK_SETTLE_TIMEOUT_MS };
      set({ playbackTime: seconds });
      try {
        await invoke('seek', { seconds });
      } catch {
        pendingSeek = null;
        set({ playbackTime: prev });
      }
    },

    toggleLoop: async () => {
      const next = !get().isLooping;
      set({ isLooping: next });
      try {
        await invoke('set_loop', { enabled: next });
      } catch (e) {
        // invoke 失敗時はステートを元に戻す
        set({ isLooping: !next });
        console.error('[toggleLoop] set_loop 失敗:', e);
      }
    },

    toggleMiniPlayer: () => {
      if (get().isMiniPlayer) {
        // 失敗したらミニプレイヤーのまま
        restoreWindowFromMini()
          .then(() => set({ isMiniPlayer: false }))
          .catch((e: unknown) => console.error('[toggleMiniPlayer] exit_mini_player 失敗:', e));
        return;
      }
      set({ isMiniPlayer: true });
      invoke('enter_mini_player', { size: get().miniPlayerSize }).catch((e: unknown) => {
        console.error('[toggleMiniPlayer] enter_mini_player 失敗:', e);
        // invoke 失敗時はステートを元に戻す
        set({ isMiniPlayer: false });
      });
    },

    setMiniPlayerSize: (size: MiniPlayerSize) => {
      const prev = get().miniPlayerSize;
      if (prev === size) return;
      set({ miniPlayerSize: size });
      saveMiniPlayerSize(size);
      if (!get().isMiniPlayer) return;
      invoke('set_mini_player_size', { size }).catch((e: unknown) => {
        console.error('[setMiniPlayerSize] set_mini_player_size 失敗:', e);
        set({ miniPlayerSize: prev });
        saveMiniPlayerSize(prev);
      });
    },

    toggleShuffle: async () => {
      const { isShuffle, queue, queueIndex, originalQueue } = get();

      if (!isShuffle) {
        const current = queue[queueIndex];
        if (!current) {
          set({ isShuffle: true });
          return;
        }
        try {
          const allVideos = (await useLibraryStore.getState().fetchAllForShuffle())
            .filter((v) => v.media_type !== 'image');
          const rest = allVideos.filter((v) => v.id !== current.id);
          for (let i = rest.length - 1; i > 0; i--) {
            const j = Math.floor(Math.random() * (i + 1));
            [rest[i], rest[j]] = [rest[j], rest[i]];
          }
          set({
            isShuffle: true,
            originalQueue: queue,
            queue: [current, ...rest],
            queueIndex: 0,
          });
        } catch (e) {
          console.error('[toggleShuffle] 全件取得失敗、現在のキューでシャッフル:', e);
          const rest = queue.filter((_, i) => i !== queueIndex);
          for (let i = rest.length - 1; i > 0; i--) {
            const j = Math.floor(Math.random() * (i + 1));
            [rest[i], rest[j]] = [rest[j], rest[i]];
          }
          set({
            isShuffle: true,
            originalQueue: queue,
            queue: [current, ...rest],
            queueIndex: 0,
          });
        }
      } else {
        const current = queue[queueIndex];
        const restored = originalQueue.length > 0 ? originalQueue : queue;
        const newIndex = current ? restored.findIndex((v) => v.id === current.id) : -1;
        set({
          isShuffle: false,
          originalQueue: [],
          queue: restored,
          queueIndex: newIndex >= 0 ? newIndex : 0,
        });
      }
    },

    playShuffleAll: async () => {
      try {
        const { isLooping } = get();
        const allVideos = (await useLibraryStore.getState().fetchAllForShuffle())
          .filter((v) => v.media_type !== 'image');
        if (allVideos.length === 0) return;
        switchSeq++;
        ignorePreviousFileUntil = 0;

        const shuffled = [...allVideos];
        for (let i = shuffled.length - 1; i > 0; i--) {
          const j = Math.floor(Math.random() * (i + 1));
          [shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]];
        }

        set({ playbackTime: 0, duration: 0, abLoopA: null, abLoopB: null, chapters: [] });
        await invokePlay(shuffled[0]);
        if (isLooping) {
          try { await invoke('set_loop', { enabled: true }); } catch { /* mpv not ready */ }
        }
        set({
          currentVideo: shuffled[0],
          startingVideo: null,
          isPaused: false,
          isShuffle: true,
          originalQueue: [],
          queue: shuffled,
          queueIndex: 0,
        });
        useLibraryStore.getState().incrementWatchCount(shuffled[0].id).catch(() => {});
        invoke<Chapter[]>('get_chapters', { videoPath: shuffled[0].path })
          .then((chapters) => set({ chapters }))
          .catch(() => { set({ chapters: [] }); });
      } catch (e) {
        const msg = e instanceof Error ? e.message : String(e);
        console.error('[playShuffleAll] エラー:', e);
        toast.error(`シャッフル再生に失敗しました: ${msg}`);
      }
    },

    setSpeed: async (speed: number) => {
      const prevSpeed = get().speed;
      set({ speed });
      try {
        await invoke('set_playback_speed', { speed });
      } catch (e) {
        // invoke 失敗時はステートを元に戻す
        set({ speed: prevSpeed });
        console.error('[setSpeed] set_playback_speed 失敗:', e);
      }
    },

    setAbLoopA: async () => {
      const { playbackTime, abLoopA } = get();
      if (abLoopA !== null) {
        // A がすでにセット済みなら ab-loop コマンドで B に進む
        try { await invoke('set_ab_loop_b'); } catch { /* 無視 */ }
        set({ abLoopB: playbackTime });
      } else {
        try { await invoke('set_ab_loop_a'); } catch { /* 無視 */ }
        set({ abLoopA: playbackTime, abLoopB: null });
      }
    },

    setAbLoopB: async () => {
      const { playbackTime } = get();
      try { await invoke('set_ab_loop_b'); } catch { /* 無視 */ }
      set({ abLoopB: playbackTime });
    },

    clearAbLoop: async () => {
      try { await invoke('clear_ab_loop'); } catch { /* 無視 */ }
      set({ abLoopA: null, abLoopB: null });
    },

    setChapters: (chapters: Chapter[]) => {
      set({ chapters });
    },

    reorderQueue: (newQueue: Video[]) => {
      const { currentVideo } = get();
      const newIndex = currentVideo ? newQueue.findIndex((v) => v.id === currentVideo.id) : -1;
      set({ queue: newQueue, queueIndex: newIndex >= 0 ? newIndex : 0 });
    },

    removeFromQueue: (videoId: number) => {
      const { queue, queueIndex } = get();
      const removeIdx = queue.findIndex((v) => v.id === videoId);
      if (removeIdx === -1) return;
      const newQueue = queue.filter((_, i) => i !== removeIdx);
      const newIndex = removeIdx < queueIndex
        ? queueIndex - 1
        : removeIdx === queueIndex
          ? Math.min(queueIndex, newQueue.length - 1)
          : queueIndex;
      set({ queue: newQueue, queueIndex: newIndex });
    },

    jumpToQueue: async (index: number) => {
      if (index < 0 || index >= get().queue.length) return;
      await switchTo(index);
    },

    dropRemovedVideo: async (videoId: number) => {
      const { currentVideo, queue, queueIndex, originalQueue } = get();
      const rest = queue.filter((v) => v.id !== videoId);
      // 消した動画の位置には次の動画が詰まる
      const index = queueIndex - queue.slice(0, Math.max(0, queueIndex)).filter((v) => v.id === videoId).length;
      set({ queue: rest, queueIndex: index, originalQueue: originalQueue.filter((v) => v.id !== videoId) });
      if (currentVideo?.id !== videoId) return;

      // もう無い動画の再生位置を保存しないように、先に外しておく
      set({ currentVideo: null, playbackTime: 0 });
      if (index >= 0 && index < rest.length) {
        try {
          await get().jumpToQueue(index);
          return;
        } catch (e) {
          console.error('[dropRemovedVideo] 次の動画を再生できません:', e);
        }
      }
      await get().quit();
    },

    // useLibraryStore 側で動画情報 (評価等) を更新した際、
    // currentVideo/queue/originalQueue にも同じ変更を反映して食い違いを防ぐ
    patchVideoFields: (videoId: number, updates: Partial<Video>) => {
      const { currentVideo, queue, originalQueue } = get();
      set({
        currentVideo: currentVideo?.id === videoId ? { ...currentVideo, ...updates } : currentVideo,
        queue: queue.map((v) => v.id === videoId ? { ...v, ...updates } : v),
        originalQueue: originalQueue.map((v) => v.id === videoId ? { ...v, ...updates } : v),
      });
    },
  };
});

// HMR 時にリスナーを解除して重複登録を防ぐ
if (import.meta.hot) {
  import.meta.hot.dispose(async () => {
    const fns = await Promise.all(unlistenFns);
    fns.forEach((fn) => fn());
    unlistenFns.length = 0;
    listenersInitialized = false;
  });
}
