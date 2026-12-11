use crate::skill_fs::{absolute, home, is_symlink, lock_directory, metadata, sha256, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

const TEMPLATE: &str = "skills/prompt-forge/resources/recommendation-rule.md";
const RECEIPT: &str = ".prompt-forge-recommendation-state.json";
const BEGIN: &[u8] = b"<!-- BEGIN prompt-forge managed recommendation v1 -->";
const END: &[u8] = b"<!-- END prompt-forge managed recommendation v1 -->";
const MARKER: &[u8] = b"prompt-forge managed recommendation";
const SKILL_PATH: &[u8] = b"{{SKILL_PATH}}";

#[derive(Clone, Copy, ValueEnum)]
enum Action {
    Install,
    Remove,
}

#[derive(Parser)]
#[command(
    name = "prompt-forge-rule",
    about = "Manage Prompt Forge's owned Codex recommendation block"
)]
struct Args {
    action: Action,
    /// Codex home (defaults to CODEX_HOME or ~/.codex).
    #[arg(long)]
    codex_home: Option<PathBuf>,
    /// Installed Prompt Forge folder (defaults to the personal installation).
    #[arg(long)]
    skill_path: Option<PathBuf>,
    /// Prompt Forge source checkout (defaults to the current directory).
    #[arg(long, visible_alias = "source-root", default_value = ".")]
    root: PathBuf,
}

pub fn cli() -> Result<()> {
    let args = Args::parse();
    let codex_home = match args
        .codex_home
        .or_else(|| env::var_os("CODEX_HOME").map(PathBuf::from))
    {
        Some(path) => path,
        None => home()?.join(".codex"),
    };
    let skill = match args.action {
        Action::Remove => None,
        Action::Install => Some(match args.skill_path {
            Some(path) => path,
            None => {
                let home = home()?;
                let personal = home.join(".agents/skills/prompt-forge");
                let legacy = home.join(".codex/skills/prompt-forge");
                if !personal.exists() && legacy.join("SKILL.md").is_file() {
                    legacy
                } else {
                    personal
                }
            }
        }),
    };
    manage(
        &codex_home,
        skill.as_deref(),
        &absolute(&args.root)?,
        atomic,
    )
}

fn safe(path: &Path) -> Result<Option<fs::Metadata>> {
    for entry in path.ancestors() {
        if is_symlink(entry)? {
            return Err(format!("Refusing symlink path: {}", entry.display()).into());
        }
    }
    let entry = metadata(path)?;
    if entry.as_ref().is_some_and(|entry| !entry.is_file()) {
        return Err(format!("Expected regular file: {}", path.display()).into());
    }
    Ok(entry)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if safe(path)?.is_none() {
        return Ok(Vec::new());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(format!("Expected regular file: {}", path.display()).into());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let entry = safe(path)?;
    let parent = path
        .parent()
        .ok_or("Instruction file must have a parent directory")?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".prompt-forge-rule-")
        .tempfile_in(parent)?;
    temporary.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = entry.map_or(0o600, |entry| entry.permissions().mode() & 0o777);
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    if let Some(entry) = entry {
        temporary.as_file().set_permissions(entry.permissions())?;
    }
    temporary.as_file().sync_all()?;
    safe(path)?;
    temporary.persist(path)?;
    Ok(())
}

fn target_for(home: &Path) -> Result<PathBuf> {
    let override_path = home.join("AGENTS.override.md");
    if read(&override_path)?
        .iter()
        .any(|&byte| !b" \t\n\r\x0b\x0c".contains(&byte))
    {
        Ok(override_path)
    } else {
        Ok(home.join("AGENTS.md"))
    }
}

// Resolve existing ancestors even when Codex home does not yet exist.
fn normalize(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) => {
            #[cfg(windows)]
            {
                // std::fs uses extended-length paths. Python's receipts and Markdown
                // use conventional drive paths where those paths are available.
                use std::path::{Component, Prefix};
                let mut parts = path.components();
                let first = parts.next();
                let stripped = match first {
                    Some(Component::Prefix(prefix)) => match prefix.kind() {
                        Prefix::VerbatimDisk(disk) => {
                            Some(PathBuf::from(format!("{}:", char::from(disk))))
                        }
                        Prefix::VerbatimUNC(server, share) => {
                            Some(Path::new(r"\\").join(server).join(share))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(mut conventional) = stripped {
                    conventional.extend(parts);
                    return Ok(conventional);
                }
            }
            Ok(path)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or(error)?;
            let mut normalized = normalize(parent)?;
            if let Some(name) = path.file_name() {
                normalized.push(name);
            } else if path.components().next_back() == Some(std::path::Component::ParentDir) {
                normalized.pop();
            }
            Ok(normalized)
        }
        Err(error) => Err(error),
    }
}

fn marker_positions<'a>(data: &'a [u8], marker: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    data.windows(marker.len())
        .enumerate()
        .filter_map(move |(index, span)| (span == marker).then_some(index))
}

