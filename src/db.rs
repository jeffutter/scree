use std::fs;
use std::io::Read;
use std::path::Path;

use belay_core::DatabaseReport;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, Transaction};
use uuid::{NoContext, Timestamp, Uuid};

use crate::error::Result;

/// Ordered, forward-only migrations. `user_version` equals the number applied.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_claim_touched.sql"),
    include_str!("migrations/003_handoff.sql"),
    include_str!("migrations/004_commits.sql"),
    include_str!("migrations/005_label.sql"),
    include_str!("migrations/006_decisions.sql"),
    include_str!("migrations/007_comment_edited.sql"),
    include_str!("migrations/008_uuid.sql"),
];

/// The schema: the migrations above and the SQL function migration 8 calls.
pub(crate) const DATABASE: belay_sqlite::Database = belay_sqlite::Database {
    migrations: MIGRATIONS,
    setup: register_uuid_v7,
};

/// Open (creating the parent directory and file if needed), configure and
/// migrate the database. A database newer than this binary is refused before
/// anything is changed.
pub fn open(path: &Path) -> Result<Connection> {
    Ok(DATABASE.open(path)?)
}

/// Open an existing database for reading only: no create, no migration.
pub fn open_read_only(path: &Path) -> Result<Connection> {
    Ok(DATABASE.open_read_only(path)?)
}

/// `uuid_v7(unix_seconds)` for the backfill in migration 8. Not deterministic:
/// every call yields a new value. A NULL (unparsable time) or negative argument
/// is an error, so the migration rolls back rather than inventing a time.
fn register_uuid_v7(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function("uuid_v7", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        let seconds: i64 = ctx.get(0)?;
        let seconds =
            u64::try_from(seconds).map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
        Ok(Uuid::new_v7(Timestamp::from_unix(NoContext, seconds, 0)).to_string())
    })
}

/// Run `f` inside `BEGIN IMMEDIATE`; commit on Ok, roll back on Err.
pub fn write<T>(conn: &mut Connection, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
    belay_sqlite::write(conn, f)
}

/// Report the database's schema state without creating `-wal` or `-shm`
/// siblings. When no live WAL needs joining (the file is absent, or its `-wal`
/// sibling does not exist or is zero bytes), read `user_version` directly from
/// the main database file header at offset 60 (4 bytes big-endian, per
/// <https://www.sqlite.org/fileformat2.html> section 1.2). When a non-empty
/// `-wal` exists, fall back to `DATABASE.report`: joining a live WAL requires
/// SQL, and the siblings are already there.
pub(crate) fn read_only_report(path: &Path) -> DatabaseReport {
    let supported = MIGRATIONS.len() as u32;
    let path_str = path.to_string_lossy().into_owned();

    if !matches!(path.try_exists(), Ok(true)) {
        return DatabaseReport {
            path: path_str,
            schema_version: None,
            supported,
            problem: Some("missing".to_owned()),
        };
    }

    // Check whether a non-empty WAL exists alongside the database.
    let wal_path = wal_path_for(path);
    let has_live_wal = match fs::metadata(&wal_path) {
        Ok(m) => m.len() > 0,
        Err(_) => false,
    };

    if has_live_wal {
        // A live WAL means we need SQL to join it; the siblings already exist.
        let report = DATABASE.report(path);
        return derive_report_problem(report, path, supported);
    }

    // Read user_version from the file header without opening through SQLite.
    match read_user_version_from_header(path) {
        Some(version) => DatabaseReport {
            path: path_str,
            schema_version: Some(version),
            supported,
            problem: database_problem(version, supported),
        },
        None => {
            // Cannot parse the header: fall back to belay's report which will
            // open the file (and may create siblings, but only when we truly
            // cannot avoid reading through SQL).
            let report = DATABASE.report(path);
            derive_report_problem(report, path, supported)
        }
    }
}

/// Replace belay's `problem` string with scree's own vocabulary derived from
/// `schema_version` vs `supported`. When the file exists but cannot be read or
/// parsed, belay returns `schema_version: None` with an error-message `problem`;
/// that is a cause chain rather than a state word, so we pass it through
/// unchanged.
fn derive_report_problem(report: DatabaseReport, path: &Path, supported: u32) -> DatabaseReport {
    let problem = match report.schema_version {
        Some(version) => database_problem(version, supported),
        None => {
            if matches!(path.try_exists(), Ok(false)) {
                Some("missing".to_owned())
            } else {
                // Genuine read/parse failure: keep belay's error message.
                report.problem.clone()
            }
        }
    };
    DatabaseReport { problem, ..report }
}

