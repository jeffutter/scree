//! Output formats, exit codes and how scree reads its environment. Every
//! command runs in a throwaway directory through the shared harness.

mod common;

use std::path::PathBuf;

use common::{Env, scree_cmd};
use serde_json::Value;

fn assert_json_list(out: &std::process::Output) {
    assert_eq!(out.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v, serde_json::json!({"tickets": []}));
}

#[test]
fn list_on_fresh_db() {
    let e = Env::new();
    // A database one level down: scree must create the parent directory.
    let db: PathBuf = e.path().join("sub").join("scree.db");
    let out = scree_cmd(&db, e.path()).arg("list").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v, serde_json::json!({"tickets": []}));
    assert!(db.exists());
}

#[test]
fn newer_schema_exits_8() {
    let e = Env::new();
    let db = e.db();
    assert_json_list(&e.run(&["list"]));
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("PRAGMA user_version = 99")
        .unwrap();
    let out = e.run(&["list"]);
    assert_eq!(out.status.code(), Some(8));
    assert!(out.stdout.is_empty());
    let v: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["code"], "storage");
}

#[test]
fn json_and_text_conflict_exits_2() {
    let e = Env::new();
    let out = e.run(&["--json", "--text", "list"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}

#[test]
fn bare_off_tty_prints_help_exit_2() {
    let e = Env::new();
    let out = e.run(&[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage"));
}

/// Bare `scree` for a human on a terminal lists tickets. Runs under
/// `script(1)` for a pty; skipped where it is missing.
#[test]
fn bare_human_on_tty_lists_tickets() {
    let e = Env::new();
    let probe = std::process::Command::new("script")
        .args(["-qec", "true", "/dev/null"])
        .output();
    if !probe.is_ok_and(|o| o.status.success()) {
        return; // no script(1) here
    }
    let inner = e.cmd(&[]);
    let mut line = String::new();
    for (k, v) in inner.get_envs() {
        match v {
            Some(v) => line.push_str(&format!("{}={:?} ", k.to_string_lossy(), v)),
            None => line.push_str(&format!("-u {} ", k.to_string_lossy())),
        }
    }
    let prog = inner.get_program().to_string_lossy().to_string();
    let dir = inner.get_current_dir().unwrap().to_path_buf();
    let out = std::process::Command::new("script")
        .args(["-qec", &format!("env {line}{prog:?}"), "/dev/null"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("Usage"), "{text}");
}

#[test]
fn text_flag_prints_plain_text() {
    let e = Env::new();
    let out = e.run(&["--text", "list"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&out.stdout).contains('\x1b'));
    assert!(serde_json::from_slice::<Value>(&out.stdout).is_err());
}

#[test]
fn bad_role_exits_2() {
    let e = Env::new();
    assert_eq!(e.code(&["--role", "robot", "list"]), 2);
}

#[test]
fn explicit_role_human_off_tty_stays_json() {
    let e = Env::new();
    let out = e.run(&["--role", "human", "list"]);
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice::<Value>(&out.stdout).unwrap();
}

#[test]
fn non_utf8_env_does_not_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let e = Env::new();
    let mut cmd = e.cmd(&["list"]);
    cmd.env("JUNK", OsStr::from_bytes(b"\xff\xfe"));
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn empty_scree_role_is_unset() {
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_ROLE", &["list"]));
}

#[test]
fn bare_with_bad_format_is_a_usage_error() {
    let e = Env::new();
    let mut cmd = e.cmd(&[]);
    cmd.env("SCREE_FORMAT", "yaml");
    let out = cmd.output().unwrap();
    // belay settles the format before anything runs, so a bad SCREE_FORMAT is
    // a usage error in the shared error shape (design table: "Parse errors
    // follow the JSON or text error contract"), not help on stdout.
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("SCREE_FORMAT must be json or text"));
}

#[test]
fn empty_scree_db_falls_back_to_xdg() {
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_DB", &["list"]));
    assert!(
        e.path().join("scree").join("scree.db").exists(),
        "the XDG fallback created no database"
    );
}

#[test]
fn empty_scree_role_resolves_as_unset() {
    // Unset role off a tty is the agent/json default.
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_ROLE", &["list"]));
}

#[test]
fn empty_scree_format_resolves_as_unset() {
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_FORMAT", &["list"]));
}

#[test]
fn empty_scree_author_resolves_as_unset() {
    // Unset author defaults to the role name; empty must not become "".
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_AUTHOR", &["list"]));
}

#[test]
fn empty_scree_session_resolves_as_unset() {
    let e = Env::new();
    assert_json_list(&e.run_empty("SCREE_SESSION", &["list"]));
}

#[test]
fn tui_without_a_tty_exits_2_and_leaves_terminal_and_db_alone() {
    let e = Env::new();
    let db = e.db();
    let out = e.run(&["tui"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("scree tui needs a terminal"));
    assert!(out.stdout.is_empty(), "no escape sequences on stdout");
    assert!(!db.exists(), "must not open the database");
}

#[test]
fn done_since_applies_before_limit() {
    let e = Env::new();
    for t in ["one", "two", "three"] {
        assert_eq!(e.code(&["add", t]), 0);
    }
    e.exec_batch(
        "UPDATE tickets SET status = 'done', done_at = '2020-01-01T00:00:00Z' WHERE number IN (1, 2);
         UPDATE tickets SET status = 'done', done_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE number = 3;",
    );
    let ids = |extra: &[&str]| -> Vec<String> {
        let mut args = vec!["list", "--status", "done", "--limit", "2"];
        args.extend(extra);
        let out = e.run(&args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    let plain = ids(&[]);
    assert_eq!(plain.len(), 2);
    let recent = ids(&["--done-since", "7d"]);
    assert_eq!(recent.len(), 1);
    assert!(
        !plain.contains(&recent[0]),
        "recent ticket sits past the limit by position"
    );
    assert_eq!(ids(&["--done-since", "2021-01-01T00:00:00Z"]), recent);
    let bad = e.run(&["list", "--done-since", "soon"]);
    assert_eq!(bad.status.code(), Some(2));
}

/// The identity belay resolves is what comments record: flag, then variable,
/// then the role's label.
#[test]
fn author_session_and_role_reach_recorded_comments() {
    let e = Env::new();
    let id = e.ok(&["add", "t"])["id"].as_str().unwrap().to_string();
    let comment = |extra: &[(&str, &str)], args: &[&str]| -> Value {
        let mut all = vec!["comment", "add", id.as_str(), "x"];
        all.extend(args);
        let out = e.run_env_at(e.path(), extra, &all);
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["comments"].as_array().unwrap().last().unwrap().clone()
    };
    let c = comment(&[("SCREE_AUTHOR", "ann"), ("SCREE_SESSION", "s9")], &[]);
    assert_eq!(c["author"], "ann");
    assert_eq!(c["session"], "s9");
    let c = comment(&[("SCREE_AUTHOR", "ann")], &["--author", "bob"]);
    assert_eq!(c["author"], "bob");
    // Off a terminal the Role is agent, so the author defaults to its label;
    // the flag and the variable move it to human.
    assert_eq!(comment(&[], &[])["author"], "agent");
    assert_eq!(comment(&[], &["--role", "human"])["author"], "human");
    assert_eq!(comment(&[("SCREE_ROLE", "human")], &[])["author"], "human");
    assert_eq!(
        comment(&[("SCREE_ROLE", "human")], &["--role", "agent"])["author"],
        "agent"
    );
}

#[test]
fn an_unknown_scree_role_is_a_usage_error() {
    let e = Env::new();
    let out = e.run_env_at(e.path(), &[("SCREE_ROLE", "bogus")], &["list"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}
