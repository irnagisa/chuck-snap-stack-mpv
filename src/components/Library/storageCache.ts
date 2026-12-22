// ストレージ整理画面の前回の集計。開いた直後に出しておき、集計し直した結果で差し替える (表示のズレを減らす)

/** 形を変えたら上げる (古い形のキャッシュは読まない) */
const CACHE_VERSION = 1;

interface Entry<T> {
  v: number;
  data: T;
}

/** localStorage に取っておいた前回の結果。無い・読めない・古い形なら null */
export function readStorageCache<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return null;
    const entry = JSON.parse(raw) as Entry<T>;
    return entry?.v === CACHE_VERSION ? entry.data : null;
  } catch {
    return null;
  }
}

export function writeStorageCache<T>(key: string, data: T): void {
  try {
    localStorage.setItem(key, JSON.stringify({ v: CACHE_VERSION, data } satisfies Entry<T>));
  } catch {
    // 保存できなくても次回の表示が遅れるだけ
  }
}

export const OVERVIEW_CACHE_KEY = "storage.overview";
export const DUPLICATES_CACHE_KEY = "storage.duplicates";
export const LEFTOVERS_CACHE_KEY = "storage.leftovers";