/// Derive the problem state from schema version vs supported version.
/// These strings are scree's contract, not belay's.
pub(crate) fn database_problem(version: u32, supported: u32) -> Option<String> {
    if version > supported {
        Some("newer than supported".to_owned())
    } else if version < supported {
        Some("behind".to_owned())
    } else {
        None
    }
}

/// The `<path>-wal` sibling of a database file.
fn wal_path_for(path: &Path) -> std::path::PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push("-wal");
    std::path::PathBuf::from(s)
}

/// Read `user_version` from the SQLite file header (offset 60, 4 bytes
/// big-endian). Returns `None` if the file cannot be opened or is too small.
fn read_user_version_from_header(path: &Path) -> Option<u32> {
    use std::io::Seek;
    let mut file = fs::File::open(path).ok()?;
    file.seek(std::io::SeekFrom::Start(60)).ok()?;
    let mut buf = [0u8; 4];
    file.read_exact(&mut buf).ok()?;
    Some(u32::from_be_bytes(buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::Value;
    use std::path::PathBuf;

    fn temp_db() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("scree.db");
        (dir, path)
    }

    #[test]
    fn open_enforces_foreign_keys_and_migrates() {
        let (_d, path) = temp_db();
        let conn = open(&path).unwrap();
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, MIGRATIONS.len() as i64);
    }

    #[test]
    fn decisions_schema_enforces_status_and_number() {
        let (_d, path) = temp_db();
        let conn = open(&path).unwrap();
        let pid: i64 = conn
            .query_row("SELECT id FROM projects LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let ins = |n: i64, status: &str, answer: Option<&str>, at: Option<&str>| {
            conn.execute(
                "INSERT INTO decisions (project_id, number, question, status, answer, decided_at, created_at, uuid)
                 VALUES (?1, ?2, 'q', ?3, ?4, ?5, 't', 'u' || ?2)",
                rusqlite::params![pid, n, status, answer, at],
            )
        };
        ins(1, "open", None, None).unwrap();
        assert!(ins(1, "open", None, None).is_err(), "duplicate number");
        assert!(
            ins(2, "decided", None, None).is_err(),
            "decided needs answer"
        );
        assert!(
            ins(3, "open", Some("a"), Some("t")).is_err(),
            "open has no answer"
        );
        assert!(ins(4, "bogus", None, None).is_err(), "bad status");
        ins(5, "decided", Some("a"), Some("t")).unwrap();
    }

    #[test]
    fn local_seeded_once() {
        let (_d, path) = temp_db();
        drop(open(&path).unwrap());
        let conn = open(&path).unwrap();
        let (n, root): (i64, Option<String>) = conn
            .query_row(
                "SELECT count(*), max(root_path) FROM projects WHERE key = 'LOCAL'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(root, None);
        let total: i64 = conn
            .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total, 1);
    }

    #[test]
    fn schema_constraints() {
        let (_d, path) = temp_db();
        let conn = open(&path).unwrap();
        // key must be A-Z0-9, 2..5 chars
        for bad in ["a1", "A", "ABCDEF", "A-B"] {
            assert!(
                conn.execute(
                    "INSERT INTO projects (key, name, created_at) VALUES (?1, 'n', 'now')",
                    [bad]
                )
                .is_err(),
                "{bad}"
            );
        }
        // claimer columns iff active
        let r = conn.execute(
            "INSERT INTO tickets (project_id, number, title, status, position, created_at, updated_at, uuid)
             VALUES (1, 1, 't', 'active', 1000, 'n', 'n', 'u')",
            [],
        );
        assert!(r.is_err());
    }

    /// Every column of every row that existed before migration 8, as text.
    fn snapshot(conn: &Connection) -> Vec<String> {
        let mut out = Vec::new();
        for table in [
            "projects",
            "tickets",
            "decisions",
            "decision_tickets",
            "comments",
            "dependencies",
        ] {
            let mut stmt = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
                .unwrap();
            let names: Vec<String> = stmt
                .column_names()
                .filter(|n| !n.starts_with("uuid"))
                .map(String::from)
                .collect();
            let mut rows = stmt.query([]).unwrap();
            while let Some(r) = rows.next().unwrap() {
                let cols: Vec<String> = names
                    .iter()
                    .map(|n| format!("{n}={:?}", r.get::<_, Value>(n.as_str()).unwrap()))
                    .collect();
                out.push(format!("{table} {}", cols.join(" ")));
            }
        }
        out
    }

    /// A database at schema version 7, as the release before UUIDs left it.
    fn version_7_db(path: &Path, rows: &str) -> Connection {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        for sql in &MIGRATIONS[..7] {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 7").unwrap();
        conn.execute_batch(rows).unwrap();
        conn
    }

    #[test]
    fn uuid_migration_backfills_existing_rows() {
        let (_d, path) = temp_db();
        let old = version_7_db(
            &path,
            "INSERT INTO tickets (id, project_id, parent_id, number, label, title, status, position, created_at, updated_at)
               VALUES (1, 1, NULL, 1, '1', 'top', 'ready', 1000, '2025-01-02T03:04:05Z', '2025-02-01T00:00:00Z'),
                      (2, 1, 1, 1, '1.1', 'sub', 'draft', 1000, '2025-03-04T05:06:07Z', '2025-03-04T05:06:07Z'),
                      (3, 1, NULL, 2, '2', 'same second', 'done', 2000, '2025-01-02T03:04:05Z', '2025-01-02T03:04:05Z');
             INSERT INTO decisions (id, project_id, number, question, created_at)
               VALUES (1, 1, 1, 'q1', '2025-04-05T06:07:08Z'),
                      (2, 1, 2, 'q2', '2025-05-06T07:08:09Z');
             INSERT INTO decision_tickets (decision_id, ticket_id) VALUES (1, 1), (2, 2);
             INSERT INTO comments (ticket_id, author, session, role, body, created_at)
               VALUES (1, 'a', 's', 'agent', 'hello', '2025-01-03T00:00:00Z');
             INSERT INTO dependencies (ticket_id, blocked_by_id) VALUES (2, 3);",
        );
        let before = snapshot(&old);
        drop(old);

        let conn = open(&path).unwrap();
        assert_eq!(snapshot(&conn), before);
        let mut seen = std::collections::HashSet::new();
        for (table, count) in [("tickets", 3), ("decisions", 2)] {
            let rows: Vec<(String, i64)> = conn
                .prepare(&format!("SELECT uuid, unixepoch(created_at) FROM {table}"))
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(rows.len(), count);
            for (text, created) in rows {
                let uuid = Uuid::parse_str(&text).unwrap();
                assert_eq!(uuid.get_version_num(), 7);
                assert_eq!(uuid.to_string(), text, "hyphenated lowercase");
                let (seconds, nanos) = uuid.get_timestamp().unwrap().to_unix();
                assert_eq!((seconds as i64, nanos), (created, 0));
                assert!(seen.insert(uuid), "distinct");
            }
        }

        // The database itself requires a UUID and keeps it unique.
        let inserts = [
            (
                "tickets",
                "INSERT INTO tickets (project_id, number, label, title, status, position, created_at, updated_at, uuid)
                 VALUES (1, 9, '9', 't', 'ready', 9000, 'n', 'n', ?1)",
            ),
            (
                "decisions",
                "INSERT INTO decisions (project_id, number, question, created_at, uuid)
                 VALUES (1, 9, 'q', 'n', ?1)",
            ),
        ];
        for (table, insert) in inserts {
            let refused = |r: rusqlite::Result<usize>, why: &str| {
                let message = r.expect_err(why).to_string();
                assert!(message.contains(why), "{table}: {message}");
            };
            let taken: String = conn
                .query_row(&format!("SELECT uuid FROM {table} WHERE id = 1"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            refused(conn.execute(insert, [None::<String>]), "CHECK constraint");
            refused(conn.execute(insert, [&taken]), "UNIQUE constraint");
            refused(
                conn.execute(&format!("UPDATE {table} SET uuid = NULL WHERE id = 1"), []),
                "CHECK constraint",
            );
            refused(
                conn.execute(
                    &format!("UPDATE {table} SET uuid = ?1 WHERE id = 2"),
                    [&taken],
                ),
                "UNIQUE constraint",
            );
            conn.execute(insert, [Uuid::now_v7().to_string()]).unwrap();
        }
    }

    #[test]
    fn uuid_migration_rolls_back_on_an_unreadable_time() {
        let (_d, path) = temp_db();
        drop(version_7_db(
            &path,
            "INSERT INTO tickets (project_id, number, label, title, status, position, created_at, updated_at)
               VALUES (1, 1, '1', 't', 'ready', 1000, 'not a time', 'n');",
        ));
        assert!(open(&path).is_err());
        let conn = Connection::open(&path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 7);
        assert!(conn.prepare("SELECT uuid FROM tickets").is_err());
    }

    /// The problem strings are scree's contract, not belay's.
    #[test]
    fn database_problem_derives_scree_vocabulary() {
        // Equal versions: no problem.
        assert_eq!(database_problem(8, 8), None);
        // Schema behind supported.
        assert_eq!(database_problem(7, 8).as_deref(), Some("behind"));
        // Schema newer than supported.
        assert_eq!(
            database_problem(9, 8).as_deref(),
            Some("newer than supported")
        );
        // Edge: version 0 vs supported 1.
        assert_eq!(database_problem(0, 1).as_deref(), Some("behind"));
    }
}
