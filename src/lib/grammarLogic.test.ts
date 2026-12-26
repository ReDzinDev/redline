import { describe, expect, it } from "vitest";
import {
  applyAllFixes,
  applySingleFix,
  buildUnderlinedSegments,
  isLatestLintResponse,
  popUndo,
  pushUndo,
  sliceVisibleCards,
  undoLatestChange,
  type LintDto,
} from "./grammarLogic";

function makeLint(overrides: Partial<LintDto>): LintDto {
  return {
    id: "1",
    start: 0,
    end: 3,
    flagged: "Teh",
    category: "spelling",
    kind: "Spelling",
    message: "Did you mean The?",
    suggestions: [{ label: "The", replacement: "The" }],
    ...overrides,
  };
}

describe("applySingleFix (flagged guard)", () => {
  it("replaces span when text slice matches flagged", () => {
    const lint = makeLint({ start: 0, end: 3, flagged: "Teh" });
    expect(applySingleFix("Teh cat sat.", lint, lint.suggestions[0]!)).toBe("The cat sat.");
  });

  it("refuses to corrupt text if span no longer matches flagged (stale or double-click)", () => {
    const lint = makeLint({ start: 0, end: 3, flagged: "Teh" });
    expect(applySingleFix("The cat sat.", lint, lint.suggestions[0]!)).toBeNull();
  });

  it("handles UTF-16 offsets around emoji accurately", () => {
    const text = "🚀 Teh cat";
    // 🚀 is 2 UTF-16 code units, space is index 2, "Teh" is 3..6
    const lint = makeLint({ start: 3, end: 6, flagged: "Teh" });
    expect(applySingleFix(text, lint, lint.suggestions[0]!)).toBe("🚀 The cat");
  });
});

describe("applyAllFixes (reverse span ordering & ignore support)", () => {
  it("applies first suggestion from last span to first without offset drift", () => {
    const text = "Teh quik fox jumpd.";
    const lints: LintDto[] = [
      makeLint({
        id: "a",
        start: 0,
        end: 3,
        flagged: "Teh",
        suggestions: [{ label: "The", replacement: "The" }],
      }),
      makeLint({
        id: "b",
        start: 4,
        end: 8,
        flagged: "quik",
        suggestions: [{ label: "quick", replacement: "quick" }],
      }),
      makeLint({
        id: "c",
        start: 13,
        end: 18,
        flagged: "jumpd",
        suggestions: [{ label: "jumped", replacement: "jumped" }],
      }),
    ];

    const res = applyAllFixes(text, lints, new Set(["b"]));
    expect(res.appliedCount).toBe(2);
    expect(res.text).toBe("The quik fox jumped.");
  });

  it("skips style suggestions in Fix all and fixableCount while applying spelling and grammar", () => {
    const text = "Teh very good idea.";
    const lints: LintDto[] = [
      makeLint({
        id: "spell",
        start: 0,
        end: 3,
        flagged: "Teh",
        category: "spelling",
        suggestions: [{ label: "The", replacement: "The" }],
      }),
      makeLint({
        id: "style",
        start: 4,
        end: 13,
        flagged: "very good",
        category: "style",
        kind: "Style",
        suggestions: [{ label: "great", replacement: "great" }],
      }),
    ];

    const sliced = sliceVisibleCards(lints, new Set());
    expect(sliced.visible).toHaveLength(2);
    expect(sliced.fixableCount).toBe(1);

    const res = applyAllFixes(text, lints, new Set());
    expect(res.appliedCount).toBe(1);
    expect(res.text).toBe("The very good idea.");
  });
});

