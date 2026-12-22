import { describe, it, expect, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: (p: string) => `asset://${p}` }));
vi.mock("../../store/usePlayerStore", () => ({ usePlayerStore: { getState: () => ({ play: vi.fn() }) } }));

import "../../i18n";
import { DuplicatePreviewDialog } from "./DuplicatePreviewDialog";
import type { CleanupItem, DuplicateGroup } from "./storageTypes";

const item = (id: number): CleanupItem => ({
  id,
  path: `/v/${id}.mp4`,
  title: `動画${id}`,
  thumbnail: null,
  fileSize: 100,
  mediaType: "video",
  rating: 0,
  watchCount: 0,
  createdAt: "2024-01-01",
  lastSeenAt: null,
  duration: 10,
  categoryId: null,
});
const group: DuplicateGroup = { exact: true, keepId: 1, reclaimableBytes: 100, items: [item(1), item(2)] };

const setup = (selected: number[] = []) => {
  const onToggle = vi.fn();
  render(
    <DuplicatePreviewDialog group={group} initialId={2} selected={new Set(selected)} onToggle={onToggle} disabled={false} onClose={vi.fn()} />,
  );
  return onToggle;
};
const video = () => document.querySelector("video");

describe("DuplicatePreviewDialog", () => {
  it("押したファイルの実物を出し、グループの中で切り替えられる", () => {
    setup();
    expect(video()?.getAttribute("src")).toBe("asset:///v/2.mp4");
    expect(screen.getByRole("button", { name: "次のファイル" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "前のファイル" }));
    expect(video()?.getAttribute("src")).toBe("asset:///v/1.mp4");
  });

  it("選択でき、残りが 1 つのファイルは選べない", () => {
    const onToggle = setup([1]);
    expect(screen.getByRole("checkbox")).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "前のファイル" }));
    fireEvent.click(screen.getByRole("checkbox"));
    expect(onToggle).toHaveBeenCalledWith(1, false);
  });

  it("再生できない形式なら mpv での再生を案内する", () => {
    setup();
    fireEvent.error(video()!);
    expect(video()).toBeNull();
    expect(screen.getByRole("button", { name: "mpv で再生" })).toBeInTheDocument();
  });
});
