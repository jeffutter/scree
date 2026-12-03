//! `scree export` against real throwaway repos and worktrees. The file format
//! itself is pinned by `export_format_is_stable` in tests/golden.rs.

mod common;

use std::path::{Path, PathBuf};
use std::process::Output;

use belay_core::Category;
use belay_test::assert_error;
use common::{Env, dump, git_cmd};
use serde_json::Value;

fn env() -> Env {
    Env::with_flags(&["--session", "s1"])
}

fn git(dir: &Path, args: &[&str]) {
    let out = git_cmd(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn repo(e: &Env, name: &str) -> PathBuf {
    let dir = e.path().join("repos").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    dir
}

fn worktree(e: &Env, repo: &Path, name: &str) -> PathBuf {
    let wt = e.path().join("wts").join(name);
    std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
    git(
        repo,
        &["worktree", "add", "-q", "-b", name, wt.to_str().unwrap()],
    );
    std::fs::canonicalize(wt).unwrap()
}

fn ids(file: &Value) -> Vec<&str> {
    file["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect()
}

fn add(e: &Env, cwd: &Path, title: &str, extra: &[&str]) {
    let mut args = vec!["add", title, "--status", "ready"];
    args.extend_from_slice(extra);
    e.ok_at(cwd, &args);
}

/// A failed export: asserts the error contract and hands back stderr.
fn refused(out: Output, category: Category) -> String {
    assert_error(&out, category);
    Env::stderr(&out)
}

#[test]
fn named_ids_bring_their_subtasks_in_order_and_nothing_else() {
    let e = env();
    let repo = repo(&e, "my-app");
    add(&e, &repo, "parent", &[]);
    for title in ["done", "abandoned", "archived", "last"] {
        add(&e, &repo, title, &["--parent", "MA-1"]);
    }
    add(&e, &repo, "unrelated", &[]);
    add(&e, &repo, "second", &[]);
    e.ok_at(&repo, &["done", "MA-1.1"]);
    e.ok_at(&repo, &["abandon", "MA-1.2", "no"]);
    e.ok_at(&repo, &["archive", "MA-1.3"]);
    e.ok_at(&repo, &["reorder", "MA-1.4", "--before", "MA-1.3"]);
    e.ok_at(&repo, &["reorder", "MA-3", "--before", "MA-1"]);

    let expected = ["MA-3", "MA-1", "MA-1.1", "MA-1.2", "MA-1.4", "MA-1.3"];
    let file = e.ok_at(&repo, &["export", "MA-1", "MA-3"]);
    assert_eq!(file["format_version"], 1);
    assert_eq!(ids(&file), expected);
    // Every subtask points at its parent, which precedes it.
    let parent = &file["tickets"][1]["uuid"];
    for t in &file["tickets"].as_array().unwrap()[2..] {
        assert_eq!(&t["parent"], parent);
    }
    // Repeats and a subtask named beside its parent change nothing; ids work
    // from any directory, in either case.
    let again = e.ok(&["export", "ma-1.2", "MA-3", "MA-1", "MA-1", "MA-3"]);
    assert_eq!(again, file);
    // --project does not narrow named ids.
    let other = e.path().join("repos").join("elsewhere");
    let with_project = e.ok(&[
        "--project",
        other.to_str().unwrap(),
        "export",
        "MA-1",
        "MA-3",
    ]);
    assert_eq!(with_project, file);
}

#[test]
fn a_promoted_ticket_with_a_dotted_id_exports_alone() {
    let e = env();
    add(&e, e.path(), "parent", &[]);
    add(&e, e.path(), "child", &["--parent", "LOCAL-1"]);
    e.ok(&["edit", "LOCAL-1.1", "--no-parent"]);
    let file = e.ok(&["export", "LOCAL-1.1"]);
    assert_eq!(ids(&file), ["LOCAL-1.1"]);
    assert!(file["tickets"][0]["parent"].is_null());
}

#[test]
fn all_covers_every_status_and_worktree_of_one_project() {
    let e = env();
    let repo = repo(&e, "my-app");
    let other = self::repo(&e, "other-thing");
    let wt = worktree(&e, &repo, "feat");
    add(&e, &other, "another project", &[]);
    e.ok_at(&repo, &["add", "draft"]);
    for title in ["ready", "active", "done", "abandoned", "archived"] {
        add(&e, &repo, title, &[]);
    }
    add(&e, &wt, "in a worktree", &[]);
    e.ok_at(&repo, &["start", "MA-3"]);
    e.ok_at(&repo, &["done", "MA-4"]);
    e.ok_at(&repo, &["abandon", "MA-5", "no"]);
    e.ok_at(&repo, &["archive", "MA-6"]);

    let file = e.ok_at(&wt, &["export", "--all"]);
    let mut got = ids(&file);
    got.sort_unstable();
    assert_eq!(
        got,
        ["MA-1", "MA-2", "MA-3", "MA-4", "MA-5", "MA-6", "MA-7"]
    );
    let mut statuses: Vec<&str> = file["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["status"].as_str().unwrap())
        .collect();
    statuses.sort_unstable();
    statuses.dedup();
    assert_eq!(statuses, ["abandoned", "active", "done", "draft", "ready"]);
    assert_eq!(e.ok_at(&repo, &["export", "--all"]), file);
    assert_eq!(
        e.ok(&["--project", repo.to_str().unwrap(), "export", "--all"]),
        file
    );
}

#[test]
fn all_outside_a_repo_is_local_and_an_unseen_repo_is_not_found() {
    let e = env();
    add(&e, e.path(), "unscoped", &[]);
    assert_eq!(ids(&e.ok(&["export", "--all"])), ["LOCAL-1"]);
    let unseen = repo(&e, "unseen");
    let args = ["export", "--all"];
    refused(e.run_at(&unseen, &args), Category::NotFound);
    let args = ["--project", unseen.to_str().unwrap(), "export", "--all"];
    refused(e.run(&args), Category::NotFound);
}

#[test]
fn refusals_write_nothing_to_stdout() {
    let e = env();
    let repo = repo(&e, "my-app");
    let other = self::repo(&e, "other-thing");
    add(&e, &repo, "parent", &[]);
    add(&e, &repo, "child", &["--parent", "MA-1"]);
    add(&e, &repo, "second", &[]);
    add(&e, &other, "elsewhere", &[]);

    let cases: &[(&[&str], Category, &str)] = &[
        (
            &["export", "MA-1.1"],
            Category::Refused,
            "MA-1.1 is a subtask; export its parent MA-1",
        ),
        (
            &["export", "MA-2", "MA-1.1"],
            Category::Refused,
            "export its parent MA-1",
        ),
        (
            &["export", "MA-1", "OT-1"],
            Category::Refused,
            "different Projects",
        ),
        (&["export", "MA-99"], Category::NotFound, "MA-99"),
        (&["export", "MA-1", "MA-99"], Category::NotFound, "MA-99"),
        // An unknown id is reported even beside a lone subtask.
        (&["export", "MA-1.1", "MA-99"], Category::NotFound, "MA-99"),
        (&["export", "7"], Category::Usage, "not a ticket id"),
        (&["export"], Category::Usage, ""),
        (&["export", "MA-1", "--all"], Category::Usage, ""),
        (&["export", "--all", "--all-worktrees"], Category::Usage, ""),
    ];
    for (args, category, message) in cases {
        let stderr = refused(e.run_at(&repo, args), *category);
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }

    // --text mode renders the error as plain text, not a JSON body, so
    // assert_error does not apply; take the number from the table.
    let out = e.run_at(&repo, &["--text", "export", "MA-1"]);
    assert_eq!(out.status.code(), Some(Category::Usage.exit().into()));
    assert!(out.stdout.is_empty());
    assert!(Env::stderr(&out).contains("JSON"));
}

#[test]
fn an_explicit_text_format_is_refused_but_a_piped_export_still_works() {
    let e = env();
    add(&e, e.path(), "t", &[]);
    // SCREE_FORMAT=text is an explicit variable: refused.
    // Text mode renders the error as plain text, not a JSON body, so
    // assert_error does not apply; take the number from the table.
    let out = e.run_env_at(
        e.path(),
        &[("SCREE_FORMAT", "text")],
        &["export", "LOCAL-1"],
    );
    assert_eq!(out.status.code(), Some(Category::Usage.exit().into()));
    assert!(out.stdout.is_empty());
    assert!(Env::stderr(&out).contains("JSON"));
    // A human role with no format env: default NotTerminal → Json, works fine.
    let out = e.run_env_at(e.path(), &[("SCREE_ROLE", "human")], &["export", "LOCAL-1"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let file: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ids(&file), ["LOCAL-1"]);
    // No env at all: default NotTerminal → Json, also works.
    let out = e.run_at(e.path(), &["export", "LOCAL-1"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let file: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ids(&file), ["LOCAL-1"]);
}

#[test]
fn export_writes_compact_json_ending_in_one_newline() {
    let e = env();
    add(&e, e.path(), "t", &[]);
    let out = e.run_at(e.path(), &["export", "LOCAL-1"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    // Must end in exactly one newline.
    assert!(
        out.stdout.ends_with(b"\n"),
        "must end with newline: {:?}",
        out.stdout
    );
    assert!(
        !out.stdout.ends_with(b"\n\n"),
        "must not end with two newlines"
    );
    // Everything before the trailing newline must be valid JSON.
    let body = &out.stdout[..out.stdout.len() - 1];
    let file: Value = serde_json::from_slice(body).expect("stdout body must be valid JSON");
    assert_eq!(ids(&file), ["LOCAL-1"]);
}

#[test]
fn export_changes_nothing_and_does_not_sweep() {
    let e = env();
    let repo = repo(&e, "my-app");
    let wt = worktree(&e, &repo, "feat");
    add(&e, &repo, "root", &[]);
    add(&e, &wt, "orphan", &["--criterion", "c"]);
    e.ok_at(&wt, &["start", "MA-2"]);
    e.ok_at(&wt, &["comment", "add", "MA-2", "note"]);
    e.ok_at(&wt, &["decision", "add", "MA-2", "Which?"]);
    git(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );

    let before = dump(&e.db());
    for args in [&["export", "--all"][..], &["export", "MA-2"][..]] {
        let out = e.run_at(&repo, args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let file: Value = serde_json::from_slice(&out.stdout).unwrap();
        let orphan = file["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "MA-2")
            .unwrap();
        assert_eq!(orphan["status"], "active");
        assert!(orphan["archived_at"].is_null());
    }
    assert_eq!(dump(&e.db()), before);
}
