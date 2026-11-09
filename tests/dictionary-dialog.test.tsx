import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { LookupDialog } from "../src/features/reader/components/LookupDialog";
import type { LookupDialogState } from "../src/features/reader/reader-types";

test("shows only the selected Oxford sense while the explanation is pending", () => {
  const lookup: LookupDialogState = {
    word: "tongue", context: "She spoke in her native tongue.", wordlistContext: null,
    cefrLevel: "B1", rootWord: "tongue", blockIndex: 1, tokenIndex: 1,
    x: 0, y: 80, loading: false, enriching: true, error: null,
    result: {
      word: "tongue", selected_word: "tongue", word_type: "noun", cefr_level: "B1",
      phonetics: [], audio_url: "", source_url: "", image_query: null,
      definitions: [
        { entry_id: "tongue_1", word_type: "noun", number: 1, definition: "the soft part in the mouth", examples: [], source_url: "" },
        { entry_id: "tongue_1", word_type: "noun", number: 3, definition: "a language", examples: [], source_url: "" },
      ],
      context_definition: { entry_id: "tongue_1", definition_number: 3, definition: "a language", examples: [], ai_explanation: "", matched: true },
      simple_meaning: "a language", in_context_meaning: "", original_meaning: "",
    },
  };
  const html = renderToStaticMarkup(<LookupDialog lookup={lookup} onClose={() => {}} onRefresh={() => {}} onMove={() => {}} onPlayPronunciation={() => {}} onOpenImage={() => {}} />);
  expect(html).toContain("a language");
  expect(html).not.toContain("the soft part in the mouth");
  expect(html).not.toContain("Oxford definitions");
  expect(html).toContain("Explaining in context");
});
