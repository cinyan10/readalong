import { Channel, invoke } from "@tauri-apps/api/core";

import type {
  BookSearchResult,
  AudioPreviewPayload,
  BookAudioPart,
  BookSummary,
  ChapterPayload,
  DictionaryLookup,
  DictionaryImage,
  ImportSummary,
  PartAlignmentPayload,
  PartAudioPayload,
  ReaderHighlight,
  ReaderPayload,
  ReadingBookmark,
  WordlistEntry,
} from "@/types";

export function listBooks() {
  return invoke<BookSummary[]>("list_books");
}

const dictionaryImageRequests = new Map<string, Promise<DictionaryImage[]>>();

export function openDictionaryImageSource(url: string) {
  return invoke<void>("open_dictionary_image_source", { url });
}

export function clearDictionaryImageCache(query: string) {
  dictionaryImageRequests.delete(query);
}

export function searchDictionaryImages(query: string): Promise<DictionaryImage[]> {
  const cached = dictionaryImageRequests.get(query);
  if (cached) return cached;
  const request = invoke<DictionaryImage[]>("search_dictionary_images", { query }).catch((error) => {
    if (dictionaryImageRequests.get(query) === request) dictionaryImageRequests.delete(query);
    throw error;
  });
  dictionaryImageRequests.set(query, request);
  return request;
}

export function clearBookAudio(bookId: number) {
  return invoke<void>("clear_book_audio", { bookId });
}

export function listMissingBookAudioParts(bookId: number) {
  return invoke<BookAudioPart[]>("list_missing_book_audio_parts", { bookId });
}

export function importBooks(paths: string[]) {
  return invoke<ImportSummary>("import_books", { paths });
}

export function getReader(bookId: number) {
  return invoke<ReaderPayload>("get_reader", { bookId });
}

export function completeAppExit() {
  return invoke<void>("complete_app_exit");
}

export type SaveBookmarkInput = {
  bookId: number;
  chapterIndex: number;
  partIndex: number;
  blockIndex: number;
  tokenIndex: number;
  word: string;
  rootWord: string;
  scrollRatio: number;
  progressPercent: number;
};

export function saveBookmark(input: SaveBookmarkInput) {
  return invoke<ReadingBookmark>("save_bookmark", {
    bookId: input.bookId,
    chapterIndex: input.chapterIndex,
    partIndex: input.partIndex,
    blockIndex: input.blockIndex,
    tokenIndex: input.tokenIndex,
    word: input.word,
    rootWord: input.rootWord,
    scrollRatio: input.scrollRatio,
    progressPercent: input.progressPercent,
  });
}

export function getChapter(bookId: number, chapterIndex: number) {
  return invoke<ChapterPayload>("get_chapter", { bookId, chapterIndex });
}

export function searchBook(bookId: number, query: string) {
  return invoke<BookSearchResult[]>("search_book", { bookId, query });
}

export function lookupWord(word: string, context: string, cefrLevel: string, rootWord: string, refresh = false) {
  return invoke<DictionaryLookup>("lookup_word", {
    word,
    context,
    cefrLevel,
    rootWord,
    refresh,
  });
}

export function lookupWordAt(bookId: number, blockIndex: number, tokenIndex: number, refresh = false, onDefinitions?: (result: DictionaryLookup) => void) {
  let settled = false;
  const channel = onDefinitions ? new Channel<DictionaryLookup>((result) => {
    if (!settled) onDefinitions(result);
  }) : undefined;
  return invoke<DictionaryLookup>("lookup_word_at", {
    bookId,
    blockIndex,
    tokenIndex,
    refresh,
    onDefinitions: channel,
  }).finally(() => { settled = true; });
}

export function listWordlistEntries() {
  return invoke<WordlistEntry[]>("list_wordlist_entries");
}

export function listBookWordlistEntries(bookId: number) {
  return invoke<WordlistEntry[]>("list_book_wordlist_entries", { bookId });
}

export type AddWordlistEntryInput = {
  bookId: number;
  chapterIndex: number;
  blockIndex: number;
  tokenIndex: number;
  word: string;
  rootWord: string;
  context: string;
  cefrLevel: string;
};

