import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { renderHook } from '@testing-library/react';

const setSearch = vi.fn(async (q: string) => {
  state.filterSearch = q;
});
const state = { filterSearch: '', setSearch };
vi.mock('../store/useLibraryStore', () => ({
  useLibraryStore: { getState: () => state },
}));

import { useDebouncedSearch, SEARCH_DEBOUNCE_MS } from './useDebouncedSearch';

describe('useDebouncedSearch', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    setSearch.mockClear();
    state.filterSearch = '';
  });
  afterEach(() => vi.useRealTimers());

  it('打つのが止まってから 1 回だけ検索する', () => {
    const { rerender } = renderHook(({ q }) => useDebouncedSearch(q, false), { initialProps: { q: 'n' } });
    vi.advanceTimersByTime(100);
    rerender({ q: 'ne' });
    vi.advanceTimersByTime(100);
    rerender({ q: 'nek' });
    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS - 1);
    expect(setSearch).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(setSearch).toHaveBeenCalledTimes(1);
    expect(setSearch).toHaveBeenCalledWith('nek');
  });

  it('IME で変換している間は検索せず、確定してから待ち始める', () => {
    const { rerender } = renderHook(({ q, c }) => useDebouncedSearch(q, c), {
      initialProps: { q: 'ねこ', c: true },
    });
    vi.advanceTimersByTime(2000);
    expect(setSearch).not.toHaveBeenCalled();
    rerender({ q: '猫', c: false });
    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS);
    expect(setSearch).toHaveBeenCalledTimes(1);
    expect(setSearch).toHaveBeenCalledWith('猫');
  });

  it('今の検索語と同じなら検索しない (開き直したときにページ送りを保つ)', () => {
    state.filterSearch = '猫';
    renderHook(() => useDebouncedSearch('猫', false));
    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS * 2);
    expect(setSearch).not.toHaveBeenCalled();
  });
});
