import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { renderHook } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(() => Promise.resolve()) }));

import { invoke } from '@tauri-apps/api/core';
import { useKeyboardShortcuts } from './useKeyboardShortcuts';
import { usePlayerStore } from '../store/usePlayerStore';
import type { Video } from '../types';

function press(init: KeyboardEventInit, target: EventTarget = window) {
  target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));
}

describe('useKeyboardShortcuts', () => {
  let unmount: () => void;

  beforeEach(() => {
    vi.mocked(invoke).mockClear();
    usePlayerStore.setState({ currentVideo: { id: 1 } as Video });
    ({ unmount } = renderHook(() => useKeyboardShortcuts()));
  });

  afterEach(() => {
    unmount();
    usePlayerStore.setState({ currentVideo: null });
  });

  it('割り当てたキーだけを押すと操作する', () => {
    press({ key: 'f' });
    expect(invoke).toHaveBeenCalledWith('toggle_fullscreen');
  });

  it.each([
    ['Cmd', { metaKey: true }],
    ['Ctrl', { ctrlKey: true }],
    ['Option', { altKey: true }],
  ])('%s と一緒に押したときは操作しない', (_, mods) => {
    press({ key: 'f', ...mods });
    press({ key: 'ArrowRight', ...mods });
    expect(invoke).not.toHaveBeenCalled();
  });

  it('IME の変換中は操作しない', () => {
    press({ key: ' ', isComposing: true });
    expect(invoke).not.toHaveBeenCalled();
  });

  it('入力欄では操作しない', () => {
    const input = document.createElement('input');
    document.body.appendChild(input);
    press({ key: 'f' }, input);
    expect(invoke).not.toHaveBeenCalled();
    input.remove();
  });

  it('ダイアログが閉じるのに使った Esc では、ほかの画面を閉じない', () => {
    unmount();
    const onEscape = vi.fn();
    ({ unmount } = renderHook(() => useKeyboardShortcuts({ onEscape })));

    const handledByDialog = (e: Event) => e.preventDefault();
    document.addEventListener('keydown', handledByDialog, { capture: true });
    press({ key: 'Escape' }, document.body);
    document.removeEventListener('keydown', handledByDialog, { capture: true });
    expect(onEscape).not.toHaveBeenCalled();

    press({ key: 'Escape' }, document.body);
    expect(onEscape).toHaveBeenCalledTimes(1);
  });
});
