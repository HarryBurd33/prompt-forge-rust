# Prompt Forge Rust validation

The measurements below describe the original 0.1.0 comparison. The benchmark now checks each CLI against its own source version and records both versions in new reports. Use a fresh output filename for each run.

Tested on an arm64 Mac running macOS 27.2.1 with Python 3.15.0 and Rust 1.99.1. The skill baseline was v0.6.0 and the Python harness was v0.1.0. The installed canonical skill matched the pinned skill checkout byte for byte. All five harness modules matched the pinned harness checkout, local wheel and installed Python package.

## Compatibility

| Suite | Passed | What it exercised |
| --- | ---: | --- |
| Original Python suites | 65 | 31 skill distribution and 34 harness tests established the baselines. |
| Native Rust unit tests | 15 | Session transactions, reply validation, deterministic packaging, installer rollback, customized files and interrupted writes. |
| Cross-implementation and CLI checks | 31 | 29 upstream CLI-driven cases plus two additional comparisons. A Python session could be finalized in Rust and vice versa. Requests, rendered answers, UTF-8 exports and brief text matched. Rebuilding in a fresh tree reproduced the released skill files, ZIP, portable prompts and checksums. |
| Provider CLI tests | 5 | Local HTTP fixtures exercised Ollama, OpenAI-compatible and Anthropic requests, response parsing, credentials, redirects, error recovery and interactive finalization. |
| Ctrl-C regressions | 4 | Real interrupt signals during provider calls and input restored the pending request or preserved a newer correction. |

The release passed formatting and Clippy with warnings treated as errors. A disposable Cargo installation installed all four binaries and registered the Rust skill under its own name. The installed instruction files and the embedded guide matched the sources. Native discovery in a fresh Codex client and live external model services remain unverified.

## Interview quality

A separate GPT-6.2 Sol / medium worker answered the two model requests printed by the Rust CLI. Both replies imported on the first attempt. A GPT-6.2 Astra / extra-high reviewer graded the rendered review and exported final prompt against criteria recorded before the interview. [Acceptance criteria](acceptance.md) · [Inputs and outputs](interview.json)

| Turn | Passed | Evidence |
| --- | ---: | --- |
| Challenge the proposed catalog | 4/4 | A correctly listed pipe wrench can still be behind a locked door. The reply proposed pre-trip access confirmation, gave observable conditions to drop or reconsider the catalog, and asked one question about earlier failed trips. |
| Finalize after the correction | 3/3 | The exported prompt specified a one-page Markdown checklist for first-time volunteers at `ops/pickup.md`, required a confirmed arrival window, and removed the catalog proposal. It ended with an acceptance check. |

The reviewer flagged one assumption. The checklist prompt asks volunteers to consult the inventory, although the user only confirmed that the inventory was accurate. The export exactly matched the accepted final reply. This single interview measures the manual workflow with one responding model. Broader model quality, token use, and inference latency were outside this comparison.

## Performance

| Workload | Python median / p95 | Rust median / p95 | Median speedup | Python / Rust peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Start CLI (version) | 59.9 / 62.3 ms | 4.7 / 5.1 ms | 12.9× | 26.9 / 6.7 MiB |
| Reopen pending request | 51.1 / 51.7 ms | 4.8 / 5.2 ms | 10.6× | 25.6 / 8.0 MiB |
| Seven-command interview | 359.0 / 366.4 ms | 32.6 / 33.6 ms | 11.0× | 25.7 / 9.1 MiB |
| Check skill distribution | 40.8 / 41.7 ms | 5.3 / 5.5 ms | 7.7× | 22.0 / 4.8 MiB |

Each workload ran twice to warm the filesystem cache, then 20 times per implementation. Each measured pair used the same input and alternated which implementation ran first. The script retained all 160 measured observations. It invoked the optimized Rust executables directly and called `python -m prompt_forge_harness` using the interpreter from the installed harness environment. The Python package check invoked the original packaging script. Both package checks read the same reference tree.

Wall time covers process launch through exit. The seven-command interview adds wall times for start, import, decide, import, finalize, import and export. Fixture preparation, human wait, model generation and compilation are excluded. Peak RSS comes from the OS for each child process. The interview uses its largest child's peak. The table reports medians and nearest-rank p95 on one machine with warm caches. [Raw paired observations, binary hashes and environment](benchmark.json)

## Reproduce

Build the Rust release from the Rust repository root. The comparison script uses the two pinned upstream checkouts as references. All test sessions and install targets are disposable.

```sh
git clone https://github.com/HarryBurd33/prompt-forge.git /tmp/forge-skill-ref
git -C /tmp/forge-skill-ref checkout ac63cac5cb2de8fd164e83279f877f59a4a7cf81
git clone https://github.com/HarryBurd33/prompt-forge-harness.git /tmp/forge-harness-ref
git -C /tmp/forge-harness-ref checkout 3b4f127d28010a09b1ca6af18ab74b6a6d5e5c77
cargo build --release --locked
cargo test --locked
python3 validation/compare.py --skill-source /tmp/forge-skill-ref --harness-source /tmp/forge-harness-ref
python3 validation/providers.py
python3 validation/interrupt.py --binary target/release/prompt-forge
python3 validation/benchmark.py --skill-source /tmp/forge-skill-ref --harness-source /tmp/forge-harness-ref --rounds 20 --out /tmp/forge-results.json
```

The provider and interrupt tests need loopback sockets. The benchmark uses `wait4` on macOS or Linux. Windows and Linux execution were outside this run.
