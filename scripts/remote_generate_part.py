"""Render an agent-authored voice plan through the LAN TTS service."""
from __future__ import annotations

import argparse
from email.message import Message
import io
import json
import math
from pathlib import Path
import re
import sys
import time
import urllib.error
import urllib.request
import wave

from book_audio_plan import atomic_write, text_hash, validate_plan


SAMPLE_RATE = 24000
DEFAULT_PARAGRAPH_PAUSE_SECONDS = 0.75


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError("The TTS server redirected the request; check its configured address.")


class StdioResponse:
    def __init__(self, result: dict):
        self.path = Path(result["path"])
        self.headers = Message()
        for key, value in result.get("headers", {}).items():
            self.headers[key] = value
        self.file = self.path.open("rb")

    def read(self, size: int = -1) -> bytes:
        return self.file.read(size)

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.file.close()
        self.path.unlink(missing_ok=True)


def stdio_request(endpoint: str, body: dict | None):
    print(json.dumps({"event": "tts_http", "endpoint": endpoint, "body": body}), flush=True)
    line = sys.stdin.readline()
    if not line:
        raise RuntimeError("The reader closed its HTTP transport.")
    result = json.loads(line)
    if result.get("error"):
        raise RuntimeError("TTS request failed: " + result["error"])
    status = result["status"]
    if not 200 <= status < 300:
        details = ""
        if result.get("path"):
            path = Path(result["path"])
            try:
                with path.open("rb") as error_file:
                    details = error_file.read(8192).decode("utf-8", errors="replace")[:1200]
            finally:
                path.unlink(missing_ok=True)
        raise urllib.error.HTTPError(endpoint, status, details or "TTS request failed", result.get("headers", {}), None)
    return StdioResponse(result)


def api_request(remote: dict, endpoint: str, body: dict | None = None):
    deadline = time.monotonic() + 120
    while True:
        try:
            if remote.get("transport") == "stdio":
                return stdio_request(endpoint, body)
            request = urllib.request.Request(
                remote["url"].rstrip("/") + endpoint,
                data=json.dumps(body).encode() if body is not None else None,
                headers={"Authorization": "Bearer " + remote["token"], "Content-Type": "application/json"},
            )
            return urllib.request.build_opener(NoRedirect).open(request, timeout=600)
        except urllib.error.HTTPError as error:
            if error.code == 429 and time.monotonic() < deadline:
                time.sleep(2)
                continue
            details = str(error.reason)
            if remote.get("transport") != "stdio":
                details = error.read(8192).decode("utf-8", errors="replace")[:1200] or details
            raise RuntimeError(f"TTS server returned HTTP {error.code}: {details}") from None


def read_wav(data: bytes) -> bytes:
    with wave.open(io.BytesIO(data), "rb") as audio:
        if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate(), audio.getcomptype()) != (1, 2, SAMPLE_RATE, "NONE"):
            raise ValueError("TTS output must be 24 kHz mono PCM16 WAV.")
        frames = audio.readframes(audio.getnframes())
        if not frames or len(frames) != audio.getnframes() * 2:
            raise ValueError("TTS output is empty or truncated.")
        return frames


def wav_bytes(frames: bytes) -> bytes:
    result = io.BytesIO()
    with wave.open(result, "wb") as audio:
        audio.setparams((1, 2, SAMPLE_RATE, 0, "NONE", "not compressed"))
        audio.writeframes(frames)
    return result.getvalue()


def chunks(text: str, max_characters: int = 1200, max_words: int = 100) -> list[str]:
    remaining = text.strip()
    result = []
    while remaining:
        if len(remaining) <= max_characters and len(remaining.split()) <= max_words:
            result.append(remaining)
            break
        words = list(re.finditer(r"\S+", remaining))
        end = min(max_characters, words[max_words - 1].end() if len(words) >= max_words else len(remaining))
        candidates = list(re.finditer(r"[.!?…][”’\"]?\s+", remaining[:end]))
        if candidates:
            end = candidates[-1].end()
        elif remaining[:end].rfind(" ") > 0:
            end = remaining[:end].rfind(" ")
        result.append(remaining[:end].strip())
        remaining = remaining[end:].lstrip()
    return result


def preview_binding(remote: dict) -> dict:
    with api_request(remote, "/v1/voices") as response:
        catalog = json.load(response)
    voices = catalog["voices"] if isinstance(catalog, dict) else catalog
    desired = remote.get("preview_voice_id") or ("narrator" if remote["engine"] == "qwen" else "am_michael")
    for voice in voices:
        if voice["engine"] == remote["engine"] and voice["voice_id"] == desired:
            return {key: voice[key] for key in ("voice_id", "voice_version")}
    raise ValueError("The server has no narrator voice for the selected engine.")


def pronunciation_text(text: str, aliases: dict[str, str]) -> str:
    if not aliases:
        return text
    alternatives = "|".join(re.escape(alias) for alias in sorted(aliases, key=len, reverse=True))
    return re.sub(r"(?<!\w)(?:" + alternatives + r")(?!\w)", lambda match: aliases[match.group()], text)