export function addWordlistEntry(input: AddWordlistEntryInput) {
  return invoke<WordlistEntry>("add_wordlist_entry", {
    bookId: input.bookId,
    chapterIndex: input.chapterIndex,
    blockIndex: input.blockIndex,
    tokenIndex: input.tokenIndex,
    word: input.word,
    rootWord: input.rootWord,
    context: input.context,
    cefrLevel: input.cefrLevel,
  });
}

export function deleteWordlistEntry(rootWord: string) {
  return invoke<boolean>("delete_wordlist_entry", { rootWord });
}

export function listBookHighlights(bookId: number) {
  return invoke<ReaderHighlight[]>("list_book_highlights", { bookId });
}

export type ToggleHighlightInput = {
  bookId: number;
  chapterIndex: number;
  blockIndex: number;
  startTokenIndex: number;
  endTokenIndex: number;
  startOffset: number;
  endOffset: number;
  text: string;
};

export function toggleHighlight(input: ToggleHighlightInput) {
  return invoke<ReaderHighlight | null>("toggle_highlight", {
    bookId: input.bookId,
    chapterIndex: input.chapterIndex,
    blockIndex: input.blockIndex,
    startTokenIndex: input.startTokenIndex,
    endTokenIndex: input.endTokenIndex,
    startOffset: input.startOffset,
    endOffset: input.endOffset,
    text: input.text,
  });
}

export function getPartAudio(bookId: number, chapterIndex: number, partIndex: number) {
  return invoke<PartAudioPayload | null>("get_part_audio", { bookId, chapterIndex, partIndex });
}

export function generateAudioPreview(speed: number) {
  return invoke<AudioPreviewPayload>("generate_audio_preview", { speed });
}

export type TtsSettings = { url: string; token: string; engine: "qwen" | "kokoro" };
export function getTtsSettings() { return invoke<TtsSettings>("get_tts_settings"); }
export function getTtsRevision(bookId: number) { return invoke<string>("get_tts_revision", { bookId }); }
export function saveTtsSettings(settings: TtsSettings) { return invoke<void>("save_tts_settings", { settings }); }
export function checkTtsConnection(settings: TtsSettings) { return invoke<string>("check_tts_connection", { settings }); }

export function getPartAlignment(bookId: number, chapterIndex: number, partIndex: number) {
  return invoke<PartAlignmentPayload | null>("get_part_alignment", { bookId, chapterIndex, partIndex });
}

export function generatePartAudio(
  bookId: number,
  chapterIndex: number,
  partIndex: number,
  regenerate: boolean,
  speed: number,
  expectedTtsRevision?: string,
) {
  return invoke<PartAudioPayload>("generate_part_audio", {
    bookId,
    chapterIndex,
    partIndex,
    regenerate,
    speed,
    expectedTtsRevision,
  });
}

export function syncPartAlignment(bookId: number, chapterIndex: number, partIndex: number, regenerate: boolean) {
  return invoke<PartAlignmentPayload>("sync_part_alignment", {
    bookId,
    chapterIndex,
    partIndex,
    regenerate,
  });
}

export type SaveProgressInput = {
  bookId: number;
  chapterIndex: number;
  partIndex: number;
  blockIndex: number;
  scrollRatio: number;
  progressPercent: number;
  audioTimeSeconds?: number | null;
  audioDurationSeconds?: number | null;
  lastPlayingBlockIndex?: number | null;
  lastPlayingTokenIndex?: number | null;
};

export function saveProgress(input: SaveProgressInput) {
  return invoke<void>("save_progress", {
    bookId: input.bookId,
    chapterIndex: input.chapterIndex,
    partIndex: input.partIndex,
    blockIndex: input.blockIndex,
    scrollRatio: input.scrollRatio,
    progressPercent: input.progressPercent,
    audioTimeSeconds: input.audioTimeSeconds ?? null,
    audioDurationSeconds: input.audioDurationSeconds ?? null,
    lastPlayingBlockIndex: input.lastPlayingBlockIndex ?? null,
    lastPlayingTokenIndex: input.lastPlayingTokenIndex ?? null,
  });
}

export function prefetchReadBlock(bookId: number, blockIndex: number) {
  return invoke<void>("prefetch_read_block", { bookId, blockIndex });
}
