"""Check the boundaries of the optional self-project adoption exercise."""
from contextlib import redirect_stderr
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import verify_local_team as trial


class SelfProject(unittest.TestCase):
    def test_adoption_is_explicit_and_only_for_the_disposable_clone(self):
        args = ["verify_local_team.py", "--daemon", "unused", "--vm", "unused",
                "--worker", "unused", "--image", "unused", "--weights", "unused"]
        with patch.object(trial, "test") as run:
            for option in ([], ["--self-test"], ["--pilot", "unused"]):
                with patch("sys.argv", args + option + ["--check-adoption"]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        trial.main()
            run.assert_not_called()
            for option in ([], ["--check-adoption"]):
                with patch("sys.argv", args + ["--self-project"] + option):
                    trial.main()
                    self.assertEqual(run.call_args.args[0].check_adoption, bool(option))

    def test_checkout_with_an_origin_is_never_modified(self):
        with tempfile.TemporaryDirectory(prefix="cf-guard-") as directory:
            root = Path(directory).resolve()
            repo = root/"fixture"
            repo.mkdir()
            trial.git(repo, "init", "-q", "-b", "main")
            trial.git(repo, "commit", "--allow-empty", "-qm", "Base")
            head = trial.git(repo, "rev-parse", "HEAD")
            trial.git(repo, "remote", "add", "origin", str(root/"unavailable"))
            node = Mock()
            with self.assertRaisesRegex(RuntimeError, "remote-free"):
                trial.check_self_adoption(root, node, "project", "candidate", "task", root/"unused",
                                          head, "crates/providers/tests/thread_budget.rs", [])
            node.rpc.assert_not_called()
            self.assertEqual(trial.git(repo, "rev-parse", "HEAD"), head)
            self.assertEqual(trial.git(repo, "status", "--porcelain"), "")

    def test_passing_baseline_for_an_older_revision_is_insufficient(self):
        node = Mock()
        node.rpc.side_effect = [None, dict(jobs=[], spec_hash="new",
            baseline=dict(spec="old", passed=True, failure=None))]
        with self.assertRaisesRegex(RuntimeError, "new baseline failed"):
            trial.revised_baseline(node, "project")


if __name__ == "__main__":
    unittest.main()
