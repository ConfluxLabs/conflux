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

    def test_measured_work_is_a_separate_code_scenario(self):
        args = ["verify_local_team.py", "--daemon", "unused", "--vm", "unused",
                "--worker", "unused", "--image", "unused", "--weights", "unused", "--measured"]
        with patch.object(trial, "test") as run:
            for flag in ["--self-project", "--boarding", "--multi", "--large", "--broad"]:
                with patch("sys.argv", [*args, flag]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        trial.main()
            run.assert_not_called()
            with patch("sys.argv", args):
                trial.main()
            self.assertTrue(run.call_args.args[0].code)
            self.assertTrue(run.call_args.args[0].measured)

    def test_measured_work_checks_receipts_against_real_bytes(self):
        node = Mock()
        metric = dict(check="destination", comparison="at_most", value="32.0")
        evidence = [dict(proof=x) for x in ["test", "one", "two"]]
        votes = {f["proof"]: dict(reruns=[f], reviewer=f["proof"]) for f in evidence[1:]}
        candidate = dict(artifact="result", measurement=metric, checks=evidence[:1], reviews=votes)
        progress = dict(phase="Awaiting integration", candidate="change",
                        observations=[dict(f, available=True, reviewer=f["proof"] if n else None)
                                      for n, f in enumerate(evidence)])
        state = dict(view=dict(candidates=dict(change=candidate), goals=dict(request=dict(target=metric))),
                     goal_status=dict(request=progress))
        report = dict(status=0, artifact="result", stdout="2\n")
        node.rpc.return_value = dict(report=report, validation=dict(problem=None, historical=False, goal="limit"))
        result = dict(changes=[dict(path="route.sh", data="YQo=")])
        with patch("builtins.print"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        self.assertEqual(node.rpc.call_count, 3)
        progress["observations"][1]["reviewer"] = "two"
        with self.assertRaisesRegex(RuntimeError, "attributes"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        progress["observations"][1]["reviewer"] = "one"
        report["stdout"] = "1"
        with self.assertRaisesRegex(RuntimeError, "disagrees"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        votes["two"]["reruns"] = [evidence[0]]
        with self.assertRaisesRegex(RuntimeError, "inconsistent"):
            trial.check_measurements(node, "repo", "request", state, "change", result)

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
