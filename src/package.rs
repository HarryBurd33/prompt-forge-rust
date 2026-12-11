use flate2::{write::DeflateEncoder, Compression};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path};
use std::sync::LazyLock;

use crate::skill_fs::{metadata, sha256, Result};

pub const VERSION: &str = "0.6.0";
const CANONICAL: &str = "skills/prompt-forge";
const ALIAS: &str = "skills/adaptive-prompt-builder";
const ARCHIVE: &str = "prompt-forge-v0.6.0.zip";
const CHECKSUMS: &str = "dist/SHA256SUMS";
const ALIAS_NOTE: &str = "> Legacy alias: Adaptive Prompt Builder is now Prompt Forge. This standalone compatibility copy contains the same instructions; install only one name to avoid duplicate discovery.\n\n";
const FROZEN: &[(&str, &str, &str)] = &[
    (
        "0.1.0",
        "adaptive-prompt-builder-v0.1.0.zip",
        "2467a25967aca798aaa89c0581fe60951320131d9f046c752ac35460446ed043",
    ),
    (
        "0.2.0",
        "prompt-forge-v0.2.0.zip",
        "a6ff4d6a137b33292664c71b2e93093dfd20d42ce49018e871076502be6b25c3",
    ),
    (
        "0.3.0",
        "prompt-forge-v0.3.0.zip",
        "362217c008ab0867e10068eed39c0b017ad337bb92e4bf05896a68a0ddd09de3",
    ),
    (
        "0.4.0",
        "prompt-forge-v0.4.0.zip",
        "08d5e8ecccc088011242ef823d3c7823ca8f0d46049a292b07360ab19b6738ab",
    ),
    (
        "0.5.0",
        "prompt-forge-v0.5.0.zip",
        "bff65088b39e9af688e2771107a323b38a4bb928b4ff917c2dda2b3ca9cd382f",
    ),
];
static LINKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]\(([^)]+)\)").unwrap());
static URL_SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.\-]*:").unwrap());
static CANONICAL_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^name: prompt-forge\s*$").unwrap());
static CANONICAL_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^  version: ["']?([^\s"']+)["']?\s*$"#).unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^# [^\n]+\n").unwrap());

type Files = BTreeMap<String, Vec<u8>>;

fn percent_decode(path: &str) -> String {
    let mut output = Vec::with_capacity(path.len());
    let mut bytes = path.as_bytes().iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let mut candidate = bytes.clone();
            if let (Some(high), Some(low)) = (candidate.next(), candidate.next()) {
                if let (Some(high), Some(low)) =
                    (char::from(high).to_digit(16), char::from(low).to_digit(16))
                {
                    output.push((high * 16 + low) as u8);
                    bytes = candidate;
                    continue;
                }
            }
        }
        output.push(byte);
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn local_target(target: &str) -> Option<String> {
    let target = target.trim().trim_matches(['<', '>']);
    let sanitized = target
        .trim_start_matches(|character| character <= ' ')
        .replace(['\t', '\r', '\n'], "");
    if target.starts_with('#') || URL_SCHEME.is_match(&sanitized) {
        return None;
    }
    let path = sanitized.split(['?', '#']).next().unwrap();
    if let Some(authority) = path.strip_prefix("//") {
        if !authority.is_empty() && !authority.starts_with('/') {
            return None;
        }
        return Some(percent_decode(authority));
    }
    Some(percent_decode(path))
}

fn normal_path(path: &Path) -> std::path::PathBuf {
    let mut normalized = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else if !normalized.has_root() {
                    normalized.push(part);
                }
            }
            _ => normalized.push(part),
        }
    }
    normalized
}

fn check_directory(root: &Path, relative: &str) -> Result<()> {
    let mut path = root.to_path_buf();
    for part in Path::new(relative).components() {
        path.push(part);
        if metadata(&path)?.is_some_and(|metadata| !metadata.is_dir()) {
            return Err(
                format!("Expected a directory without symlinks: {}", path.display()).into(),
            );
        }
    }
    Ok(())
}

