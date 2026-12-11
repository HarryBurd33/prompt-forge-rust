use crate::package::{canonical_files, render_alias};
use crate::skill_fs::{absolute, home, is_symlink, lock_directory, metadata, sha256, Result};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[path = "install_manifests.rs"]
mod manifests;

const CANONICAL_NAME: &str = "prompt-forge";
const LEGACY_NAME: &str = "adaptive-prompt-builder";
const BACKUPS_NAME: &str = ".prompt-forge-backups";
const RUST_SKILL_NAME: &str = "prompt-forge-rust";
const RUST_SKILL: &[(&str, &[u8])] = &[
    (
        "SKILL.md",
        include_bytes!("../skills/prompt-forge-rust/SKILL.md"),
    ),
    (
        "LICENSE",
        include_bytes!("../skills/prompt-forge-rust/LICENSE"),
    ),
];

type Files = BTreeMap<String, Vec<u8>>;
type Hashes = BTreeMap<String, String>;

#[derive(Parser)]
#[command(
    name = "prompt-forge-install",
    about = "Install Prompt Forge or migrate an exact recognized installation"
)]
struct Args {
    /// Skills discovery directory (defaults to ~/.agents/skills).
    #[arg(long)]
    root: Option<PathBuf>,
    /// Prompt Forge source checkout (defaults to the current directory).
    #[arg(long, default_value = ".")]
    source_root: PathBuf,
    /// Install the embedded Rust skill from this binary.
    #[arg(long, conflicts_with_all = ["migrate", "upgrade", "rollback"])]
    rust_skill: bool,
    /// Back up a recognized unchanged legacy installation outside discovery.
    #[arg(long)]
    migrate: bool,
    /// Upgrade an exact recognized v0.2.0–v0.5.0 canonical installation.
    #[arg(long)]
    upgrade: bool,
    /// Restore an owned upgrade backup, refusing later edits.
    #[arg(long, conflicts_with_all = ["migrate", "upgrade"])]
    rollback: Option<PathBuf>,
}

pub fn cli() -> Result<()> {
    let args = Args::parse();
    let root = match args.root {
        Some(root) => absolute(&root)?,
        None => home()?.join(".agents/skills"),
    };
    if args.rust_skill {
        return install_rust_skill(&root);
    }
    if let Some(backup) = args.rollback {
        return rollback(&root, &absolute(&backup)?);
    }

    let source_root = absolute(&args.source_root)?;
    let files = canonical_files(&source_root)?;
    let current_alias = byte_hashes(&render_alias(&files)?);
    install(
        &root,
        &files,
        &current_alias,
        args.migrate,
        args.upgrade,
        |from, to| fs::rename(from, to),
    )
}

fn byte_hashes(files: &Files) -> Hashes {
    files
        .iter()
        .map(|(name, data)| (name.clone(), sha256(data)))
        .collect()
}

fn installed_hashes(directory: &Path) -> Result<Option<Hashes>> {
    fn scan(directory: &Path, prefix: &str, hashes: &mut Hashes) -> Result<bool> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let entry_name = entry.file_name();
            let Some(name) = entry_name.to_str() else {
                return Ok(false);
            };
            let name = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if file_type.is_dir() {
                if !scan(&entry.path(), &name, hashes)? {
                    return Ok(false);
                }
            } else if file_type.is_file() {
                hashes.insert(name, sha256(&fs::read(entry.path())?));
            } else {
                return Ok(false);
            }
        }
        Ok(true)
    }

    if !metadata(directory)?.is_some_and(|entry| entry.is_dir()) {
        return Ok(None);
    }
    let mut hashes = Hashes::new();
    Ok(scan(directory, "", &mut hashes)?.then_some(hashes))
}

fn matches_manifest(hashes: &Hashes, manifest: &[(&str, &str)], alias_skill: Option<&str>) -> bool {
    hashes.len() == manifest.len()
        && manifest.iter().all(|&(name, hash)| {
            let expected = if name == "SKILL.md" {
                alias_skill.unwrap_or(hash)
            } else {
                hash
            };
            hashes.get(name).is_some_and(|seen| seen == expected)
        })
}

