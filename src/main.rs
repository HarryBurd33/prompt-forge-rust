mod console;
mod protocol;
mod providers;
mod session;

use clap::{Parser, Subcommand, ValueEnum};
use console::{Interrupt, Interrupted};
use providers::ProviderOptions;
use serde_json::json;
use std::{
    error::Error,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Parser)]
#[command(
    name = "prompt-forge",
    version,
    about = "Refine an idea and export a standalone prompt"
)]
struct Cli {
    #[arg(long, default_value = ".prompt-forge/session.sqlite3")]
    session: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the complete, standalone skill instructions and references.
    Guide,
    /// Start a fresh session and print the first model request.
    Start {
        idea: String,
        #[arg(long)]
        draft: bool,
    },
    /// Record a correction or feedback.
    Reply { text: String },
    /// Record the user's decision about the approach.
    Decide {
        choice: Choice,
        #[arg(default_value = "")]
        reason: String,
    },
    /// Request a standalone draft immediately.
    Draft {
        #[arg(default_value = "")]
        correction: String,
    },
    /// Request the final standalone prompt.
    Finalize {
        #[arg(default_value = "")]
        correction: String,
    },
    /// Stop this idea and preserve its transcript.
    Stop {
        #[arg(default_value = "")]
        reason: String,
    },
    /// Reprint the pending request for any model.
    Request(Output),
    /// Import a JSON reply from a UTF-8 file or stdin.
    Import {
        #[arg(default_value = "-")]
        file: PathBuf,
    },
    /// Send the pending turn to a provider and import its reply.
    Run(ProviderOptions),
    /// Interview interactively using a provider.
    Chat(ProviderOptions),
    /// Show session phase and pending request ID.
    Status,
    /// Print the latest accepted model reply.
    Show,
    /// Print a copyable brief with the conversation and decisions.
    Brief(Output),
    /// Export the current standalone prompt.
    Export(Output),
}

#[derive(Clone, Copy, ValueEnum)]
enum Choice {
    Keep,
    Revise,
    Test,
    Drop,
}

#[derive(clap::Args)]
struct Output {
    #[arg(long)]
    out: Option<PathBuf>,
}

fn import(path: &Path, input: &Path) -> Result<String> {
    let from_file = input != Path::new("-");
    let reader: Box<dyn Read> = if from_file {
        Box::new(File::open(input)?)
    } else {
        Box::new(io::stdin().lock())
    };
    let mut bytes = Vec::new();
    reader.take(4_000_004).read_to_end(&mut bytes)?;
    let too_long = "Reply exceeds one million characters. Export a shorter model reply.";
    if bytes.len() >= 4_000_004 {
        return Err(too_long.into());
    }
    let text = String::from_utf8(bytes)?;
    let text = if from_file {
        text.trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    } else {
        text
    };
    if text.chars().count() > 1_000_000 {
        return Err(too_long.into());
    }
    session::accept(path, &text, None)
}

fn write_result(out: &Output, text: &str) -> Result<()> {
    match &out.out {
        Some(path) => {
            if path.is_file() {
                let mut header = Vec::new();
                File::open(path)?.take(16).read_to_end(&mut header)?;
                if header == b"SQLite format 3\0" {
                    return Err(
                        "Choose a text output file separate from any SQLite database.".into(),
                    );
                }
            }
            fs::write(path, format!("{text}\n"))?;
        }
        None => writeln!(io::stdout().lock(), "{text}")?,
    }
    Ok(())
}

fn provider_turn(path: &Path, options: &ProviderOptions, interrupt: &Interrupt) -> Result<String> {
    interrupt.check()?;
    let (id, request) = session::claim_run(path)?;
    let options = options.clone();
    let result = interrupt
        .wait("provider request", move || {
            providers::generate(&options, &request).map_err(|error| error.to_string())
        })
        .and_then(|raw| {
            let raw = raw?;
            interrupt.check()?;
            session::accept(path, &raw, Some(&id))
        });
    session::release_run(path, &id)?;
    result
}

fn read_line(label: &str, interrupt: &Interrupt) -> Result<Option<String>> {
    interrupt.check()?;
    print!("{label}");
    io::stdout().flush()?;
    Ok(interrupt.wait("console input", || {
        let mut line = String::new();
        io::stdin()
            .read_line(&mut line)
            .map(|count| (count > 0).then(|| line.trim().to_owned()))
    })??)
}

fn chat(path: &Path, options: &ProviderOptions) -> Result<String> {
    let interrupt = Interrupt::install()?;
    match chat_session(path, options, &interrupt) {
        Err(error) if error.is::<Interrupted>() => Ok(CHAT_CLOSED.into()),
        result => result,
    }
}

