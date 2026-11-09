import { expect, test } from "bun:test";
import { readerNavigationTarget } from "../src/features/reader/reader-utils";
import type { ChapterBlock } from "../src/types";

function paragraph(blockIndex: number, words: string[]): ChapterBlock {
  return {
    block_index: blockIndex, kind: "paragraph", text: words.join(""), asset_path: null, alt: "",
    tokens: words.map((text) => ({
      text, normalized_text: /\p{L}/u.test(text) ? text.toLowerCase() : "", root_text: "",
      cefr_level: null, frequency_level: null, frequency_count: null,
    })),
  };
}

const blocks = [
  paragraph(0, ["Hello", ". “", "Next", " sentence", "!”"]),
  { ...paragraph(1, []), kind: "image" as const },
  paragraph(2, [" ", "Last", " paragraph", "."]),
];

test("navigates sentences, replays the current sentence, and crosses paragraphs", () => {
  const current = { block_index: 0, token_index: 3 };
  expect(readerNavigationTarget(blocks, current, "sentence", -1)).toEqual({ block_index: 0, token_index: 0 });
  expect(readerNavigationTarget(blocks, current, "sentence", 0)).toEqual({ block_index: 0, token_index: 2 });
  expect(readerNavigationTarget(blocks, current, "sentence", 1)).toEqual({ block_index: 2, token_index: 1 });
});

test("navigates paragraphs and stays at the first or last boundary", () => {
  const first = { block_index: 0, token_index: 0 };
  const last = { block_index: 2, token_index: 1 };
  expect(readerNavigationTarget(blocks, first, "paragraph", 1)).toEqual(last);
  expect(readerNavigationTarget(blocks, last, "paragraph", -1)).toEqual(first);
  expect(readerNavigationTarget(blocks, first, "sentence", -1)).toEqual(first);
  expect(readerNavigationTarget(blocks, last, "sentence", 1)).toEqual(last);
  expect(readerNavigationTarget(blocks, null, "sentence", 1)).toEqual(first);
  expect(readerNavigationTarget([], null, "sentence", 0)).toBeNull();
});
