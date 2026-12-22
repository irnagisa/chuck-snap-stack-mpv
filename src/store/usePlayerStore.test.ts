import { describe, it, expect, beforeEach, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
// ストア生成時に登録されたイベントのハンドラ (mock の呼び出し履歴はテストごとに消えるので別に取っておく)
const eventHandlers = vi.hoisted(() => new Map<string, (e: { payload: unknown }) => void>());
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((event: string, handler: (e: { payload: unknown }) => void) => {
    eventHandlers.set(event, handler);
    return Promise.resolve(() => {});
  }),
}));
vi.mock('@tauri-apps/api/path', () => ({
  appCacheDir: vi.fn(() => Promise.resolve('/tmp')),
  join: vi.fn((...parts: string[]) => Promise.resolve(parts.join('/'))),
}));
vi.mock('./useLibraryStore', () => ({
  useLibraryStore: {
    getState: vi.fn(() => ({
      fetchAllForShuffle: vi.fn(() => Promise.resolve([])),
    })),
  },
}));

import { invoke } from '@tauri-apps/api/core';
import { useLibraryStore } from './useLibraryStore';
import { usePlayerStore } from './usePlayerStore';
import type { Video } from '../types';

function makeVideo(id: number): Video {
  return {
    id,
    path: `/tmp/video${id}.mp4`,
    title: `Video ${id}`,
    duration: 100,
    thumbnail: null,
    watched_at: null,
    progress: 0,
    rating: 0,
    category_id: null,
    has_audio: null,
    watch_count: 0,
    created_at: '2024-01-01',
    media_type: 'video',
    source_url: null,
    status: 'active',
    source_type: null,
  };
}

const initialState = {
  currentVideo: null,
  startingVideo: null,
  playbackTime: 0,
  duration: 0,
  isPaused: false,
  isLooping: false,
  isShuffle: false,
  isMiniPlayer: false,
  miniPlayerSize: 'compact' as const,
  queue: [],
  queueIndex: -1,
  originalQueue: [],
  speed: 1.0,
  abLoopA: null,
  abLoopB: null,
  chapters: [],
};

beforeEach(() => {
  usePlayerStore.setState(initialState);
});

describe('toggleShuffle ON', () => {
  it('puts current video first, shuffles rest, saves originalQueue, sets queueIndex to 0', async () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      isShuffle: false,
      queue: [v1, v2, v3],
      queueIndex: 1,
      currentVideo: v2,
      originalQueue: [],
    });

    await usePlayerStore.getState().toggleShuffle();

    const state = usePlayerStore.getState();
    expect(state.isShuffle).toBe(true);
    expect(state.queue[0]).toEqual(v2);
    expect(state.queueIndex).toBe(0);
    expect(state.originalQueue).toEqual([v1, v2, v3]);
    expect(state.queue).toHaveLength(3);
    // All original videos present
    expect(state.queue.map((v) => v.id).sort()).toEqual([1, 2, 3]);
  });
});

describe('toggleShuffle ON — empty queue', () => {
  it('sets isShuffle to true even when queue is empty', async () => {
    usePlayerStore.setState({ queue: [], currentVideo: null, isShuffle: false });

    await usePlayerStore.getState().toggleShuffle();

    expect(usePlayerStore.getState().isShuffle).toBe(true);
    expect(usePlayerStore.getState().queue).toEqual([]);
  });
});

describe('toggleShuffle OFF', () => {
  it('restores originalQueue and finds current video index', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      isShuffle: true,
      queue: [v2, v3, v1],
      queueIndex: 0,
      currentVideo: v2,
      originalQueue: [v1, v2, v3],
    });

    usePlayerStore.getState().toggleShuffle();

    const state = usePlayerStore.getState();
    expect(state.isShuffle).toBe(false);
    expect(state.queue).toEqual([v1, v2, v3]);
    expect(state.queueIndex).toBe(1); // v2 is at index 1 in originalQueue
    expect(state.originalQueue).toEqual([]);
  });
});

