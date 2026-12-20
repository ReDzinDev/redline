// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const diffWordsWithSpace = vi.hoisted(() => vi.fn());
vi.mock("diff", () => ({ diffWordsWithSpace }));

import { DiffView } from "./DiffView";

afterEach(() => {
  cleanup();
  diffWordsWithSpace.mockReset();
});

describe("DiffView", () => {
  it("renders added, removed, and unchanged parts with ins/del/span", () => {
    diffWordsWithSpace.mockReturnValue([
      { value: "Hello ", added: false, removed: false },
      { value: "there", added: true, removed: false },
      { value: "world", added: false, removed: true },
    ]);
    const { container } = render(<DiffView original="Hello world" modified="Hello there" />);
    expect(container.querySelector("ins")?.textContent).toBe("there");
    expect(container.querySelector("del")?.textContent).toBe("world");
    expect(container.querySelector("span")?.textContent).toBe("Hello ");
  });

  it("falls back to removed original + added modified when diff times out", () => {
    diffWordsWithSpace.mockReturnValue(undefined);
    const { container } = render(<DiffView original="old text" modified="new text" />);
    expect(container.querySelector("del")?.textContent).toBe("old text");
    expect(container.querySelector("ins")?.textContent).toBe("new text");
  });
});