const CHAT_CLOSED: &str = "Chat closed. Use status to see the saved state.";

fn chat_session(path: &Path, options: &ProviderOptions, interrupt: &Interrupt) -> Result<String> {
    println!("Type /draft, /finalize, /drop, or /quit at any turn.");
    if !path.exists() {
        let Some(idea) = read_line("What idea would you like to refine? ", interrupt)? else {
            return Ok(CHAT_CLOSED.into());
        };
        if matches!(idea.as_str(), "/quit" | "/drop") {
            return Ok("No session started.".into());
        }
        session::start(path, &idea, false)?;
    }
    let (state, history) = session::snapshot(path)?;
    match state["phase"].as_str() {
        Some("stopped") => return Ok("This idea is stopped. Read the saved conversation with brief.".into()),
        Some("sending") => return Err("A provider call was already started. Use status and request to recover the pending turn.".into()),
        Some("awaiting_model") => println!("{}",provider_turn(path, options, interrupt)?),
        _ => if let Some(event) = history.last() {println!("{}",event["text"].as_str().unwrap_or_default());},
    }
    while let Some(line) = read_line("\nYou> ", interrupt)? {
        match line.to_lowercase().as_str() {
            "" => continue,
            "/quit" => return Ok("Session saved.".into()),
            "/drop" | "drop it" | "drop this idea" | "stop" => return session::stop(path, &line),
            "/draft" => {
                session::advance(path, "Draft now.", Some("draft"))?;
            }
            "/finalize" => {
                session::advance(path, "Finalize. Prompt only.", Some("finalize"))?;
            }
            _ => {
                session::advance(path, &line, None)?;
            }
        }
        println!("{}", provider_turn(path, options, interrupt)?);
        if session::snapshot(path)?.0["phase"] == "finalized" {
            return Ok("Final prompt saved. Use export to copy it.".into());
        }
    }
    Ok(CHAT_CLOSED.into())
}

fn run(cli: Cli) -> Result<()> {
    let path = &cli.session;
    let text = match cli.command {
        Command::Guide => include_str!("../portable/prompt-forge.md")
            .trim_end_matches('\n')
            .to_owned(),
        Command::Start { idea, draft } => session::start(path, &idea, draft)?,
        Command::Reply { text } => {
            if matches!(
                text.trim()
                    .trim_end_matches(['.', '!'])
                    .to_lowercase()
                    .as_str(),
                "stop" | "drop it" | "drop the idea" | "drop this idea"
            ) {
                session::stop(path, &text)?
            } else {
                session::advance(path, &text, None)?
            }
        }
        Command::Decide {
            choice: Choice::Drop,
            reason,
        }
        | Command::Stop { reason } => session::stop(path, &reason)?,
        Command::Decide { choice, reason } => {
            if matches!(choice, Choice::Revise) && reason.trim().is_empty() {
                return Err("Describe what you want to revise.".into());
            }
            let name = choice.to_possible_value().expect("named choice");
            let line = format!(
                "My decision is to {} the approach. {reason}",
                name.get_name()
            );
            session::advance(path, line.trim(), Some("refine"))?
        }
        Command::Draft { correction } => session::advance(
            path,
            format!("{correction}\nDraft now.").trim(),
            Some("draft"),
        )?,
        Command::Finalize { correction } => session::advance(
            path,
            format!("{correction}\nFinalize. Prompt only.").trim(),
            Some("finalize"),
        )?,
        Command::Import { file } => import(path, &file)?,
        Command::Run(options) => provider_turn(path, &options, &Interrupt::install()?)?,
        Command::Chat(options) => chat(path, &options)?,
        Command::Request(out) => return write_result(&out, &session::pending(path)?.1),
        Command::Export(out) => return write_result(&out, &session::export_prompt(path)?),
        Command::Brief(out) => return write_result(&out, &session::brief(path)?),
        Command::Show => session::snapshot(path)?
            .1
            .into_iter()
            .rev()
            .find(|event| event["role"] == "assistant")
            .and_then(|event| event["text"].as_str().map(str::to_owned))
            .ok_or("This session has no accepted model reply yet.")?,
        Command::Status => {
            let (state, history) = session::snapshot(path)?;
            serde_json::to_string_pretty(
                &json!({"phase":state["phase"],"mode":state["mode"],"request_id":state["request_id"],"messages":history.len()}),
            )?
        }
    };
    writeln!(io::stdout().lock(), "{text}")?;
    Ok(())
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("prompt-forge: {error}");
        std::process::exit(if error.is::<Interrupted>() { 130 } else { 1 });
    }
}
