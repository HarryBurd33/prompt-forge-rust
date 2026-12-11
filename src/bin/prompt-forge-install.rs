fn main() {
    if let Err(error) = prompt_forge::install::cli() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
