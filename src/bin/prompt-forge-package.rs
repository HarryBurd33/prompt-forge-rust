use clap::Parser;
use prompt_forge::package;
use std::path::PathBuf;
use std::process::ExitCode;

/// Build or check the synchronized legacy alias, portable prompts, and deterministic ZIP.
#[derive(Parser)]
struct Args {
    /// Project root containing skills, portable, and dist.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Check without rewriting generated files.
    #[arg(long)]
    check: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match package::run(&args.root, args.check) {
        Ok(()) => {
            let action = if args.check { "Checked" } else { "Built" };
            println!(
                "{action}: Prompt Forge {}, legacy alias, portable prompts, ZIP, SHA256SUMS",
                package::VERSION
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
