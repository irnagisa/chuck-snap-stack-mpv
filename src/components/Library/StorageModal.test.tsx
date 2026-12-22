import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: (p: string) => p }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), emit: vi.fn() }));
/** 描き直した行を数える */
const drawn = vi.hoisted(() => ({ paths: [] as string[] }));
vi.mock("./MediaThumb", () => ({
  ThumbImage: ({ src }: { src: string }) => {
    drawn.paths.push(src);
    return null;
  },
}));

import "../../i18n";
import { StorageModal } from "./StorageModal";
import type { CleanupItem, DuplicateGroups } from "./storageTypes";

const item = (id: number): CleanupItem => ({
  id,
  path: `/v/${id}.mp4`,
  title: `動画${id}`,
  thumbnail: `/t/${id}.webp`,
  fileSize: 100,
  mediaType: "video",
  rating: 0,
  watchCount: 0,
  createdAt: "2024-01-01",
  lastSeenAt: null,
  duration: 10,
  categoryId: null,
});
const result: DuplicateGroups = {
  totalGroups: 2,
  totalReclaimableBytes: 300,
  phashMissingCount: 0,
  groups: [
    { exact: true, keepId: 1, reclaimableBytes: 200, items: [item(1), item(2), item(3)] },
    { exact: true, keepId: 4, reclaimableBytes: 100, items: [item(4), item(5), item(6)] },
  ],
};
const lastCall = (cmd: string) => vi.mocked(invoke).mock.calls.filter(([c]) => c === cmd).pop()?.[1];
let resolveScan: (r: DuplicateGroups) => void = () => {};

describe("StorageModal の重複", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "get_duplicate_groups") return new Promise((r) => (resolveScan = r as typeof resolveScan));
      if (cmd === "cancel_duplicate_scan") return Promise.resolve();
      return new Promise(() => {});
    });
    Element.prototype.scrollIntoView = vi.fn();
  });

  it("1 行を選んでも、ほかのグループの行は描き直さない", async () => {
    render(<StorageModal initialKind="duplicates" onClose={vi.fn()} />);
    await act(async () => resolveScan(result));
    drawn.paths = [];
    fireEvent.click(screen.getAllByRole("checkbox")[1]);
    expect(screen.getAllByRole("checkbox")[1]).toBeChecked();
    expect(new Set(drawn.paths)).toEqual(new Set(["/t/2.webp"]));
  });

  it("閉じたら確認を止め、次に開いたときは終わるまで前回の結果を選べない状態で出す", async () => {
    const first = render(<StorageModal initialKind="duplicates" onClose={vi.fn()} />);
    await act(async () => resolveScan(result));
    first.unmount();

    const second = render(<StorageModal initialKind="duplicates" onClose={vi.fn()} />);
    expect(screen.getByRole("status")).toBeInTheDocument();
    for (const c of screen.getAllByRole("checkbox")) expect(c).toBeDisabled();
    const scanId = (lastCall("get_duplicate_groups") as { scanId: number }).scanId;
    second.unmount();
    await waitFor(() => expect(lastCall("cancel_duplicate_scan")).toEqual({ scanId }));
  });
});
