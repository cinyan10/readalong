import { expect, test } from "bun:test";
import { lookupWordAt } from "../src/lib/api";
import type { DictionaryLookup } from "../src/types";

test("dictionary definitions arrive before the completed lookup; late partials are ignored", async () => {
  const originalWindow = globalThis.window;
  let deliver: (event: unknown) => void = () => {};
  let finish!: (result: DictionaryLookup) => void;
  let unregistered = false;
  Object.assign(globalThis, { window: { __TAURI_INTERNALS__: {
    transformCallback: (callback: typeof deliver) => { deliver = callback; return 1; },
    unregisterCallback: () => { unregistered = true; },
    invoke: (command: string, args: { onDefinitions: { id: number } }) => {
      expect(command).toBe("lookup_word_at");
      expect(args.onDefinitions.id).toBe(1);
      return new Promise<DictionaryLookup>((resolve) => { finish = resolve; });
    },
  } } });
  try {
    const partial: DictionaryLookup = {
      word: "apple", selected_word: "apple", word_type: "noun", cefr_level: "A1",
      phonetics: [], audio_url: "", source_url: "", image_query: null,
      definitions: [{ entry_id: "apple", word_type: "noun", number: 1, definition: "a fruit", examples: [], source_url: "" }],
      context_definition: { entry_id: "apple", definition_number: 1, definition: "a fruit", examples: [], ai_explanation: "", matched: true },
      simple_meaning: "a fruit", in_context_meaning: "", original_meaning: "",
    };
    const received: DictionaryLookup[] = [];
    const request = lookupWordAt(1, 2, 3, false, (result) => received.push(result));
    let completed = false;
    void request.then(() => { completed = true; });
    deliver({ index: 0, message: partial });
    expect(received).toEqual([partial]);
    expect(completed).toBe(false);
    const enriched = { ...partial, in_context_meaning: "The fruit she ate.", image_query: "apple fruit" };
    finish(enriched);
    expect(await request).toEqual(enriched);
    deliver({ index: 1, message: partial });
    expect(received).toHaveLength(1);
    deliver({ index: 2, end: true });
    expect(unregistered).toBe(true);
  } finally {
    if (originalWindow) Object.assign(globalThis, { window: originalWindow });
    else Reflect.deleteProperty(globalThis, "window");
  }
});