def segment_audio(remote: dict, binding: dict, text: str, speed: float, cache: Path) -> bytes:
    if not any(character.isalnum() for character in text):
        duration = 0.7 if "…" in text or "..." in text else 0.35
        return bytes(round(SAMPLE_RATE * duration) * 2)
    body = {"engine": remote["engine"], **binding, "text": text, "language": remote.get("language", "en-US"), "speed": speed}
    cache_body = {"protocol": 1, **body}
    if remote["engine"] == "kokoro":
        cache_body["pronunciation"] = remote.get("pronunciation_revision", "none")
    key = text_hash(json.dumps(cache_body, sort_keys=True))
    filename = f"{key}.wav"
    for folder in [cache, *remote.get("legacy_segment_dirs", [])]:
        candidate = Path(folder) / filename
        if not candidate.is_file():
            continue
        try:
            return read_wav(candidate.read_bytes())
        except (ValueError, wave.Error, EOFError):
            if candidate.parent == cache:
                candidate.unlink()
    with api_request(remote, "/v1/tts/segment", body) as response:
        if response.headers.get("X-Voice-Version") != binding["voice_version"]:
            raise ValueError("The TTS voice version changed; ask an agent to update the book's voice plan.")
        data = response.read()
    frames = read_wav(data)
    atomic_write(cache / filename, data)
    return frames


def render(request: dict) -> dict:
    remote = dict(request["remote"])
    if "settings_path" in remote and remote.get("transport") != "stdio":
        remote["token"] = json.loads(Path(remote["settings_path"]).read_text(encoding="utf-8"))["token"]
    if remote.get("engine") not in ("qwen", "kokoro"):
        raise ValueError("Choose Qwen or Kokoro.")
    speed = float(request["speed"])
    if not math.isfinite(speed) or not 0.5 <= speed <= 2:
        raise ValueError("Audio speed must be between 0.5 and 2.0.")
    pause_seconds = float(request.get("paragraph_pause_seconds", DEFAULT_PARAGRAPH_PAUSE_SECONDS))
    if not math.isfinite(pause_seconds) or not 0 <= pause_seconds <= 5:
        raise ValueError("Paragraph pause must be between 0 and 5 seconds.")
    paragraph_pause = bytes(round(SAMPLE_RATE * pause_seconds) * 2)
    paragraphs = request["paragraphs"]
    if not paragraphs:
        raise ValueError("No paragraphs to render.")
    plan = None
    if remote.get("plan_path"):
        plan = json.loads(Path(remote["plan_path"]).read_text(encoding="utf-8"))
        prepared = validate_plan(plan)
        if remote.get("book_content_hash", plan["book_content_hash"]) != plan["book_content_hash"]:
            raise ValueError("This plan belongs to a different book.")
        for paragraph in paragraphs:
            index = paragraph["block_index"]
            if index < 0:
                continue
            block = prepared.get(index)
            if block is None:
                raise ValueError(f"Paragraph {index} needs agent preparation before audio generation.")
            if block["text_hash"] != text_hash(paragraph["text"]) or block["spans"][-1]["end"] != len(paragraph["text"]):
                raise ValueError(f"Paragraph {index} changed; ask an agent to refresh its narration plan.")
        narrator = plan["characters"][plan["narrator_id"]]["voices"][remote["engine"]]
        remote["language"] = plan.get("languages", {}).get(remote["engine"], remote.get("language", "en-US"))
    else:
        if not remote.get("preview", False):
            raise ValueError("This book needs an agent-prepared narration plan.")
        narrator = preview_binding(remote)
    output = Path(request["part_output_path"])
    cache = Path(remote.get("segment_cache_dir", output.parent / "segments"))
    rendered = []
    part_frames = []
    aliases = plan.get("pronunciations", {}).get(remote["engine"], {}) if plan else {}
    for paragraph in paragraphs:
        text = paragraph["text"]
        block = prepared.get(paragraph["block_index"]) if plan else None
        spans = block["spans"] if block else [{"start": 0, "end": len(text), "speaker": None}]
        frames = []
        for span in spans:
            binding = plan["characters"][span["speaker"]]["voices"][remote["engine"]] if block else narrator
            spoken = pronunciation_text(text[span["start"]:span["end"]], aliases)
            for chunk in chunks(spoken):
                frames.append(segment_audio(remote, binding, chunk, speed, cache))
        combined = b"".join(frames)
        if not combined:
            raise ValueError("A paragraph produced no audio.")
        path = Path(paragraph["output_path"])
        atomic_write(path, wav_bytes(combined))
        part_frames.extend((combined, paragraph_pause))
        rendered.append({"block_index": paragraph["block_index"], "path": str(path), "duration_seconds": round(len(combined) / (SAMPLE_RATE * 2), 3)})
        print(json.dumps({"event": "progress", "stage": "rendering", "completed": len(rendered), "total": len(paragraphs)}), flush=True)
    combined = b"".join(part_frames)
    atomic_write(output, wav_bytes(combined))
    return {"voice": request["voice"], "sample_rate": SAMPLE_RATE, "part_path": str(output), "duration_seconds": round(len(combined) / (SAMPLE_RATE * 2), 3), "paragraphs": rendered}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--request", type=Path, required=True)
    parser.add_argument("--response", type=Path, required=True)
    args = parser.parse_args()
    result = render(json.loads(args.request.read_text(encoding="utf-8")))
    atomic_write(args.response, json.dumps(result, indent=2).encode())


if __name__ == "__main__":
    main()