fn block_bounds(data: &[u8]) -> Result<Option<Range<usize>>> {
    let markers = marker_positions(data, MARKER).count();
    if markers == 0 {
        return Ok(None);
    }
    let mut begins = marker_positions(data, BEGIN);
    let mut ends = marker_positions(data, END);
    let begin = begins.next();
    let end = ends.next();
    let (Some(start), Some(end)) = (begin, end) else {
        return Err("Duplicate or malformed Prompt Forge block; preserved unchanged".into());
    };
    if markers != 2 || begins.next().is_some() || ends.next().is_some() {
        return Err("Duplicate or malformed Prompt Forge block; preserved unchanged".into());
    }
    if end < start {
        return Err("Malformed Prompt Forge block; preserved unchanged".into());
    }
    let end = end + END.len();
    let end = end + usize::from(data.get(end) == Some(&b'\n'));
    Ok(Some(start..end))
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Owned {
    schema: u8,
    target: PathBuf,
    block: String,
    separator: String,
    original: String,
    pre_sha256: String,
    post_sha256: String,
}

#[derive(Deserialize, Serialize)]
struct Pending {
    schema: u8,
    phase: String,
    target: PathBuf,
    pending_before_sha256: String,
    pending_after_sha256: String,
    before_bytes: String,
    prior: Option<Owned>,
    #[serde(rename = "final")]
    final_receipt: Option<Owned>,
}

fn save_state(
    write: &mut impl FnMut(&Path, &[u8]) -> Result<()>,
    path: &Path,
    record: &impl Serialize,
) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(record)?;
    bytes.push(b'\n');
    write(path, &bytes)
}

fn finalize(
    write: &mut impl FnMut(&Path, &[u8]) -> Result<()>,
    state: &Path,
    final_receipt: Option<&Owned>,
) -> Result<()> {
    if let Some(record) = final_receipt {
        save_state(write, state, record)
    } else {
        safe(state)?;
        fs::remove_file(state)?;
        Ok(())
    }
}

fn read_state(
    write: &mut impl FnMut(&Path, &[u8]) -> Result<()>,
    state: &Path,
    target: &Path,
    data: &[u8],
) -> Result<Option<Owned>> {
    let bytes = read(state)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(&bytes)?;
    if value.is_null() {
        return Ok(None);
    }
    if value.get("phase").and_then(Value::as_str) != Some("pending") {
        return Ok(Some(serde_json::from_value(value)?));
    }

    let pending: Pending = serde_json::from_value(value)?;
    if pending.target != target {
        return Err("Pending rule target precedence changed; inspect preserved receipt".into());
    }
    let current = sha256(data);
    let resolved = if current == pending.pending_after_sha256 {
        pending.final_receipt
    } else if current == pending.pending_before_sha256 {
        pending.prior
    } else {
        return Err("Uncertain interrupted rule update; preserved receipt and concurrent instructions for inspection".into());
    };
    finalize(write, state, resolved.as_ref())?;
    Ok(resolved)
}

fn mutate(
    write: &mut impl FnMut(&Path, &[u8]) -> Result<()>,
    state: &Path,
    target: &Path,
    before: &[u8],
    after: &[u8],
    prior: Option<Owned>,
    final_receipt: Option<Owned>,
) -> Result<()> {
    // Persist both outcomes first so an interrupted update can be recovered.
    let pending = Pending {
        schema: 1,
        phase: "pending".to_owned(),
        target: target.to_owned(),
        pending_before_sha256: sha256(before),
        pending_after_sha256: sha256(after),
        before_bytes: STANDARD.encode(before),
        prior,
        final_receipt,
    };
    save_state(write, state, &pending)?;
    let home = state
        .parent()
        .ok_or("Rule receipt must have a parent directory")?;
    if target_for(home)? != target || read(target)? != before {
        return Err(
            "Instructions changed concurrently; preserved pending receipt, no overwrite".into(),
        );
    }
    if after != before {
        write(target, after)?;
    }
    finalize(write, state, pending.final_receipt.as_ref())
}

