import { RefreshCwIcon, XIcon } from "lucide-react";
import { useRef, type MouseEvent as ReactMouseEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { clearDictionaryImageCache } from "@/lib/api";
import type { LookupDialogState, ReaderImage } from "../reader-types";
import { LookupImages } from "./LookupImages";
import { clampNumber } from "../reader-utils";

export function LookupDialog({
  lookup,
  onClose,
  onRefresh,
  onMove,
  onPlayPronunciation,
  onOpenImage,
}: {
  lookup: LookupDialogState;
  onClose: () => void;
  onRefresh: () => void;
  onMove: (x: number, y: number) => void;
  onPlayPronunciation: (audioUrl: string) => void;
  onOpenImage: (image: ReaderImage) => void;
}) {
  const result = lookup.result;
  const choice = result?.context_definition;
  const examples = choice?.examples ?? [];
  // `word` is the resolved Oxford headword; `selected_word` may be an inflection.
  const displayWord = result?.word || lookup.word;
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const startDrag = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) {
      return;
    }
    const target = event.target;
    if (target instanceof Element && target.closest("button")) {
      return;
    }
    event.preventDefault();
    const dialog = dialogRef.current;
    const startX = event.clientX;
    const startY = event.clientY;
    const startLeft = lookup.x;
    const startTop = lookup.y;
    const width = dialog?.offsetWidth ?? 380;
    const height = dialog?.offsetHeight ?? 260;
    const maxLeft = Math.max(8, window.innerWidth - width - 8);
    const maxTop = Math.max(72, window.innerHeight - height - 8);

    const move = (moveEvent: MouseEvent) => {
      onMove(
        clampNumber(startLeft + moveEvent.clientX - startX, 8, maxLeft),
        clampNumber(startTop + moveEvent.clientY - startY, 72, maxTop),
      );
    };
    const stop = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", stop);
    };

    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", stop);
  };

  return (
    <div
      ref={dialogRef}
      className="lookup-dialog"
      style={{ left: lookup.x, top: lookup.y }}
      role="dialog"
      aria-label={`${displayWord} lookup`}
      onMouseDown={(event) => event.stopPropagation()}
    >
      <div className="lookup-toolbar" onMouseDown={startDrag}>
        <div className="lookup-title">
          <strong>{displayWord}</strong>
          <div className="lookup-badges">
            {result?.cefr_level ? <Badge variant="secondary">{result.cefr_level}</Badge> : null}
            {result?.word_type ? <Badge variant="outline">{result.word_type}</Badge> : null}
          </div>
        </div>
        <div className="lookup-actions">
          <Button variant="ghost" size="icon" onClick={() => {
            if (result?.image_query) clearDictionaryImageCache(result.image_query);
            onRefresh();
          }} disabled={lookup.loading || lookup.enriching} aria-label="Refresh lookup" title="Refresh lookup">
            <RefreshCwIcon />
          </Button>
          <Button variant="ghost" size="icon" onClick={onClose} aria-label="Close lookup" title="Close lookup">
            <XIcon />
          </Button>
        </div>
      </div>

      {lookup.loading ? (
        <div className="lookup-loading">
          <Skeleton className="h-4 w-3/4" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : null}

      {lookup.error ? <p className="lookup-error">{lookup.error}</p> : null}

      {result ? (
        <div className="lookup-content">
          {result.phonetics.length ? (
            <div className="lookup-pronunciation">
              {result.audio_url ? (
                <button type="button" className="lookup-phonetic-button" onClick={() => onPlayPronunciation(result.audio_url)}>
                  {result.phonetics.join("  ")}
                </button>
              ) : (
                <span>{result.phonetics.join("  ")}</span>
              )}
            </div>
          ) : null}

          {!lookup.enriching && !result.in_context_meaning.trim() ? (
            <p role="status" className="text-xs text-muted-foreground">Contextual meaning unavailable. Refresh to try again.</p>
          ) : null}

          {!choice?.matched && !result.in_context_meaning.trim() ? (
            <section className="lookup-section">
              <h3>Oxford definitions</h3>
              {result.definitions.map((sense) => (
                <p key={`${sense.entry_id}:${sense.number}`}>
                  <b>{sense.word_type} {sense.number}. </b>{sense.definition}
                </p>
              ))}
            </section>
          ) : null}

          {choice?.matched && choice.definition ? (
            <section className="lookup-section">
              <h3>Oxford definition</h3>
              <p>
                {choice.definition_number ? <b>Definition {choice.definition_number}. </b> : null}
                {choice.definition}
              </p>
            </section>
          ) : null}

          {lookup.enriching ? <p role="status" className="text-xs text-muted-foreground">Explaining in context…</p> : null}
          <LookupSection title="In context" body={result.in_context_meaning} />

          <LookupSection title="Literal meaning" body={result.original_meaning} />

          {examples.length ? (
            <section className="lookup-section">
              <h3>Examples</h3>
              <div className="lookup-examples">
                {examples.slice(0, 3).map((example) => (
                  <blockquote key={example}>{boldLookupWord(example, lookup.word, displayWord)}</blockquote>
                ))}
              </div>
            </section>
          ) : null}

          {lookup.wordlistContext ? (
            <section className="lookup-section">
              <h3>Saved sentence</h3>
              <p className="lookup-saved-context">{boldLookupWord(lookup.wordlistContext, lookup.word, displayWord)}</p>
            </section>
          ) : null}

          {result.image_query ? (
            <LookupImages key={`${lookup.blockIndex}:${lookup.tokenIndex}:${result.image_query}`} query={result.image_query} onOpenImage={onOpenImage} />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function boldLookupWord(text: string, selectedWord: string, headword: string) {
  const words = [...new Set([selectedWord, headword].map((word) => word.trim()).filter(Boolean))].sort(
    (left, right) => right.length - left.length,
  );
  if (!words.length) {
    return text;
  }
  const expression = new RegExp(`\\b(${words.map(escapeRegex).join("|")})\\b`, "gi");
  const parts = text.split(expression);
  return parts.map((part, index) =>
    index % 2 === 1 ? <strong key={`${part}-${index}`}>{part}</strong> : part,
  );
}

function escapeRegex(value: string) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function LookupSection({ title, body }: { title: string; body: string }) {
  if (!body.trim()) {
    return null;
  }
  return (
    <section className="lookup-section">
      <h3>{title}</h3>
      <p>{body}</p>
    </section>
  );
}
