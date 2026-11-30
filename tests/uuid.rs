//! The UUIDv7 identity of tickets and Decisions: assigned on every creation
//! path and never changed. No command prints it, so it is read from the database.

mod common;

use common::{Env, git_cmd};
use uuid::Uuid;

fn uuid_of(e: &Env, query: &str) -> Uuid {
    let text: String = e.sql(query, |r| r.get(0));
    let uuid = Uuid::parse_str(&text).unwrap();
    assert_eq!(uuid.get_version_num(), 7, "{text}");
    assert_eq!(uuid.to_string(), text, "hyphenated lowercase");
    uuid
}

fn ticket(e: &Env, title: &str) -> Uuid {
    uuid_of(
        e,
        &format!("SELECT uuid FROM tickets WHERE title = '{title}'"),
    )
}

#[test]
fn every_creation_path_assigns_a_distinct_uuid() {
    let e = Env::new();
    e.ok(&["add", "top"]);
    e.ok(&["add", "sub", "--parent", "LOCAL-1"]);
    e.ok(&["decision", "add", "LOCAL-1", "Which store?"]);
    e.ok(&["decision", "add", "LOCAL-1", "Which format?"]);

    let decision = |n: i64| {
        uuid_of(
            &e,
            &format!("SELECT uuid FROM decisions WHERE number = {n}"),
        )
    };
    let all = [
        ticket(&e, "top"),
        ticket(&e, "sub"),
        decision(1),
        decision(2),
    ];
    let distinct: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(distinct.len(), all.len());
}

#[test]
fn uuid_survives_edit_reparent_and_move() {
    let e = Env::new();
    let repo = e.path().join("repo");
    let wt = e.path().join("wt");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "init"],
        &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
    ] {
        let status = git_cmd(&repo).args(args).status().unwrap();
        assert!(status.success(), "git {args:?}");
    }
    let run = |args: &[&str]| e.ok_at(&repo, args);
    run(&["add", "parent", "--key", "SCR"]);
    run(&["add", "child"]);
    let before = [ticket(&e, "parent"), ticket(&e, "child")];

    run(&["edit", "SCR-2", "--title", "renamed"]);
    assert_eq!(ticket(&e, "renamed"), before[1]);
    run(&["edit", "SCR-2", "--parent", "SCR-1"]);
    assert_eq!(ticket(&e, "renamed"), before[1]);
    run(&["move", "SCR-1", "--worktree", wt.to_str().unwrap()]);
    assert_eq!(
        [ticket(&e, "parent"), ticket(&e, "renamed")],
        before,
        "move rewrites the whole tree"
    );
    run(&["edit", "SCR-2", "--no-parent"]);
    assert_eq!(ticket(&e, "renamed"), before[1]);
}
