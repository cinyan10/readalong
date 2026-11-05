# Prepare a book's character voices

An AI agent reads the book, assigns speakers, and prepares the voice plan. Readalong executes that plan; it does not call an attribution model or redesign characters during audio generation.

## Export and annotate

Export source text from the active app's database without modifying it:

```sh
python3 scripts/book_audio_plan.py export --book-id 12 --output data/research/angel-source.json
```

The export includes the EPUB content hash and ordered paragraph blocks with exact text and SHA-256 text hashes. Read the surrounding scene and the original EPUB when needed, especially for thoughts marked with emphasis. A logical chapter can span multiple EPUB XHTML files around illustrations. Do not substitute the PC extractor's paragraph numbers for the Mac's block IDs.

Write a JSON plan with this structure:

```json
{
  "version": 1,
  "book_content_hash": "<64 lowercase hexadecimal characters>",
  "narrator_id": "amane",
  "characters": {
    "amane": {
      "name": "Amane Fujimiya",
      "voices": {
        "qwen": {"voice_id": "amane", "voice_version": "<server catalog version>"},
        "kokoro": {"voice_id": "am_fenrir", "voice_version": "<server catalog version>"}
      }
    }
  },
  "blocks": [
    {
      "block_index": 64,
      "text_hash": "<SHA-256 of the exact original paragraph>",
      "spans": [{"start": 0, "end": 20, "kind": "dialogue", "speaker": "amane"}]
    }
  ]
}
```

The example shows the shape only; its offsets are illustrative. Offsets count Unicode code points, start at zero, and exclude the ending position. They are Python string indices, not UTF-8 byte or JavaScript UTF-16 indices. Every prepared paragraph must be completely covered by contiguous nonempty spans. Supported kinds are `narration`, `dialogue`, and `thought`.

For first-person books, set `narrator_id` to the existing character ID and assign both that character's narration and dialogue to it. For third-person books such as Angel Next Door, create a separate narrator. Assign explicit internal thoughts to their thinker. Resolve viewpoint changes in the spans; the runtime does not guess. Leave unprepared paragraphs out of the plan; trying to generate them will request agent preparation.

## Prepare stable voices

Use the PC's existing voice preparation scripts to design an original Qwen reference once, preserving the WAV, its exact transcript, description, seed, and reusable clone prompt. Stop the serving GPU worker before loading VoiceDesign. Reuse the character's reference for every assigned line, including later volumes if the same cast is desired.

On Cinyan10-PC, run commands from `D:\Exa\Documents\Code\QwenTTS`. The manual API launcher is `Start-LanTTS.ps1`; setup and the administrator-only subnet firewall configuration are `Setup-LanTTS.ps1` and `Enable-LanTTSFirewall.ps1`. The service's operational reference is `LAN-API.md`. Stop a foreground launcher with Ctrl+C before preparing new voices.

For a new character, add its lowercase underscore ID and `character`, `description`, `reference_text`, and `seed` to `voices/cast.json`. Include that ID in a temporary `voice_preparation` scene in `samples/scenes.json`: the existing design tool only processes voices selected by scenes. Then run:

```powershell
.\.venv\Scripts\python.exe scripts\generate_samples.py --stage references --book voice_preparation
.\Prepare-ServiceVoices.ps1
.\Start-LanTTS.ps1
```

For an intentional change to an existing reference, use `Prepare-ServiceVoices.ps1 -RebuildPrompts`, restart the service, and refresh affected plan versions. Do not run voice design alongside the serving GPU worker.

Choose a Kokoro stock voice for each character separately. These voices approximate the intended casting; they are not clones of the designed Qwen references. Fetch the authenticated `/v1/voices` catalog and copy each engine's exact `voice_id` and `voice_version` into the plan. Updating server assets changes the version and requires updating the book plan. Never store the bearer token in the plan or commit it.

Agents can add static pronunciation directions without changing the book text:

```json
{
  "languages": {"qwen": "auto", "kokoro": "en-US"},
  "pronunciations": {
    "qwen": {
      "Amane Fujimiya": "あまね ふじみや",
      "Amane": "あまね",
      "Fujimiya": "ふじみや"
    }
  }
}
```

