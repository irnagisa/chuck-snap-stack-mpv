import { startTransition, useEffect, useState } from "react";
import type { StoreApi } from "zustand";

/**
 * ストアの値を、急がない更新 (transition) として購読する。
 * zustand の普通の購読は必ずその場で描画を終わらせるので、広い範囲を描き直す値に使うと、
 * 押したボタンの反応 (再生バーの動画名など) まで一緒に待たされる。
 * `selector` は同じ状態に同じ参照を返すこと。描画のたびに別の関数でもよい (最初のものを使い続ける)
 */
export function useTransitionStore<S, T>(store: Pick<StoreApi<S>, "getState" | "subscribe">, selector: (state: S) => T): T {
  const [select] = useState(() => selector);
  const [value, setValue] = useState<T>(() => select(store.getState()));
  useEffect(() => {
    let last = select(store.getState());
    const update = (next: T) => startTransition(() => setValue(() => next));
    // 描画してから購読するまでの間に変わっていた分
    update(last);
    return store.subscribe((state) => {
      const next = select(state);
      if (Object.is(next, last)) return;
      last = next;
      update(next);
    });
  }, [store, select]);
  return value;
}
