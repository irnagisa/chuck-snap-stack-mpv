import { useEffect } from "react";
import { useLibraryStore } from "../store/useLibraryStore";

/** 打つのが止まってから検索するまでの時間 */
export const SEARCH_DEBOUNCE_MS = 250;

/**
 * 検索欄の入力を、打つのが止まってから検索語にする。
 * - IME で変換している間 (`composing`) は検索しない。確定してから待ち始める
 *   (変換前の「ねこ」と確定後の「猫」で 2 回検索して一覧が入れ替わらないように)
 * - 今の検索語と同じなら何もしない (画面を開き直したときに読み直してページ送りが 1 に戻らないように)
 */
export function useDebouncedSearch(input: string, composing: boolean) {
  useEffect(() => {
    if (composing) return;
    const timer = setTimeout(() => {
      const store = useLibraryStore.getState();
      if (input !== store.filterSearch) void store.setSearch(input);
    }, SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [input, composing]);
}
