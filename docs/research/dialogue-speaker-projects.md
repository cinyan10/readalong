# Dialogue speaker attribution and multi-voice audiobooks

Checked against primary repositories and official documentation on 2026-11-04. This is source inspection, not an installation or accuracy benchmark on `angel_next_door`.

## Most relevant projects

| Project | Identifies who says each quote? | Approach and useful reference | Main limitation |
| --- | --- | --- | --- |
| [BookNLP](https://github.com/booknlp/booknlp) | Yes | English entity recognition, name clustering, coreference, quotation attribution. `.quotes` contains quote token boundaries, attributed mention, and character ID; `.tokens` supplies original-document offsets. Local inference after model download. | English; book-length coreference remains imperfect and can merge distinct characters. No TTS. |
| [E2A-SML](https://github.com/DrewThomasson/E2A-SML) | Yes | BookNLP analysis, character voice assignment, then an SML file for ebook2audiobook. The clearest compact example of attribution feeding voice switching. | Analysis is explicitly English only; changing `--language` changes the voice library. Separate Python/BookNLP environment. |
| [Audiobook Creator](https://github.com/prakharsr/audiobook-creator) | Yes | Two LLM passes: discover the cast, then attribute dialogue to the known cast. Produces `speaker_attributed_book.jsonl`; Kokoro/Orpheus supply voices. OpenAI-compatible endpoint can be local, such as LM Studio. | LLM quality and cost vary; current dialogue preprocessing assumes double-quoted spans. GPL-3.0 implementation. |
| [VoxNovel](https://github.com/DrewThomasson/VoxNovel) | Yes | BookNLP → per-character TTS. Includes a GUI to inspect and manually correct speaker assignments in `book.csv`. | BookNLP's English attribution limitation still applies; broader TTS language support does not establish multilingual attribution. |
| [ebook2audiobook](https://github.com/DrewThomasson/ebook2audiobook) | Attribution is supplied by E2A-SML | Supports `[voice:/path/to/voice/file]...[/voice]` and explicitly links E2A-SML for automatic tagging. Useful rendering/export reference. | Its broad TTS language support is separate from automatic identification of dialogue speakers. |
| [epub2tts](https://github.com/aedocw/epub2tts) | Not established by its documented workflow | Documents a selected voice and manual voice changes per chapter using `% <speaker>`. | A multi-speaker TTS engine or chapter voice switch does not identify novel characters. |

The BookNLP output contract and coreference caveat are documented in its [README](https://github.com/booknlp/booknlp#usage). Its MIT license makes it a simpler direct reuse candidate than copying GPL application code. [BookNLP license](https://github.com/booknlp/booknlp/blob/main/LICENSE).

## Implementation details worth borrowing

E2A-SML's [`core.py`](https://github.com/DrewThomasson/E2A-SML/blob/main/sml_extractor/core.py) explicitly instantiates `BookNLP("en", ...)`. Its [`sml_generator.py`](https://github.com/DrewThomasson/E2A-SML/blob/main/sml_extractor/sml_generator.py) walks token-level quote boundaries, maps character IDs to names, and creates consecutive same-speaker segments. Unknown IDs fall back to the narrator. This is a useful architectural reference; for Readalong, retaining an explicit `unknown` value would make uncertain dialogue reviewable instead of silently presenting it as narration.

Audiobook Creator's [`character_extraction_llm.py`](https://github.com/prakharsr/audiobook-creator/blob/main/utils/character_extraction_llm.py) supplies previous/following context, asks the LLM to select from a fixed character list, validates the returned name with an enum, and permits `unknown`. It separates quoted speech from narration before matching. Its `r'"[^"]+"'` preprocessing needs adaptation for curly quotes, Japanese quotation marks, nested quotes, and multi-paragraph dialogue. The important reusable idea is a persistent cast plus constrained contextual matching; multilingual LLM capability alone does not fix quote segmentation.

VoxNovel explicitly documents its [manual correction stage](https://github.com/DrewThomasson/VoxNovel#gui) for incorrectly assigned BookNLP quotes. A review stage is established practice in the closest existing workflow, not evidence that attribution is solved perfectly.

## Newer research baseline

[ModernBookNLP_QA](https://github.com/gasmichel/ModernBookNLP_QA) is the official code for *Fast and Accurate Quotation Attribution in Literary Texts*. It replaces BookNLP's attribution model with direct/joint scoring variants. Its [library README](https://github.com/gasmichel/ModernBookNLP_QA/blob/main/ModernBookNLP/README.md) reports improved LitBank quotation attribution and preserves an `entity,quote,coref` pipeline. This is worth comparing against original BookNLP for an English evaluation, but its published literary benchmarks do not establish accuracy on translated light novels or Japanese text. It is an attribution research implementation, not an audiobook app.

## Reuse the existing Kokoro renderer

Kokoro already accepts a selected voice per synthesis call in its [official inference example](https://github.com/hexgrad/kokoro#usage). Its [official voice inventory](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md) includes British English `bf_emma`, `bf_isabella`, `bm_george`, and `bm_fable`, among others. Those are available casting options, not recommendations validated by listening to this book. Speaker attribution can therefore be added before the existing renderer without replacing the TTS model.

The same voice inventory warns of weakness on very short utterances, especially below 10–20 tokens, and rushing on long utterances above 400 tokens. Tiny alternating dialogue turns need listening checks; splitting a paragraph into speakers may expose quality issues that whole-paragraph narration avoided. Combine only adjacent spans belonging to the same speaker when doing so preserves the source order.

## Optional Gemini rendering constraint

Google's current [TTS documentation](https://ai.google.dev/gemini-api/docs/speech-generation#limitations) limits a single multi-speaker request to two speakers using prebuilt voices. The guide now describes newer Gemini 3.8 models as well as earlier models; do not copy its request schema into an older SDK integration without checking the selected model. A narrator plus two characters already exceeds that two-speaker request limit. Per-speaker turn generation, followed by ordered audio assembly, is the straightforward route for a larger cast. TTS expects speaker assignments; this limit does not solve attribution.

## Suggested Readalong direction

This is an integration recommendation, not implemented behavior:

1. Evaluate attribution on one representative chapter of the local `angel_next_door` text before generating a full book. Include untagged back-and-forth dialogue, pronouns, narration between quotes, and name aliases.
2. Preserve the original reader text and offsets. Store speaker annotations alongside source spans, with stable cast IDs, aliases, `narrator`, and `unknown`; keep voice choice separate from identity.
3. For an English edition, compare BookNLP or ModernBookNLP against contextual LLM attribution. For a Japanese/Chinese edition, do not route it through the English BookNLP pipeline; use a language-appropriate segmentation and attribution experiment.
4. Review a small labeled sample and uncertain assignments before synthesis. Never assume alternating dialogue must alternate between exactly two characters.
5. Reuse Readalong's audio generation only after speaker spans are stable. Assign one voice per cast member and a narrator voice, then synthesize in source order.

No dependency was installed, no book was uploaded to a service, and no audio was generated for this research. Repository documentation and source code establish available approaches, not their accuracy on this user's book.
