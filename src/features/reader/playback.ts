type PlaybackAudio = Pick<HTMLAudioElement, "paused" | "play" | "pause">;

export function createPlaybackController(onError: (error: unknown) => void) {
  let requestId = 0;
  let pending: PlaybackAudio | null = null;

  const pause = (audio: PlaybackAudio) => {
    requestId += 1;
    pending = null;
    audio.pause();
  };
  const play = (audio: PlaybackAudio) => {
    if (pending === audio) {
      return;
    }
    const id = ++requestId;
    pending = audio;
    void audio.play().catch((error: unknown) => {
      // Pausing or changing the source can reject an unfinished play request.
      if (id === requestId && !(error instanceof Error && error.name === "AbortError")) {
        onError(error);
      }
    }).finally(() => {
      if (id === requestId) {
        pending = null;
      }
    });
  };

  return {
    play,
    pause,
    toggle(audio: PlaybackAudio) {
      if (pending === audio || !audio.paused) {
        pause(audio);
      } else {
        play(audio);
      }
    },
  };
}
