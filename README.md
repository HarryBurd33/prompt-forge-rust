# Prompt Forge for Rust

A native CLI for refining an idea, challenging an approach, and exporting a standalone prompt. The Rust-backed Codex skill uses the current chat as the model and saves the interview in SQLite. You can resume sessions created by the Python harness.

## Run an interview

From the checkout, build the release executables and start a session. The first build needs Cargo, a C toolchain for the bundled SQLite and TLS dependencies, and access to the Cargo registry.

```sh
cargo build --release --locked
./target/release/prompt-forge --session cabinet.sqlite3 start "Would a searchable catalog help volunteers who find our tool cabinet locked?"
```

Give the printed request to a model and save its JSON reply as `reply.json`. Import the answer, record a correction, and give the new request to the model. Use a different database filename for a new idea.

```sh
./target/release/prompt-forge --session cabinet.sqlite3 import reply.json
./target/release/prompt-forge --session cabinet.sqlite3 finalize "Use a one-page pickup checklist for first-time volunteers."
./target/release/prompt-forge --session cabinet.sqlite3 import final-reply.json
./target/release/prompt-forge --session cabinet.sqlite3 export --out checklist-prompt.txt
```

Use `status` to inspect the phase, `request` to recover a pending model turn, and `brief` to export the conversation and decisions. The single `export` command writes the accepted standalone prompt. The model receiving that prompt can then produce the requested artifact.

For `request`, `brief`, and `export`, pass a new filename to `--out`. These commands refuse existing destinations and paths reserved for the current SQLite session. Omit `--out` to print to standard output.

## Use the Rust-backed skill in Codex

To register the CLI and the separate `prompt-forge-rust` skill for your account, run the following from this checkout. The skill can find the executable in Cargo's user bin directory even when that directory is missing from PATH. The installer accepts `--root DIR` to choose a different skills directory.

```sh
cargo install --path . --locked
"${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin/prompt-forge-install" --rust-skill
```

In a new Codex chat, type `$prompt-forge-rust` followed by your idea. The skill drives the native CLI, imports the current model's reply and shows the rendered review. `prompt-forge guide` prints the complete embedded skill instructions and references. [Skill entry point](skills/prompt-forge-rust/SKILL.md)

## Use a model endpoint

For a running local Ollama server, substitute an installed model name in this command. The interactive prompt accepts `/draft`, `/finalize`, `/drop`, and `/quit`.

```sh
./target/release/prompt-forge --session local.sqlite3 chat --provider ollama --model YOUR_LOCAL_MODEL
```

`run` sends one pending turn. The other adapters are `openai-compatible` and `anthropic`. For an OpenAI-compatible server, provide its API prefix with `--base-url` (for example, a local server's `/v1`). A remote HTTPS endpoint requires `--allow-remote`. Use `--api-key-env NAME` to name the variable holding its key.

## Build or install the original skill distribution

The repository also ports the upstream package, install, and recommendation-rule commands. Run them in the checkout so they can read `skills/`, `portable/` and `dist/`.

```sh
./target/release/prompt-forge-package --check
./target/release/prompt-forge-install --root ./example/skills
```

`prompt-forge-package` rebuilds the canonical v0.6.0 ZIP, legacy skill alias, portable prompts and checksums. The installer supports `--migrate`, `--upgrade`, and `--rollback BACKUP` on recognized installations. The optional `prompt-forge-rule` command manages the original skill's recommendation block. Use `--help` on each executable for its paths and options.

## Tests and measurements

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The validation report includes whole-command latency, peak memory, source compatibility checks, provider tests and an independently scored example interview. [Results and reproduction steps](validation/RESULTS.md)

The canonical skill comes from Prompt Forge v0.6.0 and the companion CLI follows Prompt Forge Harness v0.1.0. Both upstream projects use the MIT license. [Skill source](https://github.com/HarryBurd33/prompt-forge/tree/ac63cac5cb2de8fd164e83279f877f59a4a7cf81) · [Harness source](https://github.com/HarryBurd33/prompt-forge-harness/tree/3b4f127d28010a09b1ca6af18ab74b6a6d5e5c77)
