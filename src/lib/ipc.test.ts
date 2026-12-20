import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

import {
  isApiError,
  listenMainNavigate,
  listenThemeChanged,
  takePendingMainTab,
  toApiError,
} from "./ipc";

describe("ipc helpers", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("recognizes only object errors with a string code and normalizes unknown rejections", () => {
    expect(isApiError({ code: "ai_no_key", detail: null, retryAfterSecs: null })).toBe(true);
    expect(isApiError({ code: 42 })).toBe(false);
    expect(isApiError("nope")).toBe(false);
    expect(isApiError(null)).toBe(false);
    expect(toApiError("boom")).toEqual({
      code: "ai_unexpected",
      detail: "boom",
      retryAfterSecs: null,
    });
  });

  it("validates pending main tab values", async () => {
    mocks.invoke.mockResolvedValueOnce("history");
    await expect(takePendingMainTab()).resolves.toBe("history");
    mocks.invoke.mockResolvedValueOnce("bogus");
    await expect(takePendingMainTab()).resolves.toBeNull();
    mocks.invoke.mockResolvedValueOnce(null);
    await expect(takePendingMainTab()).resolves.toBeNull();
  });

  it("filters navigation and theme events to known values", async () => {
    const nav: string[] = [];
    const theme: string[] = [];
    let navHandler: ((evt: { payload: string }) => void) | undefined;
    let themeHandler: ((evt: { payload: string }) => void) | undefined;
    mocks.listen.mockImplementation(
      (event: string, handler: (evt: { payload: string }) => void) => {
        if (event === "main:navigate") navHandler = handler;
        if (event === "settings:theme-changed") themeHandler = handler;
        return Promise.resolve(() => {});
      },
    );

    await listenMainNavigate((tab) => nav.push(tab));
    await listenThemeChanged((value) => theme.push(value));

    navHandler?.({ payload: "settings" });
    navHandler?.({ payload: "bogus" });
    themeHandler?.({ payload: "dark" });
    themeHandler?.({ payload: "neon" });

    expect(nav).toEqual(["settings"]);
    expect(theme).toEqual(["dark"]);
  });
});
