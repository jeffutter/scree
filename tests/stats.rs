//! `next`'s `has_plan` and `criteria_count`, and `scree stats`.

mod common;

use common::Env;
use serde_json::{Value, json};

fn add(e: &Env, title: &str, extra: &[&str]) -> String {
    let mut a = vec!["--role", "human", "add", title];
    a.extend_from_slice(extra);
    e.ok(&a)["id"].as_str().unwrap().to_string()
}

fn ticket<'a>(next: &'a Value, id: &str) -> &'a Value {
    next["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {next}"))
}

#[test]
fn next_reports_plan_and_criteria_count() {
    let e = Env::new();
    let planned = add(
        &e,
        "planned",
        &[
            "--status",
            "ready",
            "--plan",
            "1. do it",
            "--criterion",
            "a",
            "--criterion",
            "b",
            "--criterion",
            "c",
        ],
    );
    let bare = add(&e, "bare", &["--status", "ready"]);
    // Checked criteria count too.
    e.ok(&["check", &format!("{planned}#1")]);

    let next = e.ok(&["--role", "agent", "next", "--limit", "8"]);
    let p = ticket(&next, &planned);
    assert_eq!(p["has_plan"], true);
    assert_eq!(p["criteria_count"], 3);
    assert_eq!(p["criteria"], json!({"checked": 1, "total": 3}));
    let b = ticket(&next, &bare);
    assert_eq!(b["has_plan"], false);
    assert_eq!(b["criteria_count"], 0);

    // A plan of white space alone is no plan.
    e.ok(&["edit", &bare, "--plan", " \n\t "]);
    let next = e.ok(&["--role", "agent", "next", "--limit", "8"]);
    assert_eq!(ticket(&next, &bare)["has_plan"], false);
}

#[test]
fn stats_counts_every_status_and_lists_active_ids() {
    let e = Env::new();
    add(&e, "draft", &[]);
    add(&e, "ready", &["--status", "ready"]);
    let active = add(&e, "active", &["--status", "ready"]);
    let done = add(&e, "done", &["--status", "ready"]);
    let abandoned = add(&e, "abandoned", &[]);
    let archived = add(&e, "archived", &[]);
    e.ok(&["--role", "agent", "start", &active]);
    e.ok(&["--role", "agent", "start", &done]);
    e.ok(&["--role", "agent", "done", &done]);
    e.ok(&["abandon", &abandoned, "not needed"]);
    e.ok(&["archive", &archived]);

    let stats = e.ok(&["--role", "agent", "stats"]);
    assert_eq!(
        stats,
        json!({
            "abandoned": 1,
            "active": [active],
            "blocked_pending": 0,
            "done": 1,
            "draft": 1,
            "human_pending": 0,
            "ready": 1,
        })
    );
    // Archived tickets count only on request, as in `list`.
    let stats = e.ok(&["--role", "agent", "stats", "--archived"]);
    assert_eq!(stats["draft"], 2);
}

#[test]
fn stats_is_not_capped() {
    let e = Env::new();
    // One more than list's default limit of 50.
    for i in 0..51 {
        add(&e, &format!("t{i}"), &["--status", "ready"]);
    }
    let listed = e.ok(&["list", "--status", "ready"])["tickets"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(listed, 50, "list is capped");
    assert_eq!(e.ok(&["stats"])["ready"], 51);
}

/// `stats` gives `human_pending` and `blocked_pending` from the same code as
/// `next`, so both agree whenever `next` reports them.
#[test]
fn stats_pending_counts_match_next() {
    let e = Env::new();
    add(&e, "for a human", &["--status", "ready", "--for", "human"]);
    let blocker = add(&e, "blocker", &[]);
    add(
        &e,
        "waits",
        &["--status", "ready", "--blocked-by", &blocker],
    );

    let next = e.ok(&["--role", "agent", "next"]);
    assert_eq!(next["tickets"], json!([]));
    assert_eq!(next["human_pending"], 1);
    assert_eq!(next["blocked_pending"], 1);
    let stats = e.ok(&["--role", "agent", "stats"]);
    assert_eq!(stats["human_pending"], next["human_pending"]);
    assert_eq!(stats["blocked_pending"], next["blocked_pending"]);

    // A human caller is shown human tickets, so none are held back from it.
    let next = e.ok(&["--role", "human", "next"]);
    let stats = e.ok(&["--role", "human", "stats"]);
    assert_eq!(stats["human_pending"], next["human_pending"]);
    assert_eq!(stats["human_pending"], 0);

    // With an Available ticket `next` omits blocked_pending; stats still counts it.
    add(&e, "free", &["--status", "ready"]);
    let next = e.ok(&["--role", "agent", "next"]);
    assert!(next.get("blocked_pending").is_none());
    let stats = e.ok(&["--role", "agent", "stats"]);
    assert_eq!(stats["human_pending"], next["human_pending"]);
    assert_eq!(stats["blocked_pending"], 1);
}
