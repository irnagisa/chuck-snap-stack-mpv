import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: (p: string) => p }));

import "../../i18n";
import { isForegroundCheckRunning } from "../../lib/foregroundChecks";
import { StorageProbeCheck, type ProbeSession } from "./StorageProbeCheck";

/** 1 本ずつ手で終わらせる ffprobe */
let finish: (() => void)[] = [];
const probed = () => vi.mocked(invoke).mock.calls.filter(([c]) => c === "probe_video_info").length;
const finishAll = async () => {
  while (finish.length > 0) await act(async () => finish.splice(0).forEach((f) => f()));
};

const setup = (session: ProbeSession = { failed: new Set(), stopped: false }) => {
  const onChecked = vi.fn();
  const view = render(<StorageProbeCheck dir="" uncheckedCount={5} disabled={false} session={session} onChecked={onChecked} />);
  return { onChecked, session, ...view };
};

describe("StorageProbeCheck", () => {
  beforeEach(() => {
    finish = [];
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation((cmd) =>
      cmd === "get_videos_without_probe"
        ? Promise.resolve([1, 2, 3, 4, 5].map((id) => ({ id })))
        : new Promise((r) => finish.push(() => r(undefined))),
    );
  });

  it("自動で始め、同時に 2 本まで調べて、終わったら一覧を読み直す", async () => {
    const { onChecked } = setup();
    await waitFor(() => expect(probed()).toBe(2));
    await finishAll();
    expect(probed()).toBe(5);
    expect(onChecked).toHaveBeenCalledTimes(1);
    expect(isForegroundCheckRunning()).toBe(false);
  });

  it("外したら残りを調べず、一覧も読み直さない", async () => {
    const { onChecked, unmount } = setup();
    await waitFor(() => expect(probed()).toBe(2));
    unmount();
    await finishAll();
    expect(probed()).toBe(2);
    expect(onChecked).not.toHaveBeenCalled();
    expect(isForegroundCheckRunning()).toBe(false);
  });

  it("止めたら、開き直しても自動では始めない", async () => {
    const { session, unmount } = setup();
    await waitFor(() => expect(probed()).toBe(2));
    fireEvent.click(screen.getByRole("button"));
    await finishAll();
    expect(probed()).toBe(2);
    unmount();
    setup(session);
    await act(async () => {});
    expect(probed()).toBe(2);
  });
});
