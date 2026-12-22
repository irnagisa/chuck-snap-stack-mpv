import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string) => Promise.resolve(cmd === 'get_file_sizes' ? [null, 0, 100] : [])),
  convertFileSrc: (p: string) => p,
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string, o?: { count?: number }) => (o?.count === undefined ? key : `${key}:${o.count}`) }),
  initReactI18next: { type: '3rdParty', init: () => {} },
}));

import { useLibraryStore } from '../../store/useLibraryStore';
import type { Video } from '../../types';
import { MissingFilesModal } from './MissingFilesModal';

const videos = [1, 2, 3].map((id) => ({ id, path: `/v/${id}.mp4`, title: `v${id}` }) as Video);
const removeMultiple = vi.fn((_ids: number[]) => Promise.resolve());

beforeEach(() => {
  removeMultiple.mockClear();
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(540);
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(600);
  useLibraryStore.setState({ fetchAllForShuffle: () => Promise.resolve(videos), removeMultiple });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it('最初は何も選ばず、選んだものだけを確認してから除外する', async () => {
  render(<MissingFilesModal onClose={() => {}} />);
  const boxes = await screen.findAllByRole('checkbox');
  expect(boxes).toHaveLength(2);
  boxes.forEach((box) => expect(box).not.toBeChecked());
  expect(screen.getByRole('button', { name: 'missingFiles.removeSelected:0' })).toBeDisabled();

  fireEvent.click(boxes[1]);
  const remove = screen.getByRole('button', { name: 'missingFiles.removeSelected:1' });
  fireEvent.click(remove);
  const confirm = await screen.findByRole('alertdialog');
  expect(within(confirm).getByText('missingFiles.confirmTitle:1')).toBeInTheDocument();
  expect(removeMultiple).not.toHaveBeenCalled();

  // やめたら何も消さず、選択は残る
  fireEvent.click(within(confirm).getByRole('button', { name: 'confirm.cancel' }));
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  expect(removeMultiple).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole('button', { name: 'missingFiles.removeSelected:1' }));
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'missingFiles.confirmRemove' }));
  await waitFor(() => expect(removeMultiple).toHaveBeenCalledExactlyOnceWith([2]));
  await waitFor(() => expect(screen.queryByText('v2')).toBeNull());
  expect(screen.getByText('v1')).toBeInTheDocument();
});
