import { convertFileSrc } from "@tauri-apps/api/core";
import { AudioLinesIcon, BookMarkedIcon, BookOpenTextIcon, ClockIcon, ImportIcon, LibraryIcon, SettingsIcon, Trash2Icon, XIcon } from "lucide-react";
import { useEffect, useState, type MouseEvent as ReactMouseEvent } from "react";
import { toast } from "sonner";

import type { BookSummary } from "@/types";
import type { BookAudioQueueStatus } from "@/App";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";
import { ThemeModeControl } from "@/components/ThemeModeControl";
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { nextOvernightStart, type AudioSchedule } from "@/lib/audio-schedule";
import { useSettings } from "@/lib/settings";
import { errorMessage } from "@/lib/errors";

export function LibraryView({
  books,
  loading,
  importing,
  onImport,
  onOpenWordlist,
  onOpenSettings,
  onOpenBook,
  audioQueueStatus,
  onQueueAudio,
  onClearAudio,
  onCancelAudioQueue,
  audioSchedules,
  onScheduleAudio,
  onCancelAudioSchedule,
  onRetryAudioSchedule,
}: {
  books: BookSummary[];
  loading: boolean;
  importing: boolean;
  onImport: () => void;
  onOpenWordlist: () => void;
  onOpenSettings: () => void;
  onOpenBook: (book: BookSummary) => void;
  audioQueueStatus: BookAudioQueueStatus | null;
  onQueueAudio: (book: BookSummary) => void;
  onClearAudio: (book: BookSummary) => Promise<void>;
  onCancelAudioQueue: () => void;
  audioSchedules: AudioSchedule[];
  onScheduleAudio: (book: BookSummary, startsAt: string) => boolean;
  onCancelAudioSchedule: (bookId: number) => void;
  onRetryAudioSchedule: (bookId: number) => void;
}) {
  const [contextMenu, setContextMenu] = useState<{ book: BookSummary; x: number; y: number } | null>(null);
  const [scheduleBook, setScheduleBook] = useState<BookSummary | null>(null);
  const [clearAudioBook, setClearAudioBook] = useState<BookSummary | null>(null);
  const [clearingAudio, setClearingAudio] = useState(false);
  const [startsAt, setStartsAt] = useState(nextOvernightStart);
  const { audioGenerationSpeed } = useSettings();

  useEffect(() => {
    const dismiss = () => setContextMenu(null);
    window.addEventListener("mousedown", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      window.removeEventListener("mousedown", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, []);

  useEffect(() => {
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setContextMenu(null);
      }
    };
    window.addEventListener("keydown", dismissOnEscape);
    return () => window.removeEventListener("keydown", dismissOnEscape);
  }, []);

  const openContextMenu = (event: ReactMouseEvent, book: BookSummary) => {
    event.preventDefault();
    const width = 220;
    const height = 132;
    setContextMenu({
      book,
      x: Math.min(event.clientX, window.innerWidth - width - 12),
      y: Math.min(event.clientY, window.innerHeight - height - 12),
    });
  };

  const clearAudioDisabledReason = (book: BookSummary) => {
    if (audioQueueStatus) return "Wait for the audio queue to finish.";
    if (audioSchedules.some((schedule) => schedule.bookId === book.id)) {
      return "Cancel this book's audio schedule first.";
    }
    return undefined;
  };

  const handleClearAudio = async () => {
    if (!clearAudioBook || clearingAudio) return;
    setClearingAudio(true);
    try {
      await onClearAudio(clearAudioBook);
      toast.success(`Audio cleared for ${clearAudioBook.title}.`);
      setClearAudioBook(null);
    } catch (error) {
      toast.error(errorMessage(error, "Failed to clear audio."));
    } finally {
      setClearingAudio(false);
    }
  };

  return (
    <main className="min-h-screen bg-background text-foreground">
      <header className="sticky top-0 z-10 border-b bg-background/95 backdrop-blur">
        <div className="mx-auto flex h-16 w-full max-w-7xl items-center justify-between px-6">
          <div className="flex items-center gap-3">
            <div className="flex size-9 items-center justify-center rounded-md bg-primary text-primary-foreground">
              <BookOpenTextIcon aria-hidden="true" />
            </div>
            <div>
              <h1 className="text-base font-semibold">Readalong</h1>
              <p className="text-xs text-muted-foreground">{books.length ? `${books.length} books` : "Local reader"}</p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <ThemeModeControl />
            <Button variant="ghost" size="icon" onClick={onOpenSettings} aria-label="Open settings" title="Settings">
              <SettingsIcon />
            </Button>
            <Button variant="secondary" onClick={onOpenWordlist}>
              <BookMarkedIcon data-icon="inline-start" />
              Word list
            </Button>
            <Button onClick={onImport} disabled={importing}>
              <ImportIcon data-icon="inline-start" />
              {importing ? "Importing" : "Import"}
            </Button>
          </div>
        </div>
      </header>

      <section className="mx-auto flex w-full max-w-7xl flex-col gap-8 px-6 py-8">
        {audioSchedules.length ? (
          <div className="flex flex-col gap-3 rounded-lg border p-4" aria-label="Scheduled audio generation">
            <div>
              <h2 className="text-sm font-semibold">Scheduled audio</h2>
              <p className="mt-1 text-xs text-muted-foreground">Keep Readalong open and your computer awake. Missed start times run when you reopen the app.</p>
            </div>
            {audioSchedules.map((schedule) => (
              <div key={schedule.bookId} className="flex items-center gap-3">
                <ClockIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium">{schedule.bookTitle}</p>
                  <p className="text-xs text-muted-foreground">{new Date(schedule.startsAt).toLocaleString()} · {schedule.speed}×</p>
                  {schedule.lastError ? <p className="text-xs text-destructive">{schedule.lastError}</p> : null}
                </div>
                {schedule.lastError ? (
                  <Button variant="outline" size="sm" onClick={() => onRetryAudioSchedule(schedule.bookId)}>Retry</Button>
                ) : null}
                <Button variant="ghost" size="icon" aria-label={`Cancel scheduled audio for ${schedule.bookTitle}`} onClick={() => onCancelAudioSchedule(schedule.bookId)}>
                  <XIcon />
                </Button>
              </div>
            ))}
          </div>
        ) : null}
        {audioQueueStatus ? (
          <div className="audio-queue-status" aria-live="polite">
            <AudioLinesIcon aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <p>{audioQueueStatus.cancelling ? "Stopping audio queue" : "Generating book audio"}</p>
              <span className="truncate">
                {audioQueueStatus.activeBookTitle}
                {audioQueueStatus.totalParts
                  ? ` · ${audioQueueStatus.completedParts}/${audioQueueStatus.totalParts} parts`
                  : " · Preparing parts"}
              </span>
            </div>
            {audioQueueStatus.queuedBookCount ? (
              <span className="audio-queue-pending">+{audioQueueStatus.queuedBookCount} queued</span>
            ) : null}
            <Button
              variant="ghost"
              size="icon"
              onClick={onCancelAudioQueue}
              disabled={audioQueueStatus.cancelling}
              aria-label="Cancel audio queue"
              title="Cancel audio queue"
            >
              <XIcon />
            </Button>
          </div>
        ) : null}
        {loading ? (
          <LibrarySkeleton />
        ) : books.length ? (
          <div className="library-grid">
            {books.map((book) => (
              <BookTile
                key={book.id}
                book={book}
                audioQueueStatus={audioQueueStatus}
                onOpen={() => onOpenBook(book)}
                onContextMenu={(event) => openContextMenu(event, book)}
              />
            ))}
          </div>
        ) : (
          <Empty className="rounded-md border border-dashed bg-muted/20">
            <EmptyHeader>
              <EmptyTitle>Your shelf is empty</EmptyTitle>
              <EmptyDescription>Import an EPUB and start reading locally without audio setup.</EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button onClick={onImport} disabled={importing}>
                <ImportIcon data-icon="inline-start" />
                {importing ? "Importing" : "Import EPUB"}
              </Button>
            </EmptyContent>
          </Empty>
        )}
      </section>
      {contextMenu ? (
        <div
          className="library-context-menu"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            onClick={() => {
              onQueueAudio(contextMenu.book);
              setContextMenu(null);
            }}
          >
            <AudioLinesIcon aria-hidden="true" />
            Generate missing audio
          </button>
          <button
            type="button"
            onClick={() => {
              setStartsAt(nextOvernightStart());
              setScheduleBook(contextMenu.book);
              setContextMenu(null);
            }}
          >
            <ClockIcon aria-hidden="true" />
            Schedule audio…
          </button>
          <button
            type="button"
            data-variant="destructive"
            disabled={Boolean(clearAudioDisabledReason(contextMenu.book))}
            title={clearAudioDisabledReason(contextMenu.book)}
            onClick={() => {
              setClearAudioBook(contextMenu.book);
              setContextMenu(null);
            }}
          >
            <Trash2Icon aria-hidden="true" />
            Clear audio…
          </button>
        </div>
      ) : null}
      <AlertDialog open={Boolean(clearAudioBook)} onOpenChange={(open) => {
        if (!open && !clearingAudio) setClearAudioBook(null);
      }}>
        <AlertDialogContent aria-busy={clearingAudio}>
          <AlertDialogHeader>
            <AlertDialogTitle>Clear this book’s audio?</AlertDialogTitle>
            <AlertDialogDescription>
              Delete all generated audio and word timing files for {clearAudioBook?.title} to free up space.
              Your book, reading progress, bookmarks, and saved words will stay. You can generate audio again later.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={clearingAudio}>Cancel</AlertDialogCancel>
            <Button
              variant="destructive"
              disabled={clearingAudio || Boolean(clearAudioBook && clearAudioDisabledReason(clearAudioBook))}
              onClick={() => void handleClearAudio()}
            >
              {clearingAudio ? "Clearing audio…" : "Clear audio"}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <AlertDialog open={Boolean(scheduleBook)} onOpenChange={(open) => { if (!open) setScheduleBook(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Schedule audio generation</AlertDialogTitle>
            <AlertDialogDescription>
              Generate missing audio for {scheduleBook?.title} at {audioGenerationSpeed}×. Keep Readalong open and your computer awake at the selected time.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <form className="flex flex-col gap-4" onSubmit={(event) => {
            event.preventDefault();
            if (scheduleBook && onScheduleAudio(scheduleBook, startsAt)) setScheduleBook(null);
          }}>
            <label className="flex flex-col gap-2 text-sm font-medium">
              Start time (local time)
              <input className="h-10 rounded-md border bg-background px-3 text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring" type="datetime-local" required value={startsAt} onChange={(event) => setStartsAt(event.target.value)} />
            </label>
            <p className="text-xs leading-5 text-muted-foreground">Schedules are saved on this device. If the app is closed or your computer is asleep, generation starts when it is available again. Books run one at a time.</p>
            <AlertDialogFooter>
              <AlertDialogCancel type="button">Cancel</AlertDialogCancel>
              <Button type="submit">Schedule audio</Button>
            </AlertDialogFooter>
          </form>
        </AlertDialogContent>
      </AlertDialog>
    </main>
  );
}

function BookTile({
  book,
  audioQueueStatus,
  onOpen,
  onContextMenu,
}: {
  book: BookSummary;
  audioQueueStatus: BookAudioQueueStatus | null;
  onOpen: () => void;
  onContextMenu: (event: ReactMouseEvent) => void;
}) {
  const coverSrc = book.cover_asset_path ? convertFileSrc(book.cover_asset_path) : null;
  const progress = Math.round(book.progress_percent);
  const isGenerating = audioQueueStatus?.activeBookId === book.id;
  const liveAudioPercent = isGenerating && book.audio_total_parts > 0 && audioQueueStatus.totalParts > 0
    ? ((book.audio_generated_parts + audioQueueStatus.completedParts + audioQueueStatus.currentPartPercent / 100) / book.audio_total_parts) * 100
    : book.audio_percent;
  const audioPercent = Math.max(0, Math.min(100, liveAudioPercent));
  return (
    <article className="book-tile" onContextMenu={onContextMenu}>
      <button className="book-open" type="button" onClick={onOpen} aria-label={`Open ${book.title}`}>
        <div className="cover-frame">
          {coverSrc ? (
            <img src={coverSrc} alt="" className="cover-image" />
          ) : (
            <div className="cover-fallback">
              <LibraryIcon aria-hidden="true" />
              <span>{initials(book.title)}</span>
            </div>
          )}
        </div>
        <span className="cover-title" aria-hidden="true">
          {book.title}
        </span>
      </button>
      <div className="book-metrics">
        <div className="book-progress" aria-label={`${progress}% read`}>
          <ProgressRing percent={book.progress_percent} />
          <span>Read {progress}%</span>
        </div>
        <div className="book-progress book-audio-progress" aria-label={audioLabel(book, audioPercent, isGenerating)}>
          <ProgressRing percent={audioPercent} tone="audio" />
          <span>{isGenerating ? "Generating" : audioLabel(book, audioPercent, false)}</span>
        </div>
      </div>
    </article>
  );
}

function ProgressRing({ percent, tone }: { percent: number; tone?: "audio" }) {
  const radius = 18;
  const circumference = 2 * Math.PI * radius;
  const clampedPercent = Math.max(0, Math.min(100, percent));
  const offset = circumference * (1 - clampedPercent / 100);

  return (
    <svg className={`progress-ring${tone ? ` progress-ring-${tone}` : ""}`} viewBox="0 0 48 48" aria-hidden="true">
      <circle className="progress-ring-track" cx="24" cy="24" r={radius} />
      <circle
        className="progress-ring-fill"
        cx="24"
        cy="24"
        r={radius}
        style={{ strokeDasharray: circumference, strokeDashoffset: offset }}
      />
    </svg>
  );
}

function audioLabel(book: BookSummary, percent: number, isGenerating: boolean) {
  if (isGenerating) {
    return "Generating audio";
  }
  if (!book.audio_total_parts || percent <= 0) {
    return "No audio";
  }
  if (percent >= 100) {
    return "Ready";
  }
  return `Partial ${Math.round(percent)}%`;
}

function LibrarySkeleton() {
  return (
    <div className="library-grid">
      {Array.from({ length: 6 }).map((_, index) => (
        <div key={index} className="book-tile">
          <Skeleton className="shelf-skeleton-cover" />
          <Skeleton className="shelf-skeleton-progress" />
        </div>
      ))}
    </div>
  );
}


function initials(title: string) {
  return title
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((word) => word[0]?.toUpperCase())
    .join("");
}
