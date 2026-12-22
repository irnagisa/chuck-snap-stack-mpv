import { invoke } from "@tauri-apps/api/core";
import type { DuplicateGroups } from "./storageTypes";

/** 最後に始めた確認の番号。画面を再読み込みしても前より大きくなるよう、時刻から始める */
let lastScanId = 0;

/** 重複を探す。続けて呼ぶと、前の確認は途中で止まってエラーになる */
export function findDuplicates(dir: string): Promise<DuplicateGroups> {
  lastScanId = Math.max(lastScanId + 1, Date.now());
  return invoke<DuplicateGroups>("get_duplicate_groups", { dir: dir || null, scanId: lastScanId });
}

/** 走っている重複の確認を止める (このあとに始める確認には影響しない) */
export function cancelDuplicateScan(): void {
  invoke("cancel_duplicate_scan", { scanId: lastScanId }).catch((e: unknown) =>
    console.debug("[duplicateScan] cancel_duplicate_scan:", e),
  );
}
