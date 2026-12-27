import type { ChapterBlock, ChapterPayload, ChapterSummary, ReaderPayload, ReadingProgress, TimedToken } from "@/types";
import type { AudioQueueItem, ChapterFindMatch, ColorMode } from "./reader-types";

export function blockDomId(blockIndex: number) {
  return `reader-block-${blockIndex}`;
}

export function formatChapterTitle(title: string) {
  return title.replace(/^(\d+)\s+/, "$1 ");
}

export function countWords(text: string) {
  return text.match(/[\p{L}\p{N}]+(?:['’.-][\p{L}\p{N}]+)*/gu)?.length ?? 0;
}

export function chapterAudioQueueItems(summary: ChapterSummary, chapter: ChapterPayload): AudioQueueItem[] {
  const items: AudioQueueItem[] = [];
  for (const part of summary.parts) {
    let effort = 0;
    let paragraphCount = 0;
    for (const block of chapter.blocks) {
      if (block.kind !== "paragraph" || block.block_index < part.start_block_index || block.block_index > part.end_block_index) {
        continue;
      }
      const length = block.text.trim().length;
      if (!length) continue;
      effort += length;
      paragraphCount += 1;
    }
    if (!paragraphCount) continue;
    items.push({
      chapterIndex: summary.chapter_index,
      chapterTitle: summary.title,
      partIndex: part.part_index,
      partTitle: part.title,
      paragraphCount,
      effort,
    });
  }
  return items;
}

export function formatClock(seconds: number) {
  if (!Number.isFinite(seconds) || seconds <= 0) {
    return "0:00";
  }
  const whole = Math.floor(seconds);
  const minutes = Math.floor(whole / 60);
  const remainingSeconds = whole % 60;
  return `${minutes}:${String(remainingSeconds).padStart(2, "0")}`;
}

export function formatDuration(seconds: number) {
  if (!Number.isFinite(seconds) || seconds <= 0) {
    return "";
  }
  const rounded = Math.ceil(seconds);
  if (rounded < 60) {
    return `${rounded}s`;
  }
  const minutes = Math.floor(rounded / 60);
  const remainingSeconds = rounded % 60;
  if (minutes < 60) {
    return remainingSeconds > 0 ? `${minutes}m ${remainingSeconds}s` : `${minutes}m`;
  }
  const hours = Math.floor(minutes / 60);
  const remainingMinutes = minutes % 60;
  return remainingMinutes > 0 ? `${hours}h ${remainingMinutes}m` : `${hours}h`;
}

export function clampNumber(value: number, min: number, max: number) {
  if (!Number.isFinite(value)) {
    return min;
  }
  return Math.max(min, Math.min(max, value));
}

export function findLastIndex<T>(items: T[], predicate: (item: T) => boolean) {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (predicate(items[index])) {
      return index;
    }
  }
  return -1;
}

export function isEditableTarget(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return Boolean(target.closest("input, textarea, select, [contenteditable='true']"));
}

export function currentScrollRatio() {
  const maxScroll = Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
  if (maxScroll <= 0) {
    return 0;
  }
  return clampNumber(window.scrollY / maxScroll, 0, 1);
}

export function scheduleScrollRestore(callback: () => void) {
  window.requestAnimationFrame(() => {
    window.requestAnimationFrame(callback);
  });
}

export function restoreScrollPosition(progress: ReadingProgress, chapter: ChapterPayload) {
  scheduleScrollRestore(() => {
    const maxScroll = Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
    if (maxScroll > 0 && progress.last_read_at) {
      window.scrollTo({ top: clampNumber(progress.last_scroll_ratio, 0, 1) * maxScroll });
      return;
    }

    const target = chapter.blocks.find((block) => block.block_index >= progress.last_block_index);
    if (target) {
      document.getElementById(blockDomId(target.block_index))?.scrollIntoView({ block: "center" });
    } else {
      window.scrollTo({ top: 0 });
    }
  });
}

export function readingProgressPercent(reader: ReaderPayload, chapter: ChapterPayload | null, blockIndex: number) {
  if (reader.total_progress_units <= 0) {
    return reader.progress.progress_percent;
  }

  const progressChapter = reader.chapters.find(
    (item) => blockIndex >= item.start_block_index && blockIndex <= item.end_block_index,
  );
  if (!progressChapter) {
    return reader.progress.progress_percent;
  }

  let currentUnits = progressChapter.progress_start_unit;
  if (progressChapter.contributes_to_progress && chapter?.chapter_index === progressChapter.chapter_index) {
    currentUnits += chapter.blocks
      .filter((block) => block.kind === "paragraph" && block.block_index < blockIndex)
      .reduce((total, block) => total + block.text.length, 0);
  }

  const percent = (currentUnits / reader.total_progress_units) * 100;
  return Math.min(100, Math.max(0, Math.round(percent * 10) / 10));
}

export function findSavedPlayingToken(tokens: TimedToken[], progress: ReadingProgress) {
  if (progress.last_playing_block_index === null || progress.last_playing_token_index === null) {
    return null;
  }
  return (
    tokens.find(
      (token) =>
        token.block_index === progress.last_playing_block_index &&
        token.token_index === progress.last_playing_token_index,
    ) ?? null
  );
}

export function timedTokenAtTime(tokens: TimedToken[], time: number) {
  return (
    tokens.find((token) => time >= token.start_time && time < token.end_time) ??
    [...tokens].reverse().find((token) => token.start_time <= time) ??
    null
  );
}

export function readerNavigationTarget(
  blocks: ChapterBlock[],
  current: { block_index: number; token_index: number } | null,
  unit: "sentence" | "paragraph",
  direction: -1 | 0 | 1,
) {
  const starts: { block_index: number; token_index: number }[] = [];
  const segmenter = new Intl.Segmenter("en", { granularity: "sentence" });
  for (const block of blocks) {
    if (block.kind !== "paragraph") continue;
    const text = block.tokens.map((token) => token.text).join("");
    const boundaries = unit === "paragraph" ? [0] : Array.from(segmenter.segment(text), (segment) => segment.index);
    let offset = 0;
    let boundaryIndex = 0;
    block.tokens.forEach((token, tokenIndex) => {
      if (token.normalized_text && boundaryIndex < boundaries.length && offset >= boundaries[boundaryIndex]) {
        starts.push({ block_index: block.block_index, token_index: tokenIndex });
        while (boundaryIndex < boundaries.length && boundaries[boundaryIndex] <= offset) boundaryIndex += 1;
      }
      offset += token.text.length;
    });
  }
  if (!starts.length) return null;
  const index = current ? findLastIndex(starts, (start) =>
    start.block_index < current.block_index ||
    (start.block_index === current.block_index && start.token_index <= current.token_index),
  ) : -1;
  if (index < 0) return starts[0];
  return starts[clampNumber(index + direction, 0, starts.length - 1)];
}

export function caseInsensitiveTextRange(text: string, query: string) {
  const needle = query.trim().toLocaleLowerCase();
  if (needle.length < 2) {
    return null;
  }
  const start = text.toLocaleLowerCase().indexOf(needle);
  return start === -1 ? null : { start, end: start + needle.length };
}

export function findChapterMatches(chapter: ChapterPayload | null, query: string) {
  const needle = query.trim().toLocaleLowerCase();
  if (!chapter || !needle) {
    return [];
  }
  const matches: ChapterFindMatch[] = [];
  for (const block of chapter.blocks) {
    if (block.kind !== "paragraph") {
      continue;
    }
    const haystack = block.text.toLocaleLowerCase();
    let start = haystack.indexOf(needle);
    while (start !== -1) {
      matches.push({
        blockIndex: block.block_index,
        start,
        end: start + needle.length,
      });
      start = haystack.indexOf(needle, start + needle.length);
    }
  }
  return matches;
}

export function closestChapterFindMatchIndex(matches: ChapterFindMatch[], fallbackBlockIndex: number | null) {
  if (!matches.length) {
    return 0;
  }
  const viewportTop = 0;
  const viewportBottom = window.innerHeight;
  const viewportCenter = viewportBottom / 2;
  let bestDomIndex = -1;
  let bestDomDistance = Number.POSITIVE_INFINITY;
  let bestFallbackIndex = 0;
  let bestFallbackDistance = Number.POSITIVE_INFINITY;

  matches.forEach((match, index) => {
    const element = document.getElementById(blockDomId(match.blockIndex));
    if (element) {
      const bounds = element.getBoundingClientRect();
      const distance =
        bounds.bottom < viewportTop
          ? viewportTop - bounds.bottom
          : bounds.top > viewportBottom
            ? bounds.top - viewportBottom
            : Math.abs((bounds.top + bounds.bottom) / 2 - viewportCenter);
      if (distance < bestDomDistance) {
        bestDomDistance = distance;
        bestDomIndex = index;
      }
      return;
    }

    if (fallbackBlockIndex !== null) {
      const distance = Math.abs(match.blockIndex - fallbackBlockIndex);
      if (distance < bestFallbackDistance) {
        bestFallbackDistance = distance;
        bestFallbackIndex = index;
      }
    }
  });

  return bestDomIndex === -1 ? bestFallbackIndex : bestDomIndex;
}

export function timedTokenKey(blockIndex: number, tokenIndex: number) {
  return `${blockIndex}:${tokenIndex}`;
}

export function colorModeStorageKey() {
  return "readalong:color-mode";
}

export function storedColorMode(): ColorMode {
  const stored = window.localStorage.getItem(colorModeStorageKey());
  return stored === "cefr" ? "cefr" : "frequency";
}

export function shouldIgnorePlaybackShortcut(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
}
