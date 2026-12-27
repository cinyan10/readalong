import type { SaveProgressInput } from "@/lib/api";

export function createProgressWriter(save: (input: SaveProgressInput) => Promise<void>, reportError: (error: unknown) => void) {
  let pending: SaveProgressInput | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let writing = Promise.resolve();
  let queued = false;

  function flush() {
    clearTimeout(timer);
    timer = undefined;
    if (pending && !queued) {
      queued = true;
      // While a write is in flight, keep only the newest position for the next one.
      writing = writing.catch(() => {}).then(() => {
        const input = pending;
        pending = undefined;
        queued = false;
        if (input) return save(input);
      });
    }
    return writing;
  }

  return {
    schedule(input: SaveProgressInput, immediate = false) {
      pending = input;
      if (queued) return;
      if (immediate) {
        void flush().catch(reportError);
      } else if (timer === undefined) {
        // Keep the first deadline even during continuous scrolling or playback.
        timer = setTimeout(() => void flush().catch(reportError), 900);
      }
    },
    flush,
  };
}