describe('removeFromQueue', () => {
  it('decrements queueIndex when removing an item before current', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      queue: [v1, v2, v3],
      queueIndex: 2,
      currentVideo: v3,
    });

    usePlayerStore.getState().removeFromQueue(v1.id);

    const state = usePlayerStore.getState();
    expect(state.queue).toEqual([v2, v3]);
    expect(state.queueIndex).toBe(1);
  });

  it('clamps queueIndex with Math.min when removing current (last item)', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      queue: [v1, v2, v3],
      queueIndex: 2,
      currentVideo: v3,
    });

    usePlayerStore.getState().removeFromQueue(v3.id);

    const state = usePlayerStore.getState();
    expect(state.queue).toEqual([v1, v2]);
    expect(state.queueIndex).toBe(1); // Math.min(2, 2-1) = 1
  });

  it('keeps queueIndex unchanged when removing an item after current', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      queue: [v1, v2, v3],
      queueIndex: 0,
      currentVideo: v1,
    });

    usePlayerStore.getState().removeFromQueue(v3.id);

    const state = usePlayerStore.getState();
    expect(state.queue).toEqual([v1, v2]);
    expect(state.queueIndex).toBe(0);
  });

  it('does nothing when removing a non-existent id', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    usePlayerStore.setState({ queue: [v1, v2], queueIndex: 0, currentVideo: v1 });

    usePlayerStore.getState().removeFromQueue(999);

    const state = usePlayerStore.getState();
    expect(state.queue).toEqual([v1, v2]);
    expect(state.queueIndex).toBe(0);
  });
});

describe('reorderQueue', () => {
  it('updates queue and finds the new index of currentVideo', () => {
    const v1 = makeVideo(1);
    const v2 = makeVideo(2);
    const v3 = makeVideo(3);
    usePlayerStore.setState({
      queue: [v1, v2, v3],
      queueIndex: 0,
      currentVideo: v1,
    });

    usePlayerStore.getState().reorderQueue([v3, v1, v2]);

    const state = usePlayerStore.getState();
    expect(state.queue).toEqual([v3, v1, v2]);
    expect(state.queueIndex).toBe(1); // v1 is now at index 1
  });
});

describe('miniPlayerSize', () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue(undefined);
  });

  it('enters the mini player with the remembered size', () => {
    usePlayerStore.setState({ miniPlayerSize: 'medium' });

    usePlayerStore.getState().toggleMiniPlayer();

    expect(usePlayerStore.getState().isMiniPlayer).toBe(true);
    expect(invoke).toHaveBeenCalledWith('enter_mini_player', { size: 'medium' });
  });

  it('resizes the window when switching size inside the mini player', () => {
    usePlayerStore.setState({ isMiniPlayer: true });

    usePlayerStore.getState().setMiniPlayerSize('medium');

    expect(usePlayerStore.getState().miniPlayerSize).toBe('medium');
    expect(invoke).toHaveBeenCalledWith('set_mini_player_size', { size: 'medium' });
  });

  it('only remembers the size outside the mini player', () => {
    usePlayerStore.getState().setMiniPlayerSize('medium');

    expect(usePlayerStore.getState().miniPlayerSize).toBe('medium');
    expect(invoke).not.toHaveBeenCalled();
  });

  it('rolls back when the resize fails', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('boom'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    usePlayerStore.setState({ isMiniPlayer: true });

    usePlayerStore.getState().setMiniPlayerSize('medium');
    await vi.waitFor(() => expect(usePlayerStore.getState().miniPlayerSize).toBe('compact'));
  });
});

