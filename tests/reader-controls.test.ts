import { describe, expect, test } from "bun:test";
import { normalizeTextSize, textSizeShortcut } from "../src/lib/text-size";

describe("reading text size", () => {
  test("supports Chrome-style shortcuts on macOS and Windows", () => {
    const shortcut = { metaKey: true, ctrlKey: false, altKey: false, key: "=", code: "Equal" };
    expect(textSizeShortcut(shortcut)).toBe("increase");
    expect(textSizeShortcut({ ...shortcut, key: "+" })).toBe("increase");
    expect(textSizeShortcut({ ...shortcut, metaKey: false, ctrlKey: true, key: "-" })).toBe("decrease");
    expect(textSizeShortcut({ ...shortcut, key: "0" })).toBe("reset");
    expect(textSizeShortcut({ ...shortcut, metaKey: false })).toBe(null);
    expect(textSizeShortcut({ ...shortcut, altKey: true })).toBe(null);
  });

  test("keeps text readable and recovers from invalid saved values", () => {
    expect(normalizeTextSize(0)).toBe(70);
    expect(normalizeTextSize(500)).toBe(200);
    expect(normalizeTextSize(114)).toBe(110);
    expect(normalizeTextSize(NaN)).toBe(100);
  });
});
