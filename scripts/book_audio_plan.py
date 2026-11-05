"""Export, validate and install agent-authored narration plans; never infer speakers."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3


DEFAULT_DATA_DIR = Path.home() / "Library/Application Support/com.cinyan10.readalong"


def text_hash(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def source_book(data_dir: Path, book_id: int) -> dict:
    database = data_dir / "readalong.sqlite3"
    with sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True) as connection:
        book = connection.execute("SELECT title, content_hash FROM books WHERE id=?", (book_id,)).fetchone()
        if book is None:
            raise ValueError("Book not found.")
        blocks = [{"block_index": index, "text": text, "text_hash": text_hash(text)} for index, text in connection.execute(
            "SELECT block_index,text FROM chapter_blocks WHERE book_id=? AND kind='paragraph' ORDER BY block_index", (book_id,)
        )]
    return {"title": book[0], "book_content_hash": book[1], "blocks": blocks}


def validate_plan(plan: dict, source: dict | None = None) -> dict[int, dict]:
    if plan.get("version") != 1 or not re.fullmatch(r"[0-9a-f]{64}", plan.get("book_content_hash", "")):
        raise ValueError("Invalid narration plan version or book content hash.")
    if source is not None and source["book_content_hash"] != plan["book_content_hash"]:
        raise ValueError("The plan belongs to a different EPUB.")
    languages = plan.get("languages", {})
    pronunciations = plan.get("pronunciations", {})
    for name, settings in (("languages", languages), ("pronunciations", pronunciations)):
        if not isinstance(settings, dict) or set(settings) - {"qwen", "kokoro"}:
            raise ValueError(f"Plan {name} must contain only known engines.")
    for engine, language in languages.items():
        allowed = ("auto", "en-US") if engine == "qwen" else ("en-US",)
        if language not in allowed:
            raise ValueError(f"Unsupported {engine} language in narration plan.")
    for engine, aliases in pronunciations.items():
        if not isinstance(aliases, dict):
            raise ValueError(f"Plan {engine} pronunciations must map aliases to spoken text.")
        for alias, replacement in aliases.items():
            if not all(isinstance(value, str) and value and value == value.strip() for value in (alias, replacement)):
                raise ValueError("Pronunciation aliases and replacements must be nonempty, trimmed strings.")
    characters = plan.get("characters", {})
    if plan.get("narrator_id") not in characters:
        raise ValueError("The narrator must reference an existing character.")
    for character in characters.values():
        for engine in ("qwen", "kokoro"):
            voice = character.get("voices", {}).get(engine, {})
            if not all(isinstance(voice.get(key), str) and voice[key].strip() for key in ("voice_id", "voice_version")):
                raise ValueError(f"Every character needs a versioned {engine} voice.")
    source_blocks = {block["block_index"]: block for block in source["blocks"]} if source else None
    blocks = {}
    for block in plan.get("blocks", []):
        index = block["block_index"]
        if type(index) is not int or index < 0 or index in blocks:
            raise ValueError("Duplicate or invalid paragraph index.")
        if not re.fullmatch(r"[0-9a-f]{64}", block.get("text_hash", "")):
            raise ValueError("Missing paragraph text hash.")
        text = None
        if source_blocks is not None:
            original = source_blocks.get(index)
            if original is None or original["text_hash"] != block["text_hash"]:
                raise ValueError(f"Stale source text for paragraph {index}.")
            text = original["text"]
        cursor = 0
        for span in block.get("spans", []):
            start, end = span["start"], span["end"]
            if type(start) is not int or type(end) is not int or start != cursor or end <= start:
                raise ValueError(f"Paragraph {index} has overlapping, empty or missing spans.")
            if span.get("speaker") not in characters or span.get("kind") not in ("dialogue", "narration", "thought"):
                raise ValueError(f"Invalid speaker or span kind in paragraph {index}.")
            cursor = end
        if not cursor or (text is not None and cursor != len(text)):
            raise ValueError(f"Paragraph {index} is not completely covered.")
        blocks[index] = block
    if not blocks:
        raise ValueError("The narration plan has no prepared paragraphs.")
    return blocks


def atomic_write(path: Path, contents: bytes, private: bool = False) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    try:
        with temporary.open("wb") as handle:
            if private:
                os.chmod(temporary, 0o600)
            handle.write(contents)
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("export", "validate", "install"))
    parser.add_argument("--book-id", type=int, required=True)
    parser.add_argument("--data-dir", type=Path, default=DEFAULT_DATA_DIR)
    parser.add_argument("--plan", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    source = source_book(args.data_dir, args.book_id)
    if args.action == "export":
        encoded = json.dumps(source, ensure_ascii=False, indent=2) + "\n"
        if args.output:
            atomic_write(args.output, encoded.encode())
        else:
            print(encoded, end="")
        return
    if not args.plan:
        parser.error("--plan is required for validation and installation")
    plan = json.loads(args.plan.read_text(encoding="utf-8"))
    blocks = validate_plan(plan, source)
    if args.action == "install":
        target = args.data_dir / "book-audio" / plan["book_content_hash"] / "manifest.json"
        atomic_write(target, (json.dumps(plan, ensure_ascii=False, indent=2) + "\n").encode(), private=True)
        print(f"Installed {len(blocks)} prepared paragraphs: {target}")
    else:
        print(f"Validated {len(blocks)} prepared paragraphs.")


if __name__ == "__main__":
    main()
