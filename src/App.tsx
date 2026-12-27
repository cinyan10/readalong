import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { clearBookAudio, completeAppExit, generatePartAudio, getTtsRevision, importBooks, listBooks, listMissingBookAudioParts, syncPartAlignment } from "@/lib/api";
import { errorMessage } from "@/lib/errors";
import type { BookAudioPart, BookSummary } from "@/types";
import { TooltipProvider } from "@/components/ui/tooltip";
import { LibraryView } from "@/features/library/LibraryView";
import { ReaderView } from "@/features/reader/ReaderView";
import { WordlistView } from "@/features/wordlist/WordlistView";
import { SettingsView } from "@/features/settings/SettingsView";
import { useSettings } from "@/lib/settings";
import { AUDIO_SCHEDULE_STORAGE_KEY, finishSchedule, isScheduleDue, parseAudioSchedules, type AudioSchedule } from "@/lib/audio-schedule";

type ViewState =
  | { kind: "library" }
  | { kind: "settings" }
  | { kind: "wordlist" }
  | { kind: "reader"; bookId: number; chapterIndex?: number };

export type LeaveRequestHandler = () => void;

type AudioJob = { book: BookSummary; speed: number; schedule?: AudioSchedule };

export type BookAudioQueueStatus = {
  activeBookId: number;
  activeBookTitle: string;
  completedParts: number;
  totalParts: number;
  currentPartPercent: number;
  queuedBookCount: number;
  cancelling: boolean;
};

