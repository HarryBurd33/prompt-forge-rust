---
name: prompt-forge-rust
description: Refine an idea into one actionable prompt using the native Rust Prompt Forge CLI. Use for a saved interview, a challenge to an approach, a corrected draft, or a Skill Forge or Agent Forge handoff.
license: MIT
---

# Prompt Forge with a Rust session

Locate the native CLI before opening a session. Try `${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin/prompt-forge`, then `prompt-forge` on PATH, then `target/release/prompt-forge` when working in the Rust checkout. Run the candidate with `guide`. A successful exit and the complete Prompt Forge instructions identify the Rust CLI. Use those instructions and the same resolved executable for every command below. If none succeeds, give the installation command from the Rust checkout, `cargo install --path . --locked`.

For an interview, use a private session file in the user's working area. Pick a fresh path for a new idea. Reuse a session only when the user identifies it or it belongs to this interview. Show the path so the user can resume. Invoke subprocesses with separate arguments and pass replies via stdin or a temporary UTF-8 file.

1. Run `prompt-forge --session PATH start IDEA`. Add `--draft` for an immediate standalone prompt. For a resumed session, use `status`, `request`, `show`, or `brief` to recover the current turn.
2. Act as the model for the printed request using the current conversation. Preserve its request ID and allowed reply shape. Pipe the JSON reply to `prompt-forge --session PATH import -`. If validation fails, read the error, correct the pending reply and import it. Show the accepted, rendered answer to the user.
3. Record each subsequent answer with `reply TEXT`, a decision with `decide keep|revise|test|drop REASON`, and a requested draft or finalization with `draft CORRECTION` or `finalize CORRECTION`. Process each new request as in step 2. Dropping an idea ends the interview.
4. For a completed draft, `export` returns the standalone prompt. Use `brief` for a copyable handoff. To save a request, brief, or prompt, pass a new filename to `--out FILE`. Carry out the underlying task only on the user's explicit execution request.

The manual interview uses the current chat as its model. Use provider-backed `run` or `chat` only if the user selects that mode and endpoint.
