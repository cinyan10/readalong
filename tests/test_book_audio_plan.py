import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from book_audio_plan import text_hash, validate_plan
from remote_generate_part import api_request, chunks, preview_binding, pronunciation_text, read_wav, render, segment_audio, wav_bytes


def fixture(text="Hello 😀. Yes."):
    binding = {"voice_id": "amane", "voice_version": "test-v1"}
    return {"version": 1, "book_content_hash": "a" * 64, "narrator_id": "amane", "characters": {
        "amane": {"name": "Amane", "voices": {"qwen": binding, "kokoro": binding}},
    }, "blocks": [{"block_index": 1, "text_hash": text_hash(text), "spans": [
        {"start": 0, "end": 9, "kind": "narration", "speaker": "amane"},
        {"start": 9, "end": len(text), "kind": "dialogue", "speaker": "amane"},
    ]}]}


class PlanTests(unittest.TestCase):
    def test_paragraph_pause_reassembles_cached_speech_without_new_synthesis(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            plan = fixture()
            plan["blocks"].append({**plan["blocks"][0], "block_index": 2})
            plan_path = root / "plan.json"
            plan_path.write_text(json.dumps(plan))
            def request_for(voice, pause):
                output = root / voice / "render-1"
                return {"voice": voice, "speed": 1, "paragraph_pause_seconds": pause,
                        "remote": {"engine": "qwen", "plan_path": str(plan_path), "segment_cache_dir": str(root / "segments")},
                        "part_output_path": str(output / "part.wav"),
                        "paragraphs": [{"block_index": i, "text": "Hello 😀. Yes.", "output_path": str(output / f"{i}.wav")} for i in (1, 2)]}

            def response(*args):
                stream = io.BytesIO(wav_bytes(b"\x01\x00" * 2400))
                stream.headers = {"X-Voice-Version": "test-v1"}
                return stream
            with patch("remote_generate_part.api_request", side_effect=response) as api:
                request = request_for("remote-qwen-original", 0.75)
                first = render(request)
                calls = api.call_count
                frames = read_wav(Path(first["part_path"]).read_bytes())
                paragraph = read_wav(Path(first["paragraphs"][0]["path"]).read_bytes())
                pause = bytes(18000 * 2)
                self.assertEqual(frames, paragraph + pause + paragraph + pause)
                request = request_for("remote-qwen-longer-pause", 1)
                second = render(request)
                self.assertEqual(api.call_count, calls)
                self.assertAlmostEqual(second["duration_seconds"] - first["duration_seconds"], 0.5)
                for value in (-1, 6, float("nan")):
                    request["paragraph_pause_seconds"] = value
                    with self.assertRaisesRegex(ValueError, "Paragraph pause"):
                        render(request)

    def test_interrupted_render_can_reuse_old_and_new_segments(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            plan_path = root / "plan.json"
            plan = fixture()
            plan_path.write_text(json.dumps(plan))
            old_cache = root / "remote-qwen-old" / "segments"
            remote = {"engine": "qwen", "plan_path": str(plan_path)}
            binding = plan["characters"]["amane"]["voices"]["qwen"]

            def response(*args):
                stream = io.BytesIO(wav_bytes(bytes(4800)))
                stream.headers = {"X-Voice-Version": "test-v1"}
                return stream

            with patch("remote_generate_part.api_request", side_effect=response):
                segment_audio(remote, binding, "Hello 😀.", 1.0, old_cache)
            remote.update(segment_cache_dir=str(root / "segments"), legacy_segment_dirs=[str(old_cache)])
            for attempt in (1, 2):
                output = root / "remote-qwen-new" / f"render-{attempt}"
                request = {"voice": "remote-qwen-new", "speed": 1, "remote": remote,
                           "part_output_path": str(output / "part.wav"),
                           "paragraphs": [{"block_index": 1, "text": "Hello 😀. Yes.", "output_path": str(output / "1.wav")}]}
                with patch("remote_generate_part.api_request", side_effect=response) as api:
                    if attempt == 1:
                        with patch("remote_generate_part.wav_bytes", side_effect=InterruptedError):
                            with self.assertRaises(InterruptedError):
                                render(request)
                        self.assertFalse((output / "part.wav").exists())
                        self.assertEqual(api.call_count, 1)
                        self.assertEqual(api.call_args.args[2]["text"], "Yes.")
                    else:
                        render(request)
                        api.assert_not_called()
                        self.assertTrue((output / "part.wav").is_file())

    def test_server_rejection_keeps_structured_detail_and_removes_staging_file(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "error.tmp"
            path.write_text('{"error":{"code":"generation_limit","message":"Output allowance exceeded"}}')
            reply = {"status": 422, "headers": {}, "path": str(path)}
            with patch("remote_generate_part.sys.stdin", io.StringIO(json.dumps(reply) + "\n")), patch("remote_generate_part.sys.stdout", io.StringIO()):
                with self.assertRaisesRegex(RuntimeError, "generation_limit"):
                    api_request({"transport": "stdio"}, "/v1/tts/segment", {"text": "publisher URLs"})
            self.assertFalse(path.exists())

    def test_pronunciation_aliases_use_longest_whole_word_once(self):
        aliases = {"Amane": "Amane Fujimiya", "Amane Fujimiya": "あまね ふじみや", "Shiina": "しいな"}
        original = "Amane Fujimiya met Amane; Amaneology and xShiina stayed. Shiina's reply."
        self.assertEqual(pronunciation_text(original, aliases),
                         "あまね ふじみや met Amane Fujimiya; Amaneology and xShiina stayed. しいな's reply.")
        self.assertEqual(pronunciation_text(original, {}), original)

    def test_pronunciation_metadata_validation(self):
        for settings in (
            {"languages": {"kokoro": "auto"}}, {"languages": {"qwen": "English"}},
            {"languages": []}, {"languages": {"other": "en-US"}},
            {"pronunciations": {"other": {}}}, {"pronunciations": {"qwen": []}},
            {"pronunciations": {"qwen": {"": "あまね"}}},
            {"pronunciations": {"qwen": {" Amane": "あまね"}}},
            {"pronunciations": {"qwen": {"Amane": "あまね "}}},
            {"pronunciations": {"qwen": {"Amane": None}}},
        ):
            with self.subTest(settings=settings):
                with self.assertRaises(ValueError):
                    validate_plan({**fixture(), **settings})
        plan = {**fixture(), "languages": {"qwen": "auto", "kokoro": "en-US"},
                "pronunciations": {"qwen": {"Amane": "あまね"}, "kokoro": {"Amane": "Ah-mah-neh"}}}
        self.assertEqual(len(validate_plan(plan)), 1)

    def test_render_applies_aliases_after_source_validation_and_preserves_source(self):
        text = "Amane Fujimiya spoke."
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            plan = fixture(text)
            plan["blocks"][0]["spans"] = [{"start": 0, "end": len(text), "kind": "narration", "speaker": "amane"}]
            plan["languages"] = {"qwen": "auto"}
            plan["pronunciations"] = {"qwen": {"Amane": "あまね", "Amane Fujimiya": "あまね ふじみや"}}
            plan_path = root / "plan.json"
            plan_path.write_text(json.dumps(plan))
            original_plan = plan_path.read_bytes()
            request = {"voice": "id", "speed": 1, "remote": {"engine": "qwen", "language": "en-US", "plan_path": str(plan_path)},
                       "part_output_path": str(root / "part.wav"),
                       "paragraphs": [{"block_index": 1, "text": text, "output_path": str(root / "paragraph.wav")}]}
            stream = io.BytesIO(wav_bytes(bytes(4800)))
            stream.headers = {"X-Voice-Version": "test-v1"}
            with patch("remote_generate_part.api_request", return_value=stream) as api:
                render(request)
                body = api.call_args.args[2]
                self.assertEqual(body["text"], "あまね ふじみや spoke.")
                self.assertEqual(body["language"], "auto")
            self.assertEqual(request["paragraphs"][0]["text"], text)
            self.assertEqual(plan_path.read_bytes(), original_plan)
            self.assertEqual(plan["blocks"][0]["text_hash"], text_hash(text))
            request["paragraphs"][0]["text"] = "あまね ふじみや spoke."
            with patch("remote_generate_part.api_request") as api:
                with self.assertRaisesRegex(ValueError, "changed"):
                    render(request)
                api.assert_not_called()

    def test_language_override_has_a_separate_segment_cache(self):
        def response(*args):
            stream = io.BytesIO(wav_bytes(bytes(4800)))
            stream.headers = {"X-Voice-Version": "v1"}
            return stream
        with tempfile.TemporaryDirectory() as folder, patch("remote_generate_part.api_request", side_effect=response) as api:
            binding = {"voice_id": "narrator", "voice_version": "v1"}
            segment_audio({"engine": "qwen"}, binding, "Hello あまね.", 1, Path(folder))
            segment_audio({"engine": "qwen", "language": "auto"}, binding, "Hello あまね.", 1, Path(folder))
            self.assertEqual([call.args[2]["language"] for call in api.call_args_list], ["en-US", "auto"])
            self.assertEqual(len(list(Path(folder).glob("*.wav"))), 2)

    def test_preview_selects_a_catalog_voice_without_a_book_plan(self):
        catalog = {"voices": [{"engine": "qwen", "voice_id": "british_female", "voice_version": "v2"}]}
        stream = io.BytesIO(json.dumps(catalog).encode())
        with patch("remote_generate_part.api_request", return_value=stream):
            self.assertEqual(preview_binding({"engine": "qwen", "preview_voice_id": "british_female"}), {"voice_id": "british_female", "voice_version": "v2"})

    def test_stdio_transport_exposes_no_credentials_and_removes_staging_file(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "response.tmp"
            path.write_bytes(b'{"voices": []}')
            result = {"status": 200, "headers": {"X-Voice-Version": "v1"}, "path": str(path)}
            output = io.StringIO()
            remote = {"transport": "stdio", "token": "must-not-appear"}
            with patch("sys.stdin", io.StringIO(json.dumps(result) + "\n")), patch("sys.stdout", output):
                with api_request(remote, "/v1/voices") as response:
                    self.assertEqual(json.load(response), {"voices": []})
                    self.assertEqual(response.headers["X-Voice-Version"], "v1")
            self.assertFalse(path.exists())
            self.assertEqual(json.loads(output.getvalue()), {"event": "tts_http", "endpoint": "/v1/voices", "body": None})
            self.assertNotIn("must-not-appear", output.getvalue())

    def test_unicode_first_person_and_stale_sources(self):
        text = "Hello 😀. Yes."
        plan = fixture(text)
        source = {"book_content_hash": "a" * 64, "blocks": [{"block_index": 1, "text": text, "text_hash": text_hash(text)}]}
        self.assertEqual(len(validate_plan(plan, source)), 1)
        source["blocks"][0]["text_hash"] = text_hash("changed")
        with self.assertRaisesRegex(ValueError, "Stale"):
            validate_plan(plan, source)

    def test_overlap_unknown_speaker_and_incomplete_coverage(self):
        for change in ({"start": 8}, {"speaker": "missing"}, {"end": 12}):
            plan = fixture()
            plan["blocks"][0]["spans"][-1].update(change)
            source = {"book_content_hash": "a" * 64, "blocks": [{"block_index": 1, "text": "Hello 😀. Yes.", "text_hash": text_hash("Hello 😀. Yes.")}]}
            with self.assertRaises(ValueError):
                validate_plan(plan, source)

    def test_chunks_respect_limits_without_losing_words(self):
        text = " ".join(["This is a sentence."] * 130)
        split = chunks(text)
        self.assertEqual(" ".join(split).split(), text.split())
        self.assertTrue(all(len(t) <= 1200 and len(t.split()) <= 100 for t in split))
        self.assertTrue(all(len(t) <= 1200 for t in chunks("x" * 2500)))

    def test_wav_rejects_truncation(self):
        audio = wav_bytes(bytes(4800))
        self.assertEqual(len(read_wav(audio)), 4800)
        with self.assertRaises(ValueError):
            read_wav(audio[:-10])

    def test_render_cache_voice_changes_and_failed_download(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            plan_path = root / "plan.json"
            plan = fixture()
            plan_path.write_text(json.dumps(plan))
            request = {"voice": "render-id", "speed": 1, "remote": {"url": "http://localhost", "token": "secret", "engine": "qwen", "plan_path": str(plan_path)},
                       "part_output_path": str(root / "part.wav"), "paragraphs": [{"block_index": 1, "text": "Hello 😀. Yes.", "output_path": str(root / "block.wav")}]}

            def response(*args):
                stream = io.BytesIO(wav_bytes(bytes(4800)))
                stream.headers = {"X-Voice-Version": "test-v1"}
                return stream

            with patch("remote_generate_part.api_request", side_effect=response) as api:
                result = render(request)
                self.assertEqual(api.call_count, 2)
                self.assertEqual(result["voice"], "render-id")
                render(request)
                self.assertEqual(api.call_count, 2)
            previous = (root / "part.wav").read_bytes()
            plan["characters"]["amane"]["voices"]["qwen"]["voice_version"] = "test-v2"
            plan_path.write_text(json.dumps(plan))
            with patch("remote_generate_part.api_request", side_effect=ConnectionError("lost connection")):
                with self.assertRaises(ConnectionError):
                    render(request)
            self.assertEqual((root / "part.wav").read_bytes(), previous)
            self.assertEqual(len(list((root / "segments").glob("*.wav"))), 2)

    def test_unprepared_block_fails_before_network(self):
        with tempfile.TemporaryDirectory() as folder:
            plan = Path(folder) / "plan.json"
            plan.write_text(json.dumps(fixture()))
            request = {"voice": "id", "speed": 1, "remote": {"engine": "qwen", "plan_path": str(plan)},
                       "paragraphs": [{"block_index": 2, "text": "Other text."}]}
            with patch("remote_generate_part.api_request") as api:
                with self.assertRaisesRegex(ValueError, "agent preparation"):
                    render(request)
                api.assert_not_called()

    def test_wrong_voice_version_never_publishes_audio(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            plan = root / "plan.json"
            plan.write_text(json.dumps(fixture()))
            request = {"voice": "id", "speed": 1, "remote": {"engine": "qwen", "plan_path": str(plan)},
                       "part_output_path": str(root / "part.wav"),
                       "paragraphs": [{"block_index": 1, "text": "Hello 😀. Yes.", "output_path": str(root / "paragraph.wav")}]}
            stream = io.BytesIO(wav_bytes(bytes(4800)))
            stream.headers = {"X-Voice-Version": "other-version"}
            with patch("remote_generate_part.api_request", return_value=stream):
                with self.assertRaisesRegex(ValueError, "voice version changed"):
                    render(request)
            self.assertFalse((root / "part.wav").exists())
            self.assertFalse((root / "paragraph.wav").exists())
            self.assertFalse((root / "segments").exists())


if __name__ == "__main__":
    unittest.main()
