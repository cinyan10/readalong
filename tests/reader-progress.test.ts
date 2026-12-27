import { expect, jest, test } from "bun:test";
import { createProgressWriter } from "../src/features/reader/progress-writer";
import type { SaveProgressInput } from "../src/lib/api";

function position(seconds: number): SaveProgressInput {
  return {
    bookId: 1, chapterIndex: 0, partIndex: 0, blockIndex: 1, scrollRatio: 0.5,
    progressPercent: 50, audioTimeSeconds: seconds, audioDurationSeconds: 120,
  };
}

test("continuous position updates still save at the first deadline", async () => {
  const writes: number[] = [];
  const writer = createProgressWriter(async (input) => { writes.push(input.audioTimeSeconds!); }, () => {});
  jest.useFakeTimers();
  try {
    for (const seconds of [1, 1.25, 1.5, 1.75]) {
      writer.schedule(position(seconds));
      jest.advanceTimersByTime(250);
    }
    await Promise.resolve();
    await Promise.resolve();
    expect(writes).toEqual([1.75]);
  } finally {
    jest.useRealTimers();
  }
});

test("leaving waits for an in-flight save and then the latest playback position", async () => {
  const writes: number[] = [];
  let finish!: () => void;
  const writer = createProgressWriter(async (input) => {
    writes.push(input.audioTimeSeconds!);
    await new Promise<void>((resolve) => { finish = resolve; });
  }, () => {});

  writer.schedule(position(5), true);
  await Bun.sleep(0);
  writer.schedule(position(10), true);
  writer.schedule(position(47));
  let left = false;
  const leaving = writer.flush().then(() => { left = true; });
  expect(writes).toEqual([5]);
  finish();
  await Bun.sleep(0);
  expect(writes).toEqual([5, 47]);
  expect(left).toBe(false);
  finish();
  await leaving;
  expect(left).toBe(true);
});

test("a failed final save can be retried", async () => {
  const writes: number[] = [];
  const writer = createProgressWriter(async (input) => {
    writes.push(input.audioTimeSeconds!);
    if (writes.length === 1) throw new Error("Write failed");
  }, () => {});
  writer.schedule(position(12));
  await expect(writer.flush()).rejects.toThrow("Write failed");
  writer.schedule(position(15));
  await writer.flush();
  expect(writes).toEqual([12, 15]);
});
