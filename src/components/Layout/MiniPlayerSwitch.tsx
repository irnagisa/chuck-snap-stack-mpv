import { useEffect, useMemo, useRef, type ReactNode } from "react";
import { usePlayerStore } from "../../store/usePlayerStore";
import { useLatestCallback } from "../../hooks/useLatestCallback";
import { MiniPlayer } from "../Player/MiniPlayer";
import { cx } from "../ui";
import styles from "./Layout.module.css";

interface MiniPlayerSwitchProps {
  /** 通常の画面 */
  children: ReactNode;
  /** ミニプレイヤーから通常の画面に戻ったとき */
  onReturn: () => void;
}

/**
 * 通常の画面とミニプレイヤーの切り替え。
 * 作り直すと重いので、ミニプレイヤーの間も通常の画面は捨てずに隠しておく。
 * 窓が縮んでも配置し直さないように元の大きさで固定する (display: none や <Activity> だと、
 * 戻るたびに配置の計算・effect・入場アニメーションがやり直しになる)。
 * 切り替えで App ごと描き直さないように、isMiniPlayer はここで購読する
 */
export function MiniPlayerSwitch({ children, onReturn }: MiniPlayerSwitchProps) {
  const isMiniPlayer = usePlayerStore((s) => s.isMiniPlayer);
  // 切り替えた時点ではまだ窓は縮んでいない (ストアが値を変えたあとで窓を縮める)
  const parkedSize = useMemo(
    () => (isMiniPlayer ? { width: window.innerWidth, height: window.innerHeight } : undefined),
    [isMiniPlayer],
  );

  const handleReturn = useLatestCallback(onReturn);
  const wasMiniRef = useRef(isMiniPlayer);
  useEffect(() => {
    const wasMini = wasMiniRef.current;
    wasMiniRef.current = isMiniPlayer;
    if (wasMini && !isMiniPlayer) handleReturn();
  }, [isMiniPlayer, handleReturn]);

  return (
    <>
      {isMiniPlayer && (
        <div className={styles.shell}>
          <MiniPlayer />
        </div>
      )}
      <div className={cx(styles.shell, isMiniPlayer && styles.parked)} style={parkedSize} inert={isMiniPlayer}>
        {children}
      </div>
    </>
  );
}
