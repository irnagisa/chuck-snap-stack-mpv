import { useCallback, useState, useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from "react-i18next";
import { useLibraryStore } from '../../store/useLibraryStore';
import { Check, LoaderCircle } from "lucide-react";
import { Button, ConfirmDialog, Dialog, useDialogClose } from "../ui";
import { MissingFilesList, type MissingVideo } from "./MissingFilesList";
import styles from "./LibraryModal.module.css";

interface Props {
  onClose: () => void;
}

export function MissingFilesModal({ onClose }: Props) {
  const { t } = useTranslation();
  const { fetchAllForShuffle, removeMultiple } = useLibraryStore();
  const [loading, setLoading] = useState(true);
  const [items, setItems] = useState<MissingVideo[]>([]);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [removing, setRemoving] = useState(false);
  const [done, setDone] = useState(false);
  const [confirming, setConfirming] = useState(false);
  // 確認ダイアログに出す件数。除外して選択が空になっても、閉じるアニメーションの間は変えない
  const [confirmCount, setConfirmCount] = useState(0);
  const dialog = useDialogClose(onClose, { locked: removing });

  useEffect(() => {
    detect();
  }, []);

  const detect = async () => {
    setLoading(true);
    setDone(false);
    try {
      const allVideos = await fetchAllForShuffle({ collapseGroups: false });
      const paths = allVideos.map((v) => v.path);
      const sizes: (number | null)[] = await invoke('get_file_sizes', { paths });

      const missing: MissingVideo[] = [];
      for (let i = 0; i < allVideos.length; i++) {
        const v = allVideos[i];
        const size = sizes[i];
        if (size === null) {
          missing.push({ id: v.id, path: v.path, title: v.title, reason: 'missing' });
        } else if (size === 0) {
          missing.push({ id: v.id, path: v.path, title: v.title, reason: 'empty' });
        }
      }
      setItems(missing);
      // ドライブを外しているだけのこともあるので、消すものは自分で選んでもらう
      setSelected(new Set());
    } finally {
      setLoading(false);
    }
  };

  const toggleAll = () => {
    if (selected.size === items.length) {
      setSelected(new Set());
    } else {
      setSelected(new Set(items.map((m) => m.id)));
    }
  };

  const toggleItem = useCallback((id: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const askRemove = () => {
    setConfirmCount(selected.size);
    setConfirming(true);
  };

  const handleRemove = async () => {
    if (selected.size === 0) return;
    setRemoving(true);
    try {
      await removeMultiple(Array.from(selected));
      setItems((prev) => prev.filter((m) => !selected.has(m.id)));
      setSelected(new Set());
      setDone(true);
    } finally {
      setRemoving(false);
    }
  };

  const missingCount = items.filter((m) => m.reason === 'missing').length;
  const emptyCount = items.filter((m) => m.reason === 'empty').length;
  const selectedCount = selected.size;

  return (
    <Dialog
      {...dialog.props}
      size="lg"
      title={t('missingFiles.title')}
      closeLabel={t('confirm.close')}
      footer={
        <>
          <Button variant="ghost" size="xs" className={styles.footerLead} onClick={detect} disabled={loading || removing}>
            {t('missingFiles.redetect')}
          </Button>
          <Button variant="secondary" onClick={() => dialog.close()}>
            {t('missingFiles.close')}
          </Button>
          {items.length > 0 && (
            <Button variant="danger" disabled={selected.size === 0 || removing} onClick={askRemove}>
              {removing ? t('missingFiles.processing') : t('missingFiles.removeSelected', { count: selectedCount })}
            </Button>
          )}
        </>
      }
    >
      {loading ? (
        <div className={styles.status}>
          <LoaderCircle className={styles.spinner} aria-hidden />
          {t('missingFiles.loading')}
        </div>
      ) : items.length === 0 ? (
        <div className={styles.status}>
          <span className={styles.statusIcon}>
            <Check aria-hidden />
          </span>
          {done ? t('missingFiles.removed') : t('missingFiles.empty')}
        </div>
      ) : (
        <div className={styles.stack}>
          <div className={styles.spaceBetween}>
            <div className={styles.row}>
              {missingCount > 0 && (
                <span className={styles.badge} data-tone="danger">
                  {t('missingFiles.missingCount', { count: missingCount })}
                </span>
              )}
              {emptyCount > 0 && (
                <span className={styles.badge} data-tone="warning">
                  {t('missingFiles.emptyCount', { count: emptyCount })}
                </span>
              )}
            </div>
            <Button variant="soft" size="xs" onClick={toggleAll}>
              {selected.size === items.length ? t('missingFiles.deselectAll') : t('missingFiles.selectAll')}
            </Button>
          </div>

          <MissingFilesList items={items} selected={selected} onToggle={toggleItem} />
        </div>
      )}

      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={t('missingFiles.confirmTitle', { count: confirmCount })}
        description={t('missingFiles.confirmDescription')}
        confirmLabel={t('missingFiles.confirmRemove')}
        cancelLabel={t('confirm.cancel')}
        onConfirm={handleRemove}
        danger
      />
    </Dialog>
  );
}
