import { afterEach, expect, mock, spyOn, test } from "bun:test";
import { act, type ComponentProps } from "react";
import { createRoot, type Root } from "react-dom/client";
import * as events from "@tauri-apps/api/event";
import App from "../src/App";
import * as library from "../src/features/library/LibraryView";
import * as api from "../src/lib/api";
import * as settings from "../src/lib/settings";
import { AUDIO_SCHEDULE_STORAGE_KEY, parseAudioSchedules } from "../src/lib/audio-schedule";
import type { BookSummary, PartAudioPayload } from "../src/types";

const books = [{ id: 1, title: "First" }, { id: 2, title: "Second" }] as BookSummary[];
const recorded = { alignment_available: true } as PartAudioPayload;
let root: Root | undefined;
let view: ComponentProps<typeof library.LibraryView>;
let stored: string;
const schedules = () => parseAudioSchedules(stored);
const globals = ["window", "document", "IS_REACT_ACT_ENVIRONMENT"].map((key) => ({
  key, original: Object.getOwnPropertyDescriptor(globalThis, key),
}));

function setup() {
  stored = JSON.stringify(books.map((book) => ({
    bookId: book.id, bookTitle: book.title, startsAt: "2020-01-01T04:00:00Z", speed: 1.25,
  })));
  const localStorage = {
    getItem: (key: string) => key === AUDIO_SCHEDULE_STORAGE_KEY ? stored : null,
    setItem(key: string, value: string) { if (key === AUDIO_SCHEDULE_STORAGE_KEY) stored = value; },
  };
  // Run App's real effects and event handlers without rendering a desktop window.
  const document = Object.assign(new EventTarget(), { nodeType: 9 });
  const window = Object.assign(new EventTarget(), {
    document, localStorage, HTMLIFrameElement: class {}, setInterval, clearInterval, clearTimeout,
  });
  Object.assign(globalThis, { document, window, IS_REACT_ACT_ENVIRONMENT: true });
  spyOn(library, "LibraryView").mockImplementation((props) => { view = props; return <></>; });
  spyOn(settings, "useSettings").mockReturnValue({ audioGenerationSpeed: 1 } as ReturnType<typeof settings.useSettings>);
  spyOn(events, "listen").mockResolvedValue(() => {});
  spyOn(api, "getTtsRevision").mockResolvedValue("revision");
  const list = spyOn(api, "listBooks").mockResolvedValue(books);
  const parts = spyOn(api, "listMissingBookAudioParts").mockResolvedValue([
    { chapter_index: 0, part_index: 0 }, { chapter_index: 0, part_index: 1 },
  ]);
  const generate = spyOn(api, "generatePartAudio").mockResolvedValue(recorded);
  const sync = spyOn(api, "syncPartAlignment").mockResolvedValue({} as Awaited<ReturnType<typeof api.syncPartAlignment>>);
  return { list, parts, generate, sync };
}

async function openLibrary() {
  const container = Object.assign(new EventTarget(), { nodeType: 1, ownerDocument: document, tagName: "DIV" });
  root = createRoot(container as unknown as HTMLElement);
  await act(async () => { root!.render(<App />); });
}

async function closeLibrary() {
  await act(async () => root?.unmount());
  root = undefined;
}

afterEach(async () => {
  try {
    await closeLibrary();
  } finally {
    mock.restore();
    for (const { key, original } of globals) {
      if (original) Object.defineProperty(globalThis, key, original);
      else Reflect.deleteProperty(globalThis, key);
    }
  }
});

test("reopening resumes the interrupted and queued schedules at the saved speed", async () => {
  const { generate } = setup();
  generate.mockImplementationOnce(() => new Promise(() => {}));
  await openLibrary();
  expect(schedules().map((job) => job.bookId)).toEqual([1, 2]);
  await closeLibrary();
  await openLibrary();
  expect(generate.mock.calls.map(([id, , part, , speed]) => [id, part, speed])).toEqual([
    [1, 0, 1.25], [1, 0, 1.25], [1, 1, 1.25], [2, 0, 1.25], [2, 1, 1.25],
  ]);
  expect(schedules()).toEqual([]);
});

test("preparation and rendering failures survive reload until an explicit retry", async () => {
  const { parts, generate } = setup();
  parts.mockRejectedValueOnce(new Error("Cannot list parts"));
  generate.mockRejectedValueOnce(new Error("Worker busy"));
  await openLibrary();
  expect(schedules().filter((job) => job.lastError)).toHaveLength(2);
  await closeLibrary();
  await openLibrary();
  expect(parts).toHaveBeenCalledTimes(2);
  await act(async () => { view.onRetryAudioSchedule(1); view.onRetryAudioSchedule(2); });
  expect(generate).toHaveBeenCalledTimes(5);
  expect(schedules()).toEqual([]);
});

test("retry finishes word sync without rendering the saved part again", async () => {
  const { parts, generate, sync } = setup();
  generate.mockResolvedValueOnce({ ...recorded, alignment_available: false, alignment_error: "Sync failed" });
  await openLibrary();
  expect(schedules()[0].pendingPart).toEqual({ chapter_index: 0, part_index: 0 });
  await closeLibrary();
  await openLibrary();
  parts.mockResolvedValueOnce([{ chapter_index: 0, part_index: 1 }]);
  await act(async () => { view.onRetryAudioSchedule(1); });
  expect(sync).toHaveBeenCalledWith(1, 0, 0, false);
  expect(generate.mock.calls.filter(([book]) => book === 1).map(([, , part]) => part)).toEqual([0, 1]);
  expect(schedules()).toEqual([]);
});

test.each([1, 2])("cancelling schedule %i skips its remaining parts only", async (id) => {
  const { generate } = setup();
  let finish!: () => void;
  generate.mockImplementationOnce(() => new Promise((resolve) => { finish = () => resolve(recorded); }));
  await openLibrary();
  await act(async () => { view.onCancelAudioSchedule(id); });
  expect(schedules().map((job) => job.bookId)).toEqual([id === 1 ? 2 : 1]);
  await act(async () => finish());
  expect(generate.mock.calls.map(([book]) => book)).toEqual(id === 1 ? [1, 2, 2] : [1, 1]);
  expect(schedules()).toEqual([]);
});

test("cancelling during the library refresh leaves no phantom job", async () => {
  const { list, generate } = setup();
  let refresh!: () => void;
  list.mockResolvedValueOnce(books).mockImplementationOnce(() => new Promise((resolve) => {
    refresh = () => resolve(books);
  }));
  await openLibrary();
  await act(async () => { view.onCancelAudioQueue(); refresh(); });
  expect(schedules()).toEqual([]);
  await act(async () => { view.onQueueAudio(books[0]); });
  expect(generate.mock.calls.map(([book]) => book)).toEqual([1, 1, 1, 1]);
});
