"""The public-source preflight must catch sensitive material even after deletion."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from verify_public_source import check_file, scan


class PublicSource(unittest.TestCase):
    def test_risky_files_and_machine_paths_require_review(self):
        cases = [
            ("fresh/key.pem", b"100644", b"secret"),
            ("link", b"120000", b"../directory"),
            ("picture.png", b"100644", b"\x89PNG\0"),
            ("record.txt", b"100644", b"/"+"Users".encode()+b"/example/Desktop/project"),
            ("game-preview.json", b"100644", b"{}"),
            ("example.local.json", b"100644", b"{}"),
            ("todo.md", b"100644", b"person@"+b"gmail.com"),
            ("examples/note.json", b"100644", b'{"allowed_providers":["local"],"publish":false,'
                b'"repos":[{"name":"x","remote":"local/x","revision":"abc"}]}'),
        ]
        for name, mode, payload in cases:
            with self.subTest(name=name), self.assertRaises(ValueError):
                check_file(name, mode, payload, ())
        check_file("docs/readme.md", b"100644", b"Share only reviewed source.", ())

    def test_history_scan_catches_deleted_text_and_redacts_it(self):
        with tempfile.TemporaryDirectory(prefix="cf-git-") as folder:
            root = Path(folder)
            def git(*args):
                return subprocess.check_output(["git", "-c", "core.hooksPath=/dev/null",
                    "-c", "user.name=Test", "-c", "user.email=fixture@users.noreply.github.com",
                    "-c", "commit.gpgSign=false", *args], cwd=root,
                    env={"PATH":os.environ["PATH"],"GIT_CONFIG_GLOBAL":os.devnull,
                         "GIT_CONFIG_NOSYSTEM":"1","HOME":folder})
            git("init", "-q", "--template=", "-b", "main")
            file=root/"index.txt"
            file.write_text("Internal project label")
            git("add", "index.txt")
            git("commit", "-qm", "Example")
            file.write_text("Ready")
            git("commit", "-qam", "Revised")
            self.assertEqual(scan(root)["commits"], 2)
            with self.assertRaises(ValueError) as failure:
                scan(root, [b"internal project label"])
            self.assertNotIn("internal project label", str(failure.exception).lower())
            self.assertIn("private term", str(failure.exception))
            git("-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "-qm", "Personal")
            with self.assertRaisesRegex(ValueError, "author"):
                scan(root)
