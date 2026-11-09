import { expect, test } from "bun:test";
import { clearDictionaryImageCache, searchDictionaryImages } from "../src/lib/api";

test("image searches share pending requests, cache successes, retry failures, and refresh", async () => {
  const originalWindow = globalThis.window;
  const pending: { resolve: (images: unknown[]) => void; reject: (error: Error) => void }[] = [];
  const queries: string[] = [];
  Object.assign(globalThis, { window: { __TAURI_INTERNALS__: {
    invoke: (_command: string, args: { query: string }) => {
      queries.push(args.query);
      return new Promise((resolve, reject) => pending.push({ resolve, reject }));
    },
  } } });
  try {
    const first = searchDictionaryImages("test apple fruit");
    expect(searchDictionaryImages("test apple fruit")).toBe(first);
    pending[0].resolve([]);
    await first;
    expect(await searchDictionaryImages("test apple fruit")).toEqual([]);
    expect(queries).toHaveLength(1);

    clearDictionaryImageCache("test apple fruit");
    const refreshed = searchDictionaryImages("test apple fruit");
    expect(queries).toHaveLength(2);
    pending[1].reject(new Error("offline"));
    await expect(refreshed).rejects.toThrow("offline");
    const retry = searchDictionaryImages("test apple fruit");
    expect(queries).toHaveLength(3);
    pending[2].resolve([]);
    await retry;

    clearDictionaryImageCache("test apple fruit");
    const stale = searchDictionaryImages("test apple fruit");
    clearDictionaryImageCache("test apple fruit");
    const current = searchDictionaryImages("test apple fruit");
    pending[3].reject(new Error("stale failure"));
    await expect(stale).rejects.toThrow("stale failure");
    expect(searchDictionaryImages("test apple fruit")).toBe(current);
    pending[4].resolve([]);
    await current;
  } finally {
    clearDictionaryImageCache("test apple fruit");
    if (originalWindow) Object.assign(globalThis, { window: originalWindow });
    else Reflect.deleteProperty(globalThis, "window");
  }
});