fn recognized_version(hashes: &Hashes) -> Option<&'static str> {
    manifests::CANONICAL
        .iter()
        .find_map(|&(version, manifest)| {
            matches_manifest(hashes, manifest, None).then_some(version)
        })
}

fn recognized_alias(hashes: &Hashes, current: &Hashes) -> bool {
    hashes == current
        || matches_manifest(hashes, manifests::LEGACY_V010, None)
        || manifests::CANONICAL
            .iter()
            .zip(manifests::ALIAS_SKILL_HASHES)
            .any(|(&(_, manifest), &skill_hash)| {
                matches_manifest(hashes, manifest, Some(skill_hash))
            })
}

fn refuse(path: &Path) -> Box<dyn std::error::Error> {
    format!("Refusing to overwrite customized or unrecognized files at {}. \
        Make a manual merge into a separate copy of Prompt Forge, then move the customized installation \
        outside the skills root before retrying. All existing files were preserved.", path.display()).into()
}

fn validate_root(root: &Path) -> Result<()> {
    if let Some(entry) = metadata(root)? {
        if entry.is_symlink() {
            return Err(format!("Skills root must not be a symlink: {}", root.display()).into());
        }
        if !entry.is_dir() {
            return Err(format!("Skills root must be a directory: {}", root.display()).into());
        }
    }
    Ok(())
}

fn backup_directory(path: &Path) -> Result<()> {
    if metadata(path)?.is_none() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path)?;
    }
    if !metadata(path)?.is_some_and(|entry| entry.is_dir()) {
        return Err(format!(
            "Backup location must be a real directory: {}",
            path.display()
        )
        .into());
    }
    Ok(())
}

fn sidecar(backup: &Path) -> PathBuf {
    let mut path = backup.as_os_str().to_owned();
    path.push(".json");
    PathBuf::from(path)
}

fn next_backup(backups: &Path, name: &str) -> Result<PathBuf> {
    for index in 1.. {
        let candidate = backups.join(format!("{name}-{index}"));
        if metadata(&candidate)?.is_none() && metadata(&sidecar(&candidate))?.is_none() {
            return Ok(candidate);
        }
    }
    unreachable!()
}

#[derive(Deserialize, Serialize)]
struct UpgradeRecord {
    root: PathBuf,
    before: Hashes,
    after: Hashes,
}

fn save_record(backup: &Path, record: &UpgradeRecord) -> Result<()> {
    let mut temporary = tempfile::Builder::new()
        .prefix(".prompt-forge-upgrade-")
        .tempfile_in(backup.parent().ok_or("Missing upgrade backup directory")?)?;
    serde_json::to_writer_pretty(&mut temporary, record)?;
    temporary.write_all(b"\n")?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(sidecar(backup))?;
    Ok(())
}

fn lock_install_root(root: &Path) -> Result<(&Path, fs::File)> {
    validate_root(root)?;
    let parent = root
        .parent()
        .ok_or("Skills root must have a parent directory")?;
    fs::create_dir_all(parent)?;
    let lock = lock_directory(parent)?;
    validate_root(root)?;
    Ok((parent, lock))
}

fn stage_install(
    parent: &Path,
    name: &str,
    files: &Files,
    hashes: &Hashes,
) -> Result<tempfile::TempDir> {
    let stage = tempfile::Builder::new()
        .prefix(".prompt-forge-stage-")
        .tempdir_in(parent)?;
    let staged = stage.path().join(name);
    fs::create_dir(&staged)?;
    for (name, data) in files {
        let path = staged.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, data)?;
    }
    if installed_hashes(&staged)?.as_ref() != Some(hashes) {
        return Err("Staged installation failed verification".into());
    }
    Ok(stage)
}

