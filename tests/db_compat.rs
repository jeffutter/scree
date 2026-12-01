//! The database stays readable across the belay port: a binary built before it
//! (the baseline) and this one read each other's databases and agree.
//!
//! The baseline is the binary named by `SCREE_BASELINE_BIN` (build it from the
//! last commit before the port: `git archive e7631fa | tar -x -C <dir>`, then
//! `cargo build`). Without it the comparison tests print a note and pass, so a
//! checkout with no baseline still runs the rest of the suite.
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "test code reads the environment and reports skips on stderr; the lint targets production code"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn baseline() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("SCREE_BASELINE_BIN")?);
    if p.is_file() {
        Some(p)
    } else {
        panic!(
            "SCREE_BASELINE_BIN is set but {} is not a file",
            p.display()
        );
    }
}

fn new_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_scree"))
}

/// Run `bin` on `db` as a human in `cwd`; the JSON on stdout.
fn run(bin: &Path, db: &Path, cwd: &Path, args: &[&str]) -> Value {
    let mut cmd = Command::new(bin);
    common::scrub(&mut cmd);
    let out = cmd
        .current_dir(cwd)
        .arg("--db")
        .arg(db)
        .args(["--role", "human"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{bin:?} {args:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The commands both binaries answer from the same database.
fn reads(bin: &Path, db: &Path, cwd: &Path, id: &str) -> Vec<Value> {
    vec![
        run(bin, db, cwd, &["list", "--all-projects"]),
        run(bin, db, cwd, &["show", id]),
        run(bin, db, cwd, &["decisions"]),
        run(bin, db, cwd, &["export", "--all"]),
    ]
}

/// Create, start, comment, check and finish a ticket with `bin`; its id.
fn write_some(bin: &Path, db: &Path, cwd: &Path, title: &str) -> String {
    let t = run(
        bin,
        db,
        cwd,
        &["add", title, "--status", "ready", "--criterion", "works"],
    );
    let id = t["id"].as_str().unwrap().to_string();
    run(bin, db, cwd, &["start", &id]);
    run(bin, db, cwd, &["comment", "add", &id, "a note"]);
    run(
        bin,
        db,
        cwd,
        &["check", &format!("{id}#1"), "--evidence", "seen"],
    );
    run(bin, db, cwd, &["done", &id]);
    id
}

fn user_version(db: &Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

/// Both directions: each binary writes, then both read and must agree.
#[test]
fn old_and_new_read_each_others_databases() {
    let Some(old) = baseline() else {
        eprintln!("SCREE_BASELINE_BIN not set: skipping the baseline comparison");
        return;
    };
    let new = new_bin();
    let dir = tempfile::tempdir().unwrap();
    let cwd = std::fs::canonicalize(dir.path()).unwrap();
    let db = cwd.join("scree.db");

    let a = write_some(&new, &db, &cwd, "written by new");
    assert_eq!(
        reads(&old, &db, &cwd, &a),
        reads(&new, &db, &cwd, &a),
        "new wrote, old and new read"
    );

    let b = write_some(&old, &db, &cwd, "written by old");
    assert_eq!(
        reads(&old, &db, &cwd, &b),
        reads(&new, &db, &cwd, &b),
        "old wrote after new, old and new read"
    );

    // The old binary writes to a fresh database the new one then opens.
    let db2 = cwd.join("old-first.db");
    let c = write_some(&old, &db2, &cwd, "old first");
    assert_eq!(
        reads(&old, &db2, &cwd, &c),
        reads(&new, &db2, &cwd, &c),
        "old created the database, new reads"
    );
    write_some(&new, &db2, &cwd, "new second");
}

/// Both binaries leave `user_version` at 8, so neither refuses the other.
#[test]
fn both_binaries_leave_user_version_8() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = std::fs::canonicalize(dir.path()).unwrap();
    let db = cwd.join("new.db");
    run(&new_bin(), &db, &cwd, &["list"]);
    assert_eq!(user_version(&db), 8);
    if let Some(old) = baseline() {
        let db = cwd.join("old.db");
        run(&old, &db, &cwd, &["list"]);
        assert_eq!(user_version(&db), 8);
    }
}

/// A database from a newer scree is refused with a storage error (exit 8)
/// before anything is written.
#[test]
fn a_newer_database_is_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = std::fs::canonicalize(dir.path()).unwrap();
    let db = cwd.join("scree.db");
    run(&new_bin(), &db, &cwd, &["list"]);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("PRAGMA user_version = 9")
        .unwrap();
    let before = common::dump(&db);
    let mut cmd = Command::new(new_bin());
    common::scrub(&mut cmd);
    let out = cmd
        .current_dir(&cwd)
        .arg("--db")
        .arg(&db)
        .arg("list")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(8), "{out:?}");
    assert_eq!(user_version(&db), 9);
    assert_eq!(common::dump(&db), before);
}
