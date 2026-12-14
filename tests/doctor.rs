//! `scree doctor` against every database state and scope, read-only.

mod common;

use common::Env;

/// Sorted directory listing (file names only) for comparing before/after.
fn sorted_dir(path: &std::path::Path) -> Vec<String> {
    let mut entries: Vec<String> = std::fs::read_dir(path)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
}

/// Criterion 1: JSON has all five keys; text is five lines in part order.
#[test]
fn json_has_all_five_parts() {
    let e = Env::new();
    let v = e.ok(&["doctor"]);
    for key in ["role", "format", "database", "scope", "server"] {
        assert!(v.get(key).is_some(), "missing key: {key}");
    }
    assert_eq!(v["server"]["state"], "not_running");
}

#[test]
fn text_is_one_line_per_part_in_order() {
    let e = Env::new();
    let out = e.stdout(&["doctor", "--text"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "expected five lines, got:\n{out}");
    assert!(lines[0].starts_with("role:"), "line 1: {}", lines[0]);
    assert!(lines[1].starts_with("format:"), "line 2: {}", lines[1]);
    assert!(lines[2].starts_with("database:"), "line 3: {}", lines[2]);
    assert!(lines[3].starts_with("scope:"), "line 4: {}", lines[3]);
    assert!(lines[4].starts_with("server:"), "line 5: {}", lines[4]);
}

/// Criterion 2: never creates or migrates the database.
#[test]
fn missing_database_is_not_created() {
    let e = Env::new();
    let code = e.run(&["doctor"]).status.code().unwrap();
    assert_eq!(code, 0);
    assert!(!e.db().exists(), "doctor must not create the database");
    // No -wal/-shm siblings either.
    assert!(
        !e.path().join("scree.db-wal").exists(),
        "doctor must not create a -wal sibling"
    );
    assert!(
        !e.path().join("scree.db-shm").exists(),
        "doctor must not create a -shm sibling"
    );
}

/// SCR-104 criterion 1: after doctor runs against a database with no live WAL,
/// the directory lists exactly the entries it had before.
#[test]
fn user_version_unchanged_after_doctor() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    let before_dump = common::dump(&e.db());
    let before_listing = sorted_dir(e.path());
    let code = e.run(&["doctor"]).status.code().unwrap();
    assert_eq!(code, 0);
    let after_dump = common::dump(&e.db());
    assert_eq!(before_dump, after_dump, "doctor wrote to the database");
    let after_listing = sorted_dir(e.path());
    assert_eq!(
        before_listing, after_listing,
        "doctor created or removed files beside the database"
    );
}

/// SCR-104 criterion 1 (explicit): no -wal or -shm left behind.
#[test]
fn doctor_leaves_no_wal_or_shm_siblings() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    // Ensure any leftover WAL from the add command is gone (last writer checkpoints).
    let conn = rusqlite::Connection::open(e.db()).unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    drop(conn);
    // Remove the -wal if checkpoint left a zero-byte file.
    let wal = e.path().join("scree.db-wal");
    let shm = e.path().join("scree.db-shm");
    let _ = std::fs::remove_file(&wal);
    let _ = std::fs::remove_file(&shm);

    let before = sorted_dir(e.path());
    e.ok(&["doctor"]);
    let after = sorted_dir(e.path());
    assert_eq!(
        before,
        after,
        "doctor created files beside the database: {:?}",
        after
            .iter()
            .filter(|f| !before.contains(f))
            .collect::<Vec<_>>()
    );
}

/// SCR-104 criterion 2: doctor reports the correct schema_version when a
/// non-empty -wal exists (live server holding a committed change).
#[test]
fn doctor_reports_version_with_live_wal() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    // Start web server: it opens the database in WAL mode and keeps it open.
    let mut web = e.spawn_web(&[], &[]);
    // Do a write through the server so the WAL is definitely non-empty.
    let body = r#"title=y&description=&for=agent&criteria=""#;
    let _ = web.request_body(
        "POST",
        "/ticket/new",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        body,
    );

    // Now run doctor; the -wal is non-empty, so it falls back to DATABASE.report.
    let v = e.ok(&["doctor"]);
    assert_eq!(v["database"]["schema_version"], 8);
    assert!(v["database"]["problem"].is_null());

    // Verify the main database file was not modified by doctor.
    let main_bytes_before = std::fs::read(e.db()).unwrap();
    let _ = e.ok(&["doctor"]);
    let main_bytes_after = std::fs::read(e.db()).unwrap();
    assert_eq!(
        main_bytes_before, main_bytes_after,
        "doctor modified the database file"
    );

    web.interrupt(std::time::Duration::from_secs(5));
}

