import { describe, expect, test } from "bun:test";
import { createPlaybackController } from "../src/features/reader/playback";
import { normalizeTextSize, textSizeShortcut } from "../src/lib/text-size";

function deferredAudio() {
  const requests: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const audio = {
    paused: true,
    play() {
      audio.paused = false;
      return new Promise<void>((resolve, reject) => requests.push({ resolve, reject }));
    },
    pause() { audio.paused = true; },
  };
  return { audio, requests };
}

describe("playback requests", () => {
  test("rapid pause/resume keeps the latest request and suppresses stale errors", async () => {
    const { audio, requests } = deferredAudio();
    const errors: unknown[] = [];
    const controller = createPlaybackController((error) => errors.push(error));
    for (let index = 0; index < 100; index += 1) controller.toggle(audio);
    expect(audio.paused).toBe(true);
    controller.toggle(audio);
    expect(audio.paused).toBe(false);
    for (const request of requests.slice(0, -1)) request.reject(new Error("Interrupted"));
    requests.at(-1)!.resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(errors).toEqual([]);
    controller.toggle(audio);
    expect(audio.paused).toBe(true);
  });

  test("deduplicates pending plays and reports current playback failures", async () => {
    const { audio, requests } = deferredAudio();
    const errors: unknown[] = [];
    const controller = createPlaybackController((error) => errors.push(error));
    controller.play(audio);
    controller.play(audio);
    expect(requests).toHaveLength(1);
    const error = new Error("Unsupported audio");
    requests[0].reject(error);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(errors).toEqual([error]);
  });

  test("source changes may abort a pending play without an error toast", async () => {
    const { audio, requests } = deferredAudio();
    const errors: unknown[] = [];
    const controller = createPlaybackController((error) => errors.push(error));
    controller.play(audio);
    requests[0].reject(new DOMException("Source changed", "AbortError"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(errors).toEqual([]);
  });
});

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