function App() {
  const { audioGenerationSpeed } = useSettings();
  const [view, setView] = useState<ViewState>({ kind: "library" });
  const [books, setBooks] = useState<BookSummary[]>([]);
  const [loadingBooks, setLoadingBooks] = useState(true);
  const [importing, setImporting] = useState(false);
  const [audioQueueStatus, setAudioQueueStatus] = useState<BookAudioQueueStatus | null>(null);
  const [audioSchedules, setAudioSchedules] = useState(() => parseAudioSchedules(window.localStorage.getItem(AUDIO_SCHEDULE_STORAGE_KEY)));
  const audioSchedulesRef = useRef(audioSchedules);
  const leaveRequestHandlerRef = useRef<LeaveRequestHandler | null>(null);
  const queuedAudioBooksRef = useRef<AudioJob[]>([]);
  const queuedAudioBookIdsRef = useRef(new Set<number>());
  const activeAudioJobRef = useRef<AudioJob | null>(null);
  const audioQueueRunningRef = useRef(false);
  const cancelAudioQueueRef = useRef(false);
  const clearingAudioRef = useRef(false);

  const registerLeaveRequestHandler = useCallback((handler: LeaveRequestHandler) => {
    leaveRequestHandlerRef.current = handler;
    return () => {
      if (leaveRequestHandlerRef.current === handler) {
        leaveRequestHandlerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen("app-leave-requested", () => {
      const handler = leaveRequestHandlerRef.current;
      if (handler) {
        handler();
        return;
      }
      void completeAppExit();
    }).then((cleanup) => {
      if (disposed) {
        cleanup();
      } else {
        unlisten = cleanup;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ book_id: number; percent: number }>("part-audio-progress", (event) => {
      if (event.payload.book_id !== activeAudioJobRef.current?.book.id) {
        return;
      }
      setAudioQueueStatus((current) =>
        current
          ? { ...current, currentPartPercent: Math.max(0, Math.min(100, event.payload.percent)) }
          : current,
      );
    }).then((cleanup) => {
      if (disposed) {
        cleanup();
      } else {
        unlisten = cleanup;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const refreshLibrary = useCallback(async () => {
    setLoadingBooks(true);
    try {
      setBooks(await listBooks());
    } catch (error) {
      toast.error(errorMessage(error, "Failed to load library."));
    } finally {
      setLoadingBooks(false);
    }
  }, []);

  useEffect(() => {
    void refreshLibrary();
  }, [refreshLibrary]);

  const updateAudioSchedules = useCallback((next: AudioSchedule[], finished = false) => {
    try {
      window.localStorage.setItem(AUDIO_SCHEDULE_STORAGE_KEY, JSON.stringify(next));
    } catch {
      toast.error("Unable to save the audio schedule on this device.");
      // Do not immediately rerun a completed or failed job if storage is unavailable.
      if (!finished) return false;
    }
    audioSchedulesRef.current = next;
    setAudioSchedules(next);
    return true;
  }, []);

  const runAudioQueue = useCallback(async () => {
    if (audioQueueRunningRef.current) {
      return;
    }
    audioQueueRunningRef.current = true;
    try {
      while (queuedAudioBooksRef.current.length) {
        const item = queuedAudioBooksRef.current.shift();
        if (!item) {
          continue;
        }
        const { book, speed } = item;
        const cancelled = () => cancelAudioQueueRef.current || Boolean(item.schedule && !audioSchedulesRef.current.includes(item.schedule));
        if (cancelled()) {
          queuedAudioBookIdsRef.current.delete(book.id);
          continue;
        }
        activeAudioJobRef.current = item;
        const finish = (error?: string) => {
          if (item.schedule && !cancelled()) {
            updateAudioSchedules(finishSchedule(audioSchedulesRef.current, item.schedule, error), true);
          }
          activeAudioJobRef.current = null;
          queuedAudioBookIdsRef.current.delete(book.id);
        };
        let parts: BookAudioPart[];
        let ttsRevision: string;
        try {
          ttsRevision = await getTtsRevision(book.id);
          parts = await listMissingBookAudioParts(book.id);
          // A quit can land between publishing the WAV and writing the word timings.
          const pending = item.schedule?.pendingPart;
          if (pending && !cancelled() && !parts.some((part) =>
            part.chapter_index === pending.chapter_index && part.part_index === pending.part_index
          )) {
            await syncPartAlignment(book.id, pending.chapter_index, pending.part_index, false);
          }
        } catch (error) {
          toast.error(`Unable to prepare audio for ${book.title}.`, {
            description: errorMessage(error, "Failed to find missing audio parts."),
          });
          finish("Could not prepare audio.");
          continue;
        }

        if (cancelled() || !parts.length) {
          finish();
          continue;
        }

        let completedParts = 0;
        setAudioQueueStatus({
          activeBookId: book.id,
          activeBookTitle: book.title,
          completedParts,
          totalParts: parts.length,
          currentPartPercent: 0,
          queuedBookCount: queuedAudioBooksRef.current.length,
          cancelling: false,
        });

        for (const part of parts) {
          if (cancelled()) {
            break;
          }
          setAudioQueueStatus((current) =>
            current
              ? {
                  ...current,
                  completedParts,
                  currentPartPercent: 0,
                  queuedBookCount: queuedAudioBooksRef.current.length,
                }
              : current,
          );
          try {
            if (item.schedule) {
              const checkpoint = { ...item.schedule, pendingPart: part };
              if (!updateAudioSchedules(audioSchedulesRef.current.map((job) => job === item.schedule ? checkpoint : job))) break;
              item.schedule = checkpoint;
            }
            const recording = await generatePartAudio(book.id, part.chapter_index, part.part_index, false, speed, ttsRevision);
            if (item.schedule && !recording.alignment_available) {
              throw new Error(recording.alignment_error || "Audio saved, but word sync failed.");
            }
            completedParts += 1;
            setAudioQueueStatus((current) =>
              current ? { ...current, completedParts, currentPartPercent: 0 } : current,
            );
          } catch (error) {
            toast.error(`Audio generation stopped for ${book.title}.`, {
              description: errorMessage(error, "A book part could not be generated."),
            });
            break;
          }
        }

        finish(completedParts < parts.length ? "Audio generation stopped." : undefined);
        const latestBooks = await listBooks();
        setBooks(latestBooks);
        if (cancelAudioQueueRef.current) {
          break;
        }
      }
    } catch (error) {
      toast.error(errorMessage(error, "The audio queue could not continue."));
    } finally {
      activeAudioJobRef.current = null;
      audioQueueRunningRef.current = false;
      const wasCancelled = cancelAudioQueueRef.current;
      cancelAudioQueueRef.current = false;
      setAudioQueueStatus(null);
      if (wasCancelled) {
        toast.info("Audio queue cancelled after the active part.");
      }
      if (queuedAudioBooksRef.current.length) {
        void runAudioQueue();
      }
    }
  }, [updateAudioSchedules]);

  const enqueueBookAudio = useCallback(
    (book: BookSummary, speed = audioGenerationSpeed, schedule?: AudioSchedule) => {
      if (clearingAudioRef.current) return false;
      if (cancelAudioQueueRef.current) return false;
      if (queuedAudioBookIdsRef.current.has(book.id)) {
        toast.info(`${book.title} is already queued for audio.`);
        return false;
      }
      queuedAudioBookIdsRef.current.add(book.id);
      queuedAudioBooksRef.current.push({ book, speed, schedule });
      setAudioQueueStatus((current) =>
        current
          ? { ...current, queuedBookCount: queuedAudioBooksRef.current.length }
          : {
              activeBookId: book.id,
              activeBookTitle: book.title,
              completedParts: 0,
              totalParts: 0,
              currentPartPercent: 0,
              queuedBookCount: 0,
              cancelling: false,
            },
      );
      void runAudioQueue();
      return true;
    },
    [audioGenerationSpeed, runAudioQueue],
  );

  const scheduleBookAudio = useCallback((book: BookSummary, startsAt: string) => {
    const time = new Date(startsAt);
    if (!Number.isFinite(time.getTime()) || time.getTime() <= Date.now()) {
      toast.error("Choose a start time in the future.");
      return false;
    }
    const next = [...audioSchedulesRef.current.filter((schedule) => schedule.bookId !== book.id), {
      bookId: book.id, bookTitle: book.title, startsAt: time.toISOString(), speed: audioGenerationSpeed,
    }].sort((a, b) => Date.parse(a.startsAt) - Date.parse(b.startsAt));
    if (!updateAudioSchedules(next)) return false;
    toast.success(`Audio scheduled for ${time.toLocaleString()}.`);
    return true;
  }, [audioGenerationSpeed, updateAudioSchedules]);

  useEffect(() => {
    if (loadingBooks) return;
    const startDueSchedules = () => {
      for (const schedule of audioSchedulesRef.current) {
        if (!isScheduleDue(schedule) || queuedAudioBookIdsRef.current.has(schedule.bookId)) continue;
        const book = books.find((item) => item.id === schedule.bookId);
        if (!book) continue;
        enqueueBookAudio(book, schedule.speed, schedule);
      }
    };
    startDueSchedules();
    const timer = window.setInterval(startDueSchedules, 10_000);
    window.addEventListener("focus", startDueSchedules);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", startDueSchedules);
    };
  }, [audioSchedules, books, enqueueBookAudio, loadingBooks]);

  const cancelAudioQueue = useCallback(() => {
    if (!audioQueueRunningRef.current) {
      return;
    }
    const active = activeAudioJobRef.current;
    const remaining = audioSchedulesRef.current.filter((schedule) =>
      schedule !== active?.schedule && !queuedAudioBooksRef.current.some((job) => job.schedule === schedule),
    );
    if (remaining.length !== audioSchedulesRef.current.length && !updateAudioSchedules(remaining)) return;
    queuedAudioBooksRef.current = [];
    queuedAudioBookIdsRef.current.clear();
    if (active) {
      queuedAudioBookIdsRef.current.add(active.book.id);
    }
    cancelAudioQueueRef.current = true;
    setAudioQueueStatus((current) =>
      current ? { ...current, queuedBookCount: 0, cancelling: true } : current,
    );
  }, [updateAudioSchedules]);

  const handleClearBookAudio = async (book: BookSummary) => {
    if (clearingAudioRef.current || audioQueueRunningRef.current || queuedAudioBookIdsRef.current.size) {
      throw new Error("Wait for the audio queue to finish before clearing audio.");
    }
    if (audioSchedulesRef.current.some((schedule) => schedule.bookId === book.id)) {
      throw new Error("Cancel this book's audio schedule before clearing its audio.");
    }
    clearingAudioRef.current = true;
    try {
      await clearBookAudio(book.id);
      setBooks((current) => current.map((item) => item.id === book.id
        ? { ...item, audio_generated_parts: 0, audio_percent: 0 }
        : item));
    } finally {
      clearingAudioRef.current = false;
    }
  };

  const handleImport = async () => {
    const selected = await open({
      multiple: true,
      directory: false,
      filters: [{ name: "EPUB books", extensions: ["epub"] }],
    });
    const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
    if (!paths.length) {
      return;
    }

    setImporting(true);
    try {
      const summary = await importBooks(paths);
      setBooks(summary.books);
      if (summary.failed.length) {
        toast.error(`${summary.failed.length} import failed`, {
          description: summary.failed[0]?.message,
        });
      } else if (summary.imported) {
        toast.success(`Imported ${summary.imported} book${summary.imported === 1 ? "" : "s"}.`);
      } else {
        toast.info("Those books are already in your library.");
      }
    } catch (error) {
      toast.error(errorMessage(error, "Import failed."));
    } finally {
      setImporting(false);
    }
  };

  if (view.kind === "reader") {
    return (
      <ReaderView
        bookId={view.bookId}
        initialChapterIndex={view.chapterIndex}
        registerLeaveRequestHandler={registerLeaveRequestHandler}
        onBack={async () => {
          setView({ kind: "library" });
          await refreshLibrary();
        }}
      />
    );
  }

  if (view.kind === "wordlist") {
    return (
      <TooltipProvider>
        <WordlistView
          onBack={() => setView({ kind: "library" })}
          onOpenEntry={(entry) =>
            setView({
              kind: "reader",
              bookId: entry.book_id,
              chapterIndex: entry.chapter_index,
            })
          }
        />
      </TooltipProvider>
    );
  }

  if (view.kind === "settings") {
    return (
      <TooltipProvider>
        <SettingsView onBack={() => { void refreshLibrary(); setView({ kind: "library" }); }} />
      </TooltipProvider>
    );
  }

  return (
    <TooltipProvider>
      <LibraryView
        books={books}
        loading={loadingBooks}
        importing={importing}
        onImport={() => void handleImport()}
        onOpenWordlist={() => setView({ kind: "wordlist" })}
        onOpenSettings={() => setView({ kind: "settings" })}
        audioQueueStatus={audioQueueStatus}
        onQueueAudio={enqueueBookAudio}
        onClearAudio={handleClearBookAudio}
        onCancelAudioQueue={cancelAudioQueue}
        audioSchedules={audioSchedules}
        onScheduleAudio={scheduleBookAudio}
        onCancelAudioSchedule={(bookId) => updateAudioSchedules(audioSchedulesRef.current.filter((schedule) => schedule.bookId !== bookId))}
        onRetryAudioSchedule={(bookId) => updateAudioSchedules(audioSchedulesRef.current.map((schedule) =>
          schedule.bookId === bookId ? { ...schedule, lastError: undefined } : schedule,
        ))}
        onOpenBook={(book) =>
          setView({
            kind: "reader",
            bookId: book.id,
          })
        }
      />
    </TooltipProvider>
  );
}

export default App;