These optional top-level fields accept only the `qwen` and `kokoro` engines. Qwen accepts `auto` or `en-US`; Kokoro accepts `en-US`. Missing languages keep the request language, defaulting to `en-US`. Aliases and replacements must be nonempty strings without leading or trailing whitespace. Matching is case-sensitive, uses whole-word boundaries, and prefers longer aliases in one replacement pass, so replacing a full name does not cause a second replacement inside its spoken form.

The worker validates the original paragraph hash and offsets first, slices each original speaker span, applies that engine's aliases, and only then chunks the spoken text. Reader text, stored hashes, and span offsets stay unchanged. Actual synthesis text and language participate in the segment cache key. Plans without these fields retain the existing Qwen cache keys. Hiragana names use Qwen's `auto` mode; do not route mixed-language aliases through Kokoro's English-only mode.

The Angel first-chapter plan is prepared locally at `data/research/angel-next-door-manifest.json`. Its cast uses the existing Qwen `narrator`, `amane`, and `mahiru` references, with Kokoro `am_michael`, `am_fenrir`, and `af_heart`. Bind current server versions before installation. This plan covers all 46 paragraph blocks from 64 through 110, skipping the image at block 100. Original EPUB emphasis identifies Amane's thoughts in blocks 78, 82, and 96.

After the baseline chapter tests, the user requested a British female narrator and rejected the first Qwen candidate, `angel_narrator_british_female`. Replacement auditions use `angel_narrator_british_warm` and `angel_narrator_emma_reference`; the latter clones a saved stock synthetic Kokoro `bf_emma` reference. Auditions are under `data/audio/british-female-narrator-candidates/`. The staged preferred cast at `data/research/angel-next-door-british-female-manifest.json` uses the Emma-reference candidate unless subsequent feedback selects another voice, and Kokoro `bf_emma`. Character voices and source spans are preserved. Expand this plan for the scheduled whole-book run; keep the baseline audio intact for comparison.

