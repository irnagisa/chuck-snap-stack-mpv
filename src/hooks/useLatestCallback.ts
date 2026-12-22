import { useCallback, useLayoutEffect, useRef } from "react";

/**
 * 参照が変わらない関数を返し、呼ばれたときは最新の描画の `fn` を実行する。
 * memo した子に渡すイベントハンドラで、毎回の描画で子が描き直されないようにするためのもの。
 * 描画中には呼ばないこと (イベントハンドラ・effect から呼ぶ)。
 */
export function useLatestCallback<A extends unknown[], R>(fn: (...args: A) => R): (...args: A) => R {
  const ref = useRef(fn);
  useLayoutEffect(() => {
    ref.current = fn;
  });
  return useCallback((...args: A) => ref.current(...args), []);
}
