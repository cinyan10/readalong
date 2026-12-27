import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest


@unittest.skipUnless(sys.platform == "darwin", "Uses macOS plutil and ditto")
class MacUpdaterTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.script = self.root / "scripts/update-macos-app.sh"
        self.script.parent.mkdir()
        shutil.copyfile(Path(__file__).resolve().parents[1] / "scripts" / self.script.name, self.script)
        self.built = self.root / "src-tauri/target/release/bundle/macos/Readalong.app"
        self.make_bundle(self.built)
        for name in ("bun", "osascript", "open"):
            command = self.root / name
            command.write_text("#!/bin/sh\necho invoked >> commands.log\n")
            command.chmod(0o755)

    def make_bundle(self, path, identifier="com.cinyan10.readalong"):
        (path / "Contents").mkdir(parents=True)
        (path / "Contents/Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": identifier}))

    def update(self, destination):
        return subprocess.run(
            ["/bin/bash", str(self.script), "--local"], capture_output=True, text=True,
            env={"PATH": f"{self.root}:/usr/bin:/bin", "READALONG_APP_PATH": str(destination)},
            cwd=self.root, timeout=15,
        )

    def test_refuses_unrelated_paths_before_building(self):
        folder = self.root / "Readers"
        folder.mkdir()
        (folder / "keep").touch()
        foreign = self.root / "Other.app"
        self.make_bundle(foreign, "org.example.other")
        link = self.root / "Link.app"
        link.symlink_to(self.built)
        for path in (folder, foreign, link):
            with self.subTest(path=path):
                self.assertNotEqual(self.update(path).returncode, 0)
                self.assertFalse((self.root / "commands.log").exists())
        self.assertTrue((folder / "keep").exists())
        self.assertTrue(link.is_symlink())
        self.assertIn(b"org.example.other", (foreign / "Contents/Info.plist").read_bytes())

    def test_installs_and_replaces_only_a_verified_bundle(self):
        target = self.root / "My Apps/Readalong.app"
        for version in ("first", "second"):
            (self.built / "version").write_text(version)
            result = self.update(target)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((target / "version").read_text(), version)
        (self.built / "Contents/Info.plist").write_bytes(b"broken")
        self.assertNotEqual(self.update(target).returncode, 0)
        self.assertEqual((target / "version").read_text(), "second")
        self.assertEqual(list(target.parent.iterdir()), [target])

    def test_restores_previous_app_when_the_final_move_fails(self):
        target = self.root / "My Apps/Readalong.app"
        self.make_bundle(target)
        (target / "version").write_text("installed")
        move = self.root / "mv"
        move.write_text(
            '#!/bin/sh\n'
            'case "$1" in */.Readalong.app.*/Readalong.app) exit 1 ;; esac\n'
            'exec /bin/mv "$@"\n'
        )
        move.chmod(0o755)
        result = self.update(target)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("restored", result.stderr)
        self.assertEqual((target / "version").read_text(), "installed")
        self.assertEqual(list(target.parent.iterdir()), [target])