describe('pauseResume / seekTo (mpv の返事を待たずに表示を変える)', () => {
  // ストア生成時に登録された mpv://playback-time のハンドラ
  function playbackTimeHandler() {
    return eventHandlers.get('mpv://playback-time')!;
  }

  it('toggles isPaused before invoke resolves', async () => {
    vi.mocked(invoke).mockReturnValueOnce(new Promise(() => {}));
    void usePlayerStore.getState().pauseResume();
    expect(usePlayerStore.getState().isPaused).toBe(true);
  });

  it('rolls back isPaused when invoke fails', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('no mpv'));
    await usePlayerStore.getState().pauseResume();
    expect(usePlayerStore.getState().isPaused).toBe(false);
  });

  it('shows the seek target immediately and ignores stale positions until mpv catches up', async () => {
    const onTime = playbackTimeHandler();
    usePlayerStore.setState({ playbackTime: 10 });
    vi.mocked(invoke).mockResolvedValueOnce(undefined);
    await usePlayerStore.getState().seekTo(60);
    expect(usePlayerStore.getState().playbackTime).toBe(60);

    onTime({ payload: 10.2 }); // シーク前の位置 (遅れて届いた)
    expect(usePlayerStore.getState().playbackTime).toBe(60);

    onTime({ payload: 60.1 }); // mpv が追いついた
    expect(usePlayerStore.getState().playbackTime).toBe(60.1);

    onTime({ payload: 61 });
    expect(usePlayerStore.getState().playbackTime).toBe(61);
  });

  it('accepts mpv positions again after the timeout', async () => {
    const onTime = playbackTimeHandler();
    vi.useFakeTimers();
    try {
      vi.mocked(invoke).mockResolvedValueOnce(undefined);
      await usePlayerStore.getState().seekTo(60);
      vi.advanceTimersByTime(2500);
      onTime({ payload: 12 }); // シーク先が範囲外だった等で mpv が別の位置にいる
      expect(usePlayerStore.getState().playbackTime).toBe(12);
    } finally {
      vi.useRealTimers();
    }
  });

  it('rolls back the position when seek fails', async () => {
    usePlayerStore.setState({ playbackTime: 10 });
    vi.mocked(invoke).mockRejectedValueOnce(new Error('no mpv'));
    await usePlayerStore.getState().seekTo(60);
    expect(usePlayerStore.getState().playbackTime).toBe(10);
  });
});

describe('dropRemovedVideo', () => {
  const [a, b, c] = [makeVideo(1), makeVideo(2), makeVideo(3)];
  const playedPaths = () =>
    vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'play').map(([, args]) => (args as { path: string }).path);

  beforeEach(() => {
    const updateProgress = vi.fn(() => Promise.resolve());
    vi.mocked(useLibraryStore.getState).mockReturnValue({
      updateProgress,
      incrementWatchCount: vi.fn(() => Promise.resolve()),
    } as unknown as ReturnType<typeof useLibraryStore.getState>);
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue([]);
  });

  it('再生中の動画を消したら次の動画を再生し、消した動画の再生位置は保存しない', async () => {
    usePlayerStore.setState({ currentVideo: b, queue: [a, b, c], queueIndex: 1, originalQueue: [c, b, a], playbackTime: 30 });
    await usePlayerStore.getState().dropRemovedVideo(2);
    const s = usePlayerStore.getState();
    expect(s.currentVideo?.id).toBe(3);
    expect(s.queue.map((v) => v.id)).toEqual([1, 3]);
    expect(s.queueIndex).toBe(1);
    expect(s.originalQueue.map((v) => v.id)).toEqual([3, 1]);
    expect(playedPaths()).toEqual([c.path]);
    expect(useLibraryStore.getState().updateProgress).not.toHaveBeenCalled();
  });

  it('次の動画がなければ再生を終える', async () => {
    usePlayerStore.setState({ currentVideo: c, queue: [a, c], queueIndex: 1, playbackTime: 30, isMiniPlayer: true });
    await usePlayerStore.getState().dropRemovedVideo(3);
    expect(usePlayerStore.getState()).toMatchObject({ currentVideo: null, queue: [], isMiniPlayer: false });
    expect(playedPaths()).toEqual([]);
    expect(invoke).toHaveBeenCalledWith('quit_mpv');
  });

  it('もう次へ進んでいたら、キューから外すだけで再生は続ける', async () => {
    usePlayerStore.setState({ currentVideo: b, queue: [a, b, c], queueIndex: 1 });
    await usePlayerStore.getState().dropRemovedVideo(1);
    const s = usePlayerStore.getState();
    expect(s.currentVideo?.id).toBe(2);
    expect(s.queueIndex).toBe(0);
    expect(playedPaths()).toEqual([]);
  });
});

