import { describe, expect, it } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import { create } from 'zustand';
import { useTransitionStore } from './useTransitionStore';

describe('useTransitionStore', () => {
  it('選んだ値が変わったときだけ追従する', () => {
    const store = create(() => ({ a: 1, b: 1 }));
    let renders = 0;
    const { result } = renderHook(() => {
      renders++;
      return useTransitionStore(store, (s) => s.a);
    });
    const before = renders;
    act(() => store.setState({ b: 2 }));
    expect(renders).toBe(before);
    act(() => store.setState({ a: 5 }));
    expect(result.current).toBe(5);
  });
});
