import { describe, expect, it } from "vitest";
import { formatRecordedShortcut } from "./shortcut";

describe("formatRecordedShortcut", () => {
  it("uses physical e.code so Ctrl+Shift+1 does not turn into Ctrl+Shift+!", () => {
    expect(
      formatRecordedShortcut({
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
        key: "!",
        code: "Digit1",
      }),
    ).toBe("Ctrl+Shift+1");
  });

  it("maps letters, Space, function keys, and arrows consistently", () => {
    expect(
      formatRecordedShortcut({
        ctrlKey: true,
        altKey: true,
        shiftKey: false,
        metaKey: false,
        key: "g",
        code: "KeyG",
      }),
    ).toBe("Ctrl+Alt+G");

    expect(
      formatRecordedShortcut({
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
        key: " ",
        code: "Space",
      }),
    ).toBe("Ctrl+Shift+Space");

    expect(
      formatRecordedShortcut({
        ctrlKey: false,
        altKey: true,
        shiftKey: false,
        metaKey: false,
        key: "F8",
        code: "F8",
      }),
    ).toBe("Alt+F8");
  });

  it("ignores bare modifier presses and unmodified keys", () => {
    expect(
      formatRecordedShortcut({
        ctrlKey: true,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        key: "Control",
        code: "ControlLeft",
      }),
    ).toBeNull();

    expect(
      formatRecordedShortcut({
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        key: "g",
        code: "KeyG",
      }),
    ).toBeNull();
  });
});
