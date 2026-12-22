import { useEffect } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(() => Promise.resolve()), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock('../Player/MiniPlayer', () => ({ MiniPlayer: () => <div>mini</div> }));

import { usePlayerStore } from '../../store/usePlayerStore';
import { MiniPlayerSwitch } from './MiniPlayerSwitch';

const setMini = (isMiniPlayer: boolean) => act(() => usePlayerStore.setState({ isMiniPlayer }));

beforeEach(() => usePlayerStore.setState({ isMiniPlayer: false }));
afterEach(cleanup);

describe('MiniPlayerSwitch', () => {
  it('ミニプレイヤーの間も通常の画面を作り直さず、元の大きさで操作できなくして隠す', () => {
    const rendered = vi.fn();
    const mounted = vi.fn();
    const unmounted = vi.fn();
    function Full() {
      rendered();
      useEffect(() => {
        mounted();
        return unmounted;
      }, []);
      return <div>full</div>;
    }
    const onReturn = vi.fn();
    render(<MiniPlayerSwitch onReturn={onReturn}><Full /></MiniPlayerSwitch>);
    const holder = screen.getByText('full').parentElement!;

    setMini(true);
    expect(screen.getByText('mini')).toBeInTheDocument();
    expect(holder).toHaveAttribute('inert');
    expect(holder.style.width).toBe(`${window.innerWidth}px`);
    expect(onReturn).not.toHaveBeenCalled();

    setMini(false);
    expect(screen.queryByText('mini')).toBeNull();
    expect(holder).not.toHaveAttribute('inert');
    expect(holder.style.width).toBe('');
    expect(onReturn).toHaveBeenCalledTimes(1);
    expect(rendered).toHaveBeenCalledTimes(1);
    expect(mounted).toHaveBeenCalledTimes(1);
    expect(unmounted).not.toHaveBeenCalled();
  });
});
