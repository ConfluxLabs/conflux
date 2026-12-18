"""Exercise the immutable development compiler without running guest programs."""
import json
from pathlib import Path
import tempfile
import unittest

from devkit import LOCK, compiler_driver, compiler_file


class GuestCompiler(unittest.TestCase):
    def test_toolchain_closure_is_pinned_for_each_architecture(self):
        display = json.loads(LOCK.with_name("display-lock.json").read_bytes())
        for arch, data in json.loads(LOCK.read_bytes()).items():
            packages = {p["name"]: p for p in data["native"]}
            self.assertEqual(len(packages), len(data["native"]))
            self.assertTrue({"gcc", "binutils", "musl-dev"} <= packages.keys())
            self.assertFalse(packages.keys() & {p["name"] for p in data["alpine"]})
            for pin in packages.values():
                self.assertRegex(pin["sha256"], r"^[a-f0-9]{64}$")
                self.assertGreater(pin["bytes"], 0)
            for pin in display[arch]:
                if pin["name"] in packages:
                    self.assertEqual(pin["sha256"], packages[pin["name"]]["sha256"])

    def test_compiler_does_not_replace_the_loader_or_import_another_architecture(self):
        self.assertIsNone(compiler_file("musl-dev", "aarch64", "lib/libc.so"))
        self.assertIsNone(compiler_file("gcc", "aarch64", "bin/cc"))
        self.assertIsNone(compiler_file("gcc", "aarch64", "lib/bfd-plugins/liblto_plugin.so"))
        self.assertIsNone(compiler_file("binutils", "aarch64", "x86_64-alpine-linux-musl/bin/ld"))
        self.assertIsNone(compiler_file("binutils", "aarch64", "aarch64-alpine-linux-musl/bin/../ld"))
        for arch in ("aarch64", "x86_64"):
            path = arch + "-alpine-linux-musl/bin/ar"
            self.assertEqual(compiler_file("binutils", arch, path), "bin/ar")
            self.assertEqual(compiler_file("musl-dev", arch, "include/stdint.h"), "include/stdint.h")

    def test_missing_tools_fail_before_creating_a_driver(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            (root / "bin").mkdir()
            (root / "include").mkdir()
            for tool in ("aarch64-alpine-linux-musl-gcc", "ar", "as", "ld", "ranlib"):
                (root / "bin" / tool).touch()
            with self.assertRaisesRegex(ValueError, "Missing libc headers"):
                compiler_driver(root, "aarch64")
            self.assertFalse((root / "bin/cc").exists())
            (root / "include/stdint.h").touch()
            compiler_driver(root, "aarch64")
            self.assertEqual((root / "bin/cc").readlink(), Path("gcc"))
            driver = (root / "bin/gcc").read_text()
            self.assertIn('exec /opt/tools/bin/aarch64-alpine-linux-musl-gcc "$@"', driver)
            self.assertNotIn(str(root), driver)
            with self.assertRaises(FileExistsError):
                compiler_driver(root, "aarch64")