Sentence auditions are under `data/audio/british-female-narrator-previews/`. Hiragana readings are `Amane Fujimiya` → `あまね ふじみや` and `Mahiru Shiina` → `まひる しいな`, preserving the English name order. The readings are verified against the [official character page](https://otonarino-tenshisama.jp/#character). These are synthesis-only experiments; the book source is unchanged. The Kokoro English pipeline's hiragana trial reads the glyphs as “Japanese letter,” so use romanized or phonetic names for Kokoro.

## Validate and install

```sh
python3 scripts/book_audio_plan.py validate --book-id 12 --plan data/research/angel-next-door-manifest.json
python3 scripts/book_audio_plan.py install --book-id 12 --plan data/research/angel-next-door-manifest.json
```

Installation validates source hashes and coverage, then atomically stores the plan at `<app-data>/book-audio/<EPUB-hash>/manifest.json`. Use `--data-dir` to select another installation. Existing audio remains intact; voice-plan changes produce a different render identity.

## Remote worker contract

`scripts/remote_generate_part.py --request request.json --response response.json` accepts the existing generator request plus `remote`: `url`, `engine`, `settings_path`, and `plan_path`. The private settings file contains the bearer `token`; request files should not contain it. Paragraph `text` must remain the original source text for offset and hash validation. Include `book_content_hash` inside `remote` to explicitly check EPUB identity.

Preview requests omit `plan_path` and set `remote.preview` to `true`. They use the server catalog's `narrator` Qwen voice or `am_michael` Kokoro voice. Remote requests never fall back to another engine.

For an agent-led audition, set `remote.preview_voice_id` to another catalog voice ID. `remote.language` defaults to `en-US`; Qwen's explicit `auto` option is available for mixed English/hiragana experiments. Kokoro rejects `auto`. Voice versions and language are included in the segment cache identity.

The desktop app sets `remote.transport` to `stdio`: the worker emits an `event: "tts_http"` JSON line containing only `endpoint` and `body`. Rust performs the authenticated HTTP request and returns one stdin JSON line with `status`, `headers`, and a downloaded staging-file `path`, or `error`. The worker deletes that staging file after reading it. This keeps credentials out of worker messages and lets the existing Rust HTTP client own application networking. CLI runs use the standard-library HTTP transport by default.

The application applies its existing pronunciation adjustments to Kokoro synthesis text after validating and slicing the original spans. Qwen receives original text unless the agent saves explicit pronunciation aliases in the plan. The user approved hiragana names with Qwen `auto`; the staged preferred plan includes those settings. A pronunciation revision separates the application's Kokoro segment cache from standalone CLI renders; source text and annotation offsets remain unchanged.

The worker splits long spans within 1,200 characters and 100 words, checks returned voice versions and WAV structure, caches complete segments, and downloads atomically. Completed segments survive interruption. It assembles spans into original paragraph WAVs, adds a 0.75-second pause between paragraphs, and publishes the part only after every paragraph succeeds. Rust supplies the pause in the request and uses the same value when computing alignment offsets. Paragraph spacing is included in the render identity and paragraph cache hashes; synthesis segments remain reusable when only spacing changes. The Mac's existing alignment worker then aligns the original paragraph text against those WAVs.

Run the deterministic checks with:

```sh
python3 -m unittest discover -s tests -p 'test_book_audio_plan.py'
```

## Live chapter acceptance

The named Rust test below renders the installed first-chapter plan through the application's Rust HTTP transport, assembles its audio, runs local alignment, and registers both in the active reader database. It intentionally writes audio records for Angel Next Door (book ID 12); it is excluded from normal tests. Run each engine separately with the PC service available:

```sh
READALONG_TTS_ACCEPTANCE_ENGINE=kokoro cargo test --manifest-path src-tauri/Cargo.toml render_angel_first_chapter -- --ignored --nocapture
READALONG_TTS_ACCEPTANCE_ENGINE=qwen cargo test --manifest-path src-tauri/Cargo.toml render_angel_first_chapter -- --ignored --nocapture
```

Completed segments are reusable after interruption. The first logical chapter is reader chapter index 4 in this import; derive it from the chapter title rather than treating raw EPUB chapter indices as reader indices. Generated assets live under `<app-data>/audio/book-12/chapter-4/part-0/remote-<engine>-<render-hash>/`, where the render hash includes the saved plan and paragraph spacing. Existing single-voice assets remain separate.

The baseline chapter completed with both engines: Qwen produced 468.42 seconds with 1,359 of 1,400 alignment words mapped (97.1%); Kokoro produced 557.82 seconds with 1,330 mapped (95.0%). Both outputs were 24 kHz mono PCM16, with no clipped samples and timestamps within bounds. Interruption/resume, native playback, seeking, word highlighting, engine switching, and cached playback with the PC stopped were verified. These chapter outputs use the original narrator cast; replacement narrator auditions are separate. Full-book generation is scheduled for 04:00 on 5 November 2026, Europe/Berlin, and is not part of the completed chapter acceptance. At the measured Qwen rate, the whole book may take about 30 hours.

The scheduled run's full preparation covers all 2,530 imported paragraph blocks, including front matter, the afterword, and the bonus story. Agent-reviewed fragments and manual label provenance are saved under `data/research/angel-plan-blocks-*.json`. The merged plan separates narration, 72 Amane thought spans, and character dialogue. All 16 first-person afterword paragraphs use the `saekisan` character identity. Anonymous sports-crowd and exam-score classmates retain separate role identities; a reused voice actor does not assert they are the same person. Block 1356 follows the source's explicit feminine attribution to Mahiru and retains a review note about the awkward viewpoint transition. These assignments were checked for complete source coverage, exact hashes, and contiguous code-point offsets; they have not all received listening review.

The publisher URL list exhausted Qwen's output allowance even after the service increased its URL budget. The saved Qwen pronunciation map now includes agent-authored spoken forms for publisher and catalog links, such as “Yen Press dot com.” The original source remains unchanged. The spoken-form retry succeeded, and compatible cached segments were preserved when installing the revised plan. Full-book generation can now run and resume through the [CLI](cli.md), without an open desktop window or an unlocked screen.