describe("undo stack, stale lint responses, card cap, and segmentation", () => {
  it("pushes and pops undo entries cleanly", () => {
    const s1 = pushUndo([], "original");
    const s2 = pushUndo(s1, "after apply 1");
    const firstPop = popUndo(s2);
    expect(firstPop.previousText).toBe("after apply 1");
    const secondPop = popUndo(firstPop.nextStack);
    expect(secondPop.previousText).toBe("original");
    expect(popUndo(secondPop.nextStack).previousText).toBeNull();
  });

  it.each([
    ["nothing typed", "I saw the cat.", "I saw teh cat."],
    ["typed at the end", "I saw the cat. It ran.", "I saw teh cat. It ran."],
    ["typed before the fix", "Today I saw the cat.", "Today I saw teh cat."],
    ["typed right after the fixed word", "I saw the big cat.", "I saw teh big cat."],
    ["other words deleted", "saw the cat.", "saw teh cat."],
    ["everything deleted", "", "I saw teh cat."],
  ])("undoes a fix and keeps later edits: %s", (_name, current, expected) => {
    const changes = [{ before: "I saw teh cat.", after: "I saw the cat." }];
    expect(undoLatestChange(changes, current)).toEqual({ text: expected, changes: [] });
  });

  it.each([
    ["Fix all", "Teh cat adn teh dog.", "The cat and the dog.", "The cat and their dog."],
    [
      "a rewrite",
      "we need the report by friday because the client is waiting",
      "Please send the report by Friday, as the client is waiting.",
      "Kindly send the report by Friday, as the client is waiting.",
    ],
    [
      "a rewrite in another alphabet",
      "Моя кошка любит рыбу",
      "Наша собака обожает мясо",
      "Наша собачка обожает мясо",
    ],
  ])(
    "undoes all of %s after an edit inside it, then returns the edit",
    (_name, before, after, typed) => {
      const once = undoLatestChange([{ before, after }], typed);
      expect(once?.text).toBe(before);
      expect(undoLatestChange(once!.changes, once!.text)).toEqual({ text: typed, changes: [] });
    },
  );

  it("does not take a longer word for one the user put back", () => {
    const changes = [{ before: "Here on Monday.", after: "Here Monday." }];
    expect(undoLatestChange(changes, "Here upon Monday.")?.text).toMatch(/\bon\b/);
  });

  it("keeps a word the user typed earlier when a rewrite has moved it", () => {
    const changes = [{ before: "tomorrow maybe", after: "maybe later" }];
    const once = undoLatestChange(changes, "maybe");
    expect(once?.text).toBe("tomorrow maybe");
    expect(undoLatestChange(once!.changes, once!.text)?.text).toBe("maybe");
  });

  it("swaps a fixed word the user has edited and gives it back on the next Undo", () => {
    const first = { before: "Teh cat recieve.", after: "The cat recieve." };
    const second = { before: "The cat recieve.", after: "The cat receive." };
    const typed = "The cat received. It ran.";

    const once = undoLatestChange([first, second], typed);
    expect(once?.text).toBe("The cat recieve. It ran.");
    const twice = undoLatestChange(once!.changes, once!.text);
    expect(twice).toEqual({ text: typed, changes: [first] });
    expect(undoLatestChange(twice!.changes, twice!.text)?.text).toBe("Teh cat received. It ran.");
  });

  it("skips a fix the user already changed back by hand", () => {
    const first = { before: "Teh cat recieve.", after: "The cat recieve." };
    const second = { before: "The cat recieve.", after: "The cat receive." };
    expect(undoLatestChange([first, second], "The cat recieve.")).toEqual({
      text: "Teh cat recieve.",
      changes: [],
    });
  });

  it.each([
    ["I really like it.", "I like it.", "I really like it."],
    ["I really like it.", "I like it.", "I really like it. Truly."],
    ["I saw the the cat.", "I saw the cat.", "I saw the the cat."],
    ["Yes, I do.", "Yes I do.", "Yes, I do."],
  ])("does not double words the user put back by hand: %s", (before, after, typed) => {
    expect(undoLatestChange([{ before, after }], typed)).toEqual({ text: typed, changes: [] });
  });

  it.each([
    ["I have a apple.", "I have an apple.", "I have that apple."],
    ["Hello", "Hello!", "Hello."],
  ])("still undoes %s after the fixed part was replaced", (before, after, typed) => {
    const once = undoLatestChange([{ before, after }], typed);
    expect(once?.text).toBe(before);
    expect(undoLatestChange(once!.changes, once!.text)?.text).toBe(typed);
  });

  it("gives the user's set-aside version back whole after more typing", () => {
    const once = undoLatestChange(
      [{ before: "send it", after: "Please forward" }],
      "Kindly deliver",
    );
    expect(once?.text).toBe("send it");
    const twice = undoLatestChange(once!.changes, "post it");
    expect(twice?.text).toBe("Kindly deliver");
    expect(undoLatestChange(twice!.changes, twice!.text)?.text).toBe("post it");
  });

  it("compares whole words in other alphabets", () => {
    const changes = [{ before: "Моя кошка любит рыбу", after: "Моя собака любит рыбу" }];
    expect(undoLatestChange(changes, "Моя собака очень любит рыбу")).toEqual({
      text: "Моя кошка очень любит рыбу",
      changes: [],
    });
  });

  it("undoes a long rewrite with an edit in the middle without losing either version", () => {
    const words = (prefix: string) =>
      Array.from({ length: 6000 }, (_, i) => `${prefix}${i}`).join(" ");
    const changes = [{ before: words("a"), after: words("b") }];
    const typed = `Hi. ${words("b").replace("b3000", "b3000 typed")} Bye.`;

    const once = undoLatestChange(changes, typed);
    expect(once?.text).toBe(`Hi. ${words("a")} Bye.`);
    expect(undoLatestChange(once!.changes, once!.text)).toEqual({ text: typed, changes: [] });
  });

  it("drops stale out-of-order lint responses", () => {
    expect(isLatestLintResponse(4, 5)).toBe(false);
    expect(isLatestLintResponse(5, 5)).toBe(true);
  });

  it("caps visible cards at 20 and reports overflow count", () => {
    const many = Array.from({ length: 25 }, (_, i) => makeLint({ id: String(i) }));
    const { visible, overflowCount, fixableCount } = sliceVisibleCards(many, new Set(["0"]));
    expect(visible).toHaveLength(20);
    expect(overflowCount).toBe(4);
    expect(fixableCount).toBe(24);
  });

  it("segments text with distinct underline lints", () => {
    const lint = makeLint({ start: 0, end: 3, flagged: "Teh" });
    const segments = buildUnderlinedSegments("Teh cat", [lint], new Set());
    expect(segments).toEqual([
      { text: "Teh", lint },
      { text: " cat", lint: null },
    ]);
  });

  it("skips stale spans during Fix all without touching text", () => {
    const result = applyAllFixes("The cat", [makeLint({ flagged: "Teh" })], new Set());
    expect(result).toEqual({ text: "The cat", appliedCount: 0 });
  });

  it("drops ignored, stale, and overlapping underline lints", () => {
    const ignored = makeLint({ id: "ignored", start: 0, end: 3, flagged: "Teh" });
    const stale = makeLint({ id: "stale", start: 4, end: 7, flagged: "nope" });
    const first = makeLint({ id: "first", start: 0, end: 3, flagged: "Teh" });
    const overlap = makeLint({ id: "overlap", start: 1, end: 4, flagged: "eh c" });
    const tail = makeLint({ id: "tail", start: 12, end: 15, flagged: "cat" });
    const segments = buildUnderlinedSegments(
      "Teh cat sat cat",
      [ignored, stale, first, overlap, tail],
      new Set(["ignored"]),
    );
    expect(segments).toEqual([
      { text: "Teh", lint: first },
      { text: " cat sat ", lint: null },
      { text: "cat", lint: tail },
    ]);
  });
});
