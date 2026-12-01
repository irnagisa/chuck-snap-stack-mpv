import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, act } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
// 文言はキーのまま出して、言語に左右されないようにする
vi.mock(import('react-i18next'), async (importOriginal) => ({
  ...(await importOriginal()),
  useTranslation: (() => ({ t: (key: string) => key })) as never,
}));

import { invoke } from '@tauri-apps/api/core';
import { VideoOrganizerPanel } from './VideoOrganizerPanel';
import { useTagStore } from '../../store/useTagStore';
import { useLibraryStore } from '../../store/useLibraryStore';
import type { Category, Tag, Video } from '../../types';

const video: Video = {
  id: 10, path: '/media/a.mp4', title: 'a', duration: 60, thumbnail: null, watched_at: null,
  progress: 0, rating: 0, category_id: null, has_audio: 1, watch_count: 0,
  created_at: '2024-01-01', media_type: 'video', source_url: null, status: 'active', source_type: 'import',
};
const movie: Category = { id: 1, name: 'Movie', color: '#6366f1', parent_id: null, icon: null, created_at: '2024-01-01' };
const funny: Tag = { id: 2, name: 'Funny', color: '#6366f1', icon: null, tag_category_id: null, created_at: '2024-01-01' };

/**
 * ブラウザでのクリックを、押してから離すまで holdMs かけて再現する。
 * mousedown が止められていなければ、ブラウザは押した時点で入力欄のフォーカスを外す。
 * 離すまでの間にタイマーが進み、離したときに行がまだあれば click が届く。
 */
async function slowClick(target: HTMLElement, holdMs: number) {
  const notPrevented = fireEvent.mouseDown(target);
  if (notPrevented) act(() => (document.activeElement as HTMLElement | null)?.blur());
  await act(async () => { await vi.advanceTimersByTimeAsync(holdMs); });
  if (!target.isConnected) return;
  fireEvent.mouseUp(target);
  fireEvent.click(target);
}

describe('VideoOrganizerPanel', () => {
  const mockInvoke = vi.mocked(invoke);

  beforeEach(() => {
    vi.useFakeTimers();
    mockInvoke.mockReset();
    mockInvoke.mockImplementation(((cmd: string) =>
      Promise.resolve(cmd.startsWith('db_fetch') ? [] : undefined)) as never);
    useTagStore.setState({ tags: [funny], categories: [movie], videoTags: { 10: [] } });
    useLibraryStore.setState({ videos: [video], filterCategoryId: null, watchDirs: [] });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('picks a category even when the button is held longer than the menu close delay', async () => {
    render(<VideoOrganizerPanel video={video} />);
    const input = screen.getByLabelText('detail.categoryPick');
    act(() => input.focus());
    await slowClick(screen.getByRole('option', { name: /Movie/ }), 400);

    expect(mockInvoke).toHaveBeenCalledWith('db_set_video_category', { videoId: 10, categoryId: 1 });
    expect(screen.queryByRole('listbox')).toBeNull();
    // 一覧全体は読み直さず、この 1 件だけを書き換える
    expect(useLibraryStore.getState().videos[0].category_id).toBe(1);
    expect(mockInvoke).not.toHaveBeenCalledWith('db_fetch_videos', expect.anything());
  });

  it('picks a tag even when the button is held longer than the menu close delay', async () => {
    render(<VideoOrganizerPanel video={video} />);
    const input = screen.getByPlaceholderText('detail.tagSearchPlaceholder');
    act(() => input.focus());
    await slowClick(screen.getByRole('option', { name: /Funny/ }), 400);

    expect(mockInvoke).toHaveBeenCalledWith('db_add_tag_to_video', { videoId: 10, tagId: 2 });
    expect(useTagStore.getState().videoTags[10].map((t) => t.id)).toEqual([2]);
    await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('shows the category before the DB write finishes and undoes it when the write fails', async () => {
    let fail!: (e: Error) => void;
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === 'db_set_video_category'
        ? new Promise((_, rej) => { fail = rej; })
        : Promise.resolve(cmd.startsWith('db_fetch') ? [] : undefined)) as never);
    render(<VideoOrganizerPanel video={video} />);
    act(() => screen.getByLabelText('detail.categoryPick').focus());
    await slowClick(screen.getByRole('option', { name: /Movie/ }), 50);

    // 書き込みを待たずに出ている
    expect(screen.getByText('Movie')).toBeInTheDocument();
    expect(useLibraryStore.getState().videos[0].category_id).toBe(1);

    await act(async () => { fail(new Error('locked')); });
    expect(screen.queryByText('Movie')).toBeNull();
    expect(useLibraryStore.getState().videos[0].category_id).toBeNull();
  });
});
