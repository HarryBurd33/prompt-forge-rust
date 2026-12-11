use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use rusqlite::Connection;
use serde_json::{json, Value};

fn forge(session: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_prompt-forge"));
    command.arg("--session").arg(session);
    command
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn refused(output: Output, reason: &str) {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(reason),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn status(session: &Path) -> Value {
    serde_json::from_slice(&success(forge(session).arg("status").output().unwrap())).unwrap()
}

#[test]
fn output_collisions_preserve_the_session_and_imported_reply() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.sqlite3");
    let request = success(
        forge(&session)
            .args(["start", "--draft", "Write a volunteer checklist."])
            .output()
            .unwrap(),
    );
    let pending = status(&session);
    let request_file = directory.path().join("request.txt");

    success(
        forge(&session)
            .args(["request", "--out"])
            .arg(&request_file)
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read(&request_file).unwrap(), request);
    refused(
        forge(&session)
            .args(["brief", "--out"])
            .arg(&request_file)
            .output()
            .unwrap(),
        "already exists",
    );
    assert_eq!(fs::read(&request_file).unwrap(), request);
    assert_eq!(status(&session), pending);

    let reply = directory.path().join("model-reply.json");
    let contents = json!({
        "request_id": pending["request_id"],
        "kind": "prompt",
        "prompt": "Provide a one-page volunteer checklist."
    })
    .to_string();
    fs::write(&reply, &contents).unwrap();
    success(forge(&session).arg("import").arg(&reply).output().unwrap());
    let drafted = status(&session);
    assert_eq!(drafted["phase"], "drafted");
    let database = fs::read(&session).unwrap();

    for target in [&session, &reply] {
        refused(
            forge(&session)
                .args(["export", "--out"])
                .arg(target)
                .output()
                .unwrap(),
            "already exists",
        );
    }
    assert_eq!(fs::read(&session).unwrap(), database);
    assert_eq!(fs::read_to_string(&reply).unwrap(), contents);
    assert_eq!(status(&session), drafted);

    let fresh = directory.path().join("prompt.txt");
    success(
        forge(&session)
            .args(["export", "--out"])
            .arg(&fresh)
            .output()
            .unwrap(),
    );
    assert_eq!(
        fs::read_to_string(fresh).unwrap(),
        "Provide a one-page volunteer checklist.\n"
    );
    assert_eq!(status(&session), drafted);
}

#[test]
fn output_refuses_active_and_absent_sqlite_sidecars() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.sqlite3");
    success(
        forge(&session)
            .args(["start", "Write a volunteer checklist."])
            .output()
            .unwrap(),
    );
    let pending = status(&session);
    let db = Connection::open(&session).unwrap();
    let mode: String = db
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    db.execute_batch(
        "CREATE TABLE fixture (note TEXT); INSERT INTO fixture VALUES ('keep this row');",
    )
    .unwrap();

    let wal = directory.path().join("session.sqlite3-wal");
    let wal_data = fs::read(&wal).unwrap();
    assert!(!wal_data.is_empty());
    let journal = directory.path().join("session.sqlite3-journal");
    assert!(!journal.exists());

    for target in [&wal, &journal] {
        refused(
            forge(&session)
                .args(["request", "--out"])
                .arg(target)
                .output()
                .unwrap(),
            "SQLite session sidecars",
        );
    }
    assert_eq!(fs::read(wal).unwrap(), wal_data);
    assert!(!journal.exists());
    assert_eq!(status(&session), pending);
}

#[test]
fn competing_outputs_publish_exactly_one_result() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.sqlite3");
    let destination = directory.path().join("output.txt");
    let request = success(
        forge(&session)
            .args(["start", "Write a volunteer checklist."])
            .output()
            .unwrap(),
    );
    let pending = status(&session);
    let brief = success(forge(&session).arg("brief").output().unwrap());
    let publish = |command| {
        forge(&session)
            .args([command, "--out"])
            .arg(&destination)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let first = publish("request");
    let second = publish("brief");
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    assert_ne!(first.status.success(), second.status.success());
    let expected = if first.status.success() {
        refused(second, "already exists");
        request
    } else {
        refused(first, "already exists");
        brief
    };
    assert_eq!(fs::read(destination).unwrap(), expected);
    assert_eq!(status(&session), pending);
}

#[cfg(unix)]
#[test]
fn output_refuses_sidecar_aliases() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("café.sqlite3");
    success(
        forge(&session)
            .args(["start", "Write a volunteer checklist."])
            .output()
            .unwrap(),
    );
    let alias = directory.path().join("alias");
    symlink(directory.path(), &alias).unwrap();
    refused(
        forge(&session)
            .args(["request", "--out"])
            .arg(alias.join("café.sqlite3-shm"))
            .output()
            .unwrap(),
        "SQLite session sidecars",
    );
    assert!(!directory.path().join("café.sqlite3-shm").exists());

    if directory.path().join("cafe\u{0301}.sqlite3").is_file() {
        let normalized = directory.path().join("cafe\u{0301}.sqlite3-shm");
        refused(
            forge(&session)
                .args(["request", "--out"])
                .arg(&normalized)
                .output()
                .unwrap(),
            "SQLite session sidecars",
        );
        assert!(!normalized.exists());
    }
}

#[cfg(any(unix, windows))]
#[test]
fn output_refuses_final_symlinks_regardless_of_the_target() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.sqlite3");
    success(
        forge(&session)
            .args(["start", "Write a volunteer checklist."])
            .output()
            .unwrap(),
    );
    let existing = directory.path().join("existing.txt");
    fs::write(&existing, "Keep this text.").unwrap();
    let absent = directory.path().join("absent.txt");

    for (name, target) in [("existing", &existing), ("dangling", &absent)] {
        let path = directory.path().join(name);
        let created = symlink_file(target, &path);
        #[cfg(windows)]
        if created.as_ref().is_err_and(|error| {
            error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314)
        }) {
            eprintln!(
                "Skipping symlink assertions because this Windows account cannot create them."
            );
            return;
        }
        created.unwrap();
        let original_link = fs::read_link(&path).unwrap();
        refused(
            forge(&session)
                .args(["request", "--out"])
                .arg(&path)
                .output()
                .unwrap(),
            "already exists",
        );
        assert_eq!(fs::read_link(path).unwrap(), original_link);
    }

    assert_eq!(fs::read_to_string(existing).unwrap(), "Keep this text.");
    assert!(!absent.exists());
}
