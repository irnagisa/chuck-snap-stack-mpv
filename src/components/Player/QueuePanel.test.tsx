import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(() => Promise.resolve()), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

import { usePlayerStore } from '../../store/usePlayerStore';
import { useModalStore } from '../../store/useModalStore';
import type { Video } from '../../types';
import { QueuePanel } from './QueuePanel';

const queue = Array.from({ length: 3000 }, (_, i) => ({ id: i + 1, path: `/v/${i}.mp4`, title: `v${i}` }) as Video);
const jumpToQueue = vi.fn(() => Promise.resolve());
const removeFromQueue = vi.fn();

beforeEach(() => {
  // jsdom は配置を計算しないので、一覧の高さを決めておく
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(480);
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(280);
  usePlayerStore.setState({ queue, queueIndex: 1, jumpToQueue, removeFromQueue });
  useModalStore.setState({ showQueuePanel: true });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  jumpToQueue.mockClear();
  removeFromQueue.mockClear();
});

describe('QueuePanel', () => {
  it('見えている行だけを描画し、再生中の行に印を付ける', () => {
    render(<QueuePanel />);
    const rows = screen.getAllByRole('listitem');
    expect(rows.length).toBeGreaterThan(5);
    expect(rows.length).toBeLessThan(40);
    expect(rows[1]).toHaveAttribute('aria-current', 'true');
    expect(rows[1]).toHaveAttribute('aria-setsize', '3000');
  });

  it('行を押すとその動画へ移り、削除ボタンでは移らない', () => {
    render(<QueuePanel />);
    fireEvent.click(screen.getByText('v3'));
    expect(jumpToQueue).toHaveBeenCalledWith(3);
    fireEvent.click(screen.getAllByRole('listitem')[0].querySelector('button')!);
    expect(removeFromQueue).toHaveBeenCalledWith(1);
    expect(jumpToQueue).toHaveBeenCalledTimes(1);
  });
});
