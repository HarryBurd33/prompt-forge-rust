use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::protocol::{make_request, parse_reply, render_reply, trim};

#[derive(Debug)]
pub struct SessionError(pub String);

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for SessionError {}

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

const APPLICATION_ID: i32 = 0x50464831;
const SESSION_VERSION: i32 = 1;
const MAX_INPUT: usize = 100_000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

struct State {
    phase: String,
    mode: Option<String>,
    request_id: Option<String>,
    last_prompt: Option<String>,
}

impl State {
    fn pending(&self) -> bool {
        matches!(self.phase.as_str(), "awaiting_model" | "sending")
    }

    fn as_json(&self) -> Value {
        json!({
            "phase": self.phase,
            "mode": self.mode,
            "request_id": self.request_id,
            "last_prompt": self.last_prompt,
        })
    }

    fn request(&self, db: &Connection) -> Result<(String, String)> {
        let id = self.request_id.as_deref().unwrap_or_default();
        let mode = self.mode.as_deref().unwrap_or_default();
        Ok((id.to_owned(), make_request(id, mode, &history(db)?)?))
    }
}

pub fn clean_text(value: &str) -> Result<&str> {
    let value = trim(value);
    if value.is_empty() {
        return Err(SessionError("Enter an idea, correction, or decision.".into()).into());
    }
    if value.chars().take(MAX_INPUT + 1).count() > MAX_INPUT {
        return Err(SessionError("Use at most 100,000 characters in one turn.".into()).into());
    }
    Ok(value)
}

fn requested_mode<'a>(text: &str, default: &'a str) -> &'a str {
    let tail = trim(text).trim_end_matches(['.', '!', ' ']);
    let tail = trim(
        tail.rsplit(['.', '!', '?', '\n'])
            .next()
            .unwrap_or_default(),
    );
    // These are the only Unicode case folds beyond ASCII that can match a command.
    let command = tail
        .to_ascii_lowercase()
        .replace('ſ', "s")
        .replace('ﬁ', "fi");
    match command.as_str() {
        "draft now" | "please draft now" => "draft",
        "finalize" | "please finalize" | "prompt only" | "finalize, prompt only" => "finalize",
        _ => default,
    }
}

fn open_existing(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err(SessionError(format!(
            "No session at {}. Use start to create one.",
            path.display()
        ))
        .into());
    }
    let db = open_database(path)?;
    let application_id: i32 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    if application_id != APPLICATION_ID {
        return Err(SessionError("This file is not a Prompt Forge Harness session.".into()).into());
    }
    let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != SESSION_VERSION {
        return Err(
            SessionError("This session needs a compatible version of the harness.".into()).into(),
        );
    }
    Ok(db)
}

fn open_database(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    Ok(db)
}

fn transaction<T>(
    path: &Path,
    write: bool,
    action: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    let mut db = open_existing(path)?;
    let behavior = if write {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    };
    let tx = db.transaction_with_behavior(behavior)?;
    let value = action(&tx)?;
    tx.commit()?;
    Ok(value)
}

fn state(db: &Connection) -> Result<State> {
    Ok(db.query_row(
        "SELECT phase, mode, request_id, last_prompt FROM session",
        [],
        |row| {
            Ok(State {
                phase: row.get(0)?,
                mode: row.get(1)?,
                request_id: row.get(2)?,
                last_prompt: row.get(3)?,
            })
        },
    )?)
}

fn history(db: &Connection) -> Result<Vec<Value>> {
    let mut query = db.prepare("SELECT role, text FROM events ORDER BY number")?;
    let records = query.query_map([], |row| {
        let role: String = row.get(0)?;
        let text: String = row.get(1)?;
        Ok(json!({"role": role, "text": text}))
    })?;
    Ok(records.collect::<rusqlite::Result<_>>()?)
}

fn append(db: &Connection, role: &str, text: &str) -> Result<()> {
    db.execute(
        "INSERT INTO events(role, text) VALUES (?, ?)",
        params![role, text],
    )?;
    Ok(())
}

fn begin_turn(db: &Connection, text: &str, mode: &str) -> Result<String> {
    let id = Uuid::new_v4().simple().to_string();
    append(db, "user", text)?;
    db.execute(
        "UPDATE session SET phase='awaiting_model', mode=?, request_id=?, last_prompt=NULL",
        params![mode, id],
    )?;
    make_request(&id, mode, &history(db)?)
}