fn build_block(source: &Path, skill: &Path) -> Result<Vec<u8>> {
    let skill = absolute(skill)?;
    let skill_text = skill.to_str().ok_or("Invalid skill path")?;
    if skill_text.contains(['\n', '\r']) || skill_text.contains("{{") {
        return Err("Invalid skill path".into());
    }
    let entry = skill.join("SKILL.md");
    if !entry.is_file() {
        return Err("Expected installed skill directory with SKILL.md".into());
    }

    let template = fs::read(source.join(TEMPLATE))?;
    let entry = entry.to_str().ok_or("Invalid skill path")?;
    let mut block = Vec::new();
    let mut cursor = 0;
    for offset in marker_positions(&template, SKILL_PATH) {
        block.extend_from_slice(&template[cursor..offset]);
        block.extend_from_slice(entry.as_bytes());
        cursor = offset + SKILL_PATH.len();
    }
    block.extend_from_slice(&template[cursor..]);
    if cursor == 0 || block_bounds(&block)? != Some(0..block.len()) {
        return Err("Invalid recommendation rule template".into());
    }
    Ok(block)
}

fn manage(
    home: &Path,
    skill: Option<&Path>,
    source: &Path,
    mut write: impl FnMut(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
    let home = absolute(home)?;
    if is_symlink(&home)? {
        return Err("Codex home must not be a symlink".into());
    }
    let home = normalize(&home)?;
    let block_for_new_home = if metadata(&home)?.is_none() {
        let Some(skill) = skill else {
            println!("No owned recommendation rule to remove");
            return Ok(());
        };
        let block = build_block(source, skill)?;
        fs::create_dir_all(&home)?;
        Some(block)
    } else {
        None
    };
    if !metadata(&home)?.is_some_and(|entry| entry.is_dir()) {
        return Err("Codex home must be a directory".into());
    }
    let _lock = lock_directory(&home)?;

    let state_path = home.join(RECEIPT);
    let target = target_for(&home)?;
    let data = read(&target)?;
    let state = read_state(&mut write, &state_path, &target, &data)?;
    if state.as_ref().is_some_and(|state| state.target != target) {
        return Err(
            "Global instruction precedence changed; reconcile owned rule before retrying".into(),
        );
    }
    let bounds = block_bounds(&data)?;
    match (&state, &bounds) {
        (Some(owned), Some(bounds)) if data[bounds.clone()] == STANDARD.decode(&owned.block)? => {}
        (Some(_), _) => {
            return Err("Owned block changed or missing; preserving customization".into())
        }
        (None, Some(_)) => {
            return Err(
                "Existing block has no ownership record; preserve and reconcile manually".into(),
            )
        }
        (None, None) => {}
    }

    let mut output = Vec::new();
    let Some(skill) = skill else {
        if let (Some(owned), Some(bounds)) = (state, bounds) {
            let separator = STANDARD.decode(&owned.separator)?;
            let preceding = &data[..bounds.start];
            output.extend_from_slice(
                preceding
                    .strip_suffix(separator.as_slice())
                    .unwrap_or(preceding),
            );
            output.extend_from_slice(&data[bounds.end..]);
            mutate(
                &mut write,
                &state_path,
                &target,
                &data,
                &output,
                Some(owned),
                None,
            )?;
            println!("Removed unchanged owned rule: {}", target.display());
        } else {
            println!("No owned recommendation rule to remove");
        }
        return Ok(());
    };

    let block = match block_for_new_home {
        Some(block) => block,
        None => build_block(source, skill)?,
    };
    let (separator, original, pre_sha256) = match (&state, bounds) {
        (Some(owned), Some(bounds)) => {
            STANDARD.decode(&owned.separator)?;
            output.extend_from_slice(&data[..bounds.start]);
            output.extend_from_slice(&block);
            output.extend_from_slice(&data[bounds.end..]);
            (
                owned.separator.clone(),
                owned.original.clone(),
                owned.pre_sha256.clone(),
            )
        }
        _ => {
            let separator: &[u8] = if data.is_empty() {
                b""
            } else if data.ends_with(b"\n") {
                b"\n"
            } else {
                b"\n\n"
            };
            output.extend_from_slice(&data);
            output.extend_from_slice(separator);
            output.extend_from_slice(&block);
            (
                STANDARD.encode(separator),
                STANDARD.encode(&data),
                sha256(&data),
            )
        }
    };
    let record = Owned {
        schema: 1,
        target: target.clone(),
        block: STANDARD.encode(block),
        separator,
        original,
        pre_sha256,
        post_sha256: sha256(&output),
    };
    if output != data || state.as_ref() != Some(&record) {
        mutate(
            &mut write,
            &state_path,
            &target,
            &data,
            &output,
            state,
            Some(record),
        )?;
    }
    println!("Managed recommendation rule: {}", target.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_write_failures_preserve_or_recover() -> Result<()> {
        for fail_at in 1..=3 {
            let temporary = tempfile::tempdir()?;
            let home = temporary.path().join("codex");
            fs::create_dir(&home)?;
            let home = home.canonicalize()?;
            let source = Path::new(env!("CARGO_MANIFEST_DIR"));
            let skill = source.join("skills/prompt-forge");
            let target = home.join("AGENTS.md");
            let state = home.join(RECEIPT);
            let original = b"original instructions with non-UTF8 bytes: \xff";
            fs::write(&target, original)?;
            let mut writes = 0;
            let failed = manage(&home, Some(&skill), source, |path, data| {
                writes += 1;
                if writes == fail_at {
                    return Err(io::Error::other("injected write failure").into());
                }
                atomic(path, data)
            });
            assert_eq!(failed.unwrap_err().to_string(), "injected write failure");
            if fail_at == 1 {
                assert!(!state.exists());
            } else {
                let pending: Pending = serde_json::from_slice(&fs::read(&state)?)?;
                assert_eq!(pending.phase, "pending");
                assert_eq!(STANDARD.decode(pending.before_bytes)?, original);
            }
            if fail_at < 3 {
                assert_eq!(fs::read(&target)?, original);
            }
            manage(&home, Some(&skill), source, atomic)?;
            assert!(serde_json::from_slice::<Value>(&fs::read(&state)?)?
                .get("phase")
                .is_none());
            manage(&home, None, source, atomic)?;
            assert_eq!(fs::read(&target)?, original);
            assert!(!state.exists());
        }
        Ok(())
    }

    #[test]
    fn pending_receipt_refuses_unknown_changed_bytes() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let home = temporary.path().canonicalize()?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        let skill = source.join("skills/prompt-forge");
        let target = home.join("AGENTS.md");
        fs::write(&target, b"original")?;
        let mut writes = 0;
        let outcome = manage(&home, Some(&skill), source, |path, bytes| {
            writes += 1;
            if writes == 3 {
                return Err(io::Error::other("injected final write failure").into());
            }
            atomic(path, bytes)
        });
        assert!(outcome.is_err());
        let changed = [fs::read(&target)?.as_slice(), b"other instructions"].concat();
        fs::write(&target, &changed)?;
        let before = fs::read(home.join(RECEIPT))?;
        let error = manage(&home, Some(&skill), source, atomic).unwrap_err();
        assert!(error
            .to_string()
            .contains("Uncertain interrupted rule update"));
        assert_eq!(fs::read(&target)?, changed);
        assert_eq!(fs::read(home.join(RECEIPT))?, before);
        Ok(())
    }

    #[test]
    fn precedence_change_during_receipt_write_preserves_both_instruction_files() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let home = temporary.path().canonicalize()?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        let skill = source.join("skills/prompt-forge");
        let target = home.join("AGENTS.md");
        let override_path = home.join("AGENTS.override.md");
        fs::write(&target, b"original")?;
        let outcome = manage(&home, Some(&skill), source, |path, bytes| {
            atomic(path, bytes)?;
            if path.ends_with(RECEIPT) {
                fs::write(&override_path, b"concurrent override")?;
            }
            Ok(())
        });
        assert!(outcome.unwrap_err().to_string().contains("concurrently"));
        assert_eq!(fs::read(&target)?, b"original");
        assert_eq!(fs::read(&override_path)?, b"concurrent override");
        let error = manage(&home, Some(&skill), source, atomic).unwrap_err();
        assert!(error.to_string().contains("target precedence changed"));
        Ok(())
    }
}
