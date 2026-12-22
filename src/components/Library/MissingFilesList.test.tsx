import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MissingFilesList, type MissingVideo } from './MissingFilesList';

const items: MissingVideo[] = Array.from({ length: 3000 }, (_, i) => ({
  id: i + 1, path: `/v/${i}.mp4`, title: `v${i}`, reason: i % 2 ? 'empty' : 'missing',
}));

beforeEach(() => {
  // jsdom は配置を計算しないので、一覧の高さを決めておく
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(540);
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(600);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it('見えている行だけを描画し、行ごとに選択を切り替えられる', () => {
  const onToggle = vi.fn();
  render(<MissingFilesList items={items} selected={new Set([1])} onToggle={onToggle} />);
  const boxes = screen.getAllByRole('checkbox');
  expect(boxes.length).toBeGreaterThan(5);
  expect(boxes.length).toBeLessThan(40);
  expect(boxes[0]).toBeChecked();
  expect(boxes[1]).not.toBeChecked();

  fireEvent.click(boxes[2]);
  expect(onToggle).toHaveBeenCalledExactlyOnceWith(3);
});
