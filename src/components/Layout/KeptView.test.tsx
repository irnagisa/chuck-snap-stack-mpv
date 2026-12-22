import { useEffect } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { KeptView } from './KeptView';

afterEach(cleanup);

describe('KeptView', () => {
  it('初めて開くまで作らず、閉じても捨てずに操作できなくして隠す', () => {
    const mounted = vi.fn();
    const unmounted = vi.fn();
    function Heavy() {
      useEffect(() => {
        mounted();
        return unmounted;
      }, []);
      return <div>heavy</div>;
    }
    const view = (active: boolean) => <KeptView active={active}><Heavy /></KeptView>;

    const { rerender } = render(view(false));
    expect(screen.queryByText('heavy')).toBeNull();

    rerender(view(true));
    const holder = screen.getByText('heavy').parentElement!;
    expect(holder).not.toHaveAttribute('inert');

    rerender(view(false));
    expect(holder).toHaveAttribute('inert');
    rerender(view(true));
    expect(holder).not.toHaveAttribute('inert');
    expect(mounted).toHaveBeenCalledTimes(1);
    expect(unmounted).not.toHaveBeenCalled();
  });
});
