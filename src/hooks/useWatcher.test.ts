import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { renderHook } from '@testing-library/react';

const handlers = new Map<string, (e: { payload: unknown }) => void>();
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, cb: (e: { payload: unknown }) => void) => {
    handlers.set(name, cb);
    return Promise.resolve(() => handlers.delete(name));
  }),
}));

type Batch = { creates: { path: string; title: string }[] };
const order: string[] = [];
const batchWatcherUpdate = vi.fn(async (_batch: Batch) => {
  order.push('batch:start');
  await new Promise((r) => setTimeout(r, 100));
  order.push('batch:end');
});
const handleDirRenamed = vi.fn(async (oldDir: string, newDir: string) => {
  order.push(`dir:${oldDir}->${newDir}`);
});
vi.mock('../store/useLibraryStore', () => ({
  useLibraryStore: { getState: () => ({ batchWatcherUpdate, handleDirRenamed }) },
}));
vi.mock('../store/useToastStore', () => ({ toast: { info: vi.fn(), error: vi.fn() } }));

import { useWatcher } from './useWatcher';

function created(path: string) {
  handlers.get('video-file-created')?.({ payload: { path, title: path } });
}

describe('useWatcher', () => {
  let unmount: () => void;

  beforeEach(async () => {
    vi.useFakeTimers();
    batchWatcherUpdate.mockClear();
    handleDirRenamed.mockClear();
    order.length = 0;
    ({ unmount } = renderHook(() => useWatcher()));
    // listen の登録 (async) を終わらせる
    await vi.advanceTimersByTimeAsync(0);
  });

  afterEach(() => {
    unmount();
    vi.useRealTimers();
  });

  it('イベントが止まってから少し待ってまとめて反映する', async () => {
    created('/w/a.mp4');
    created('/w/b.mp4');
    await vi.advanceTimersByTimeAsync(499);
    expect(batchWatcherUpdate).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(batchWatcherUpdate).toHaveBeenCalledTimes(1);
    expect(batchWatcherUpdate.mock.calls[0]![0]).toMatchObject({
      creates: [{ path: '/w/a.mp4' }, { path: '/w/b.mp4' }],
    });
  });

  it('イベントが途切れなくても、最初のイベントから 3 秒で一度反映する', async () => {
    for (let i = 0; i < 15; i++) {
      created(`/w/${i}.mp4`);
      await vi.advanceTimersByTimeAsync(200);
    }
    // 3 秒たった時点 (15 件目の直後) で 1 回目が出ている
    expect(batchWatcherUpdate).toHaveBeenCalledTimes(1);
    expect(batchWatcherUpdate.mock.calls[0]![0].creates).toHaveLength(15);

    created('/w/late.mp4');
    await vi.advanceTimersByTimeAsync(500);
    expect(batchWatcherUpdate).toHaveBeenCalledTimes(2);
    expect(batchWatcherUpdate.mock.calls[1]![0].creates).toEqual([{ path: '/w/late.mp4', title: '/w/late.mp4' }]);
  });

  it('フォルダの名前の変更は、それまでのファイルの変更を反映し終えてから付け替える', async () => {
    handlers.get('video-file-renamed')?.({ payload: { old_path: '/w/m.mp4', new_path: '/w/sub/m.mp4', title: 'm' } });
    handlers.get('video-dir-renamed')?.({ payload: { old_dir: '/w/sub', new_dir: '/w/sub2' } });
    // 待たずにすぐ反映が始まる
    await vi.advanceTimersByTimeAsync(0);
    expect(batchWatcherUpdate).toHaveBeenCalledTimes(1);
    expect(handleDirRenamed).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(100);
    expect(order).toEqual(['batch:start', 'batch:end', 'dir:/w/sub->/w/sub2']);
  });
});
