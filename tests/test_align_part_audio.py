import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import align_part_audio


class AlignmentTests(unittest.TestCase):
    def test_short_alignment_and_failed_resync(self):
        words = "a short part works too".split()
        tokens = [
            {"block_index": 1, "token_index": i, "text": word, "normalized_text": word}
            for i, word in enumerate(words)
        ]
        transcript = [
            {"normalized_text": word, "start_time": i, "end_time": i + 1}
            for i, word in enumerate(words)
        ]
        with tempfile.TemporaryDirectory() as folder:
            request = Path(folder) / "request.json"
            response = Path(folder) / "alignment.json"
            request.write_text(json.dumps({
                "book_id": 1, "chapter_index": 0, "part_index": 0, "voice": "test",
                "audio_path": "part.wav", "duration_seconds": 6,
                "paragraphs": [{"tokens": tokens, "audio_path": "block.wav", "offset_seconds": 1}],
            }))
            with patch.dict(sys.modules, {"faster_whisper": Mock()}), \
                    patch.object(sys, "argv", ["align", "--request", str(request), "--response", str(response)]), \
                    patch.object(align_part_audio, "transcribe_words", return_value=transcript) as transcribe, \
                    patch("builtins.print"):
                align_part_audio.main()
                saved = response.read_bytes()
                self.assertEqual(json.loads(saved)["mapped_token_count"], 5)
                for failed in ([], transcript[:1], transcript * 3):
                    transcribe.return_value = failed
                    with self.assertRaisesRegex(RuntimeError, "Alignment matched"):
                        align_part_audio.main()
                    self.assertEqual(response.read_bytes(), saved)
