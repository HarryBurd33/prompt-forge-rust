"""Run selected upstream assertions against native executables on disposable data."""
import argparse
import importlib.util
import io
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skill-source", required=True, type=Path)
    parser.add_argument("--harness-source", required=True, type=Path)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    args = parser.parse_args()
    binaries = args.bin_dir.resolve()
    skill = args.skill_source.resolve()
    harness = args.harness_source.resolve()
    sys.path.insert(0, str(harness))
    distro = module("distribution", skill / "tests/test_distribution.py")
    upgrade = module("upgrade", skill / "tests/test_upgrade_rule.py")
    session = module("session_checks", harness / "tests/test_session_cli.py")
    cases = unittest.TestSuite()

    def native_command(test, script, *arguments, success=True, ok=True):
        root = getattr(test, "repo", skill)
        programs = {"install.py": "install", "recommendation_rule.py": "rule", "package.py": "package"}
        command = [binaries / ("prompt-forge-" + programs[script]), *map(str, arguments)]
        result = subprocess.run(command, cwd=root, capture_output=True, text=True)
        test.assertEqual(result.returncode == 0, success and ok, result.stderr + result.stdout)
        return result

    def native_session(test, *arguments, ok=True):
        stdin = sys.stdin.read() if isinstance(sys.stdin, io.StringIO) else None
        result = subprocess.run([binaries / "prompt-forge", "--session", test.path, *arguments],
                                input=stdin, text=True, capture_output=True)
        test.assertEqual(result.returncode, 0 if ok else 1, result.stderr + result.stdout)
        return result.stdout if ok else result.stderr

    # Pure Python imports, mock-internal fault injection, unrelated upstream docs, and
    # in-process provider mocks do not exercise a native executable.
    exclude = {
        "test_alias_is_standalone_and_synchronized", "test_archive_bytes_ignore_host_zip_metadata_default",
        "test_start_here_routes_have_reachable_files", "test_failed_second_directory_move_restores_upgrade",
        "test_failed_stage_rename_restores_upgrade", "test_rule_receipt_failures_preserve_or_recover",
        "test_pending_unknown_concurrent_change_refused", "test_concurrent_call_cannot_overwrite_correction",
        "test_provider_failure_preserves_exact_request", "test_interactive_to_finalized",
    }
    for cls in (distro.DistributionTests, upgrade.UpgradeRuleTests, session.SessionTests):
        for name in unittest.defaultTestLoader.getTestCaseNames(cls):
            if name not in exclude:
                cases.addTest(cls(name))

    class Interop(unittest.TestCase):
        def test_exchange_sessions_and_rendering(self):
            with tempfile.TemporaryDirectory() as directory:
                for creator in ("rust", "python"):
                    path = Path(directory) / (creator + ".sqlite3")
                    def invoke(version, *args, raw=None, expected=0):
                        command = [binaries / "prompt-forge"] if version == "rust" else [sys.executable, "-m", "prompt_forge_harness"]
                        result = subprocess.run([*command, "--session", path, *args], cwd=harness,
                                                text=True, capture_output=True, input=raw)
                        self.assertEqual(result.returncode, expected, result.stderr)
                        return result.stdout
                    other = "python" if creator == "rust" else "rust"
                    request = invoke(creator, "start", "A café shift handover 🗒")
                    self.assertEqual(request, invoke(other, "request"))
                    ident = json.loads(request.split("Request JSON\n")[-1])["request_id"]
                    bad = '{"request_id":' + json.dumps(ident) + ',"kind":"clarify","missing":"x","missing":"y","question":"Why?"}'
                    invoke(other, "import", "-", raw=bad, expected=1)
                    self.assertEqual(request, invoke(creator, "request"))
                    rendered = invoke(other, "import", "-", raw=json.dumps(dict(request_id=ident, kind="clarify", missing="Who uses it?", question="Which shift?")))
                    self.assertEqual(rendered, invoke(creator, "show"))
                    req = invoke(other, "finalize", "Make Shift.xlsx for incoming leads.")
                    self.assertEqual(req, invoke(creator, "request"))
                    final_id = json.loads(req.split("Request JSON\n")[-1])["request_id"]
                    final = "Create Shift.xlsx for the incoming café leads."
                    invoke(creator, "import", "-", raw=json.dumps(dict(request_id=final_id, kind="prompt", prompt=final)))
                    for cmd in ("export", "brief", "status", "show"):
                        self.assertEqual(invoke(creator, cmd), invoke(other, cmd))
                    self.assertEqual(invoke(other, "export"), final + "\n")
                    self.assertEqual(json.loads(invoke(other, "status"))["phase"], "finalized")

        def test_compiled_guide_and_generated_bytes(self):
            text = subprocess.check_output([binaries / "prompt-forge", "guide"])
            self.assertEqual(text, (skill / "portable/prompt-forge.md").read_bytes())
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                shutil.copytree(ROOT / "skills/prompt-forge", root / "skills/prompt-forge")
                shutil.copytree(ROOT / "dist", root / "dist")
                (root / "dist/SHA256SUMS").unlink()
                (root / "dist/prompt-forge-v0.6.0.zip").unlink()
                subprocess.run([binaries / "prompt-forge-package", "--root", root], capture_output=True, check=True)
                for subdir in ("skills/prompt-forge", "skills/adaptive-prompt-builder", "dist", "portable"):
                    def contents(base):
                        return {p.relative_to(base): p.read_bytes() for p in (base / subdir).rglob("*") if p.is_file()}
                    self.assertEqual(contents(root), contents(skill))

    cases.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(Interop))
    with patch.object(distro.DistributionTests, "command", native_command), patch.object(upgrade.UpgradeRuleTests, "command", native_command), patch.object(session.SessionTests, "cli", native_session):
        return not unittest.TextTestRunner(verbosity=2).run(cases).wasSuccessful()


if __name__ == "__main__":
    sys.exit(main())
