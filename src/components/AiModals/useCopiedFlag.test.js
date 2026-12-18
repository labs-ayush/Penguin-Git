import { renderHook, act } from "@testing-library/react";
import { describe, it, expect, vi, afterEach } from "vitest";
import { useCopiedFlag } from "./useCopiedFlag";

describe("useCopiedFlag", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("clears the flag after the delay", () => {
    vi.useFakeTimers();
    const { result } = renderHook(() => useCopiedFlag(2000));

    act(() => result.current[1]());
    expect(result.current[0]).toBe(true);

    act(() => vi.advanceTimersByTime(2000));
    expect(result.current[0]).toBe(false);
  });

  it("cancels its timer when the dialog closes", () => {
    vi.useFakeTimers();
    const { result, unmount } = renderHook(() => useCopiedFlag(2000));

    act(() => result.current[1]());
    expect(vi.getTimerCount()).toBe(1);

    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});
