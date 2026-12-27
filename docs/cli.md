# Readalong CLI

Run these commands from the repository. They use the same Rust audio generation, private server settings, saved speaker plan, segment cache, SQLite records, and local word alignment as the desktop reader. No window or unlocked desktop is needed.

```sh
bun run cli books
bun run cli audio check
bun run cli audio status 12 --speed 1
bun run cli audio generate 12 --speed 1
bun run cli audio stop
```

`generate` renders the whole book, reuses compatible completed parts and segments, and defaults to exactly 1×. Running it again resumes interrupted work. The installed plan selects the narrator and character voices; Angel Next Door currently uses Qwen's Emma-reference narrator, automatic language mode, and hiragana name aliases. Changing `--speed` separates segment caches and regenerates incompatible paragraph audio.

Paragraphs have a 0.75-second pause for breathing room. Spacing changes use a separate render identity and alignment, while retaining compatible speech segments.

Output is JSON. Generation emits one JSON object per progress event, including the chapter, part, paragraph counts, and timestamp. Errors go to stderr and return a nonzero exit code. `status` reports compatible completed parts, the latest saved progress, and the last CLI error. Server rejection details are retained so failures can be diagnosed without a disappearing toast. The token is read from the private settings file and is never included in CLI output.

Paragraph counts and progress percentages describe the current part. `completed_parts` and `total_parts` describe the whole book. The CLI counts a part as complete once both the recording and its word timings are available. The desktop library counts playable recordings, including those still waiting for word sync. Rerunning `generate` can finish word sync without rendering compatible audio again.

To leave a render running after closing the terminal:

```sh
mkdir -p data/audio
nohup bun run cli audio generate 12 --speed 1 > data/audio/angel-generation.log 2>&1 < /dev/null &
```

The CLI needs both computers powered, awake, and connected while rendering. Screen locking is fine. `audio stop` waits for the active synthesis request to return, then stops before the next worker event; completed segments remain saved. Alignment already in progress finishes before stopping. A filesystem lock prevents another CLI or an updated desktop reader from generating concurrently. Closing an older running desktop build before CLI generation avoids its older locking behavior.

All commands accept `--data-dir PATH`; the default is the reader's macOS application data directory. The repository launcher builds the Rust executable incrementally. A standalone release binary can also be built with:

```sh
cargo build --release --manifest-path src-tauri/Cargo.toml --bin readalong-cli
```
