export type AudioSchedule = {
  bookId: number;
  bookTitle: string;
  startsAt: string;
  speed: number;
};

export const AUDIO_SCHEDULE_STORAGE_KEY = "readalong:audio-schedules:v1";

export function parseAudioSchedules(json: string | null): AudioSchedule[] {
  try {
    const value: unknown = JSON.parse(json ?? "[]");
    if (!Array.isArray(value)) return [];
    const byBook = new Map<number, AudioSchedule>();
    for (const item of value) {
      if (item && Number.isSafeInteger(item.bookId) && item.bookId > 0 &&
        typeof item.bookTitle === "string" && typeof item.startsAt === "string" &&
        Number.isFinite(Date.parse(item.startsAt)) && Number.isFinite(item.speed) &&
        item.speed >= 0.5 && item.speed <= 2) {
        byBook.set(item.bookId, { bookId: item.bookId, bookTitle: item.bookTitle, startsAt: item.startsAt, speed: item.speed });
      }
    }
    return [...byBook.values()].sort((a, b) => Date.parse(a.startsAt) - Date.parse(b.startsAt));
  } catch {
    return [];
  }
}

export function nextOvernightStart(now = new Date()) {
  const start = new Date(now);
  start.setHours(2, 0, 0, 0);
  if (start <= now) start.setDate(start.getDate() + 1);
  return localDateTimeValue(start);
}

export function localDateTimeValue(date: Date) {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
