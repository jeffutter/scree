//! Byte-exact JSON for show, list, next and export. Keys are alphabetical because
//! serde_json has no `preserve_order`; the other tests parse into `Value`,
//! which ignores key order, so only this file catches a reordering.
//! Regenerate with `GOLDEN_BLESS=1 cargo nextest run --test golden`.
#![allow(
    clippy::disallowed_methods,
    reason = "test code reads the environment and reports skips on stderr; the lint targets production code"
)]

mod common;

use common::Env;

/// Every golden command carries these globals.
const FLAGS: &[&str] = &["--author", "bob", "--session", "sess1", "--role", "agent"];

/// Replace every `YYYY-MM-DDTHH:MM:SSZ` with `TS`.
fn redact(s: &str) -> String {
    let b = s.as_bytes();
    let shape = b"dddd-dd-ddTdd:dd:ddZ";
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let hit = i + shape.len() <= b.len()
            && shape.iter().enumerate().all(|(j, c)| match c {
                b'd' => b[i + j].is_ascii_digit(),
                c => b[i + j] == *c,
            });
        if hit {
            out.push_str("TS");
            i += shape.len();
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

fn check(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("GOLDEN_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap();
    assert_eq!(actual, want, "{name}");
}

#[test]
fn json_key_order_is_stable() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&[
        "add",
        "Parent",
        "--description",
        "desc",
        "--plan",
        "the plan",
        "--criterion",
        "first",
        "--criterion",
        "second",
    ]);
    e.stdout(&[
        "add",
        "Waits",
        "--blocked-by",
        "LOCAL-1",
        "--status",
        "ready",
    ]);
    e.stdout(&["ready", "LOCAL-1"]);
    e.stdout(&["start", "LOCAL-1"]);
    e.stdout(&["check", "LOCAL-1#1", "--evidence", "ran it"]);
    e.stdout(&["comment", "add", "LOCAL-1", "a note"]);
    e.stdout(&["add", "Free", "--status", "ready"]);
    e.stdout(&["add", "Sub", "--parent", "LOCAL-3"]);
    e.stdout(&["add", "Open", "--status", "ready"]);

    check("show_detail.json", &redact(&e.stdout(&["show", "LOCAL-1"])));
    check(
        "show_blocked.json",
        &redact(&e.stdout(&["show", "LOCAL-2"])),
    );
    check(
        "show_subtasks.json",
        &redact(&e.stdout(&["show", "LOCAL-3"])),
    );
    check("list.json", &redact(&e.stdout(&["list"])));
    check("next.json", &redact(&e.stdout(&["next"])));
}

#[test]
fn show_carries_open_and_decided_decisions() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Needs answers", "--status", "ready"]);
    e.exec_batch(
        "INSERT INTO decisions (id, project_id, number, question, options, recommendation, created_at, uuid)
           VALUES (1, 1, 1, 'Which store?', '[\"sqlite\",\"files\"]', 'sqlite', '2026-01-01T00:00:00Z', 'u1');
         INSERT INTO decisions (id, project_id, number, question, status, answer, rationale,
                                decided_by, decided_at, superseded_by, created_at, uuid)
           VALUES (2, 1, 2, 'Which format?', 'decided', 'json', 'simple', 'jeff',
                   '2026-01-02T00:00:00Z', 1, '2026-01-01T00:00:00Z', 'u2');
         INSERT INTO decision_tickets (decision_id, ticket_id) VALUES (2, 1), (1, 1);",
    );
    check(
        "show_decisions.json",
        &redact(&e.stdout(&["show", "LOCAL-1"])),
    );
}

#[test]
fn show_payload_round_trips_through_typed_model() {
    for name in [
        "show_detail.json",
        "show_blocked.json",
        "show_subtasks.json",
        "show_decisions.json",
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(name);
        let raw = std::fs::read_to_string(path).unwrap();
        let raw = raw.trim_end();
        let t: scree::model::TicketDetail = serde_json::from_str(raw).unwrap();
        assert_eq!(serde_json::to_string(&t).unwrap(), raw, "{name}");
    }
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/next.json"),
    )
    .unwrap();
    let raw = raw.trim_end();
    let n: scree::model::NextResult = serde_json::from_str(raw).unwrap();
    assert_eq!(serde_json::to_string(&n).unwrap(), raw);
}