describe('startingVideo (mpv の起動を待つ間の表示)', () => {
  const mockInvoke = vi.mocked(invoke);
  /** play だけ手で終わらせる invoke */
  function holdPlay() {
    const plays: { resolve: () => void; reject: (e: unknown) => void }[] = [];
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === 'play'
        ? new Promise<void>((resolve, reject) => plays.push({ resolve, reject }))
        : Promise.resolve([])) as never);
    return plays;
  }

  beforeEach(() => {
    vi.mocked(useLibraryStore.getState).mockReturnValue({
      incrementWatchCount: vi.fn(() => Promise.resolve()),
      updateProgress: vi.fn(() => Promise.resolve()),
    } as never);
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('起動を待つ間だけ入り、始まったら currentVideo に替わる', async () => {
    const plays = holdPlay();
    const v = makeVideo(1);
    const done = usePlayerStore.getState().playWithQueue([v], 0);

    expect(usePlayerStore.getState().startingVideo).toEqual(v);
    expect(usePlayerStore.getState().currentVideo).toBeNull();

    plays[0].resolve();
    await done;
    expect(usePlayerStore.getState().startingVideo).toBeNull();
    expect(usePlayerStore.getState().currentVideo).toEqual(v);
  });

  it('起動に失敗したら消す', async () => {
    const plays = holdPlay();
    const done = usePlayerStore.getState().play(makeVideo(1));
    plays[0].reject('mpv なし');

    await expect(done).rejects.toBe('mpv なし');
    expect(usePlayerStore.getState().startingVideo).toBeNull();
    expect(usePlayerStore.getState().currentVideo).toBeNull();
  });

  it('待っている間に別の動画を始めたら、前の失敗でその表示を消さない', async () => {
    const plays = holdPlay();
    const second = makeVideo(2);
    const a = usePlayerStore.getState().play(makeVideo(1));
    const b = usePlayerStore.getState().play(second);
    plays[0].reject('中止');

    await expect(a).rejects.toBe('中止');
    expect(usePlayerStore.getState().startingVideo).toBe(second);
    plays[1].resolve();
    await b;
  });

  it('再生中の切り替えでは入れない', async () => {
    const plays = holdPlay();
    usePlayerStore.setState({ currentVideo: makeVideo(1) });
    const done = usePlayerStore.getState().play(makeVideo(2));

    expect(usePlayerStore.getState().startingVideo).toBeNull();
    plays[0].resolve();
    await done;
  });
});

describe('ミニプレイヤーから戻る', () => {
  const mockInvoke = vi.mocked(invoke);
  const exitCalls = () => mockInvoke.mock.calls.filter(([cmd]) => cmd === 'exit_mini_player').length;

  beforeEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockResolvedValue(undefined);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    usePlayerStore.setState({ isMiniPlayer: true });
  });

  it('窓が広がってから通常の画面に替え、続けて押しても 1 度しか戻さない', async () => {
    usePlayerStore.getState().toggleMiniPlayer();
    usePlayerStore.getState().toggleMiniPlayer();
    await Promise.resolve();
    expect(usePlayerStore.getState().isMiniPlayer).toBe(true);

    window.dispatchEvent(new Event('resize'));
    await vi.waitFor(() => expect(usePlayerStore.getState().isMiniPlayer).toBe(false));
    expect(exitCalls()).toBe(1);
  });

  it('resize が届かなくても (大きさが変わらないとき) 戻る', async () => {
    usePlayerStore.getState().toggleMiniPlayer();
    await vi.waitFor(() => expect(usePlayerStore.getState().isMiniPlayer).toBe(false));
  });

  it('窓を戻せなければミニプレイヤーのまま', async () => {
    mockInvoke.mockRejectedValue('失敗');
    usePlayerStore.getState().toggleMiniPlayer();
    await vi.waitFor(() => expect(console.error).toHaveBeenCalled());
    expect(usePlayerStore.getState().isMiniPlayer).toBe(true);
  });

  it('再生を終えたときも、窓を戻してから通常の画面に替える', async () => {
    const done = usePlayerStore.getState().quit();
    await Promise.resolve();
    expect(usePlayerStore.getState().isMiniPlayer).toBe(true);
    window.dispatchEvent(new Event('resize'));
    await done;
    expect(usePlayerStore.getState().isMiniPlayer).toBe(false);
    expect(exitCalls()).toBe(1);
  });
});

