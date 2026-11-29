//! `scree streams`: read-only proof, determinism, agent packing and active
//! anchoring, through the real binary.

mod common;

use common::Env;
use serde_json::Value;

const FLAGS: &[&str] = &["--role", "agent"];

/// A snapshot of everything `streams` must not touch: status and position per
/// ticket, and the whole dependency table.
fn state(e: &Env) -> String {
    let conn = rusqlite::Connection::open(e.db()).unwrap();
    let mut dump = String::new();
    let mut stmt = conn
        .prepare("SELECT id, status, position FROM tickets ORDER BY id")
        .unwrap();
    for row in stmt
        .query_map([], |r| {
            Ok(format!(
                "{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?
            ))
        })
        .unwrap()
        .flatten()
    {
        dump.push_str(&row);
        dump.push('\n');
    }
    let mut stmt = conn
        .prepare(
            "SELECT t.id, d.blocked_by_id FROM dependencies d
             JOIN tickets t ON t.id = d.ticket_id ORDER BY 1, 2",
        )
        .unwrap();
    for row in stmt
        .query_map([], |r| {
            Ok(format!("{}<-{}", r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })
        .unwrap()
        .flatten()
    {
        dump.push_str(&row);
        dump.push('\n');
    }
    dump
}

fn batches(v: &Value) -> Vec<Vec<String>> {
    v["streams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            s["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

/// The diamond plus a loner: LOCAL-1 blocks 2 and 3; LOCAL-4 needs both;
/// LOCAL-5 is unconnected.
fn diamond_and_loner(e: &Env) {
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

#[test]
fn running_the_command_changes_nothing() {
    let e = Env::with_flags(FLAGS);
    diamond_and_loner(&e);
    let before = state(&e);
    e.ok(&["streams", "--json"]);
    assert_eq!(state(&e), before);
}

#[test]
fn two_runs_on_an_unchanged_database_are_identical() {
    let e = Env::with_flags(FLAGS);
    diamond_and_loner(&e);
    let first = e.stdout(&["streams", "--json"]);
    let second = e.stdout(&["streams", "--json"]);
    assert_eq!(first, second);
    let text = e.stdout(&["streams", "--text"]);
    assert_eq!(text, e.stdout(&["streams", "--text"]), "text too");
}

#[test]
fn agents_n_covers_every_unfinished_ticket_once_in_order() {
    let e = Env::with_flags(FLAGS);
    diamond_and_loner(&e);
    for k in 1..=3 {
        let v = e.ok(&["streams", "--json", "--agents", &k.to_string()]);
        let bs = batches(&v);
        assert!(bs.len() <= k, "k={k}: {bs:?}");
        let all: Vec<&String> = bs.iter().flatten().collect();
        assert_eq!(all.len(), 5, "k={k}: {bs:?}");
        let mut sorted = all.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 5, "k={k}: each ticket once: {bs:?}");
        // Every dependency is either respected within its batch or stalled.
        let pos = |id: &str| {
            bs.iter()
                .enumerate()
                .find_map(|(bi, ids)| ids.iter().position(|x| x == id).map(|pi| (bi, pi)))
        };
        for (blocker, blocked) in [
            ("LOCAL-1", "LOCAL-2"),
            ("LOCAL-1", "LOCAL-3"),
            ("LOCAL-2", "LOCAL-4"),
            ("LOCAL-3", "LOCAL-4"),
        ] {
            let (a, b) = (pos(blocker).unwrap(), pos(blocked).unwrap());
            if a.0 == b.0 {
                assert!(a.1 < b.1, "k={k}: {blocker} must precede {blocked}: {bs:?}");
            } else {
                let stall = v["stalls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["blocker"] == blocker && s["blocked"] == blocked);
                assert!(stall, "k={k}: cross-batch edge missing from stalls");
            }
        }
    }
}

#[test]
fn an_active_ticket_keeps_its_batch_across_runs() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Upstream", "--status", "ready"]);
    e.stdout(&["start", "LOCAL-1"]);
    e.stdout(&["done", "LOCAL-1"]);
    e.stdout(&[
        "add",
        "Claimed",
        "--status",
        "ready",
        "--blocked-by",
        "LOCAL-1",
    ]);
    e.stdout(&["add", "Free", "--status", "ready"]);
    // Another caller holds LOCAL-2 (its only blocker is already done).
    e.stdout(&["start", "LOCAL-2", "--author", "other", "--session", "s2"]);
    let first = e.ok(&["streams", "--json"]);
    let second = e.ok(&["streams", "--json"]);
    let batch_of = |v: &Value, id: &str| -> usize {
        v["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["items"].as_array().unwrap().iter().any(|i| i["id"] == id))
            .map(|s| s["batch"].as_u64().unwrap() as usize)
            .expect("ticket listed")
    };
    assert_eq!(batch_of(&first, "LOCAL-2"), batch_of(&second, "LOCAL-2"));
    // It is anchored: nothing is scheduled before it in its own stream.
    for bs in batches(&first) {
        if bs.contains(&"LOCAL-2".to_string()) {
            assert_eq!(bs[0], "LOCAL-2", "{bs:?}");
        }
    }
    // And the plan lists every unfinished ticket exactly once.
    let mut all: Vec<String> = batches(&first).into_iter().flatten().collect();
    all.sort();
    assert_eq!(all, ["LOCAL-2", "LOCAL-3"]);
}

#[test]
fn agents_one_does_not_schedule_unrelated_work_before_an_active_ticket() {
    // SCR-45 regression: with --agents 1, an unconnected ticket must not land
    // ahead of an active ticket in the merged bin.
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Foundation", "--status", "ready"]); // LOCAL-1
    e.stdout(&["add", "Unrelated", "--status", "ready"]); // LOCAL-2
    e.stdout(&[
        "add",
        "Needs Foundation",
        "--status",
        "ready",
        "--blocked-by",
        "LOCAL-1",
    ]); // LOCAL-3
    e.stdout(&["add", "Active work", "--status", "ready"]); // LOCAL-4
    e.stdout(&[
        "start",
        "LOCAL-4",
        "--author",
        "agent",
        "--session",
        "running-agent",
    ]);
    e.stdout(&["dep", "add", "LOCAL-4", "LOCAL-3"]); // race: dep added after claim

    let v = e.ok(&["streams", "--json", "--agents", "1"]);
    let bs = batches(&v);
    assert_eq!(bs.len(), 1, "expected one batch: {bs:?}");
    let order = &bs[0];
    // LOCAL-4 is active; everything before it must transitively block it.
    let pos_active = order
        .iter()
        .position(|id| id == "LOCAL-4")
        .expect("LOCAL-4 listed");
    // LOCAL-2 (unrelated) must come after LOCAL-4.
    let pos_unrelated = order
        .iter()
        .position(|id| id == "LOCAL-2")
        .expect("LOCAL-2 listed");
    assert!(
        pos_unrelated > pos_active,
        "unrelated LOCAL-2 must not precede active LOCAL-4: {order:?}"
    );
    // LOCAL-1 and LOCAL-3 transitively block LOCAL-4 so they may precede it.
    let pos_1 = order.iter().position(|id| id == "LOCAL-1").unwrap();
    let pos_3 = order.iter().position(|id| id == "LOCAL-3").unwrap();
    assert!(pos_1 < pos_3, "LOCAL-1 blocks LOCAL-3: {order:?}");
    assert!(pos_3 < pos_active, "LOCAL-3 blocks LOCAL-4: {order:?}");
}

#[test]
fn agents_zero_is_a_usage_error() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "One", "--status", "ready"]);
    assert_eq!(e.code(&["streams", "--agents", "0"]), 2);
}

#[test]
fn spans_the_whole_project_not_just_the_current_worktree() {
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Here", "--status", "ready"]);
    // A ticket elsewhere in the Project still shows up because streams always
    // plans across Worktrees. Outside a repo everything shares one Worktree,
    // so scope here is the Project itself; graph with the same flag agrees.
    let g = e.ok(&["graph", "--json", "--all-worktrees"]);
    let s = e.ok(&["streams", "--json"]);
    let g_ids: Vec<String> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let s_ids: Vec<String> = batches(&s).into_iter().flatten().collect();
    assert_eq!(g_ids, s_ids);
}

#[test]
fn claim_commands_all_succeed_when_pasted_in_order() {
    // Regression pin for SCR-44: every `scree` line printed under "claim
    // commands" must exit 0 when run sequentially in the same env.
    let e = Env::with_flags(FLAGS);
    // A draft ticket (the `scree add` default) and a ready ticket.
    e.stdout(&["add", "Draft idea nobody promoted"]);
    e.stdout(&["add", "Ready work", "--status", "ready"]);

    let text = e.stdout(&["streams", "--text"]);

    // Extract lines that start with "scree " (skip comments and blank lines).
    let commands: Vec<Vec<&str>> = text
        .lines()
        .filter(|l| l.starts_with("scree "))
        .map(|l| l.split_whitespace().skip(1).collect())
        .collect();

    assert!(!commands.is_empty(), "no scree commands found:\n{text}");

    // Run each command in order; all must succeed.
    for args in &commands {
        let code = e.code(args);
        assert_eq!(code, 0, "command failed: scree {args:?}\ntext was:\n{text}");
    }
}

#[test]
fn claim_commands_skip_active_tickets() {
    // An already-active ticket emits a comment, not a command.
    let e = Env::with_flags(FLAGS);
    e.stdout(&["add", "Held by another", "--status", "ready"]);
    e.stdout(&["start", "LOCAL-1", "--author", "other", "--session", "s2"]);
    e.stdout(&["add", "Free to claim", "--status", "ready"]);

    let text = e.stdout(&["streams", "--text"]);

    // LOCAL-1 is active so should appear as a comment, not a command.
    assert!(
        text.contains("# LOCAL-1 already active"),
        "expected comment for active ticket:\n{text}"
    );
    assert!(
        !text.contains("scree start LOCAL-1"),
        "active ticket should not have a start command:\n{text}"
    );

    // Every printed command still succeeds.
    let commands: Vec<Vec<&str>> = text
        .lines()
        .filter(|l| l.starts_with("scree "))
        .map(|l| l.split_whitespace().skip(1).collect())
        .collect();

    for args in &commands {
        let code = e.code(args);
        assert_eq!(code, 0, "command failed: scree {args:?}\ntext was:\n{text}");
    }
}
