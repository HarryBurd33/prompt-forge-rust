fn main() {
    if let Err(error) = prompt_forge::rule::cli() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
