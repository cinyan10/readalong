import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { act, Children, isValidElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import * as events from "@tauri-apps/api/event";
import * as tooltip from "../src/components/ui/tooltip";
import { ReaderView } from "../src/features/reader/ReaderView";
import * as settings from "../src/lib/settings";

const chapters = [0, 1].map((index) => ({
  title: `Chapter ${index + 1}`, chapter_index: index, start_block_index: index, end_block_index: index,
  parts: [{ part_index: 0, start_block_index: index, end_block_index: index }],
}));
const loads: string[] = [];
let finish: (() => void) | undefined;
let root: Root;
let view: ReactNode;
const globals = ["window", "document", "IntersectionObserver", "IS_REACT_ACT_ENVIRONMENT", "fetch", "AudioContext"].map((key) => ({
  key, original: Object.getOwnPropertyDescriptor(globalThis, key),
}));

async function invoke(command: string, { chapterIndex: index }: { chapterIndex: number }) {
  const part = {
    book_id: 1, chapter_index: index, part_index: 0, audio_path: `part-${index}.wav`,
    generated_at: "first", duration_seconds: 120, alignment_available: true,
  };
  const token = { block_index: index, token_index: 0, text: "A", normalized_text: "a", start_time: 0, end_time: 99 };
  switch (command) {
    case "get_reader": return {
      id: 1, title: "Test", chapters, total_progress_units: 2,
      progress: { progress_percent: 0, last_chapter_index: 0, last_block_index: 0, last_part_index: 0, last_audio_time_seconds: null },
    };
    case "get_chapter": return { ...chapters[index], blocks: [{ block_index: index, kind: "paragraph", text: "A", tokens: [token] }] };
    case "get_part_audio": return part;
    case "get_part_alignment": return { ...part, tokens: [token] };
    case "generate_part_audio":
    case "sync_part_alignment":
      await new Promise<void>((resolve) => { finish = resolve; });
      return { ...part, generated_at: "second", tokens: [token] };
    case "save_bookmark": return { chapter_index: index, ...token };
    case "save_progress": return;
    case "list_book_highlights":
    case "list_wordlist_entries": return [];
    default: throw new Error(command);
  }
}

// Capture the controls and token map from ReaderView while running its real React effects.
type ViewProps = {
  children?: ReactNode; className?: string; "aria-label"?: string; onClick?: () => void;
  currentTime?: number; onSeek?: (seconds: number) => void;
  timedTokensByKey?: Map<string, unknown>; bookmarkedTokenKey?: string;
};
function props(node: ReactNode = view): ViewProps[] {
  return Children.toArray(node).flatMap((element) => isValidElement<ViewProps>(element)
    ? [element.props, ...props(element.props.children ?? null)] : []);
}

async function click(label: string) {
  const control = props().find((item) => item["aria-label"] === label || Children.toArray(item.children).includes(label));
  if (!control?.onClick) throw new Error(`Missing control: ${label}`);
  await act(async () => control.onClick!());
}

beforeEach(async () => {
  const document = Object.assign(new EventTarget(), {
    nodeType: 9, documentElement: { scrollHeight: 1000 }, querySelectorAll: () => [], getElementById: () => null,
  });
  const window = Object.assign(new EventTarget(), {
    document, HTMLIFrameElement: class {}, localStorage: { getItem: () => null, setItem: () => {} },
    __TAURI_INTERNALS__: { invoke, convertFileSrc: (path: string) => path },
    setTimeout, clearTimeout, scrollTo: () => {}, innerHeight: 1000, scrollY: 0,
    requestAnimationFrame: (callback: () => void) => callback(), cancelAnimationFrame: () => {},
  });
  Object.assign(globalThis, {
    document, window, IS_REACT_ACT_ENVIRONMENT: true, IntersectionObserver: class { observe() {} disconnect() {} },
    fetch: async (url: string) => { loads.push(url); return new Response(new Uint8Array(4)); },
    AudioContext: class { async decodeAudioData() { return { duration: 120 }; } async close() {} },
  });
  spyOn(events, "listen").mockResolvedValue(() => {});
  spyOn(settings, "useSettings").mockReturnValue({ audioGenerationSpeed: 1 } as ReturnType<typeof settings.useSettings>);
  spyOn(tooltip, "TooltipProvider").mockImplementation(({ children }) => { view = children; return <></>; });
  loads.length = 0;
  finish = undefined;
  const container = Object.assign(new EventTarget(), { nodeType: 1, ownerDocument: document, tagName: "DIV" });
  root = createRoot(container as unknown as HTMLElement);
  await act(async () => { root.render(<ReaderView bookId={1} onBack={() => {}} registerLeaveRequestHandler={() => () => {}} />); });
});

afterEach(async () => {
  try {
    await act(async () => root.unmount());
  } finally {
    mock.restore();
    for (const { key, original } of globals) {
      if (original) Object.defineProperty(globalThis, key, original);
      else Reflect.deleteProperty(globalThis, key);
    }
  }
});

test.each(["Regenerate", "Resync words"])("finishing %s after navigation preserves the new chapter's audio and timing", async (label) => {
  await click(label);
  await act(async () => props().filter((item) => item.className?.startsWith("toc-item"))[1].onClick!());
  await act(async () => finish!());
  expect(loads).toEqual(["part-0.wav", "part-1.wav"]);
  expect([...props().find((item) => item.timedTokensByKey)!.timedTokensByKey!.keys()]).toEqual(["1:0"]);
});

test("regeneration reloads a replacement recording at the same path", async () => {
  await click("Regenerate");
  await act(async () => finish!());
  expect(loads).toEqual(["part-0.wav", "part-0.wav"]);
});

test("saving a bookmark preserves the loaded recording and playback position", async () => {
  await act(async () => props().find((item) => item.onSeek)!.onSeek!(47));
  await click("Save bookmark");
  expect(props().find((item) => item.timedTokensByKey)?.bookmarkedTokenKey).toBe("0:0");
  expect(loads).toEqual(["part-0.wav"]);
  expect(props().find((item) => item.onSeek)?.currentTime).toBe(47);
});
