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

test("seeking while the audio context resumes starts one source at the new offset", async () => {
  const starts: number[] = [];
  let stops = 0;
  let resume!: () => void;
  const audio = new BufferAudio({
    currentTime: 0, state: "suspended", destination: {},
    resume: () => new Promise<void>((resolve) => { resume = resolve; }),
    async close() {},
    createBufferSource: () => ({
      start(_when: number, offset: number) { starts.push(offset); },
      stop() { stops++; },
      connect() {}, disconnect() {},
    }),
  } as unknown as AudioContext);
  audio.setBuffer({ duration: 120 } as AudioBuffer);
  try {
    const playing = audio.play();
    await Promise.resolve();
    audio.currentTime = 47;
    expect(starts).toEqual([]);
    resume();
    await playing;
    expect(starts).toEqual([47]);
    audio.pause();
    expect(stops).toBe(1);
  } finally {
    audio.dispose();
  }
});

test("replacing audio at the same path reloads the recording and its duration", async () => {
  const originalFetch = globalThis.fetch;
  const durations = [120, 90];
  const audio = new BufferAudio({
    async decodeAudioData() { return { duration: durations.shift() }; },
    async close() {},
  } as unknown as AudioContext);
  globalThis.fetch = (async () => new Response(new Uint8Array(4))) as typeof fetch;
  try {
    for (const duration of [120, 90]) {
      audio.src = "part.wav";
      expect(audio.readyState).toBe(0);
      expect(audio.currentTime).toBe(0);
      const loaded = new Promise((resolve) => audio.addEventListener("loadedmetadata", resolve, { once: true }));
      audio.load();
      await loaded;
      expect(audio.duration).toBe(duration);
      audio.currentTime = 47;
    }
  } finally {
    audio.dispose();
    globalThis.fetch = originalFetch;
  }
});