describe('キューの切り替え (mpv の反応を待たない)', () => {
  const mockInvoke = vi.mocked(invoke);
  const [a, b, c, d] = [1, 2, 3, 4].map(makeVideo);
  const playedPaths = () =>
    mockInvoke.mock.calls.filter(([cmd]) => cmd === 'play').map(([, args]) => (args as { path: string }).path);
  const emit = (event: string, payload: unknown) => eventHandlers.get(event)!({ payload });
  const updateProgress = vi.fn((_id: number, _time: number) => Promise.resolve());
  let plays: { resolve: () => void; reject: (e: unknown) => void }[] = [];
  const flush = () => new Promise((r) => setTimeout(r, 0));

  beforeEach(async () => {
    plays = [];
    updateProgress.mockClear();
    mockInvoke.mockReset();
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === 'play'
        ? new Promise<void>((resolve, reject) => plays.push({ resolve, reject }))
        : Promise.resolve([])) as never);
    vi.mocked(useLibraryStore.getState).mockReturnValue({
      incrementWatchCount: vi.fn(() => Promise.resolve()),
      updateProgress,
    } as never);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    emit('mpv://duration', 100);
    usePlayerStore.setState({ currentVideo: a, queue: [a, b, c, d], queueIndex: 0, playbackTime: 30, duration: 100 });
  });

  it('押した時点で表示を替え、前の動画の位置を保存する', async () => {
    const done = usePlayerStore.getState().playNext();
    expect(usePlayerStore.getState()).toMatchObject({ currentVideo: b, queueIndex: 1, playbackTime: 0, duration: 0 });
    expect(updateProgress).toHaveBeenCalledWith(1, 30);
    await flush();
    plays[0].resolve();
    await done;
    expect(playedPaths()).toEqual([b.path]);
  });

  it('続けて押したら押した回数だけ進み、途中の動画は mpv に送らない', async () => {
    const first = usePlayerStore.getState().playNext();
    await flush();
    const second = usePlayerStore.getState().playNext();
    const third = usePlayerStore.getState().playNext();
    expect(usePlayerStore.getState().currentVideo).toBe(d);

    plays[0].resolve();
    await flush();
    plays[1].resolve();
    await Promise.all([first, second, third]);
    expect(playedPaths()).toEqual([b.path, d.path]);
    expect(updateProgress).toHaveBeenCalledTimes(1);
  });

  it('新しいファイルの長さが届くまで、前の動画の位置と終了を使わない', async () => {
    const done = usePlayerStore.getState().playNext();
    emit('mpv://playback-time', 31);
    emit('mpv://end-file', 'eof');
    expect(usePlayerStore.getState()).toMatchObject({ currentVideo: b, playbackTime: 0 });

    emit('mpv://duration', 50);
    emit('mpv://playback-time', 0.2);
    expect(usePlayerStore.getState()).toMatchObject({ duration: 50, playbackTime: 0.2 });
    await flush();
    plays[0].resolve();
    await done;
  });

  it('失敗したら元の動画に戻す', async () => {
    const done = usePlayerStore.getState().playNext();
    await flush();
    plays[0].reject('失敗');
    await expect(done).rejects.toBe('失敗');
    expect(usePlayerStore.getState()).toMatchObject({ currentVideo: a, queueIndex: 0, playbackTime: 30, duration: 100 });
  });

  it('送る前に再生を終えたら、待っていた動画は再生しない', async () => {
    const first = usePlayerStore.getState().playNext();
    await flush();
    const second = usePlayerStore.getState().playNext();
    await usePlayerStore.getState().quit();
    plays[0].resolve();
    await Promise.all([first, second]);
    expect(playedPaths()).toEqual([b.path]);
    expect(usePlayerStore.getState().currentVideo).toBeNull();
  });
});

