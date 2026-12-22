import { memo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Checkbox } from "../ui";
import styles from "./LibraryModal.module.css";

export interface MissingVideo {
  id: number;
  path: string;
  title: string | null;
  reason: "missing" | "empty";
}

/** 1 行の高さ (px)。名前 18 + パス 16.5 + 間 2 + 上下の余白 16 + 区切り線 1 */
const ROW_HEIGHT = 54;

interface RowProps {
  item: MissingVideo;
  /** 一覧の中での縦の位置 (px) */
  top: number;
  selected: boolean;
  onToggle: (id: number) => void;
}

const MissingFileRow = memo(function MissingFileRow({ item, top, selected, onToggle }: RowProps) {
  const { t } = useTranslation();
  return (
    <label
      className={styles.panelRow}
      data-virtual=""
      style={{ top, height: ROW_HEIGHT }}
      data-tone="danger"
      data-selected={selected || undefined}
    >
      <Checkbox checked={selected} onCheckedChange={() => onToggle(item.id)} />
      <span className={styles.fileText}>
        <span className={styles.fileName}>{item.title ?? item.path.split("/").pop()}</span>
        <span className={styles.filePath}>{item.path}</span>
      </span>
      <span className={styles.badge} data-tone={item.reason === "missing" ? "danger" : "warning"}>
        {item.reason === "missing" ? t("missingFiles.badgeMissing") : t("missingFiles.badgeEmpty")}
      </span>
    </label>
  );
});

interface ListProps {
  items: MissingVideo[];
  selected: Set<number>;
  /** 行の memo を保つため、参照を変えないこと */
  onToggle: (id: number) => void;
}

/** 見つからないファイルの一覧。ドライブを外すと何千件にもなるので、見えている行だけを描画する */
export function MissingFilesList({ items, selected, onToggle }: ListProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 5,
  });

  return (
    <div className={styles.panel}>
      <div ref={scrollRef} className={styles.panelScroller}>
        <div className={styles.panelRows} style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map(({ index, start }) => {
            const item = items[index];
            return (
              <MissingFileRow
                key={item.id}
                item={item}
                top={start}
                selected={selected.has(item.id)}
                onToggle={onToggle}
              />
            );
          })}
        </div>
      </div>
    </div>
  );
}