fn scan_files(base: &Path, directory: &Path, names: &mut BTreeSet<String>) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            scan_files(base, &path, names)?;
        } else if kind.is_file() {
            let name = path
                .strip_prefix(base)?
                .to_str()
                .ok_or("Invalid UTF-8 skill path")?;
            let name = name.replace(std::path::MAIN_SEPARATOR, "/");
            if name.contains('\\') {
                return Err(format!("Unsafe archive path: {name}").into());
            }
            names.insert(name);
        } else {
            return Err(format!(
                "Skill source must not contain symlinks or special files: {}",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

fn sources(root: &Path, relative: &str) -> Result<Files> {
    check_directory(root, relative)?;
    let base = root.join(relative);
    if !base.is_dir() {
        return Err(format!("Missing skill directory or symlink: {}", base.display()).into());
    }
    let base = base.canonicalize()?;
    let mut names = BTreeSet::new();
    scan_files(&base, &base, &mut names)?;
    let mut files = Files::new();
    for name in &names {
        let path = base.join(name);
        let data = fs::read(&path)?;
        if name.ends_with(".md") {
            let content = std::str::from_utf8(&data)?
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            for capture in LINKS.captures_iter(&content) {
                let target = &capture[1];
                if let Some(relative) = local_target(target) {
                    let resolved = normal_path(&path.parent().unwrap().join(relative));
                    let prefix = resolved.strip_prefix(&base).map_err(|_| {
                        format!("Escaping skill link: {}: {target}", path.display())
                    })?;
                    let target_name = prefix
                        .to_str()
                        .unwrap()
                        .replace(std::path::MAIN_SEPARATOR, "/");
                    if !names.contains(&target_name) {
                        return Err(
                            format!("Broken skill link: {}: {target}", path.display()).into()
                        );
                    }
                }
            }
        }
        files.insert(name.clone(), data);
    }
    Ok(files)
}

pub fn canonical_files(root: &Path) -> Result<Files> {
    let files = sources(root, CANONICAL)?;
    let primary = std::str::from_utf8(files.get("SKILL.md").map_or(&[], Vec::as_slice))?;
    let metadata = primary
        .strip_prefix("---\n")
        .and_then(|text| text.split_once("---"))
        .map(|(metadata, _)| metadata)
        .ok_or("Unexpected canonical skill metadata")?;
    if !CANONICAL_NAME.is_match(metadata) {
        return Err("Unexpected canonical skill name".into());
    }
    if CANONICAL_VERSION
        .captures(metadata)
        .is_none_or(|capture| &capture[1] != VERSION)
    {
        return Err(
            format!("Canonical metadata version must equal package version {VERSION}").into(),
        );
    }
    if !files.contains_key("LICENSE") {
        return Err("Canonical skill requires LICENSE".into());
    }
    Ok(files)
}

pub fn alias_files(root: &Path) -> Result<Files> {
    render_alias(&canonical_files(root)?)
}

pub(crate) fn render_alias(files: &Files) -> Result<Files> {
    let skill = std::str::from_utf8(&files["SKILL.md"])?.replacen(
        "name: prompt-forge\n",
        "name: adaptive-prompt-builder\n",
        1,
    );
    let heading = TITLE
        .find(&skill)
        .ok_or("Canonical skill requires a top-level title")?;
    let mut alias = skill[..heading.start()].to_owned();
    alias.push_str("# Adaptive Prompt Builder (legacy alias)\n\n");
    alias.push_str(ALIAS_NOTE);
    alias.push_str(&skill[heading.end()..]);
    let mut result = files.clone();
    result.insert("SKILL.md".into(), alias.into_bytes());
    Ok(result)
}

fn first_message(files: &Files) -> Result<String> {
    let skill = std::str::from_utf8(&files["SKILL.md"])?;
    let heading = "## Start the interview\n\n";
    for (start, _) in skill.match_indices(heading) {
        if start != 0 && skill.as_bytes()[start - 1] != b'\n' {
            continue;
        }
        let tail = &skill[start + heading.len()..];
        if let Some(end) = tail.find("\n## ") {
            return Ok(format!(
                "{}\n\nMy idea: I want to make volunteer handovers easier.\n",
                tail[..end].trim()
            ));
        }
    }
    Err("Missing canonical first-message instructions".into())
}

fn inline_links(
    text: &str,
    parent: &Path,
    files: &Files,
    included: &mut BTreeSet<String>,
    sections: &mut Vec<String>,
) -> Result<String> {
    let mut output = String::new();
    let mut end = 0;
    for capture in LINKS.captures_iter(text) {
        let whole = capture.get(0).unwrap();
        output.push_str(&text[end..whole.start()]);
        end = whole.end();
        let Some(target) = local_target(&capture[1]) else {
            output.push_str(whole.as_str());
            continue;
        };
        let target = normal_path(&parent.join(target));
        let name = target
            .to_str()
            .unwrap()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let data = files
            .get(&name)
            .ok_or_else(|| format!("Unsupported portable link: {name}"))?;
        if included.insert(name) {
            let body = inline_links(
                std::str::from_utf8(data)?.trim(),
                target.parent().unwrap(),
                files,
                included,
                sections,
            )?;
            sections.push(body);
        }
        let (label, _) = whole.as_str().split_once("](").unwrap();
        output.push_str(&label[1..]);
        output.push_str(" (included in this prompt)");
    }
    output.push_str(&text[end..]);
    Ok(output)
}

fn portable_text(files: &Files) -> Result<String> {
    let skill = std::str::from_utf8(&files["SKILL.md"])?;
    let body = skill
        .splitn(3, "---")
        .nth(2)
        .ok_or("Unexpected canonical skill metadata")?;
    let mut sections = Vec::new();
    let text = inline_links(
        body.trim_start(),
        Path::new("."),
        files,
        &mut BTreeSet::new(),
        &mut sections,
    )?;
    let sections = sections
        .iter()
        .map(|body| format!("---\n\n{body}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let license = std::str::from_utf8(&files["LICENSE"])?.trim();
    Ok(format!("<!-- Generated from the canonical skill by scripts/package.py. -->\nUse these instructions to refine my idea into a standalone prompt.\n\n{}\n\n{sections}\n\n---\n\n## License\n\n{license}\n", text.trim_end()))
}

fn word(output: &mut Vec<u8>, number: u16) {
    output.extend(number.to_le_bytes());
}

fn dword(output: &mut Vec<u8>, number: u32) {
    output.extend(number.to_le_bytes());
}

fn archive_bytes(files: &Files) -> Result<Vec<u8>> {
    const DOS_DATE: u16 = ((2026 - 1980) << 9) | (10 << 5) | 18;
    const VERSION_NEEDED: u16 = 20;
    const VERSION_MADE_BY: u16 = (3 << 8) | VERSION_NEEDED;
    const DEFLATE: u16 = 8;
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    // Fixed ZIP headers reproduce the release format without extra fields or data descriptors.
    for (name, data) in files {
        let filename = format!("prompt-forge/{name}");
        let flag = if filename.is_ascii() { 0 } else { 1 << 11 };
        let filename_len = u16::try_from(filename.len())?;
        let offset = u32::try_from(archive.len())?;
        let crc = crc32fast::hash(data);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data)?;
        let compressed = encoder.finish()?;
        let mut header = Vec::with_capacity(26);
        for field in [VERSION_NEEDED, flag, DEFLATE, 0, DOS_DATE] {
            word(&mut header, field);
        }
        for field in [
            crc,
            u32::try_from(compressed.len())?,
            u32::try_from(data.len())?,
        ] {
            dword(&mut header, field);
        }
        word(&mut header, filename_len);
        word(&mut header, 0); // Extra field length.

        dword(&mut archive, 0x04034b50);
        archive.extend(&header);
        archive.extend(filename.as_bytes());
        archive.extend(compressed);

        dword(&mut directory, 0x02014b50);
        word(&mut directory, VERSION_MADE_BY);
        directory.extend(&header);
        for unused in [0, 0, 0] {
            // Comment length, start disk, and internal attributes.
            word(&mut directory, unused);
        }
        dword(&mut directory, 0o100644 << 16);
        dword(&mut directory, offset);
        directory.extend(filename.as_bytes());
    }
    let start = u32::try_from(archive.len())?;
    let size = u32::try_from(directory.len())?;
    let entry_count = u16::try_from(files.len())?;
    archive.extend(directory);
    dword(&mut archive, 0x06054b50);
    for field in [0, 0, entry_count, entry_count] {
        word(&mut archive, field);
    }
    dword(&mut archive, size);
    dword(&mut archive, start);
    word(&mut archive, 0);

    let mut verification = zip::ZipArchive::new(Cursor::new(&archive))?;
    if verification.len() != files.len() {
        return Err("Archive integrity failure".into());
    }
    for (name, data) in files {
        let mut unpacked = Vec::new();
        verification
            .by_name(&format!("prompt-forge/{name}"))?
            .read_to_end(&mut unpacked)?;
        if unpacked != *data {
            return Err(format!("Archive content mismatch: prompt-forge/{name}").into());
        }
    }
    Ok(archive)
}

fn expected_outputs(root: &Path) -> Result<Files> {
    let files = canonical_files(root)?;
    let alias = render_alias(&files)?;
    for folder in ["dist", "portable", ALIAS] {
        check_directory(root, folder)?;
    }
    let mut historical = BTreeMap::new();
    for entry in fs::read_dir(root.join("dist"))? {
        let entry = entry?;
        if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "zip")
            || entry.file_name() == ARCHIVE
        {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Invalid ZIP filename")?;
        if !entry.file_type()?.is_file() {
            return Err(format!("Expected a regular archive: {}", entry.path().display()).into());
        }
        historical.insert(name, sha256(&fs::read(entry.path())?));
    }
    for (version, name, hash) in FROZEN {
        if historical.get(*name).is_none_or(|found| found != hash) {
            return Err(format!("Frozen v{version} archive is missing or changed").into());
        }
    }
    let alias_path = root.join(ALIAS);
    if alias_path.is_dir() {
        let mut existing = BTreeSet::new();
        scan_files(&alias_path, &alias_path, &mut existing).map_err(|_| {
            "Unexpected files or symlinks in generated alias; inspect before rebuilding"
        })?;
        if existing.iter().any(|name| !alias.contains_key(name)) {
            return Err(
                "Unexpected files or symlinks in generated alias; inspect before rebuilding".into(),
            );
        }
    }
    let generated: Files = [
        (format!("dist/{ARCHIVE}"), archive_bytes(&files)?),
        (
            "portable/adaptive-prompt-builder.md".into(),
            portable_text(&alias)?.into_bytes(),
        ),
        (
            "portable/prompt-forge.md".into(),
            portable_text(&files)?.into_bytes(),
        ),
        (
            "portable/start.txt".into(),
            first_message(&files)?.into_bytes(),
        ),
    ]
    .into_iter()
    .collect();
    let mut checksums = String::new();
    for (name, hash) in historical {
        checksums.push_str(&format!("{hash}  {name}\n"));
    }
    for (name, data) in &generated {
        let name = match name.strip_prefix("dist/") {
            Some(name) => name.to_owned(),
            None => format!("../{name}"),
        };
        checksums.push_str(&format!("{}  {name}\n", sha256(data)));
    }
    let mut outputs = generated;
    outputs.extend(
        alias
            .into_iter()
            .map(|(name, data)| (format!("{ALIAS}/{name}"), data)),
    );
    outputs.insert(CHECKSUMS.into(), checksums.into_bytes());
    Ok(outputs)
}

pub fn run(root: &Path, check: bool) -> Result<()> {
    let mut outputs = expected_outputs(root)?;
    let mut drift = Vec::new();
    for (name, data) in &outputs {
        let path = root.join(name);
        let (parent, _) = name.rsplit_once('/').unwrap();
        check_directory(root, parent)?;
        let metadata = metadata(&path)?;
        if metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.is_file())
        {
            return Err(format!(
                "Expected a regular generated file without symlinks: {}",
                path.display()
            )
            .into());
        }
        if check && (metadata.is_none() || fs::read(&path)? != *data) {
            drift.push(name.as_str());
        }
    }
    if check {
        if !drift.is_empty() {
            return Err(format!("Generated file drift: {}", drift.join(", ")).into());
        }
        sources(root, ALIAS)?;
    } else {
        // Publish checksums after all of the files they describe have been written.
        let checksums = outputs.remove_entry(CHECKSUMS).unwrap();
        for (name, data) in outputs.into_iter().chain([checksums]) {
            let path = root.join(name);
            let parent = path.parent().unwrap();
            fs::create_dir_all(parent)?;
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(fs::Permissions::from_mode(0o666));
            }
            let mut output = builder.tempfile_in(parent)?;
            output.write_all(&data)?;
            if let Some(previous) = metadata(&path)? {
                output.as_file().set_permissions(previous.permissions())?;
            }
            output.persist(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<tempfile::TempDir> {
        let release = Path::new(env!("CARGO_MANIFEST_DIR"));
        let location = tempfile::tempdir()?;
        for folder in [CANONICAL, "dist"] {
            let original = release.join(folder);
            let mut names = BTreeSet::new();
            scan_files(&original, &original, &mut names)?;
            for name in names {
                let path = location.path().join(folder).join(&name);
                fs::create_dir_all(path.parent().unwrap())?;
                fs::copy(original.join(name), path)?;
            }
        }
        Ok(location)
    }

    #[test]
    fn builds_the_published_release_byte_for_byte() -> Result<()> {
        let release = Path::new(env!("CARGO_MANIFEST_DIR"));
        let location = fixture()?;
        run(location.path(), false)?;
        run(location.path(), true)?;
        for name in expected_outputs(release)?.keys() {
            assert_eq!(
                fs::read(location.path().join(name))?,
                fs::read(release.join(name))?,
                "{name}"
            );
        }
        fs::write(location.path().join("portable/start.txt"), "drift")?;
        let error = run(location.path(), true).unwrap_err().to_string();
        assert!(error.contains("Generated file drift: portable/start.txt"));
        Ok(())
    }

    #[test]
    fn rejects_missing_and_escaping_skill_links() -> Result<()> {
        let location = fixture()?;
        let skill = location.path().join(CANONICAL).join("SKILL.md");
        let original = fs::read_to_string(&skill)?;
        fs::write(
            &skill,
            format!("{original}\n[missing](references/nope.md)\n"),
        )?;
        let error = canonical_files(location.path()).unwrap_err().to_string();
        assert!(error.contains("Broken skill link"));
        fs::write(
            &skill,
            format!("{original}\n[outside](%2E%2E/%2E%2E/LICENSE)\n"),
        )?;
        let error = canonical_files(location.path()).unwrap_err().to_string();
        assert!(error.contains("Escaping skill link"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_in_inputs_and_outputs() -> Result<()> {
        let location = fixture()?;
        let root = location.path();
        let trap = root.join("trap");
        fs::write(&trap, "protected")?;
        let input_symlink = root.join(CANONICAL).join("symlink");
        std::os::unix::fs::symlink(&trap, &input_symlink)?;
        assert!(canonical_files(root)
            .unwrap_err()
            .to_string()
            .contains("symlinks"));

        fs::remove_file(input_symlink)?;
        fs::create_dir(root.join("portable"))?;
        std::os::unix::fs::symlink(&trap, root.join("portable/start.txt"))?;
        assert!(run(root, false)
            .unwrap_err()
            .to_string()
            .contains("symlinks"));
        assert_eq!(fs::read_to_string(&trap)?, "protected");
        Ok(())
    }
}
