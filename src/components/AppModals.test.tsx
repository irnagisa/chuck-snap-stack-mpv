import { useState } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string, args?: { paths?: string[] }) =>
    Promise.resolve(cmd === 'trash_multiple_video_files' ? args?.paths?.map((p) => [p, true]) : [])),
  convertFileSrc: (p: string) => p,
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string, o?: { count?: number }) => (o?.count === undefined ? key : `${key}:${o.count}`) }),
  initReactI18next: { type: '3rdParty', init: () => {} },
}));

import { useLibraryStore } from '../store/useLibraryStore';
import { useModalStore } from '../store/useModalStore';
import type { Video } from '../types';
import { AppModals } from './AppModals';

const all = [1, 2, 3].map((id) => ({ id, path: `/v/${id}.mp4`, title: `v${id}` }) as Video);

/** App と同じく、選んだ id と表示中の一覧から selectedVideos を作る */
function Harness() {
  const [ids, setIds] = useState(new Set([1, 2]));
  const videos = useLibraryStore((s) => s.videos);
  return (
    <>
      <button onClick={() => setIds((prev) => new Set([...prev, 3]))}>check 3</button>
      <output>{[...ids].join(',')}</output>
      <AppModals
        selectedVideoIds={ids}
        selectedVideos={videos.filter((v) => ids.has(v.id))}
        onClearSelection={() => setIds(new Set())}
      />
    </>
  );
}

beforeEach(() => {
  useModalStore.getState().closeAll();
  useLibraryStore.setState({
    videos: all,
    // 本物と同じく、終わった時点で一覧から消えている
    removeMultiple: async (removed: number[]) =>
      useLibraryStore.setState((s) => ({ videos: s.videos.filter((v) => !removed.includes(v.id)) })),
    // 絞り込みに合わなくなって一覧から消える場合
    renameVideoFile: async (id: number) =>
      useLibraryStore.setState((s) => ({ videos: s.videos.filter((v) => v.id !== id) })),
  });
});
afterEach(cleanup);

it.each(['bulkDelete.removeFromLibrary', 'bulkDelete.moveToTrash'])(
  '一括削除 (%s) のあとに別のカードを選んでも削除モーダルは出ない',
  async (label) => {
    render(<Harness />);
    act(() => useModalStore.getState().openBulkModal('delete'));
    fireEvent.click(await screen.findByText(label));

    await waitFor(() => expect(useLibraryStore.getState().videos).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    fireEvent.click(screen.getByText('check 3'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(useModalStore.getState().bulkModal).toBeNull();
    // 消した動画の選択も残らない
    expect(screen.getByRole('status')).toHaveTextContent(/^3$/);
  },
);

it('一括リネームで一覧から消えても、結果を見て閉じるまでモーダルが残る', async () => {
  render(<Harness />);
  act(() => useModalStore.getState().openBulkModal('rename'));
  fireEvent.click(await screen.findByRole('radio', { name: 'bulkRename.modePrefix' }));
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'x_' } });
  fireEvent.click(screen.getByRole('button', { name: 'bulkRename.rename:2' }));

  fireEvent.click(await screen.findByRole('button', { name: 'bulkRename.close' }));
  await waitFor(() => expect(useModalStore.getState().bulkModal).toBeNull());
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
});