fn install_rust_skill(root: &Path) -> Result<()> {
    let (parent, _lock) = lock_install_root(root)?;
    let files = RUST_SKILL
        .iter()
        .map(|(name, bytes)| (name.to_string(), bytes.to_vec()))
        .collect();
    let hashes = byte_hashes(&files);
    let target = root.join(RUST_SKILL_NAME);
    let refuse = || {
        format!(
            "Refusing to overwrite customized or unrecognized Rust skill at {}",
            target.display()
        )
    };
    if metadata(&target)?.is_some() {
        if installed_hashes(&target)?.as_ref() != Some(&hashes)
            || fs::read_dir(&target)?.count() != files.len()
        {
            return Err(refuse().into());
        }
        println!("Already installed, unchanged: {}", target.display());
        return Ok(());
    }

    fs::create_dir_all(root)?;
    let stage = stage_install(parent, RUST_SKILL_NAME, &files, &hashes)?;
    validate_root(root)?;
    if metadata(&target)?.is_some() {
        return Err(refuse().into());
    }
    fs::rename(stage.path().join(RUST_SKILL_NAME), &target)?;
    println!("Installed: {}", target.display());
    Ok(())
}

fn install(
    root: &Path,
    files: &Files,
    current_alias: &Hashes,
    migrate: bool,
    upgrade: bool,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    let (parent, _lock) = lock_install_root(root)?;

    let canonical = root.join(CANONICAL_NAME);
    let legacy = root.join(LEGACY_NAME);
    let canonical_hashes = byte_hashes(files);
    let previous = installed_hashes(&canonical)?;
    let canonical_present = metadata(&canonical)?.is_some();
    let needs_upgrade = canonical_present && previous.as_ref() != Some(&canonical_hashes);
    let previous_version = if needs_upgrade {
        let version = previous
            .as_ref()
            .and_then(recognized_version)
            .ok_or_else(|| refuse(&canonical))?;
        if !upgrade {
            return Err(format!("Recognized v{version} installation: rerun with --upgrade for a verified backup and upgrade").into());
        }
        Some(version)
    } else {
        None
    };

    let legacy_previous = installed_hashes(&legacy)?;
    let legacy_present = metadata(&legacy)?.is_some();
    if legacy_present {
        if !legacy_previous
            .as_ref()
            .is_some_and(|hashes| recognized_alias(hashes, current_alias))
        {
            return Err(refuse(&legacy));
        }
        if !migrate {
            return Err("A recognized legacy installation exists. Run again with --migrate to back it up and replace discovery with Prompt Forge.".into());
        }
    }
    if canonical_present && !legacy_present && !needs_upgrade {
        println!("Already installed, unchanged: {}", canonical.display());
        return Ok(());
    }

    fs::create_dir_all(root)?;
    let stage = stage_install(parent, CANONICAL_NAME, files, &canonical_hashes)?;
    let staged = stage.path().join(CANONICAL_NAME);
    validate_root(root)?;
    for (path, expected) in [(&canonical, &previous), (&legacy, &legacy_previous)] {
        let unchanged = if expected.is_some() {
            &installed_hashes(path)? == expected
        } else {
            metadata(path)?.is_none()
        };
        if !unchanged {
            return Err(refuse(path));
        }
    }

    let backups = parent.join(BACKUPS_NAME);
    if legacy_present || needs_upgrade {
        backup_directory(&backups)?;
    }
    let mut upgrade_receipt = None;
    let mut moved_upgrade = false;
    let mut legacy_backup = None;

    let commit = (|| -> Result<()> {
        if let Some((version, before)) = previous_version.zip(previous) {
            let backup = next_backup(&backups, &format!("prompt-forge-v{version}"))?;
            save_record(
                &backup,
                &UpgradeRecord {
                    root: root.to_owned(),
                    before,
                    after: canonical_hashes,
                },
            )?;
            upgrade_receipt = Some(backup.clone());
            rename(&canonical, &backup)?;
            moved_upgrade = true;
        }
        if legacy_present {
            let backup = next_backup(&backups, LEGACY_NAME)?;
            rename(&legacy, &backup)?;
            legacy_backup = Some(backup);
        }
        if !canonical_present || needs_upgrade {
            rename(&staged, &canonical)?;
        }
        Ok(())
    })();

    if let Err(error) = commit {
        let mut recovery_errors = Vec::new();
        if let Some(backup) = &legacy_backup {
            try_restore(&mut rename, backup, &legacy, &mut recovery_errors);
        }
        if let Some(backup) = &upgrade_receipt {
            let restored = !moved_upgrade
                || try_restore(&mut rename, backup, &canonical, &mut recovery_errors);
            if restored {
                if let Err(error) = fs::remove_file(sidecar(backup)) {
                    recovery_errors.push(format!(
                        "remove unused upgrade receipt {}: {error}",
                        sidecar(backup).display()
                    ));
                }
            }
        }
        return Err(with_recovery_errors(error, recovery_errors));
    }
    println!("Installed: {}", canonical.display());
    if let Some(backup) = upgrade_receipt {
        println!("Upgrade backup outside discovery: {}", backup.display());
    }
    if let Some(backup) = legacy_backup {
        println!(
            "Legacy backup outside skill discovery: {}",
            backup.display()
        );
    }
    Ok(())
}