describe('ループ・シャッフルの反映', () => {
  const ids = () => usePlayerStore.getState().queue.map((v) => v.id);
  const library = [1, 2, 3, 4, 5].map(makeVideo);
  let running = false;
  let starting: Promise<void> = Promise.resolve();

  beforeEach(() => {
    running = false;
    starting = Promise.resolve();
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation((async (cmd: string) => {
      if (cmd === 'play') { await starting; running = true; }
      if (cmd === 'quit_mpv') running = false;
      if (cmd === 'set_loop' && !running) throw new Error('mpv が起動していません');
      return cmd === 'get_chapters' ? [] : undefined;
    }) as never);
    vi.mocked(useLibraryStore.getState).mockReturnValue({
      fetchAllForShuffle: () => Promise.resolve(library),
      incrementWatchCount: () => Promise.resolve(),
      updateProgress: () => Promise.resolve(),
    } as never);
  });

  it('待機中に ON にしたループは残り、再生を始めるときに mpv へ渡す', async () => {
    await usePlayerStore.getState().toggleLoop();
    expect(usePlayerStore.getState().isLooping).toBe(true);
    await usePlayerStore.getState().playWithQueue(library, 0);
    expect(invoke).toHaveBeenCalledWith('play', { path: '/tmp/video1.mp4', videoId: 1, looping: true });
  });

  it('ループ ON で再生を終えたあと、待機中に OFF にできる', async () => {
    await usePlayerStore.getState().playWithQueue(library, 0);
    await usePlayerStore.getState().toggleLoop();
    await usePlayerStore.getState().quit();
    await usePlayerStore.getState().toggleLoop();
    expect(usePlayerStore.getState().isLooping).toBe(false);
  });

  it('再生中に送れなかったループは元に戻す', async () => {
    await usePlayerStore.getState().playWithQueue(library, 0);
    running = false;
    await usePlayerStore.getState().toggleLoop();
    expect(usePlayerStore.getState().isLooping).toBe(false);
  });

  it('mpv の起動を待つ間に変えたループは、起動してから送る', async () => {
    let start!: () => void;
    starting = new Promise<void>((r) => { start = r; });
    const played = usePlayerStore.getState().playWithQueue(library, 0);
    await usePlayerStore.getState().toggleLoop();
    eventHandlers.get('mpv://loop')?.({ payload: false }); // 起動時の値
    start();
    await played;
    expect(usePlayerStore.getState().isLooping).toBe(true);
    expect(invoke).toHaveBeenCalledWith('set_loop', { enabled: true });
  });

  it('mpv のウィンドウで切り替えたループを表示に反映する', async () => {
    await usePlayerStore.getState().playWithQueue(library, 0);
    eventHandlers.get('mpv://loop')?.({ payload: true });
    expect(usePlayerStore.getState().isLooping).toBe(true);
  });

  it('シャッフルはすぐ反映し、今のキューの外の動画を混ぜない', async () => {
    await usePlayerStore.getState().playWithQueue(library.slice(0, 3), 1);
    usePlayerStore.getState().toggleShuffle();
    expect(usePlayerStore.getState().isShuffle).toBe(true);
    expect(ids()[0]).toBe(2);
    expect(ids().sort()).toEqual([1, 2, 3]);
    usePlayerStore.getState().toggleShuffle();
    expect(usePlayerStore.getState().isShuffle).toBe(false);
    expect(ids()).toEqual([1, 2, 3]);
    expect(usePlayerStore.getState().queueIndex).toBe(1);
  });

  it('再生が始まるのを待つ間に ON にしたシャッフルもキューに反映する', async () => {
    let start!: () => void;
    starting = new Promise<void>((r) => { start = r; });
    const played = usePlayerStore.getState().playWithQueue(library, 2);
    usePlayerStore.getState().toggleShuffle();
    start();
    await played;
    const s = usePlayerStore.getState();
    expect(s.queueIndex).toBe(0);
    expect(s.queue[0].id).toBe(3);
    expect(s.originalQueue).toEqual(library);
  });

  it('全件シャッフル再生のあと OFF にすると元の並びに戻る', async () => {
    await usePlayerStore.getState().playShuffleAll();
    const playing = usePlayerStore.getState().currentVideo!.id;
    usePlayerStore.getState().toggleShuffle();
    const s = usePlayerStore.getState();
    expect(ids()).toEqual([1, 2, 3, 4, 5]);
    expect(s.queue[s.queueIndex].id).toBe(playing);
  });

  it('OFF にしても、外した動画や画像はキューに戻らない', async () => {
    usePlayerStore.setState({ isShuffle: true });
    const image = { ...makeVideo(9), media_type: 'image' as const };
    await usePlayerStore.getState().playWithQueue([...library, image], 0);
    usePlayerStore.getState().removeFromQueue(4);
    usePlayerStore.getState().toggleShuffle();
    expect(ids()).toEqual([1, 2, 3, 5]);
  });
});