/// A diamond: D needs B and C, which both need A; E is unconnected.
fn diamond(e: &Env) {
    e.stdout(&["add", "Foundation", "--status", "ready"]);
    e.stdout(&[
        "add",
        "Left",
        "--status",
        "ready",
        "--blocked-by",
        "LOCAL-1",
    ]);
    e.stdout(&[
        "add",
        "Right",
        "--status",
        "ready",
        "--blocked-by",
        "LOCAL-1",
    ]);
    e.stdout(&[
        "add",
        "Top",
        "--status",
        "ready",
        "--blocked-by",
        "LOCAL-2",
        "--blocked-by",
        "LOCAL-3",
    ]);
    e.stdout(&["add", "Loner", "--status", "ready"]);
}

fn graph_out(e: &Env, locale: &str, args: &[&str]) -> String {
    read_out(e, "graph", locale, args)
}

fn read_out(e: &Env, command: &str, locale: &str, args: &[&str]) -> String {
    let mut a = vec![command];
    a.extend_from_slice(args);
    let out = e.run_env_at(e.path(), &[("LANG", locale)], &a);
    assert_eq!(out.status.code(), Some(0), "{a:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn graph_outputs_are_stable() {
    let e = Env::with_flags(FLAGS);
    diamond(&e);
    check(
        "graph.txt",
        &(graph_out(&e, "en_US.UTF-8", &["--text"]) + "\n"),
    );
    check(
        "graph_ascii.txt",
        &(graph_out(&e, "en_US.UTF-8", &["--text", "--ascii"]) + "\n"),
    );
    check(
        "graph.mmd",
        &(graph_out(&e, "en_US.UTF-8", &["--format", "mermaid"]) + "\n"),
    );
    check(
        "graph.json",
        &(graph_out(&e, "en_US.UTF-8", &["--json"]) + "\n"),
    );
}

/// Streams carry no timestamps, so they are pinned unredacted.
#[test]
fn streams_outputs_are_stable() {
    let e = Env::with_flags(FLAGS);
    diamond(&e);
    check(
        "streams.txt",
        &(read_out(&e, "streams", "en_US.UTF-8", &["--text"]) + "\n"),
    );
    check(
        "streams_ascii.txt",
        &(read_out(&e, "streams", "en_US.UTF-8", &["--text", "--ascii"]) + "\n"),
    );
    check(
        "streams.json",
        &(read_out(&e, "streams", "en_US.UTF-8", &["--json"]) + "\n"),
    );
}

#[test]
fn open_decision_queue_json_and_text() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Needs answers", "--status", "ready"]);
    e.stdout(&["add", "Also waits", "--status", "ready"]);
    e.exec_batch(
        "INSERT INTO decisions (id, project_id, number, question, options, recommendation, created_at, uuid)
           VALUES (1, 1, 1, 'Which store?', '[\"sqlite\",\"files\"]', 'sqlite', '2026-01-01T00:00:00Z', 'u1'),
                  (2, 1, 2, 'Which format?', '[\"json\",\"toml\"]', NULL, '2026-01-02T00:00:00Z', 'u2');
         INSERT INTO decision_tickets (decision_id, ticket_id) VALUES (1, 1), (2, 1), (2, 2);",
    );
    check(
        "decisions.json",
        &redact(&e.stdout(&["decisions", "--open"])),
    );
    check(
        "decisions.txt",
        &redact(&e.stdout(&["--text", "decisions", "--open"])),
    );
}

