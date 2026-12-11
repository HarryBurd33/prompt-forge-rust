---
name: prompt-forge-rust
description: Refine an idea into one actionable prompt using the native Rust Prompt Forge CLI. Use for a saved interview, a challenge to an approach, a corrected draft, or a Skill Forge or Agent Forge handoff.
license: MIT
---

# Prompt Forge with a Rust session

Use the native `prompt-forge` executable on PATH, or `target/release/prompt-forge` in the Rust checkout. Run `prompt-forge guide` once to load the complete Prompt Forge instructions and references. If the command is unavailable, explain that the local Rust binary is required and give the build command from the checkout, `cargo build --release --locked`.

For an interview, use a private session file in the user's working area. Pick a fresh path for a new idea. Reuse a session only when the user identifies it or it belongs to this interview. Show the path so the user can resume. Invoke subprocesses with separate arguments and pass replies via stdin or a temporary UTF-8 file.

1. Run `prompt-forge --session PATH start IDEA`. Add `--draft` for an immediate standalone prompt. For a resumed session, use `status`, `request`, `show`, or `brief` to recover the current turn.
2. Act as the model for the printed request using the current conversation. Preserve its request ID and allowed reply shape. Pipe the JSON reply to `prompt-forge --session PATH import -`. If validation fails, read the error, correct the pending reply and import it. Show the accepted, rendered answer to the user.
3. Record each subsequent answer with `reply TEXT`, a decision with `decide keep|revise|test|drop REASON`, and a requested draft or finalization with `draft CORRECTION` or `finalize CORRECTION`. Process each new request as in step 2. Dropping an idea ends the interview.
4. For a completed draft, `export` returns the standalone prompt. Use `--out FILE` when the user requests a file. Use `brief` for a copyable handoff. Carry out the underlying task only on the user's explicit execution request.

The manual interview uses the current chat as its model. Use provider-backed `run` or `chat` only if the user selects that mode and endpoint.
