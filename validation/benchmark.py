"""Paired process benchmarks for Rust and upstream Python; Linux/macOS, no provider calls."""
import argparse
import hashlib
import json
import math
import os
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
IDEA = "Should volunteer leads maintain a new catalog when the inventory is accurate but the cabinet is locked?"
CORRECTION = "Give incoming leads a UTF-8 pickup checklist instead."
PROMPT = "Write a UTF-8 pickup checklist for incoming volunteer leads."
CLARIFICATION = {"kind": "clarify", "missing": "We need a reliable pickup process.", "question": "Who holds the key?"}


def execute(argv, workdir, stdin="", env=None):
    # wait4 returns this child’s peak RSS. Using files also avoids a pipe deadlock on long requests.
    with tempfile.TemporaryFile() as src, tempfile.TemporaryFile() as dst, tempfile.TemporaryFile() as err:
        src.write(stdin.encode())
        src.seek(0)
        start = time.perf_counter_ns()
        proc = subprocess.Popen(argv, cwd=workdir, stdin=src, stdout=dst, stderr=err, env=env)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = time.perf_counter_ns() - start
        proc.returncode = os.waitstatus_to_exitcode(status)
        if proc.returncode:
            err.seek(0)
            raise RuntimeError(f"{argv[0]} failed: {err.read().decode()}")
        dst.seek(0)
        memory = int(usage.ru_maxrss) * (1 if sys.platform == "darwin" else 1024)
        return dst.read().decode(), elapsed / 1_000_000, memory


def request_id(text):
    return json.loads(text.rsplit("Request JSON\n", 1)[1])["request_id"]


def release_version(manifest, table):
    """Read the literal version in this project's package or project table."""
    section = manifest.read_text(encoding="utf-8").split("[" + table + "]", 1)
    if len(section) == 2:
        body = re.split(r"(?m)^\s*\[", section[1], maxsplit=1)[0]
        versions = re.findall(r'(?m)^version[ \t]*=[ \t]*"([^"]+)"[ \t]*$', body)
        if len(versions) == 1:
            return versions[0]
    raise ValueError(f"Expected one literal version in [{table}] in {manifest}")


def main():
    if not __debug__:
        raise SystemExit("Run without Python -O so every timed command and parity check executes.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skill-source", required=True, type=Path)
    parser.add_argument("--harness-source", required=True, type=Path)
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    if args.rounds < 1 or sys.platform not in ("darwin", "linux"):
        parser.error("Use a positive number of rounds on macOS or Linux.")
    bin_dir = args.bin_dir.resolve()
    skill = args.skill_source.resolve()
    harness = args.harness_source.resolve()
    py = args.python
    if os.path.lexists(args.out):
        parser.error("Choose a new benchmark output path.")
    releases = {"rust": release_version(ROOT / "Cargo.toml", "package"),
                "python": release_version(harness / "pyproject.toml", "project")}
    rust = bin_dir / "prompt-forge"
    env = {**os.environ, "PYTHONUTF8": "1"}
    rows = []
    with tempfile.TemporaryDirectory() as folder:
        base = Path(folder)
        pending = base / "pending.sqlite3"
        expected, _, _ = execute([py, "-m", "prompt_forge_harness", "--session", pending, "start", IDEA], harness, env=env)
        for case in ("startup", "request", "manual_interview", "package_check"):
            for trial in range(-2, args.rounds):
                for participant in (("python", "rust") if trial % 2 == 0 else ("rust", "python")):
                    with tempfile.TemporaryDirectory(dir=base) as working:
                        calls = []
                        prefix = [py, "-m", "prompt_forge_harness"] if participant == "python" else [rust]
                        def invoke(argv, stdin=""):
                            result, elapsed, rss = execute(argv, harness, stdin, env)
                            calls.append((elapsed, rss))
                            return result
                        def cli(session, *cmd, stdin=""):
                            return invoke([*prefix, "--session", session, *cmd], stdin)
                        if case == "startup":
                            actual = invoke([*prefix, "--version"]).strip()
                            expected_version = ("prompt-forge " if participant == "rust" else "") + releases[participant]
                            assert actual == expected_version, (participant, actual, expected_version)
                        elif case == "request":
                            assert cli(pending, "request") == expected
                        elif case == "manual_interview":
                            session = Path(working) / "idea.sqlite3"
                            def accept(req, fields):
                                return cli(session, "import", "-", stdin=json.dumps({"request_id": request_id(req), **fields}))
                            req = cli(session, "start", IDEA)
                            assert CLARIFICATION["question"] in accept(req, CLARIFICATION)
                            req = cli(session, "decide", "test", "Try a staffed pickup window.")
                            assert "Who" in accept(req, CLARIFICATION)
                            req = cli(session, "finalize", CORRECTION)
                            assert CORRECTION in req
                            assert accept(req, {"kind": "prompt", "prompt": PROMPT}) == PROMPT + "\n"
                            assert cli(session, "export") == PROMPT + "\n"
                        else:
                            command = ([py, skill / "scripts/package.py", "--check"] if participant == "python" else
                                       [bin_dir / "prompt-forge-package", "--root", skill, "--check"])
                            assert "Checked" in invoke(command)
                        if trial >= 0:
                            rows.append({"case": case, "round": trial + 1, "implementation": participant,
                                         "order": 1 if (participant == "python") == (trial % 2 == 0) else 2,
                                         "processes": len(calls), "wall_ms": sum(t for t, _ in calls),
                                         "peak_rss_bytes": max(m for _, m in calls)})
    summary = {}
    for row in rows:
        case, impl = row["case"], row["implementation"]
        key = case + "/" + impl
        if key in summary:
            continue
        values = [r for r in rows if r["case"] == case and r["implementation"] == impl]
        ms = sorted(r["wall_ms"] for r in values)
        summary[key] = {"n": len(ms), "median_ms": statistics.median(ms), "p95_ms": ms[math.ceil(.95*len(ms))-1],
                        "median_peak_mib": statistics.median(r["peak_rss_bytes"] for r in values)/1024**2}
    def git_head(path):
        return subprocess.check_output(["git","-C",path,"rev-parse","HEAD"],text=True).strip()
    def version(cmd):
        return subprocess.check_output(cmd, text=True).strip()
    data = {"utc_finished": datetime.now(timezone.utc).isoformat(), "platform": platform.platform(),
            "architecture": platform.machine(), "python": version([py,"--version"]),
            "rustc": version(["rustc","--version"]), "warmup_pairs": 2, "source_commits": {"skill": git_head(skill), "harness": git_head(harness)},
            "binary_sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in (rust, bin_dir/"prompt-forge-package")},
            "cli_versions": releases, "summary": summary, "observations": rows}
    with args.out.open("x", encoding="utf-8") as report:
        report.write(json.dumps(data, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
