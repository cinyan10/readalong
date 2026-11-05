from __future__ import annotations

import argparse
import json
import math
import unicodedata
from pathlib import Path
from typing import Any

import numpy as np
import soundfile as sf
import torch
from kokoro import KModel, KPipeline


SAMPLE_RATE = 24_000
REPO_ID = "hexgrad/Kokoro-82M"
DEFAULT_VOICE = "bf_emma"
ELLIPSIS_SILENCE_SECONDS = 0.7
PUNCTUATION_SILENCE_SECONDS = 0.35


def emit_progress(stage: str, completed: int, total: int) -> None:
    print(
        json.dumps(
            {
                "event": "progress",
                "stage": stage,
                "completed": completed,
                "total": total,
            },
            ensure_ascii=False,
        ),
        flush=True,
    )


def render_audio(pipeline: KPipeline, text: str, voice: str, speed: float) -> np.ndarray:
    chunks: list[np.ndarray] = []

    with torch.inference_mode():
        for result in pipeline(text, voice=voice, speed=speed):
            if result.audio is None:
                continue
            chunks.append(result.audio.detach().cpu().numpy())

    if not chunks:
        raise RuntimeError("No audio generated.")

    return np.concatenate(chunks)


def punctuation_only_silence(text: str) -> np.ndarray | None:
    """Return a pause for punctuation-only blocks instead of voicing punctuation."""
    stripped = text.strip()
    if not stripped or not all(
        character.isspace() or unicodedata.category(character).startswith(("P", "S"))
        for character in stripped
    ):
        return None

    duration = (
        ELLIPSIS_SILENCE_SECONDS
        if "…" in stripped or "..." in stripped
        else PUNCTUATION_SILENCE_SECONDS
    )
    return np.zeros(int(SAMPLE_RATE * duration), dtype=np.float32)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--request", type=Path, required=True)
    parser.add_argument("--response", type=Path, required=True)
    args = parser.parse_args()

    request = json.loads(args.request.read_text(encoding="utf-8"))
    voice = request.get("voice") or DEFAULT_VOICE
    speed = float(request.get("speed") or 0.95)
    pause_seconds = float(request.get("paragraph_pause_seconds", 0.75))
    if not math.isfinite(pause_seconds) or not 0 <= pause_seconds <= 5:
        raise ValueError("Paragraph pause must be between 0 and 5 seconds.")
    part_output_path = Path(request["part_output_path"])
    paragraphs: list[dict[str, Any]] = request["paragraphs"]

    part_output_path.parent.mkdir(parents=True, exist_ok=True)
    for paragraph in paragraphs:
        Path(paragraph["output_path"]).parent.mkdir(parents=True, exist_ok=True)

    emit_progress("loading_model", 0, len(paragraphs))
    device = "cuda" if torch.cuda.is_available() else "cpu"
    model = KModel(repo_id=REPO_ID).to(device).eval()
    pipeline = KPipeline(lang_code="b", repo_id=REPO_ID, model=model)
    silence = np.zeros(round(SAMPLE_RATE * pause_seconds), dtype=np.float32)

    rendered: list[dict[str, Any]] = []
    part_chunks: list[np.ndarray] = []

    for paragraph in paragraphs:
        output_path = Path(paragraph["output_path"])
        audio = punctuation_only_silence(paragraph["text"])
        if audio is None:
            audio = render_audio(pipeline, paragraph["text"], voice, speed)
        sf.write(output_path, audio, SAMPLE_RATE)
        part_chunks.append(audio)
        part_chunks.append(silence)
        rendered.append(
            {
                "block_index": paragraph["block_index"],
                "path": str(output_path),
                "duration_seconds": round(len(audio) / SAMPLE_RATE, 3),
            }
        )
        emit_progress("rendering", len(rendered), len(paragraphs))

    if not part_chunks:
        raise RuntimeError("No paragraph audio generated.")

    emit_progress("assembling", len(paragraphs), len(paragraphs))
    part_audio = np.concatenate(part_chunks)
    sf.write(part_output_path, part_audio, SAMPLE_RATE)

    response = {
        "voice": voice,
        "sample_rate": SAMPLE_RATE,
        "part_path": str(part_output_path),
        "duration_seconds": round(len(part_audio) / SAMPLE_RATE, 3),
        "paragraphs": rendered,
    }
    args.response.write_text(json.dumps(response, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(response, ensure_ascii=False))


if __name__ == "__main__":
    main()
