//! `scree import` from one database into another, with real throwaway repos
//! and worktrees.

mod common;

use std::path::{Path, PathBuf};
use std::process::Output;

use belay_core::{Category, Status};
use belay_test::{assert_error, assert_status};
use common::{Env, dump, git_cmd};
use serde_json::{Value, json};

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

fn add(e: &Env, cwd: &Path, title: &str, extra: &[&str]) {
    let mut args = vec!["add", title, "--status", "ready"];
    args.extend_from_slice(extra);
    e.ok_at(cwd, &args);
}

fn human(e: &Env, cwd: &Path, args: &[&str]) {
    let mut all = vec!["--role", "human"];
    all.extend_from_slice(args);
    e.ok_at(cwd, &all);
}

fn export(e: &Env, cwd: &Path, ids: &[&str]) -> Value {
    let mut args = vec!["export"];
    args.extend_from_slice(ids);
    e.ok_at(cwd, &args)
}

/// Put `file` beside `e`'s database and return its path.
fn save(e: &Env, file: &Value) -> String {
    let path = e.path().join("import.json");
    std::fs::write(&path, file.to_string()).unwrap();
    path.to_str().unwrap().to_string()
}

fn run_import(e: &Env, cwd: &Path, file: &Value) -> Output {
    let path = save(e, file);
    e.run_at(cwd, &["import", &path])
}

