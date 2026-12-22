import { useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { cx, motionPresets } from "../ui";
import styles from "./Layout.module.css";

interface KeptViewProps {
  /** 表示しているか */
  active: boolean;
  children: ReactNode;
}

/**
 * 作り直すと重い画面を、一度開いたあとは捨てずに隠しておく (スクロール位置なども残る)。
 * 初めて開くまでは作らない。隠し方は MiniPlayerSwitch と同じ
 */
export function KeptView({ active, children }: KeptViewProps) {
  const [opened, setOpened] = useState(active);
  if (active && !opened) setOpened(true);
  if (!opened) return null;

  return (
    <motion.div className={cx(styles.fill, !active && styles.parked)} inert={!active} {...motionPresets.viewEnter}>
      {children}
    </motion.div>
  );
}
