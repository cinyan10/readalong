import { describe, expect, test } from "bun:test";
import { localDateTimeValue, nextOvernightStart, parseAudioSchedules } from "../src/lib/audio-schedule";

describe("saved audio schedules", () => {
  const schedule = { bookId: 1, bookTitle: "A book", startsAt: "2026-10-27T01:00:00.000Z", speed: 0.95 };

  test("restores schedules including missed start times and the selected speed", () => {
    const missed = { ...schedule, startsAt: "2020-01-01T00:00:00.000Z", speed: 1.25 };
    expect(parseAudioSchedules(JSON.stringify([schedule, missed]))).toEqual([missed]);
  });

  test("ignores malformed records without losing valid schedules", () => {
    expect(parseAudioSchedules("broken JSON")).toEqual([]);
    expect(parseAudioSchedules(null)).toEqual([]);
    expect(parseAudioSchedules(JSON.stringify([null, {}, schedule, { ...schedule, speed: 0 }]))).toEqual([schedule]);
  });

  test("defaults to the next 2 a.m. in local time", () => {
    expect(nextOvernightStart(new Date(2026, 9, 26, 1, 30))).toBe("2026-10-26T02:00");
    expect(nextOvernightStart(new Date(2026, 9, 26, 2, 0))).toBe("2026-10-27T02:00");
    expect(nextOvernightStart(new Date(2026, 9, 31, 21, 0))).toBe("2026-11-01T02:00");
    expect(localDateTimeValue(new Date(2026, 9, 26, 9, 5))).toBe("2026-10-26T09:05");
  });
});
