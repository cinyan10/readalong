// AVPlayer can deadlock WebKit's UI thread on macOS during pause/resume.
// Keep the audio context running and pause only the buffer source instead.
// shortcut: decode one part in memory; use streamed PCM if parts outgrow available memory.
export class BufferAudio extends EventTarget {
  private context?: AudioContext;
  private buffer: AudioBuffer | null = null;
  private source: AudioBufferSourceNode | null = null;
  private offset = 0;
  private startedAt = 0;
  private request = 0;
  private timer: ReturnType<typeof setInterval> | undefined;
  private loading: Promise<void> | null = null;
  private abort: AbortController | null = null;
  private url = "";
  private playing = false;

  constructor(context?: AudioContext) {
    super();
    this.context = context;
  }

  get src() { return this.url; }
  set src(value: string) {
    // Regeneration replaces the recording at the same path.
    this.loadReset();
    this.url = value;
  }
  get duration() { return this.buffer?.duration ?? 0; }
  get readyState() { return this.buffer ? 4 : 0; }
  get paused() { return !this.playing; }
  get currentTime() {
    return Math.min(this.duration || Infinity, this.offset + (this.source ? this.audioContext.currentTime - this.startedAt : 0));
  }
  set currentTime(value: number) {
    if (!Number.isFinite(value)) return;
    const resume = this.source !== null;
    this.stopSource();
    this.offset = Math.max(0, Math.min(value, this.duration || Infinity));
    if (resume && this.buffer) this.startSource();
    this.dispatchEvent(new Event("timeupdate"));
    this.dispatchEvent(new Event("seeked"));
  }
  private get audioContext() {
    return this.context ??= new AudioContext();
  }

  setBuffer(buffer: AudioBuffer) {
    this.buffer = buffer;
    this.dispatchEvent(new Event("loadedmetadata"));
  }

  copyFrom(audio: BufferAudio) {
    if (this.src === audio.src && this.buffer === audio.buffer) return;
    this.src = audio.src;
    this.buffer = audio.buffer;
  }

  removeAttribute(name: string) { if (name === "src") this.src = ""; }

  private loadReset() {
    this.pause();
    this.abort?.abort();
    this.abort = null;
    this.loading = null;
    this.buffer = null;
    this.offset = 0;
  }

  private ensureLoaded(): Promise<void> {
    if (this.buffer) return Promise.resolve();
    if (this.loading) return this.loading;
    if (!this.src) return Promise.reject(new Error("No audio source selected."));
    const abort = this.abort = new AbortController();
    this.loading = (async () => {
      const response = await fetch(this.src, { signal: abort.signal, cache: "no-store" });
      if (!response.ok) throw new Error(`Unable to load audio (${response.status}).`);
      const buffer = await this.audioContext.decodeAudioData(await response.arrayBuffer());
      if (abort.signal.aborted) throw new DOMException("Source changed", "AbortError");
      this.setBuffer(buffer);
    })().catch((error) => {
      if (this.abort === abort) this.loading = null;
      throw error;
    });
    return this.loading;
  }

  load() {
    if (!this.src) return;
    void this.ensureLoaded().catch((error: unknown) => {
      if (!(error instanceof Error && error.name === "AbortError")) {
        this.dispatchEvent(new CustomEvent("error", { detail: error }));
      }
    });
  }

  async play() {
    if (this.playing) return;
    const request = ++this.request;
    this.playing = true;
    try {
      await this.ensureLoaded();
      if (this.audioContext.state === "suspended") await this.audioContext.resume();
      if (request !== this.request || !this.playing) return;
      if (this.offset >= this.duration) this.offset = 0;
      this.startSource();
      this.dispatchEvent(new Event("play"));
    } catch (error) {
      if (request === this.request) this.playing = false;
      throw error;
    }
  }

  pause() {
    ++this.request;
    const wasPlaying = this.playing;
    this.offset = this.currentTime;
    this.playing = false;
    this.stopSource();
    if (wasPlaying) this.dispatchEvent(new Event("pause"));
  }

  private startSource() {
    const source = this.audioContext.createBufferSource();
    source.buffer = this.buffer;
    source.connect(this.audioContext.destination);
    source.onended = () => {
      if (this.source !== source) return;
      this.offset = this.duration;
      this.playing = false;
      this.stopSource();
      this.dispatchEvent(new Event("timeupdate"));
      this.dispatchEvent(new Event("pause"));
      this.dispatchEvent(new Event("ended"));
    };
    this.startedAt = this.audioContext.currentTime;
    this.source = source;
    source.start(0, this.offset);
    this.timer = setInterval(() => this.dispatchEvent(new Event("timeupdate")), 250);
  }

  private stopSource() {
    clearInterval(this.timer);
    if (!this.source) return;
    this.source.onended = null;
    this.source.stop();
    this.source.disconnect();
    this.source = null;
  }

  dispose() {
    this.loadReset();
    void this.context?.close();
    this.context = undefined;
  }
}
