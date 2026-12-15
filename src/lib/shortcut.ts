const CODE_KEY_MAP: Record<string, string> = {
  Space: "Space",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Enter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

function keyFromEvent(e: Pick<KeyboardEvent, "key" | "code">): string | null {
  const code = e.code ?? "";
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    return code;
  }
  if (code in CODE_KEY_MAP) {
    return CODE_KEY_MAP[code] ?? null;
  }
  if (e.key === " ") return "Space";
  if (e.key.length === 1) return e.key.toUpperCase();
  if (e.key.startsWith("Arrow")) return e.key.replace(/^Arrow/, "");
  return e.key || null;
}

/**
 * Formats a recorded global hotkey using physical `KeyboardEvent.code` first so shifted
 * digits and non-US keyboard layouts record valid Tauri accelerator strings (e.g. `Ctrl+Shift+1`
 * instead of `Ctrl+Shift+!`).
 */
export function formatRecordedShortcut(
  e: Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "key" | "code">,
): string | null {
  const modifiers: string[] = [];
  if (e.ctrlKey) modifiers.push("Ctrl");
  if (e.altKey) modifiers.push("Alt");
  if (e.shiftKey) modifiers.push("Shift");
  if (e.metaKey) modifiers.push("Super");

  // Ignore bare modifier presses.
  if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) {
    return null;
  }
  if (modifiers.length === 0) {
    return null;
  }

  const key = keyFromEvent(e);
  if (!key) {
    return null;
  }
  return [...modifiers, key].join("+");
}
