import { expect, test } from "bun:test";
import { BufferAudio } from "../src/features/reader/buffer-audio";

test("rapid pause/resume and seeking reuse decoded audio without AVPlayer transitions", async () => {
  const sources: { start: (...args: number[]) => void; stop: () => void; connect: () => void; disconnect: () => void; onended: (() => void) | null; buffer: unknown }[] = [];
  let resumes = 0;
  const context = {
    currentTime: 0, state: "running", destination: {},
    async resume() { resumes++; },
    async close() {},
    createBufferSource() {
      const source = { start() {}, stop() {}, connect() {}, disconnect() {}, onended: null, buffer: null };
      sources.push(source);
      return source;
    },
  };
  const audio = new BufferAudio(context as unknown as AudioContext);
  audio.setBuffer({ duration: 120 } as AudioBuffer);
  for (let i = 0; i < 100; i++) {
    await audio.play();
    context.currentTime += 0.1;
    audio.pause();
  }
  expect(audio.currentTime).toBeCloseTo(10);
  expect(audio.paused).toBe(true);
  expect(resumes).toBe(0);
  await audio.play();
  audio.currentTime = 70;
  expect(audio.currentTime).toBe(70);
  expect(audio.paused).toBe(false);
  audio.pause();
  audio.currentTime = 500;
  expect(audio.currentTime).toBe(120);
  audio.dispose();
});

test("pausing during decoding does not start playback when loading finishes", async () => {
  let finishDecode!: (buffer: AudioBuffer) => void;
  let starts = 0;
  const context = {
    state: "running", currentTime: 0,
    decodeAudioData: () => new Promise<AudioBuffer>((resolve) => { finishDecode = resolve; }),
    createBufferSource() { starts++; throw new Error("Playback must remain paused"); },
    async close() {},
  };
  const originalFetch = globalThis.fetch;
  globalThis.fetch = (async () => new Response(new Uint8Array(4))) as typeof fetch;
  const audio = new BufferAudio(context as unknown as AudioContext);
  try {
    audio.src = "test.wav";
    const playback = audio.play();
    audio.pause();
    while (!finishDecode) await new Promise((resolve) => setTimeout(resolve, 0));
    finishDecode({ duration: 120 } as AudioBuffer);
    await playback;
    expect(audio.paused).toBe(true);
    expect(starts).toBe(0);
    expect(audio.duration).toBe(120);
  } finally {
    audio.dispose();
    globalThis.fetch = originalFetch;
  }
});
