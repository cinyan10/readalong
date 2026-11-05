# Character voices: Angel Next Door feasibility

Research date: 2026-11-04.

Speaker attribution is feasible for the English translation of *The Angel Next Door Spoils Me Rotten, Vol. 1*. The smallest useful approach is to annotate text spans with stable character IDs, review unresolved cases, and reuse the existing Kokoro generator with a fixed voice per character. This inspection establishes feasibility, not a measured accuracy rate or an implemented feature.

## Local evidence

Inspected the active desktop app's database in read-only mode: `~/Library/Application Support/com.cinyan10.readalong/readalong.sqlite3`, book ID 12, content hash `5df730934c5bc0b5b70e2a13d1b591de32add4021e3562e644a0e9008c56e030`. Also checked the original imported EPUB's thought markup. Block IDs below refer to this import; they are not printed page numbers or reader chapter numbers.

Across the imported book, 2,530 paragraph blocks include front matter and end matter. Of these, 1,466 contain an opening curly double quotation mark, and 54 contain at least two opening and two closing curly double quotation marks. There are 1,521 same-block quotation-pair candidates, counted as `min(opening_count, closing_count)` per paragraph. These are punctuation counts, not verified counts of dialogue turns or speakers.

The local sample files are in ignored `data/research/`: `angel-next-door-speaker-labels.json` records the assistant's contextual judgments, and `angel-next-door-speaker-sample.json` expands them into exact source spans. Across 31 selected blocks, the sample contains 32 dialogue spans (31 assigned and one unresolved), two thought spans, and 16 narration spans. These deliberately selected examples are not a full-book annotation or an accuracy estimate. No book text was uploaded to a separate attribution service.

| Source block | Short excerpt or structure | Attribution | Evidence |
| --- | --- | --- | --- |
| 64 / 84 | “What’re you doing?” | Amane Fujimiya | Following narration identifies Amane as the person addressing Mahiru. |
| 90 | “Fujimiya? May I help you?” | Mahiru Shiina | She addresses Amane by surname; the following narration confirms Mahiru remembered his name. |
| 93 / 94 | Concern about the rain / refusal of help | Amane / Mahiru | The surrounding exchange and description of Mahiru's voice anchor the turns. |
| 101 | “Ah, I see,” + attribution | Amane, then narrator | This continues the park exchange across an image-only XHTML file. |
| 130 | Itsuki's speech → narration → more speech | Itsuki, narrator, Itsuki | The narration mentions both Itsuki and Amane. Assigning the whole paragraph to one voice would voice narration incorrectly. |
| 149 | Mahiru's speech → narration → more speech | Mahiru, narrator, Mahiru | The same speaker resumes after an action beat. |
| 1112 / 1113 | Calling Itsuki / greeting “Chi” | Chitose / Itsuki | Following narration identifies Chitose's arrival. Block 324 establishes Chi as her nickname. The name in a quote is often the addressee. |
| 1118–1132 | Three-person conversation | Itsuki / Amane / Chitose | Explicit tags anchor the scene; the untagged replies follow the exchange. Itsuki speaks again at 1132. Simple global alternation would fail. |
| 78 / 96 | Internal thoughts | Amane's thoughts | Original EPUB uses `<em>`; stored block text loses this distinction. Keep these distinct from spoken dialogue. |
| 1960 | Excited agreement about ordering pizza | Unresolved | The immediate tag says “he said,” following Amane's reply, but block 1961 describes Chitose's excitable voice. Keep this reviewable rather than silently forcing a speaker. |

The sample is the research assistant's own annotation after reading context. Checks passed for source identity, quotation coverage in the selected blocks, valid speaker IDs, contiguous offsets, exact reconstruction of every selected paragraph, and JSON round-trip serialization. Sample offsets count Unicode code points, not JavaScript UTF-16 code units. There is no independent human gold standard, no trained attribution model run, and no full-book accuracy claim.