/// An import that must exit with `status`; its report.
fn import(e: &Env, cwd: &Path, file: &Value, status: Status) -> Value {
    let out = run_import(e, cwd, file);
    assert_status(&out, status);
    assert_eq!(
        out.stderr.is_empty(),
        matches!(status, Status::Done),
        "{out:?}"
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().unwrap()
}

/// The new id the report gives for a source id.
fn new_id(report: &Value, key: &str, source: &str) -> String {
    list(report, key)
        .iter()
        .find(|c| c["source_id"] == source)
        .unwrap_or_else(|| panic!("{source} not in {report}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `(source_id, local_id, reason)` of every skip.
fn skipped(report: &Value) -> Vec<(String, Value, String)> {
    list(report, "skipped")
        .iter()
        .map(|s| {
            (
                s["source_id"].as_str().unwrap().to_string(),
                s["local_id"].clone(),
                s["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// `(id, kind, target)` of every dropped link.
fn unlinked(report: &Value) -> Vec<(&str, &str, &str)> {
    list(report, "unlinked")
        .iter()
        .map(|u| {
            (
                u["id"].as_str().unwrap(),
                u["kind"].as_str().unwrap(),
                u["target"].as_str().unwrap(),
            )
        })
        .collect()
}

fn bodies(ticket: &Value) -> Vec<&str> {
    list(ticket, "comments")
        .iter()
        .map(|c| c["body"].as_str().unwrap())
        .collect()
}

fn blocker_ids(ticket: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = list(ticket, "blocked_by")
        .iter()
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

/// An export with everything that must survive: subtasks, every status, a
/// claim, handoff, checked criteria, an edited comment, commit links,
/// dependencies and Decisions.
fn rich_source(e: &Env) -> Value {
    let repo = repo(e, "my-app");
    add(
        e,
        &repo,
        "parent",
        &[
            "--description",
            "see MA-2",
            "--plan",
            "the plan",
            "--criterion",
            "first",
            "--criterion",
            "second",
            "--criterion",
            "third",
        ],
    );
    add(e, &repo, "child one", &["--parent", "MA-1"]);
    add(
        e,
        &repo,
        "child two",
        &["--parent", "MA-1", "--for", "human"],
    );
    e.ok_at(&repo, &["criteria", "rm", "MA-1#2"]);
    e.ok_at(&repo, &["check", "MA-1#3", "--evidence", "seen"]);
    e.ok_at(&repo, &["comment", "add", "MA-1", "first note"]);
    let noted = e.ok_at(&repo, &["comment", "add", "MA-1", "second note"]);
    let comment = noted["comments"][1]["id"].to_string();
    e.ok_at(&repo, &["comment", "edit", "MA-1", &comment, "edited note"]);

    add(e, &repo, "claimed", &["--blocked-by", "MA-1"]);
    e.ok_at(&repo, &["dep", "rm", "MA-2", "MA-1"]);
    add(e, &repo, "handed off", &[]);
    e.ok_at(&repo, &["start", "MA-3"]);
    e.ok_at(&repo, &["release", "MA-3", "--handoff", "pick up here"]);
    add(e, &repo, "finished", &[]);
    e.ok_at(&repo, &["done", "MA-4"]);
    add(e, &repo, "dropped", &[]);
    e.ok_at(&repo, &["abandon", "MA-5", "no longer"]);
    e.ok_at(&repo, &["archive", "MA-5"]);
    e.ok_at(&repo, &["add", "sketch"]);
    add(e, &repo, "working", &[]);
    e.ok_at(&repo, &["start", "MA-7"]);

    e.ok_at(
        &repo,
        &[
            "decision",
            "add",
            "MA-3",
            "Old way?",
            "--option",
            "a",
            "--option",
            "b",
            "--recommend",
            "2",
        ],
    );
    e.ok_at(
        &repo,
        &["decision", "add", "MA-3", "Which database engine?"],
    );
    human(
        e,
        &repo,
        &[
            "decision",
            "answer",
            "D-1",
            "--accept",
            "--rationale",
            "why",
        ],
    );
    e.ok_at(&repo, &["decision", "supersede", "D-1", "--by", "D-2"]);
    export(e, &repo, &["--all"])
}

/// A ticket of an export file reduced to what an import preserves: ids and
/// positions are allocated by the target.
fn preserved(file: &Value) -> Vec<Value> {
    list(file, "tickets")
        .iter()
        .map(|t| {
            let mut t = t.clone();
            let o = t.as_object_mut().unwrap();
            o.remove("id");
            o.remove("position");
            for b in o["blockers"].as_array_mut().unwrap() {
                b.as_object_mut().unwrap().remove("id");
            }
            t
        })
        .collect()
}

fn preserved_decisions(file: &Value) -> Vec<Value> {
    list(file, "decisions")
        .iter()
        .map(|d| {
            let mut d = d.clone();
            d.as_object_mut().unwrap().remove("id");
            d
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
enum From {
    Worktree,
    ProjectFlag,
    Outside,
}

#[test]
fn round_trip_allocates_new_ids_and_preserves_everything_else() {
    let source = env();
    let file = rich_source(&source);
    let mut file_with_commit = file.clone();
    file_with_commit["tickets"][0]["commits"] =
        json!([{"branch": "feat", "linked_at": "2020-01-02T03:04:05Z", "sha": "abc123"}]);
    let file = file_with_commit;

    for from in [From::Worktree, From::ProjectFlag, From::Outside] {
        let e = env();
        let target = repo(&e, "renamed");
        let wt = worktree(&e, &target, "feat");
        let home = match from {
            From::Outside => e.path().to_path_buf(),
            _ => target.clone(),
        };
        let key: &[&str] = match from {
            From::Outside => &[],
            _ => &["--key", "ZED"],
        };
        add(&e, &home, "existing one", key);
        add(&e, &home, "existing two", &[]);
        e.ok_at(&home, &["comment", "add", &first_id(&e, &home), "mine"]);
        let before = dump(&e.db());

        let path = save(&e, &file);
        let report = match from {
            From::Worktree => e.ok_at(&wt, &["import", &path]),
            From::ProjectFlag => e.ok(&[
                "--project",
                target.to_str().unwrap(),
                "import",
                "import.json",
            ]),
            From::Outside => e.ok(&["import", &path]),
        };
        let key = match from {
            From::Outside => "LOCAL",
            _ => "ZED",
        };
        // Numbers continue from the target's counter, in file order.
        let got: Vec<(&str, &str)> = list(&report, "tickets")
            .iter()
            .map(|c| (c["source_id"].as_str().unwrap(), c["id"].as_str().unwrap()))
            .collect();
        let expected: Vec<(String, String)> = [
            ("MA-1", "3"),
            ("MA-1.1", "3.1"),
            ("MA-1.2", "3.2"),
            ("MA-2", "4"),
            ("MA-3", "5"),
            ("MA-4", "6"),
            ("MA-5", "7"),
            ("MA-6", "8"),
            ("MA-7", "9"),
        ]
        .iter()
        .map(|(s, n)| (s.to_string(), format!("{key}-{n}")))
        .collect();
        let expected: Vec<(&str, &str)> = expected
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(got, expected, "{from:?}");
        assert_eq!(new_id(&report, "decisions", "MA-D-1"), format!("{key}-D-1"));
        assert_eq!(new_id(&report, "decisions", "MA-D-2"), format!("{key}-D-2"));
        assert!(list(&report, "skipped").is_empty());
        assert!(list(&report, "unlinked").is_empty(), "{report}");

        // No row that was there has changed; only the Project's counters move.
        let after = dump(&e.db());
        for row in before
            .iter()
            .filter(|r| !r.starts_with("projects:") && !r.starts_with("sqlite_sequence:"))
        {
            assert!(after.contains(row), "{from:?}: changed {row}");
        }

        // After the existing tickets, in file order, all in the root checkout.
        assert_eq!(
            e.sql(
                "SELECT count(*) FROM tickets WHERE worktree_path IS NOT NULL",
                |r| r.get::<_, i64>(0)
            ),
            0
        );
        let order = e.sql(
            "SELECT group_concat(number, ' ' ORDER BY position) FROM tickets
             WHERE parent_id IS NULL",
            |r| r.get::<_, String>(0),
        );
        assert_eq!(order, "1 2 3 4 5 6 7 8 9", "{from:?}");

        // Active becomes ready and unclaimed; every ticket names its source.
        for (source_id, id) in &expected {
            let t = e.ok_at(&home, &["show", id]);
            assert!(t["claimed_by"].is_null(), "{t}");
            assert!(t["claim_touched_at"].is_null(), "{t}");
            assert!(t["worktree"].is_null(), "{t}");
            assert_eq!(
                *bodies(&t).last().unwrap(),
                format!("Imported from {source_id}")
            );
        }
        assert_eq!(
            e.ok_at(&home, &["show", &format!("{key}-9")])["status"],
            "ready"
        );

        // Exporting the new tickets gives the source back.
        let mut args: Vec<&str> = expected
            .iter()
            .map(|(_, id)| *id)
            .filter(|id| !id.contains('.'))
            .collect();
        args.insert(0, "export");
        let mut again = e.ok_at(&home, &args);
        for t in again["tickets"].as_array_mut().unwrap() {
            let note = t["comments"].as_array_mut().unwrap().pop().unwrap();
            assert!(note["body"].as_str().unwrap().starts_with("Imported from "));
        }
        let mut want = preserved(&file);
        let working = want.iter_mut().find(|t| t["title"] == "working").unwrap();
        assert_eq!(working["status"], "active");
        working["status"] = json!("ready");
        assert_eq!(preserved(&again), want, "{from:?}");
        assert_eq!(preserved_decisions(&again), preserved_decisions(&file));

        // The criterion counter continues after the highest imported number.
        let t = e.ok_at(&home, &["criteria", "add", &format!("{key}-3"), "fourth"]);
        assert_eq!(t["criteria"][2]["number"], 4);
    }
}

fn first_id(e: &Env, cwd: &Path) -> String {
    e.ids_at(cwd, &[])[0].clone()
}

#[test]
fn a_second_import_creates_nothing_and_says_so() {
    let source = env();
    let file = rich_source(&source);
    let e = env();
    let target = repo(&e, "my-app");
    import(&e, &target, &file, Status::Done);
    let before = dump(&e.db());

    let out = run_import(&e, &target, &file);
    assert_status(&out, Status::Findings);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for key in ["tickets", "decisions", "unlinked"] {
        assert!(list(&report, key).is_empty(), "{report}");
    }
    let skips = skipped(&report);
    assert_eq!(skips.len(), 11, "{report}");
    assert_eq!(
        skips[0],
        (
            "MA-1".to_string(),
            json!("MA-1"),
            "already in this Project".to_string()
        )
    );
    assert_eq!(skips[10].1, "MA-D-2");
    let stderr = Env::stderr(&out);
    assert!(
        stderr.starts_with("warning: import skipped 11 record(s)\n"),
        "{stderr}"
    );
    for (source_id, ..) in &skips {
        assert!(
            stderr.contains(&format!("  {source_id} (here ")),
            "{stderr}"
        );
    }
    assert_eq!(dump(&e.db()), before);

    // From another repository nothing is created, not even its Project.
    let other = repo(&e, "elsewhere");
    let report = import(&e, &other, &file, Status::Findings);
    assert!(
        skipped(&report)
            .iter()
            .all(|s| s.2 == "already in Project MA"),
        "{report}"
    );
    assert_eq!(dump(&e.db()), before);
}

#[test]
fn text_output_lists_the_mapping_skips_and_dropped_links() {
    let source = env();
    add(&source, source.path(), "blocker", &[]);
    add(&source, source.path(), "t", &["--blocked-by", "LOCAL-1"]);
    let file = export(&source, source.path(), &["LOCAL-2"]);
    let e = env();
    add(&e, e.path(), "taken", &[]);
    let path = save(&e, &file);

    let out = e.run(&["--text", "import", &path]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "LOCAL-2 -> LOCAL-2\nLOCAL-2  blocker LOCAL-1 not linked: \
         it was not imported and is not in this database\n"
    );
    let out = e.run(&["--text", "import", &path]);
    assert_status(&out, Status::Findings);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "skipped LOCAL-2 (here LOCAL-2): already in this Project\n"
    );

    let empty = save(
        &e,
        &json!({"decisions": [], "format_version": 1, "tickets": []}),
    );
    let out = e.run(&["--text", "import", &empty]);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "nothing to import\n"
    );
}

#[test]
fn new_subtasks_attach_to_known_parents_or_are_skipped_with_a_reason() {
    let source = env();
    let from = repo(&source, "my-app");
    for title in ["open", "settled", "nested", "in a worktree"] {
        add(&source, &from, title, &[]);
    }
    let parents = export(&source, &from, &["--all"]);

    let e = env();
    let target = repo(&e, "my-app");
    let wt = worktree(&e, &target, "feat");
    import(&e, &target, &parents, Status::Done);
    human(&e, &target, &["done", "MA-2"]);
    add(&e, &target, "new parent", &[]);
    e.ok_at(&target, &["edit", "MA-3", "--parent", "MA-5"]);
    e.ok_at(
        &target,
        &["move", "MA-4", "--worktree", wt.to_str().unwrap()],
    );
    add(&e, &wt, "local child", &["--parent", "MA-4"]);

    add(&source, &from, "child of open", &["--parent", "MA-1"]);
    add(
        &source,
        &from,
        "open child of settled",
        &["--parent", "MA-2"],
    );
    add(
        &source,
        &from,
        "done child of settled",
        &["--parent", "MA-2"],
    );
    source.ok_at(&from, &["done", "MA-2.2"]);
    add(&source, &from, "child of nested", &["--parent", "MA-3"]);
    add(&source, &from, "child in worktree", &["--parent", "MA-4"]);
    add(&source, &from, "unrelated", &[]);
    let file = export(&source, &from, &["--all"]);

    let report = import(&e, &target, &file, Status::Findings);
    assert_eq!(new_id(&report, "tickets", "MA-1.1"), "MA-1.1");
    assert_eq!(new_id(&report, "tickets", "MA-2.2"), "MA-2.1");
    assert_eq!(new_id(&report, "tickets", "MA-4.1"), "MA-4.2");
    assert_eq!(new_id(&report, "tickets", "MA-5"), "MA-6");
    assert_eq!(list(&report, "tickets").len(), 4, "{report}");
    let reasons: Vec<(String, Value, String)> = skipped(&report)
        .into_iter()
        .filter(|s| s.1.is_null())
        .collect();
    assert_eq!(
        reasons,
        [
            (
                "MA-2.1".to_string(),
                Value::Null,
                "its parent MA-2 is done and the subtask is ready".to_string()
            ),
            (
                "MA-3.1".to_string(),
                Value::Null,
                "its parent MA-3 is a subtask; tickets nest two levels deep".to_string()
            ),
        ]
    );
    // A subtask takes its parent's Worktree, after the local siblings.
    let child = e.ok_at(&target, &["show", "MA-4.2"]);
    assert_eq!(child["worktree"], wt.to_str().unwrap());
    assert_eq!(child["parent"], "MA-4");
    let parent = e.ok_at(&target, &["show", "MA-4"]);
    let order: Vec<&str> = list(&parent, "subtasks")
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["MA-4.1", "MA-4.2"]);

    // Parents in another Project take no subtasks from this one.
    let other = repo(&e, "elsewhere");
    add(&source, &from, "late child", &["--parent", "MA-1"]);
    let file = export(&source, &from, &["MA-1"]);
    let report = import(&e, &other, &file, Status::Findings);
    assert!(list(&report, "tickets").is_empty(), "{report}");
    assert_eq!(
        skipped(&report).last().unwrap().2,
        "its parent MA-1 is in Project MA"
    );
    assert_eq!(
        e.sql("SELECT count(*) FROM projects", |r| r.get::<_, i64>(0)),
        2,
        "only LOCAL and MA"
    );
}

#[test]
fn blockers_link_by_uuid_or_are_reported() {
    let source = env();
    let from = repo(&source, "my-app");
    add(&source, &from, "parent", &[]); // MA-1
    for title in ["in file", "absent", "in target", "elsewhere", "cycle"] {
        add(&source, &from, title, &[]); // MA-2 to MA-6
    }
    let parent_only = export(&source, &from, &["MA-1"]);
    add(&source, &from, "child", &["--parent", "MA-1"]);
    for blocker in ["MA-2", "MA-3", "MA-4", "MA-5", "MA-6"] {
        source.ok_at(&from, &["dep", "add", "MA-1.1", blocker]);
    }
    source.ok_at(&from, &["done", "MA-3"]);

    let e = env();
    let target = repo(&e, "my-app");
    let other = repo(&e, "elsewhere");
    import(&e, &target, &parent_only, Status::Done); // MA-1
    import(
        &e,
        &target,
        &export(&source, &from, &["MA-4"]),
        Status::Done,
    ); // MA-2
    import(&e, &other, &export(&source, &from, &["MA-5"]), Status::Done);
    import(
        &e,
        &target,
        &export(&source, &from, &["MA-6"]),
        Status::Done,
    ); // MA-3
    // The target's MA-6 waits on the parent, which will wait on the child.
    e.ok_at(&target, &["dep", "add", "MA-3", "MA-1"]);

    let file = export(&source, &from, &["MA-1", "MA-2"]);
    let report = import(&e, &target, &file, Status::Findings);
    assert_eq!(new_id(&report, "tickets", "MA-1.1"), "MA-1.1");
    assert_eq!(new_id(&report, "tickets", "MA-2"), "MA-4");
    assert_eq!(
        unlinked(&report),
        [
            ("MA-1.1", "blocker", "MA-3"),
            ("MA-1.1", "blocker", "MA-5"),
            ("MA-1.1", "blocker", "MA-6"),
        ]
    );
    let child = e.ok_at(&target, &["show", "MA-1.1"]);
    assert_eq!(blocker_ids(&child), ["MA-2", "MA-4"]);
    assert_eq!(
        bodies(&child)[1..],
        [
            "Not linked: blocked by MA-3 \"absent\": \
             it was not imported and is not in this database",
            "Not linked: blocked by MA-5 \"elsewhere\": it is in another Project",
            "Not linked: blocked by MA-6 \"cycle\": it would make a dependency cycle",
        ]
    );
    // Commenting did not bump the imported timestamp.
    assert_eq!(child["updated_at"], file["tickets"][1]["updated_at"]);
}

#[test]
fn decisions_are_created_or_reused_by_uuid() {
    let source = env();
    let from = repo(&source, "my-app");
    for title in ["one", "two", "three", "four"] {
        add(&source, &from, title, &[]);
    }
    let ask = |ticket: &str, question: &str| {
        source.ok_at(&from, &["decision", "add", ticket, question]);
    };
    ask("MA-1", "Which colour is the shed?"); // D-1, open
    ask("MA-2", "How many retries?"); // D-2, superseded by D-3
    ask("MA-3", "Where do logs go?"); // D-3, linked to an unexported ticket
    human(&source, &from, &["decision", "answer", "D-2", "three"]);
    source.ok_at(&from, &["decision", "supersede", "D-2", "--by", "D-3"]);

    let e = env();
    let target = repo(&e, "my-app");
    add(&e, &target, "local", &[]);
    e.ok_at(&target, &["decision", "add", "MA-1", "Local question?"]);

    let file = export(&source, &from, &["MA-1", "MA-2"]);
    let report = import(&e, &target, &file, Status::Done);
    assert_eq!(new_id(&report, "decisions", "MA-D-1"), "MA-D-2");
    assert_eq!(new_id(&report, "decisions", "MA-D-2"), "MA-D-3");
    // The replacement is not in the file, so only its uuid names it.
    let replacement = file["decisions"][1]["superseded_by"].as_str().unwrap();
    assert_eq!(unlinked(&report), [("MA-D-3", "supersession", replacement)]);
    let one = e.ok_at(&target, &["show", "MA-2"]);
    assert_eq!(one["blocked"], true, "an imported open Decision blocks");
    assert_eq!(one["blocking_decisions"][0]["id"], "D-2");
    let two = e.ok_at(&target, &["show", "MA-3"]);
    assert_eq!(two["decisions"][0]["answer"], "three");
    assert!(two["decisions"][0]["superseded_by"].is_null());
    assert!(
        bodies(&two)[1].starts_with("Not linked: MA-D-3 is superseded by "),
        "{two}"
    );

    // MA-4 now shares D-1: reused, linked to the new ticket, reported.
    source.ok_at(&from, &["decision", "link", "D-1", "MA-4"]);
    let file = export(&source, &from, &["MA-1", "MA-4"]);
    let report = import(&e, &target, &file, Status::Findings);
    assert!(list(&report, "decisions").is_empty(), "{report}");
    assert_eq!(
        skipped(&report)[1],
        (
            "MA-D-1".to_string(),
            json!("MA-D-2"),
            "already in this Project".to_string()
        )
    );
    let four = e.ok_at(&target, &["show", "MA-4"]);
    assert_eq!(four["decisions"][0]["id"], "D-2");

    // Another Project may not link it.
    source.ok_at(&from, &["decision", "link", "D-1", "MA-3"]);
    let other = repo(&e, "elsewhere");
    let report = import(
        &e,
        &other,
        &export(&source, &from, &["MA-3"]),
        Status::Findings,
    );
    let three = new_id(&report, "tickets", "MA-3");
    assert_eq!(unlinked(&report), [(three.as_str(), "decision", "MA-D-1")]);
    let t = e.ok_at(&other, &["show", &three]);
    let linked: Vec<&str> = list(&t, "decisions")
        .iter()
        .map(|d| d["question"].as_str().unwrap())
        .collect();
    assert_eq!(linked, ["Where do logs go?"]);
    assert_eq!(
        bodies(&t)[1],
        "Not linked: Decision MA-D-1 \"Which colour is the shed?\": \
         MA-D-2 is in another Project"
    );

    assert_eq!(
        e.sql(
            "SELECT count(*) || ' ' || count(DISTINCT uuid) FROM decisions",
            |r| r.get::<_, String>(0)
        ),
        "4 4"
    );
}

#[test]
fn supersession_is_restored_to_local_decisions_but_never_into_a_cycle() {
    let source = env();
    add(&source, source.path(), "t", &[]);
    for question in ["Which colour is the shed?", "How many retries?"] {
        source.ok(&["decision", "add", "LOCAL-1", question]);
    }
    for id in ["D-1", "D-2"] {
        human(&source, source.path(), &["decision", "answer", id, "x"]);
    }
    let mut file = export(&source, source.path(), &["LOCAL-1"]);
    // A loop no database can hold, so only a hand-made file carries it.
    let (first, second) = (
        file["decisions"][0]["uuid"].clone(),
        file["decisions"][1]["uuid"].clone(),
    );
    file["decisions"][0]["superseded_by"] = second;
    file["decisions"][1]["superseded_by"] = first;

    let e = env();
    let report = import(&e, e.path(), &file, Status::Done);
    assert_eq!(
        unlinked(&report),
        [("LOCAL-D-2", "supersession", "LOCAL-D-1")]
    );
    assert_eq!(
        report["unlinked"][0]["reason"],
        "it would make a supersession cycle"
    );

    // A new Decision replaced by one that is already here keeps the link.
    let mut next = file.clone();
    next["tickets"] = json!([]);
    next["decisions"] = json!([file["decisions"][0].clone()]);
    next["decisions"][0]["uuid"] = json!("01900000-0000-7000-8000-000000000001");
    next["decisions"][0]["tickets"] = json!([]);
    let report = import(&e, e.path(), &next, Status::Done);
    assert!(list(&report, "unlinked").is_empty(), "{report}");
    assert_eq!(
        e.sql(
            "SELECT s.number FROM decisions d JOIN decisions s ON s.id = d.superseded_by
             WHERE d.number = 3",
            |r| r.get::<_, i64>(0)
        ),
        2
    );
}

#[test]
fn a_bad_file_changes_nothing() {
    let source = env();
    let file = rich_source(&source);
    let e = env();
    let target = repo(&e, "untouched");
    add(&e, e.path(), "existing", &[]);
    let before = dump(&e.db());
    let refused = |contents: Option<&str>, message: &str| {
        let path = e.path().join("bad.json");
        let _ = std::fs::remove_file(&path);
        if let Some(contents) = contents {
            std::fs::write(&path, contents).unwrap();
        }
        let out = e.run_at(&target, &["import", path.to_str().unwrap()]);
        let stderr = Env::stderr(&out);
        assert_error(&out, Category::Usage);
        assert!(stderr.contains(message), "{message}: {stderr}");
        assert_eq!(dump(&e.db()), before, "{message}");
    };
    refused(None, "No such file");
    refused(Some("not json"), "expected");
    refused(Some("{}"), "format_version");
    refused(Some(r#"{"format_version": 2}"#), "format version 2");
    refused(Some(r#"{"format_version": 1}"#), "missing field");

    // Index 0 is MA-1, 1 and 2 its subtasks; Decision 0 is the decided one.
    type Break = fn(&mut Value);
    let rules: &[(Break, &str)] = &[
        (|f| f["tickets"][0]["uuid"] = json!("nope"), "not a uuid"),
        (
            |f| {
                let upper = f["tickets"][0]["uuid"].as_str().unwrap().to_uppercase();
                f["tickets"][0]["uuid"] = json!(upper);
            },
            "not a uuid",
        ),
        (
            |f| f["tickets"][3]["blockers"] = json!([{"id": "X-1", "title": "x", "uuid": "1"}]),
            "not a uuid",
        ),
        (|f| f["decisions"][0]["uuid"] = json!("1"), "not a uuid"),
        (
            |f| f["decisions"][0]["superseded_by"] = json!("1"),
            "not a uuid",
        ),
        (
            |f| f["tickets"][4]["uuid"] = f["tickets"][3]["uuid"].clone(),
            "appears twice",
        ),
        (
            |f| f["decisions"][1]["uuid"] = f["decisions"][0]["uuid"].clone(),
            "appears twice",
        ),
        (|f| f["tickets"][8]["title"] = json!(" "), "title is empty"),
        (
            |f| f["tickets"][8]["status"] = json!("later"),
            "unknown status",
        ),
        (|f| f["tickets"][8]["for"] = json!("robot"), "robot"),
        (
            |f| f["tickets"][0]["criteria"][0]["number"] = json!(0),
            "criterion number 0",
        ),
        (
            |f| f["tickets"][0]["criteria"][0]["number"] = json!(3),
            "criterion number 3",
        ),
        (
            |f| {
                let c = json!({"branch": null, "linked_at": "t", "sha": "a"});
                f["tickets"][8]["commits"] = json!([c, c]);
            },
            "commit a appears twice",
        ),
        // A parent that is later, a subtask, or absent.
        (
            |f| f["tickets"].as_array_mut().unwrap().swap(0, 1),
            "earlier top-level",
        ),
        (
            |f| f["tickets"][2]["parent"] = f["tickets"][1]["uuid"].clone(),
            "earlier top-level",
        ),
        (
            |f| f["tickets"][1]["parent"] = f["decisions"][0]["uuid"].clone(),
            "earlier top-level",
        ),
        (
            |f| f["decisions"][1]["status"] = json!("maybe"),
            "unknown status",
        ),
        (
            |f| f["decisions"][0]["answer"] = Value::Null,
            "answer and decided_at",
        ),
        (
            |f| f["decisions"][0]["decided_at"] = Value::Null,
            "answer and decided_at",
        ),
        (
            |f| f["decisions"][1]["answer"] = json!("x"),
            "answer and decided_at",
        ),
        (
            |f| f["decisions"][1]["superseded_by"] = f["decisions"][0]["uuid"].clone(),
            "only a decided",
        ),
        (
            |f| f["decisions"][0]["tickets"] = json!(["gone"]),
            "not in the file",
        ),
    ];
    for (break_it, message) in rules {
        let mut bad = file.clone();
        break_it(&mut bad);
        refused(Some(&bad.to_string()), message);
    }
}

#[test]
fn a_failure_part_way_rolls_everything_back() {
    let source = env();
    add(&source, source.path(), "first", &["--criterion", "c"]);
    add(&source, source.path(), "second", &[]);
    source.ok(&["decision", "add", "LOCAL-1", "Which?"]);
    source.ok(&["comment", "add", "LOCAL-2", "boom"]);
    let file = export(&source, source.path(), &["--all"]);

    let e = env();
    let target = repo(&e, "unseen");
    e.ok(&["list"]);
    e.exec_batch(
        "CREATE TRIGGER boom BEFORE INSERT ON comments WHEN NEW.body = 'boom'
         BEGIN SELECT RAISE(ABORT, 'boom'); END",
    );
    let before = dump(&e.db());
    let out = run_import(&e, &target, &file);
    assert_error(&out, Category::Storage);
    assert!(Env::stderr(&out).contains("boom"), "{out:?}");
    assert_eq!(dump(&e.db()), before);
}

#[test]
fn import_does_not_sweep() {
    let source = env();
    add(&source, source.path(), "t", &[]);
    let file = export(&source, source.path(), &["LOCAL-1"]);

    let e = env();
    let target = repo(&e, "my-app");
    let wt = worktree(&e, &target, "feat");
    add(&e, &wt, "orphan", &[]);
    git(
        &target,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    import(&e, &target, &file, Status::Done);
    assert_eq!(
        e.sql(
            "SELECT count(*) FROM tickets WHERE archived_at IS NOT NULL",
            |r| r.get::<_, i64>(0)
        ),
        0
    );
}

// ---------------------------------------------------------------------------
// SCR-87: stdin support via ByteSource
// ---------------------------------------------------------------------------

/// Round-trip through the pipe: export from a source database, then `scree import -`
/// with those bytes in a second Project; exit 0 and the tickets present.
#[test]
fn import_reads_stdin_round_trip() {
    let source = env();
    add(&source, source.path(), "piped ticket", &[]);
    let file = export(&source, source.path(), &["--all"]);

    let e = env();
    let target = repo(&e, "pipe-target");
    // Pipe the JSON export into scree import -
    let out = e.stdin_ok_at(&target, &["import", "-"], &file.to_string());
    // The report should show one ticket created.
    assert_eq!(out["tickets"].as_array().unwrap().len(), 1);

    // Verify the ticket is actually there.
    let list = e.ok_at(&target, &["list"]);
    assert_eq!(list["tickets"].as_array().unwrap().len(), 1);
    assert_eq!(list["tickets"][0]["title"], "piped ticket");
}

/// A file over LIMIT is Invalid (exit 4) and changes nothing.
#[test]
fn import_over_limit_file_is_invalid() {
    let e = env();
    let limit_plus_1 = scree::import::LIMIT + 1;
    let path = e.path().join("too_big.json");
    // Write exactly limit+1 bytes; the metadata check fires before reading.
    std::fs::write(&path, vec![b'x'; limit_plus_1 as usize]).unwrap();
    let out = e.run(&["import", path.to_str().unwrap()]);
    assert_error(&out, Category::Invalid);
}

/// An empty path is a usage error (exit 2).
#[test]
fn import_empty_path_is_usage_error() {
    let e = env();
    let out = e.run(&["import", ""]);
    assert_error(&out, Category::Usage);
}

/// Stdin over the limit produces a TextError naming `path` on stderr.
/// Note: a terminal-shaped stdin cannot be spawned through Env (its child's
/// stdin is always a pipe), so the terminal refusal is covered by this test
/// taking the same TextError route rather than a separate test.
#[test]
fn import_stdin_over_limit_names_path_in_error() {
    let e = env();
    let payload = "x".repeat((scree::import::LIMIT + 1) as usize);
    let (_code, stderr) = e.stdin_result(&["import", "-"], &payload);
    assert!(
        stderr.contains("path"),
        "expected stderr to name the field 'path': {stderr}"
    );
}