fn try_restore(
    rename: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
    backup: &Path,
    target: &Path,
    errors: &mut Vec<String>,
) -> bool {
    let result = metadata(target).and_then(|entry| {
        if entry.is_some() {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the original location is occupied",
            ))
        } else {
            rename(backup, target)
        }
    });
    if let Err(error) = result {
        errors.push(format!(
            "restore {} to {}: {error}",
            backup.display(),
            target.display()
        ));
        return false;
    }
    true
}

fn with_recovery_errors(
    error: Box<dyn std::error::Error>,
    recovery_errors: Vec<String>,
) -> Box<dyn std::error::Error> {
    if recovery_errors.is_empty() {
        error
    } else {
        format!(
            "{error}\nRecovery requires inspection: {}",
            recovery_errors.join(", ")
        )
        .into()
    }
}

fn rollback(root: &Path, backup: &Path) -> Result<()> {
    let parent = root
        .parent()
        .ok_or("Skills root must have a parent directory")?;
    let backups = parent.join(BACKUPS_NAME);
    let _lock = lock_directory(parent)?;
    if is_symlink(root)?
        || is_symlink(backup)?
        || is_symlink(&backups)?
        || backup.parent() != Some(&backups)
    {
        return Err("Rollback requires an owned backup outside this skills root".into());
    }
    let record_path = sidecar(backup);
    if let Some(entry) = metadata(&record_path)? {
        if entry.is_symlink() {
            return Err("Rollback record must not be a symlink".into());
        }
        if !entry.is_file() {
            return Err("Rollback record must be a regular file".into());
        }
    }
    let record: UpgradeRecord = serde_json::from_slice(&fs::read(&record_path)?)?;
    let previous_version = recognized_version(&record.before)
        .filter(|_| record.root.as_os_str() == root.as_os_str())
        .ok_or("Rollback backup ownership or version mismatch")?;
    let canonical = root.join(CANONICAL_NAME);
    if installed_hashes(backup)?.as_ref() != Some(&record.before)
        || installed_hashes(&canonical)?.as_ref() != Some(&record.after)
    {
        return Err(
            "Rollback refuses changed installation or backup; preserve and merge customizations"
                .into(),
        );
    }
    if metadata(&root.join(LEGACY_NAME))?.is_some() {
        return Err("Rollback refuses competing alias".into());
    }
    let displaced = next_backup(&backups, "prompt-forge-rollback")?;
    fs::rename(&canonical, &displaced)?;
    let mut rename = |from: &Path, to: &Path| fs::rename(from, to);
    if let Err(error) = fs::rename(backup, &canonical) {
        let mut recovery_errors = Vec::new();
        try_restore(&mut rename, &displaced, &canonical, &mut recovery_errors);
        return Err(with_recovery_errors(error.into(), recovery_errors));
    }
    if let Err(error) = fs::remove_file(record_path) {
        let mut recovery_errors = Vec::new();
        if try_restore(&mut rename, &canonical, backup, &mut recovery_errors) {
            try_restore(&mut rename, &displaced, &canonical, &mut recovery_errors);
        }
        return Err(with_recovery_errors(error.into(), recovery_errors));
    }
    println!("Restored v{previous_version}: {}", canonical.display());
    println!(
        "Displaced installation outside discovery: {}",
        displaced.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_skill_installs_independently_and_preserves_customizations() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("skills");
        let target = root.join(RUST_SKILL_NAME);
        fs::create_dir_all(root.join(CANONICAL_NAME))?;
        fs::create_dir_all(root.join(LEGACY_NAME))?;

        install_rust_skill(&root)?;
        install_rust_skill(&root)?;
        for (name, bytes) in RUST_SKILL {
            assert_eq!(&fs::read(target.join(name))?, bytes);
        }
        assert_eq!(fs::read_dir(root.join(CANONICAL_NAME))?.count(), 0);
        assert_eq!(fs::read_dir(root.join(LEGACY_NAME))?.count(), 0);
        assert!(!temp.path().join(BACKUPS_NAME).exists());

        let unexpected = target.join("local");
        fs::create_dir(&unexpected)?;
        assert!(install_rust_skill(&root).is_err());
        assert!(unexpected.is_dir());
        fs::remove_dir(unexpected)?;
        let primary = target.join("SKILL.md");
        fs::write(&primary, b"local customization")?;
        let error = install_rust_skill(&root).unwrap_err();
        assert!(error
            .to_string()
            .contains("Refusing to overwrite customized"));
        assert_eq!(fs::read(primary)?, b"local customization");
        Ok(())
    }

    #[test]
    fn rust_skill_conflicts_with_canonical_migration_options() {
        for arguments in [
            &["--migrate"][..],
            &["--upgrade"][..],
            &["--rollback", "backup"][..],
        ] {
            let command = ["prompt-forge-install", "--rust-skill"]
                .into_iter()
                .chain(arguments.iter().copied());
            let error = Args::try_parse_from(command).err().unwrap();
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }

    #[test]
    fn failed_directory_moves_restore_upgrade_and_migration() -> Result<()> {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        let files = canonical_files(source)?;
        let aliases = render_alias(&files)?;
        let alias_hashes = byte_hashes(&aliases);

        for failed_move in [LEGACY_NAME, CANONICAL_NAME] {
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("skills");
            fs::create_dir(&root)?;
            let archive = fs::File::open(source.join("dist/prompt-forge-v0.2.0.zip"))?;
            zip::ZipArchive::new(archive)?.extract(&root)?;
            let canonical = root.join(CANONICAL_NAME);
            let old = installed_hashes(&canonical)?;
            let legacy = root.join(LEGACY_NAME);
            for (name, data) in &aliases {
                let file = legacy.join(name);
                fs::create_dir_all(file.parent().unwrap())?;
                fs::write(file, data)?;
            }

            let mut attempts = 0;
            let outcome = install(&root, &files, &alias_hashes, true, true, |from, to| {
                attempts += 1;
                // The first move always displaces the old canonical install.
                if attempts > 1 && from.file_name().is_some_and(|name| name == failed_move) {
                    return Err(io::Error::other("injected directory move failure"));
                }
                fs::rename(from, to)
            });
            assert_eq!(
                outcome.unwrap_err().to_string(),
                "injected directory move failure"
            );
            assert_eq!(installed_hashes(&canonical)?, old);
            assert_eq!(installed_hashes(&legacy)?, Some(alias_hashes.clone()));
            assert_eq!(fs::read_dir(temp.path().join(BACKUPS_NAME))?.count(), 0);
            assert_eq!(fs::read_dir(temp.path())?.count(), 2);
        }
        Ok(())
    }
}
