/** 進み具合を画面に出す間隔 */
const PROGRESS_INTERVAL_MS = 250;

/**
 * 進み具合の通知を間引く。1 件終わるごとに画面を描き直さないため。
 * 最初と最後 (done === total) は必ず通す
 */
export function throttleProgress(
  report: (done: number, total: number) => void,
  intervalMs = PROGRESS_INTERVAL_MS,
): (done: number, total: number) => void {
  let last = -Infinity;
  return (done, total) => {
    const now = Date.now();
    if (done < total && now - last < intervalMs) return;
    last = now;
    report(done, total);
  };
}
