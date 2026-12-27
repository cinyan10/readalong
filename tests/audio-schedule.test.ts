import { describe, expect, test } from "bun:test";
import { finishSchedule, isScheduleDue, localDateTimeValue, nextOvernightStart, parseAudioSchedules } from "../src/lib/audio-schedule";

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

  test("interrupted jobs resume, failed jobs wait for retry, and only finished jobs disappear", () => {
    const queued = { ...schedule, bookId: 2 };
    const now = Date.parse(schedule.startsAt);
    const restored = parseAudioSchedules(JSON.stringify([schedule, queued]));
    expect(restored.filter((item) => isScheduleDue(item, now))).toEqual([schedule, queued]);
    const failed = finishSchedule(restored, restored[0], "Audio generation stopped.");
    const reopened = parseAudioSchedules(JSON.stringify(failed));
    expect(reopened.filter((item) => isScheduleDue(item, now))).toEqual([queued]);
    expect(finishSchedule(reopened, reopened[1])).toEqual([{ ...schedule, lastError: "Audio generation stopped." }]);
  });

  test("a late result cannot remove or mark a replacement schedule as failed", () => {
    const replacement = { ...schedule, speed: 1.2 };
    expect(finishSchedule([replacement], schedule)).toEqual([replacement]);
    expect(finishSchedule([replacement], schedule, "Stopped")).toEqual([replacement]);
    expect(finishSchedule([], schedule, "Stopped")).toEqual([]);
  });

  test("defaults to the next 2 a.m. in local time", () => {
    expect(nextOvernightStart(new Date(2026, 9, 26, 1, 30))).toBe("2026-10-26T02:00");
    expect(nextOvernightStart(new Date(2026, 9, 26, 2, 0))).toBe("2026-10-27T02:00");
    expect(nextOvernightStart(new Date(2026, 9, 31, 21, 0))).toBe("2026-11-01T02:00");
    expect(localDateTimeValue(new Date(2026, 9, 26, 9, 5))).toBe("2026-10-26T09:05");
  });
});