#[test]
fn decided_ledger_json_and_text() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Needs answers", "--status", "ready"]);
    e.stdout(&["add", "Also waits", "--status", "ready"]);
    e.exec_batch(
        "INSERT INTO decisions (id, project_id, number, question, options, created_at, status, answer, rationale, decided_by, decided_at, superseded_by, uuid)
           VALUES (1, 1, 1, 'Which store?', '[]', '2026-01-01T00:00:00Z', 'decided', 'sqlite', 'no server', 'jeff', '2026-01-03T00:00:00Z', NULL, 'u1'),
                  (2, 1, 2, 'Which format?', '[\"json\",\"toml\"]', '2026-01-01T00:00:00Z', 'decided', 'json', NULL, 'jeff', '2026-01-04T00:00:00Z', NULL, 'u2'),
                  (3, 1, 3, 'Old store?', '[]', '2026-01-01T00:00:00Z', 'decided', 'files', 'legacy', 'jeff', '2026-01-02T00:00:00Z', 1, 'u3');
         INSERT INTO decision_tickets (decision_id, ticket_id) VALUES (1, 1), (2, 1), (2, 2), (3, 2);",
    );
    check(
        "decisions_decided.json",
        &redact(&e.stdout(&["decisions", "--decided", "--include-superseded"])),
    );
    check(
        "decisions_decided.txt",
        &redact(&e.stdout(&["--text", "decisions", "--decided", "--include-superseded"])),
    );
}

/// Every field of the export format: a parent with a subtask, a done and
/// archived ticket, blockers done, open, inside and outside the file, and
/// Decisions open, decided, superseded and absent.
#[test]
fn export_format_is_stable() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Open blocker outside", "--status", "ready"]);
    e.stdout(&["add", "Done blocker outside", "--status", "ready"]);
    e.stdout(&["done", "LOCAL-2"]);
    e.stdout(&[
        "add",
        "Parent",
        "--description",
        "desc",
        "--plan",
        "the plan",
        "--criterion",
        "first",
        "--criterion",
        "second",
        "--for",
        "human",
    ]);
    e.stdout(&["add", "Finished", "--status", "ready"]);
    e.stdout(&["done", "LOCAL-4"]);
    e.stdout(&["archive", "LOCAL-4"]);
    e.stdout(&["add", "Sub", "--parent", "LOCAL-3", "--status", "ready"]);
    for blocker in ["LOCAL-4", "LOCAL-1", "LOCAL-2"] {
        e.stdout(&["dep", "add", "LOCAL-3", blocker]);
    }
    e.stdout(&["check", "LOCAL-3#1", "--evidence", "ran it"]);
    e.stdout(&["comment", "add", "LOCAL-3", "left alone"]);
    e.stdout(&["comment", "add", "LOCAL-3", "before"]);
    e.stdout(&["comment", "edit", "LOCAL-3", "2", "after"]);
    e.stdout(&["start", "LOCAL-3.1"]);
    e.stdout(&["release", "LOCAL-3.1", "--handoff", "next: finish"]);
    e.exec_batch(
        "UPDATE tickets SET uuid = 'u' || id;
         INSERT INTO ticket_commits (ticket_id, sha, branch, linked_at)
           VALUES (3, 'abc123', 'main', '2026-01-01T00:00:00Z'),
                  (3, 'def456', NULL, '2026-01-02T00:00:00Z');
         INSERT INTO decisions (id, project_id, number, question, options, recommendation, created_at, uuid)
           VALUES (1, 1, 1, 'Which store?', '[\"sqlite\",\"files\"]', 'sqlite', '2026-01-01T00:00:00Z', 'd1'),
                  (4, 1, 4, 'Unrelated?', '[]', NULL, '2026-01-01T00:00:00Z', 'd4');
         INSERT INTO decisions (id, project_id, number, question, status, answer, rationale,
                                decided_by, decided_at, superseded_by, created_at, uuid)
           VALUES (3, 1, 3, 'Which format now?', 'decided', 'json', NULL, 'jeff',
                   '2026-01-03T00:00:00Z', NULL, '2026-01-01T00:00:00Z', 'd3'),
                  (2, 1, 2, 'Which format?', 'decided', 'toml', 'simple', 'jeff',
                   '2026-01-02T00:00:00Z', 3, '2026-01-01T00:00:00Z', 'd2');
         INSERT INTO decision_tickets (decision_id, ticket_id)
           VALUES (1, 4), (1, 3), (2, 3), (3, 5), (4, 1);",
    );
    let out = redact(&e.stdout(&["export", "LOCAL-3", "LOCAL-4"]));
    check("export.json", &out);
    // The types `import` reads write back the same bytes.
    let file: scree::export::ExportFile = serde_json::from_str(out.trim_end()).unwrap();
    assert_eq!(serde_json::to_string(&file).unwrap(), out.trim_end());
}