/// Criterion 3: a missing, behind or newer-than-supported database is reported
/// as a problem row rather than an error.
#[test]
fn missing_database_reports_problem_row() {
    let e = Env::new();
    let v = e.ok(&["doctor"]);
    assert_eq!(v["database"]["problem"], "missing");
    assert!(v["database"]["schema_version"].is_null());
}

#[test]
fn behind_database_reports_problem_row() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    // Downgrade the schema version on disk.
    let conn = rusqlite::Connection::open(e.db()).unwrap();
    conn.execute_batch("PRAGMA user_version = 7").unwrap();
    drop(conn);
    let v = e.ok(&["doctor"]);
    assert_eq!(v["database"]["problem"], "behind");
    assert_eq!(v["database"]["schema_version"], 7);
    // The supported count matches the migration list length (8).
    assert_eq!(v["database"]["supported"], 8);
    // Verify doctor did not migrate it back.
    let conn = rusqlite::Connection::open(e.db()).unwrap();
    let uv: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(uv, 7, "doctor must not migrate the database");
}

#[test]
fn newer_database_reports_problem_row() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    let conn = rusqlite::Connection::open(e.db()).unwrap();
    conn.execute_batch("PRAGMA user_version = 99").unwrap();
    drop(conn);
    let out = e.run(&["doctor"]);
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["database"]["problem"], "newer than supported");
    assert_eq!(v["problems"][0], "database: newer than supported");
    assert_eq!(v["database"]["schema_version"], 99);
}

/// Without git the scope is a finding; every other part is still reported.
#[test]
fn missing_git_is_a_problem_not_a_failure() {
    let e = Env::new();
    let out = e
        .cmd_at(e.path(), &["doctor"])
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", Env::stderr(&out));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.get("scope").is_none(), "{v}");
    for key in ["role", "format", "database", "server"] {
        assert!(v.get(key).is_some(), "missing key: {key}");
    }
    let problem = v["problems"][0].as_str().unwrap();
    assert!(problem.starts_with("scope: cannot run git"), "{problem}");
}

/// Scope: none outside a repo, checkout inside one.
#[test]
fn scope_none_outside_repo() {
    let e = Env::new();
    let v = e.ok(&["doctor"]);
    assert_eq!(v["scope"]["kind"], "none");
}

#[test]
fn scope_checkout_inside_repo() {
    let e = Env::new();
    let dir = e.path().join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(
        common::git_cmd(&dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let v = e.ok_at(&dir, &["doctor"]);
    assert_eq!(v["scope"]["kind"], "checkout");
    assert!(v["scope"]["root"].is_string());
}

/// Server: reports running when a web server is up, not running otherwise.
#[test]
fn server_not_running_by_default() {
    let e = Env::new();
    let v = e.ok(&["doctor"]);
    assert_eq!(v["server"]["state"], "not_running");
}

#[test]
fn server_running_when_web_up() {
    let e = Env::new();
    e.ok(&["add", "x"]);
    let mut web = e.spawn_web(&[], &[]);
    let v = e.ok(&["doctor"]);
    assert_eq!(v["server"]["state"], "running");
    assert!(v["server"]["address"].is_string());
    // Stop the server and verify it reports not_running again.
    if !web.interrupt(std::time::Duration::from_secs(5)) {
        // If interrupt times out the Drop kill still works; note but don't fail.
        eprintln!("warning: web server did not exit on SIGINT within 5s");
    }
    let v = e.ok(&["doctor"]);
    assert_eq!(v["server"]["state"], "not_running");
}

/// Criterion 5: exits 0 from inside a repo, outside one, and with no database.
#[test]
fn always_exits_zero() {
    let e = Env::new();
    // No db at all, outside any repo.
    assert_eq!(e.code(&["doctor"]), 0);
    // Inside a repo.
    let dir = e.path().join("repo2");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(
        common::git_cmd(&dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(e.code_at(&dir, &["doctor"]), 0);
    // With a db that exists.
    e.ok(&["add", "y"]);
    assert_eq!(e.code(&["doctor"]), 0);
}