pub fn start(path: &Path, idea: &str, draft: bool) -> Result<String> {
    let idea = clean_text(idea)?;
    let mut directories = DirBuilder::new();
    directories.recursive(true);
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        directories.mode(0o700);
        options.mode(0o600);
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        directories.create(parent)?;
    }
    match options.open(path) {
        Ok(file) => drop(file),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(SessionError(format!(
                "{} already exists. Use status or choose another session path.",
                path.display()
            ))
            .into());
        }
        Err(error) => return Err(error.into()),
    }

    let setup = || {
        let mut db = open_database(path)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SESSION_VERSION)?;
        tx.execute_batch(
            "CREATE TABLE session (phase TEXT, mode TEXT, request_id TEXT, last_prompt TEXT);
             CREATE TABLE events (number INTEGER PRIMARY KEY, role TEXT NOT NULL, text TEXT NOT NULL);
             INSERT INTO session VALUES ('new', NULL, NULL, NULL);",
        )?;
        let mode = if draft {
            "draft"
        } else {
            requested_mode(idea, "review")
        };
        let request = begin_turn(&tx, idea, mode)?;
        tx.commit()?;
        Ok(request)
    };
    let result = setup();
    if result.is_err() {
        match fs::remove_file(path) {
            Ok(()) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    result
}

pub fn advance(path: &Path, text: &str, mode: Option<&str>) -> Result<String> {
    let text = clean_text(text)?;
    transaction(path, true, |db| {
        let state = state(db)?;
        if state.phase == "stopped" {
            return Err(SessionError(
                "This idea was stopped. Its brief is available. Use start in a new session for another idea.".into(),
            )
            .into());
        }
        let default = if state.pending() {
            state.mode.as_deref().unwrap_or_default()
        } else {
            "refine"
        };
        let mode = mode
            .filter(|mode| !mode.is_empty())
            .unwrap_or_else(|| requested_mode(text, default));
        begin_turn(db, text, mode)
    })
}

pub fn stop(path: &Path, reason: &str) -> Result<String> {
    transaction(path, true, |db| {
        if state(db)?.phase != "stopped" {
            let mut decision = "Decision: drop this idea.".to_owned();
            if !trim(reason).is_empty() {
                decision.push(' ');
                decision.push_str(clean_text(reason)?);
            }
            append(db, "user", &decision)?;
            db.execute(
                "UPDATE session SET phase='stopped', request_id=NULL, mode=NULL, last_prompt=NULL",
                [],
            )?;
        }
        Ok("Idea stopped. The transcript and decision are available with brief.".into())
    })
}

pub fn snapshot(path: &Path) -> Result<(Value, Vec<Value>)> {
    transaction(path, false, |db| Ok((state(db)?.as_json(), history(db)?)))
}

pub fn pending(path: &Path) -> Result<(String, String)> {
    transaction(path, false, |db| {
        let state = state(db)?;
        if !state.pending() {
            return Err(SessionError(
                "There is no pending model turn. Use reply, draft, or finalize to create one."
                    .into(),
            )
            .into());
        }
        state.request(db)
    })
}

pub fn claim_run(path: &Path) -> Result<(String, String)> {
    transaction(path, true, |db| {
        let state = state(db)?;
        match state.phase.as_str() {
            "sending" => return Err(SessionError(
                "A provider request is already in progress. If interrupted, use request to recover it or reply to start a new turn.".into(),
            ).into()),
            "awaiting_model" => {},
            _ => return Err(SessionError("There is no pending turn to send.".into()).into()),
        }
        let request = state.request(db)?;
        db.execute("UPDATE session SET phase='sending'", [])?;
        Ok(request)
    })
}

pub fn release_run(path: &Path, request_id: &str) -> Result<()> {
    transaction(path, true, |db| {
        db.execute(
            "UPDATE session SET phase='awaiting_model' WHERE phase='sending' AND request_id=?",
            [request_id],
        )?;
        Ok(())
    })
}

pub fn accept(path: &Path, raw: &str, expected_id: Option<&str>) -> Result<String> {
    transaction(path, true, |db| {
        let state = state(db)?;
        if !state.pending() || expected_id.is_some_and(|id| Some(id) != state.request_id.as_deref())
        {
            return Err(SessionError(
                "That turn is no longer pending. Use status to see the current state.".into(),
            )
            .into());
        }
        let mode = state.mode.as_deref().unwrap_or_default();
        let reply = parse_reply(raw, state.request_id.as_deref().unwrap_or_default(), mode)?;
        let rendered = render_reply(&reply);
        append(db, "assistant", &rendered)?;
        let phase = match (reply.kind.as_str(), mode) {
            ("prompt", "finalize") => "finalized",
            ("prompt", _) => "drafted",
            _ => "awaiting_user",
        };
        db.execute(
            "UPDATE session SET phase=?, request_id=NULL, last_prompt=?",
            params![phase, reply.prompt()],
        )?;
        Ok(rendered)
    })
}

pub fn export_prompt(path: &Path) -> Result<String> {
    transaction(path, false, |db| {
        state(db)?.last_prompt.filter(|prompt| !prompt.is_empty()).ok_or_else(|| {
            SessionError(
                "There is no current standalone prompt to export. Complete a draft or finalization first.".into(),
            ).into()
        })
    })
}

pub fn brief(path: &Path) -> Result<String> {
    let (state, history) = snapshot(path)?;
    let data = json!({"phase": state["phase"], "mode": state["mode"], "conversation": history});
    Ok(format!(
        "Prompt Forge handoff. Apply the user's latest corrections and decisions. Assistant suggestions are proposals.\n{}",
        serde_json::to_string_pretty(&data)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn invalid_reply_preserves_transcript_and_replaced_claim_stays_stale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite3");
        let request = start(&path, "Build a PDF.", true).unwrap();
        let (old, claimed) = claim_run(&path).unwrap();
        assert_eq!(request, claimed);
        assert!(claim_run(&path).is_err());

        advance(&path, "Use café.xlsx. Finalize.", None).unwrap();
        let (id, _) = claim_run(&path).unwrap();
        assert_ne!(old, id);
        release_run(&path, &old).unwrap();
        let before = snapshot(&path).unwrap();
        assert_eq!(before.0["phase"], "sending");
        assert!(accept(&path, "invalid", Some(&old)).is_err());
        assert!(accept(&path, "invalid", Some(&id)).is_err());
        assert_eq!(snapshot(&path).unwrap(), before);

        release_run(&path, &id).unwrap();
        assert_eq!(snapshot(&path).unwrap().0["phase"], "awaiting_model");
        let reply = json!({"request_id": id, "kind": "prompt", "prompt": "Use café.xlsx.\n"});
        accept(&path, &reply.to_string(), None).unwrap();
        assert_eq!(export_prompt(&path).unwrap(), "Use café.xlsx.\n");
        assert_eq!(snapshot(&path).unwrap().0["phase"], "finalized");
    }

    #[test]
    fn concurrent_claims_only_send_one_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite3");
        start(&path, "Build a PDF.", true).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let claims: Vec<_> = (0..2)
            .map(|_| {
                let path = path.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    claim_run(&path).is_ok()
                })
            })
            .collect();
        assert_eq!(
            claims
                .into_iter()
                .map(|claim| claim.join().unwrap())
                .filter(|claimed| *claimed)
                .count(),
            1
        );
        assert_eq!(snapshot(&path).unwrap().0["phase"], "sending");
    }

    #[test]
    fn mode_commands_are_complete_sentences_and_stop_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/test.sqlite3");
        start(&path, "We should not draft now.", false).unwrap();
        assert_eq!(snapshot(&path).unwrap().0["mode"], "review");
        advance(&path, "Please draft now!", None).unwrap();
        assert_eq!(snapshot(&path).unwrap().0["mode"], "draft");
        advance(&path, "Please ﬁnalize.", None).unwrap();
        assert_eq!(snapshot(&path).unwrap().0["mode"], "finalize");
        stop(&path, "Solved elsewhere.").unwrap();
        let before = snapshot(&path).unwrap();
        stop(&path, "Unrecorded second stop.").unwrap();
        assert_eq!(snapshot(&path).unwrap(), before);
        assert!(brief(&path).unwrap().contains("Solved elsewhere."));
        assert!(advance(&path, "Reopen.", None).is_err());
    }
}
