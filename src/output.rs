use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

const SQLITE_SIDECARS: [&str; 3] = ["journal", "wal", "shm"];

fn canonical_entry(path: &Path) -> io::Result<PathBuf> {
    let last = path
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|byte| std::path::is_separator(char::from(*byte)))
        .next();
    let name = path
        .file_name()
        .filter(|_| !matches!(last, Some(b"" | b"." | b"..")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Expected a file path."))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent.canonicalize()?.join(name))
}

fn is_sidecar(session: &Path, output: &Path) -> bool {
    SQLITE_SIDECARS.iter().any(|suffix| {
        let mut name = session.as_os_str().to_owned();
        name.push("-");
        name.push(suffix);
        name.eq_ignore_ascii_case(output.as_os_str())
    })
}

fn resolves_to_sidecar(database: &Path, output: &Path) -> bool {
    let Some(filename) = output.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    #[cfg(windows)]
    let filename = filename.trim_end_matches([' ', '.']);
    let Some((stem, suffix)) = filename.rsplit_once('-') else {
        return false;
    };
    SQLITE_SIDECARS
        .iter()
        .any(|name| suffix.eq_ignore_ascii_case(name))
        && output
            .with_file_name(stem)
            .canonicalize()
            .is_ok_and(|path| path == database)
}

fn already_exists(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "{} already exists. Choose a new output file.",
            path.display()
        ),
    )
}

pub fn write_new(session: &Path, path: &Path, text: &str) -> io::Result<()> {
    let path = canonical_entry(path)?;
    let database = session.canonicalize()?;
    if is_sidecar(&canonical_entry(session)?, &path)
        || is_sidecar(&database, &path)
        || resolves_to_sidecar(&database, &path)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an output path separate from SQLite session sidecars.",
        ));
    }
    match path.symlink_metadata() {
        Ok(_) => return Err(already_exists(&path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut output = NamedTempFile::new_in(path.parent().expect("canonical parent"))?;
    writeln!(output, "{text}")?;
    output.as_file().sync_all()?;
    output.persist_noclobber(&path).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            already_exists(&path)
        } else {
            error.error
        }
    })?;
    Ok(())
}
