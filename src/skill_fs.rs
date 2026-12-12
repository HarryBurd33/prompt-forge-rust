use sha2::{Digest, Sha256};
use std::env;
use std::error::Error;
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

pub(crate) type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) fn home() -> Result<PathBuf> {
    env::home_dir().ok_or_else(|| "Could not determine the home directory".into())
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf> {
    let path = if let Ok(suffix) = path.strip_prefix("~") {
        home()?.join(suffix)
    } else if path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        path.to_owned()
    };
    Ok(std::path::absolute(path)?)
}

pub(crate) fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn is_symlink(path: &Path) -> io::Result<bool> {
    Ok(metadata(path)?.is_some_and(|entry| entry.is_symlink()))
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(windows)]
const DIRECTORY_LOCK_FILE: &str = ".prompt-forge-directory.lock";

pub(crate) fn lock_directory(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;

        let directory = File::open(path)?;
        // The descriptor remains owned by the returned guard.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(directory)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Denying write sharing on the directory also blocks atomic renames into it.
        // Keep the exclusive handle on a separate file that Windows removes on close.
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path.join(DIRECTORY_LOCK_FILE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn directory_lock_excludes_contenders_and_allows_atomic_file_replacement() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let lock = lock_directory(directory.path())?;
        assert!(lock_directory(directory.path()).is_err());
        let target = directory.path().join("receipt.json");
        for bytes in [b"pending".as_slice(), b"complete".as_slice()] {
            let mut temporary = tempfile::NamedTempFile::new_in(directory.path())?;
            temporary.write_all(bytes)?;
            temporary.as_file().sync_all()?;
            temporary.persist(&target)?;
            assert_eq!(fs::read(&target)?, bytes);
        }
        drop(lock);
        drop(lock_directory(directory.path())?);
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn directory_lock_preserves_an_existing_path() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(DIRECTORY_LOCK_FILE);
        fs::write(&path, b"foreign lock data")?;
        assert!(lock_directory(directory.path()).is_err());
        assert_eq!(fs::read(path)?, b"foreign lock data");
        Ok(())
    }
}