## Proposed minimum pipeline

1. Read a complete logical chapter or scene, retaining block IDs. Include context on both sides of each target passage. An image-only XHTML split must not reset conversation state.
2. Build a book-level cast and alias map from the text: for example, Amane/Fujimiya, Mahiru/Shiina, Itsuki/Akazawa, and Chitose/Shirakawa/Chi. Context still resolves ambiguous surnames; an alias map alone cannot distinguish relatives.
3. Separate narration, dialogue, and internal thoughts into exact source spans. Use quote punctuation as a boundary hint, then contextual reasoning to determine the speaker. Preserve EPUB emphasis if thoughts need their own treatment; emphasis alone is not proof of a thought.
4. Have the attribution step return only character IDs, offsets, evidence, and a review flag. Slice the original text locally rather than letting a model rewrite it. Validate complete, ordered, non-overlapping coverage, known speaker IDs, and matching source hashes. Use an explicit unknown value when evidence is insufficient. Model confidence is not a measured probability of correctness.
5. Save the annotations and corrections once. Fix a character-to-voice map for the book. Unknown spans use the narrator until reviewed. For the first version, the narrator can also read thoughts while keeping their semantic label separate.
6. Render each span with its assigned Kokoro voice, concatenate spans back into the existing paragraph WAV, then assemble the part and run the existing paragraph-based alignment.

Kokoro already accepts a `voice` argument per generation call. Its official catalog lists multiple British male and female voices, so the existing British-English pipeline can provide an initial cast without a new speech model. An illustrative, unauditioned map is narrator `bf_emma`, Amane `bm_george`, Mahiru `bf_isabella`, Itsuki `bm_fable`, and Chitose `bf_lily`. These are stock voices, not replicas of anime actors. Voice selection needs listening tests, particularly for short replies: the official catalog documents weakness on very short utterances. Sources: [Kokoro usage](https://github.com/hexgrad/kokoro), [official voice catalog](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md).

## Integration points in the active app

No production files were changed for this research. A future implementation must reach these existing boundaries:

- `src-tauri/src/epub.rs` and block storage if retaining emphasis for thoughts. Existing imports would need their original EPUB re-read to recover markup.
- `src-tauri/src/commands/audio_worker.rs`: extend the generator request to carry span attribution/voices; validate annotations and include the source text, span boundaries, character assignment, voice map, and generation settings in cache identity.
- `src-tauri/src/commands/audio.rs`: load annotations and provide the cast instead of only `DEFAULT_AUDIO_VOICE`.
- `scripts/kokoro_generate_part.py`: reuse one loaded model, render spans in order, and return one concatenated WAV per original block. Match the voice's language/accent pipeline if mixing voice families. Do not automatically add the current 0.22-second paragraph pause between every inline fragment.
- `src-tauri/src/db/audio.rs`, schema/model definitions, and all current default-voice lookups: distinguish a cast render from the existing single-voice render. Preserve existing audio; a changed cast or corrected speaker must not reuse stale WAVs or alignment. Reader lookups and missing-audio checks must select the same render identity as generation.
- Existing alignment can continue taking original paragraph text plus the final paragraph WAV if that contract is preserved. Regenerate alignment whenever audio changes, and verify playback/highlighting around voice transitions.

Before integration, label a representative set of dialogue from several scenes independently and compare candidate attribution methods against that reference. Include two-person exchanges, group scenes, scene changes, interrupted quotations, pronouns, thoughts, and unresolved speakers. Measure speaker accuracy and unresolved rate separately; manually inspect both named and unknown outputs. Listen to a short cast render to assess prosody and whether inline voice changes introduce unnatural gaps.

See [reference projects](dialogue-speaker-projects.md) for existing implementations to borrow from. The recommended direction is contextual attribution plus the current Kokoro renderer, with BookNLP as a local baseline to compare rather than an assumed solution for this book.
