import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { throttleProgress } from "./throttleProgress";

describe("throttleProgress", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("間隔の中の通知は飛ばし、最初と最後は通す", () => {
    const report = vi.fn();
    const progress = throttleProgress(report, 100);
    progress(1, 5);
    progress(2, 5);
    vi.advanceTimersByTime(100);
    progress(3, 5);
    progress(4, 5);
    progress(5, 5);
    expect(report.mock.calls).toEqual([[1, 5], [3, 5], [5, 5]]);
  });
});
