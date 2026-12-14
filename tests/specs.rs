//! The command records derived on `scree::cli::Command` (belay's `Specs`)
//! against the clap tree and against the behavior of the binary.

mod common;

use std::path::{Path, PathBuf};

use clap::CommandFactory;
use scree::cli::{Command, Root};

use belay_core::{Category, CommandSpec, RolesAllowed, Specs};
use belay_test::assert_error;
use common::{Env, dump, git_cmd, redact};

/// Commands whose behaviour is verified by a separate test rather than the
/// argv table (they spawn servers or hold the database open).
///
/// A `needs_dir=false` command must not consult the caller's directory itself;
/// a path the caller hands over is resolved by the operating system, so the
/// table always passes absolute paths.
const COVERED_ELSEWHERE: [&str; 2] = ["web", "web status"];

/// Every command that runs by itself, as a space-joined path. A group (a
/// command whose subcommand is required) is not one; `web` is, because it
/// serves with no subcommand and also has `web status`. `help` is clap's.
fn runnable(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        let path = if prefix.is_empty() {
            sub.get_name().to_string()
        } else {
            format!("{prefix} {}", sub.get_name())
        };
        if !sub.is_subcommand_required_set() {
            out.push(path.clone());
        }
        runnable(sub, &path, out);
    }
}

fn names(specs: &[CommandSpec]) -> Vec<String> {
    let mut v: Vec<String> = specs.iter().map(|s| s.path.join(" ")).collect();
    v.sort();
    v
}

#[test]
fn specs_name_every_command_of_the_clap_tree() {
    let mut tree = Vec::new();
    runnable(&Root::command(), "", &mut tree);
    tree.sort();
    assert_eq!(
        names(&Command::specs()),
        tree,
        "a command has no record, or a record names no command"
    );
}

/// The classification, pinned: one row per record as
/// `path: writes|reads|local, needs_dir, human_only, in_skill`.
#[test]
fn specs_are_pinned_to_their_classification() {
    let mut actual: Vec<String> = Command::specs()
        .iter()
        .map(|s| {
            let kind = if s.local {
                "local"
            } else if s.writes {
                "writes"
            } else {
                "reads"
            };
            let roles = match s.roles {
                RolesAllowed::Any => "any",
                RolesAllowed::HumanOnly => "human_only",
                RolesAllowed::AgentOnly => "agent_only",
            };
            format!(
                "{}: {kind} dir={} roles={roles} skill={} mcp={}",
                s.path.join(" "),
                s.needs_dir,
                s.in_skill,
                s.mcp
            )
        })
        .collect();
    actual.sort();

    let writes_dir = [
        "add",
        "decisions",
        "decision link",
        "decision unlink",
        "decision supersede",
        "done",
        "link",
        "list",
        "move",
        "next",
        "start",
        "stats",
    ];
    let writes = [
        "abandon",
        "check",
        "comment add",
        "comment edit",
        "comment rm",
        "criteria add",
        "criteria rm",
        "decision add",
        "dep add",
        "dep rm",
        "draft",
        "edit",
        "ready",
        "release",
        "reopen",
        "reorder",
        "uncheck",
    ];
    let mut expected: Vec<String> = Vec::new();
    for p in writes_dir {
        expected.push(format!(
            "{p}: writes dir=true roles=any skill=true mcp=false"
        ));
    }
    for p in writes {
        expected.push(format!(
            "{p}: writes dir=false roles=any skill=true mcp=false"
        ));
    }
    expected.extend(
        [
            "decision answer: writes dir=true roles=human_only skill=true mcp=false",
            "docs: local dir=false roles=any skill=true mcp=false",
            "doctor: reads dir=true roles=any skill=true mcp=false",
            "show: reads dir=false roles=any skill=true mcp=false",
            // For humans: the skill names them and points at --help.
            "export: reads dir=true roles=any skill=false mcp=false",
            "import: writes dir=true roles=any skill=false mcp=false",
            "graph: writes dir=true roles=any skill=false mcp=false",
            "streams: writes dir=true roles=any skill=false mcp=false",
            "web status: reads dir=false roles=any skill=false mcp=false",
            "web: local dir=false roles=any skill=false mcp=false",
            "tui: local dir=true roles=any skill=false mcp=false",
            "skill: local dir=true roles=any skill=false mcp=false",
            "completions: local dir=false roles=any skill=false mcp=false",
            "project relink: writes dir=true roles=any skill=false mcp=false",
            "sweep: writes dir=true roles=any skill=false mcp=false",
            "archive: writes dir=false roles=any skill=false mcp=false",
            "unarchive: writes dir=false roles=any skill=false mcp=false",
        ]
        .map(String::from),
    );
    expected.sort();
    assert_eq!(actual, expected);
}

/// A command line for each restricted command, run as the role it refuses. A
/// restricted command with no line here fails the test, so adding one means
/// writing its line.
fn refusal_args(path: &str) -> Vec<&'static str> {
    match path {
        "decision answer" => vec!["decision", "answer", "D-1", "yes"],
        other => panic!("no command line for the restricted command `{other}`"),
    }
}

#[test]
fn specs_restricted_commands_refuse_the_other_role_and_change_nothing() {
    let mut restricted = 0;
    for spec in Command::specs() {
        let (refused_role, args) = match spec.roles {
            RolesAllowed::Any => continue,
            RolesAllowed::HumanOnly => ("agent", refusal_args(&spec.path.join(" "))),
            RolesAllowed::AgentOnly => ("human", refusal_args(&spec.path.join(" "))),
        };
        restricted += 1;
        let env = Env::new();
        // Settle the database so the Project is registered; a brand-new db
        // would differ by exactly that row after any command.
        env.run(&["list"]);
        let before = dump(&env.db());
        let mut full = vec!["--role", refused_role];
        full.extend(args);
        let out = env.run(&full);
        assert_error(&out, Category::Refused);
        assert_eq!(
            before,
            dump(&env.db()),
            "{}: the refusal changed something",
            spec.path.join(" ")
        );
    }
    assert!(restricted > 0, "no restricted command left to check");
}

// ---------------------------------------------------------------------------
// Behavioural proof that needs_dir=false commands truly ignore the working
// directory.
// ---------------------------------------------------------------------------

/// Build a git repo at `<dir>/<name>` with one empty commit.
fn make_repo(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::create_dir_all(&p).unwrap();
    let out = git_cmd(&p).args(["init", "-q"]).output().unwrap();
    assert!(out.status.success());
    let out = git_cmd(&p)
        .args(["commit", "-q", "--allow-empty", "-m", "init"])
        .output()
        .unwrap();
    assert!(out.status.success());
    std::fs::canonicalize(&p).unwrap()
}

/// Four directories a command might be launched from: the project checkout,
/// a subdirectory within it, a plain non-repo directory, and a second unrelated
/// repo.
fn cwds(e: &Env, project: &Path) -> Vec<(&'static str, PathBuf)> {
    let subdir = project.join("src");
    std::fs::create_dir_all(&subdir).unwrap();
    let plain = e.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let other = make_repo(&e.path().join("other"), "unrelated");
    vec![
        ("project", project.to_path_buf()),
        ("repo subdir", subdir),
        ("plain", plain),
        ("other repo", other),
    ]
}

/// Ticket ids captured during fixture setup, plus the absolute directory
/// holding payload files for file-form argv lines.
struct Fixture {
    t_draft: String,
    t_ready: String,
    t_active: String,
    t_done: String,
    t_sibling: String,
    t_archivable: String,
    t_archived: String,
    t_dep_a: String,
    t_dep_b: String,
    comment_id: i64,
    payload_dir: PathBuf,
}

const FLAGS: &[&str] = &["--author", "bot", "--session", "s1", "--role", "agent"];

/// Create the fixture: a set of tickets in various states, established through
/// dir=true commands run inside the project repo so both sides start identical.
fn build_fixture(e: &Env, project: &Path) -> Fixture {
    let id_of = |v: &serde_json::Value| v["id"].as_str().unwrap().to_string();

    let t_draft = id_of(&e.ok_at(project, &["add", "Draft"]));
    let t_ready = id_of(&e.ok_at(project, &["add", "Ready", "--status", "ready"]));
    let tmp_active = id_of(&e.ok_at(project, &["add", "Active", "--status", "ready"]));
    e.ok_at(project, &["start", &tmp_active]);
    let t_active = tmp_active;
    let tmp_done = id_of(&e.ok_at(project, &["add", "Done", "--status", "ready"]));
    e.ok_at(project, &["done", "--force", &tmp_done]);
    let t_done = tmp_done;
    let t_sibling = id_of(&e.ok_at(project, &["add", "Sibling", "--status", "ready"]));
    let t_archivable = id_of(&e.ok_at(project, &["add", "Archivable"]));
    let tmp_arch = id_of(&e.ok_at(project, &["add", "Archived"]));
    e.ok_at(project, &["archive", &tmp_arch]);
    let t_archived = tmp_arch;
    let t_dep_a = id_of(&e.ok_at(project, &["add", "DepA"]));
    let t_dep_b = id_of(&e.ok_at(project, &["add", "DepB", "--status", "ready"]));
    e.ok_at(project, &["dep", "add", &t_dep_a, &t_dep_b]);
    e.ok_at(project, &["criteria", "add", &t_ready, "first criterion"]);
    e.ok_at(
        project,
        &["check", &format!("{t_ready}#1"), "--evidence", "setup"],
    );
    let comment = e.ok_at(project, &["comment", "add", &t_ready, "a note"]);
    let comment_id = comment["comments"].as_array().unwrap().last().unwrap()["id"]
        .as_i64()
        .unwrap();

    // Write payload files for file-form argv lines. Each file contains text
    // byte-identical to the inline literal used in the corresponding argv line.
    let payload_dir = e.path().join("payloads");
    std::fs::create_dir_all(&payload_dir).unwrap();
    write_payload(&payload_dir, "reason.txt", "not needed");
    write_payload(&payload_dir, "evidence.txt", "ev");
    write_payload(&payload_dir, "body_note.txt", "a note");
    write_payload(&payload_dir, "body_edited.txt", "edited");
    write_payload(&payload_dir, "criterion.txt", "new criterion");
    write_payload(&payload_dir, "question.txt", "Q?");
    write_payload(&payload_dir, "option_x.txt", "x");
    write_payload(&payload_dir, "option_y.txt", "y");
    write_payload(&payload_dir, "description.txt", "file description");
    write_payload(&payload_dir, "handoff.txt", "done: shipped it");

    Fixture {
        t_draft,
        t_ready,
        t_active,
        t_done,
        t_sibling,
        t_archivable,
        t_archived,
        t_dep_a,
        t_dep_b,
        comment_id,
        payload_dir,
    }
}

/// Write a payload file with no trailing newline so its content matches the
/// inline literal byte-for-byte.
fn write_payload(dir: &Path, name: &str, content: &str) {
    std::fs::write(dir.join(name), content.as_bytes()).unwrap();
}

/// One or more command lines for each `needs_dir=false` command, referencing
/// fixture entities. The first line always uses inline text; for the eight
/// text-carrying commands a second line exercises the `--*-file` input form
/// with an absolute path. A dir=false command with no line here panics, so
/// adding one means writing its line.
fn ignore_dir_args(path: &str, fx: &Fixture) -> Vec<Vec<String>> {
    let cid = fx.comment_id.to_string();
    let p = |name: &str| fx.payload_dir.join(name).to_str().unwrap().to_string();
    match path {
        "docs" => vec![vec!["docs".into()], vec!["docs".into(), "decisions".into()]],
        "abandon" => vec![
            vec!["abandon".into(), fx.t_draft.clone(), "not needed".into()],
            vec![
                "abandon".into(),
                fx.t_draft.clone(),
                "--reason-file".into(),
                p("reason.txt"),
            ],
        ],
        "archive" => vec![vec!["archive".into(), fx.t_archivable.clone()]],
        "check" => vec![
            vec![
                "check".into(),
                format!("{}#1", fx.t_ready),
                "--evidence".into(),
                "ev".into(),
            ],
            vec![
                "check".into(),
                format!("{}#1", fx.t_ready),
                "--evidence-file".into(),
                p("evidence.txt"),
            ],
        ],
        "comment add" => vec![
            vec![
                "comment".into(),
                "add".into(),
                fx.t_ready.clone(),
                "a note".into(),
            ],
            vec![
                "comment".into(),
                "add".into(),
                fx.t_ready.clone(),
                "--body-file".into(),
                p("body_note.txt"),
            ],
        ],
        "comment edit" => vec![
            vec![
                "comment".into(),
                "edit".into(),
                fx.t_ready.clone(),
                cid.clone(),
                "edited".into(),
            ],
            vec![
                "comment".into(),
                "edit".into(),
                fx.t_ready.clone(),
                cid,
                "--body-file".into(),
                p("body_edited.txt"),
            ],
        ],
        "comment rm" => vec![vec!["comment".into(), "rm".into(), fx.t_ready.clone(), cid]],
        "criteria add" => vec![
            vec![
                "criteria".into(),
                "add".into(),
                fx.t_ready.clone(),
                "new criterion".into(),
            ],
            vec![
                "criteria".into(),
                "add".into(),
                fx.t_ready.clone(),
                "--criterion-file".into(),
                p("criterion.txt"),
            ],
        ],
        "criteria rm" => vec![vec![
            "criteria".into(),
            "rm".into(),
            format!("{}#1", fx.t_ready),
        ]],
        "decision add" => vec![
            vec![
                "decision".into(),
                "add".into(),
                fx.t_ready.clone(),
                "Q?".into(),
                "--option".into(),
                "x".into(),
                "--option".into(),
                "y".into(),
            ],
            vec![
                "decision".into(),
                "add".into(),
                fx.t_ready.clone(),
                "--question-file".into(),
                p("question.txt"),
                "--option-file".into(),
                p("option_x.txt"),
                "--option-file".into(),
                p("option_y.txt"),
            ],
        ],
        "dep add" => vec![vec![
            "dep".into(),
            "add".into(),
            fx.t_draft.clone(),
            fx.t_dep_b.clone(),
        ]],
        "dep rm" => vec![vec![
            "dep".into(),
            "rm".into(),
            fx.t_dep_a.clone(),
            fx.t_dep_b.clone(),
        ]],
        "draft" => vec![vec!["draft".into(), fx.t_ready.clone()]],
        "edit" => vec![
            vec![
                "edit".into(),
                fx.t_ready.clone(),
                "--title".into(),
                "new title".into(),
            ],
            vec![
                "edit".into(),
                fx.t_ready.clone(),
                "--description-file".into(),
                p("description.txt"),
            ],
        ],
        "ready" => vec![vec!["ready".into(), fx.t_draft.clone()]],
        "release" => vec![
            vec!["release".into(), fx.t_active.clone()],
            vec![
                "release".into(),
                fx.t_active.clone(),
                "--handoff-file".into(),
                p("handoff.txt"),
            ],
        ],
        "reopen" => vec![vec!["reopen".into(), fx.t_done.clone()]],
        "reorder" => vec![vec![
            "reorder".into(),
            fx.t_ready.clone(),
            "--after".into(),
            fx.t_sibling.clone(),
        ]],
        "completions" => vec![vec!["completions".into(), "bash".into()]],
        "show" => vec![vec!["show".into(), fx.t_ready.clone()]],
        "unarchive" => vec![vec!["unarchive".into(), fx.t_archived.clone()]],
        "uncheck" => vec![vec!["uncheck".into(), format!("{}#1", fx.t_ready)]],
        other => panic!("no command line for `{other}`"),
    }
}

/// Every `needs_dir=false` command path must appear in the argv table or in
/// COVERED_ELSEWHERE. This stops the table drifting behind the derive.
#[test]
fn needs_dir_false_paths_are_all_covered() {
    let mut expected: Vec<String> = Command::specs()
        .iter()
        .filter(|s| !s.needs_dir)
        .map(|s| s.path.join(" "))
        .collect();
    expected.sort();

    // Build the list of paths handled by ignore_dir_args by probing it.
    let mut covered: Vec<String> = Vec::new();
    for spec in Command::specs() {
        if spec.needs_dir {
            continue;
        }
        let path = spec.path.join(" ");
        if COVERED_ELSEWHERE.contains(&path.as_str()) {
            covered.push(path);
        } else {
            // Probe: if ignore_dir_args panics, the path is not covered.
            let dummy = Fixture {
                t_draft: "X-1".into(),
                t_ready: "X-2".into(),
                t_active: "X-3".into(),
                t_done: "X-4".into(),
                t_sibling: "X-5".into(),
                t_archivable: "X-6".into(),
                t_archived: "X-7".into(),
                t_dep_a: "X-8".into(),
                t_dep_b: "X-9".into(),
                comment_id: 1,
                payload_dir: PathBuf::from("/nonexistent"),
            };
            let lines = ignore_dir_args(&path, &dummy);
            assert!(
                !lines.is_empty(),
                "ignore_dir_args returned no lines for `{path}`"
            );
            covered.push(path);
        }
    }
    covered.sort();
    assert_eq!(
        expected, covered,
        "a needs_dir=false command is missing from ignore_dir_args"
    );
}

/// For every `needs_dir=false` command (except those in COVERED_ELSEWHERE),
/// run each of its argv lines from four different working directories against
/// the same database state and assert every result is identical.
#[test]
fn needs_dir_false_commands_ignore_the_working_directory() {
    let e = Env::with_flags(FLAGS);
    let project = make_repo(e.path(), "my-app");
    let dirs = cwds(&e, &project);
    let fx = build_fixture(&e, &project);

    // Take one snapshot after fixture setup; every command restores from this.
    let snap = e.snapshot();
    let pre_dump: Vec<String> = dump(&e.db()).iter().map(|r| redact(r)).collect();

    let mut tested = 0;
    for spec in Command::specs() {
        if spec.needs_dir || COVERED_ELSEWHERE.contains(&spec.path.join(" ").as_str()) {
            continue;
        }
        let path = spec.path.join(" ");
        let lines = ignore_dir_args(&path, &fx);

        // Criterion 1: the eight text-carrying commands must have at least
        // two argv lines (inline + file form).
        let text_carrying = [
            "abandon",
            "check",
            "comment add",
            "comment edit",
            "criteria add",
            "decision add",
            "edit",
            "release",
        ];
        if text_carrying.contains(&path.as_str()) {
            assert!(
                lines.len() >= 2,
                "{path}: expected at least 2 argv lines (inline + file form), got {}",
                lines.len()
            );
        }

        for (line_idx, args) in lines.iter().enumerate() {
            let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();

            struct Result {
                code: Option<i32>,
                stdout: String,
                stderr: String,
                db: Vec<String>,
            }
            let mut results = Vec::new();

            for (_label, cwd) in &dirs {
                e.restore_from(&snap);
                let out = e.run_at(cwd, &arg_refs);
                results.push(Result {
                    code: out.status.code(),
                    stdout: redact(&String::from_utf8_lossy(&out.stdout)),
                    stderr: redact(&String::from_utf8_lossy(&out.stderr)),
                    db: dump(&e.db()).iter().map(|r| redact(r)).collect(),
                });
            }

            let label = if line_idx == 0 { "inline" } else { "file" };

            // Baseline must exit 0.
            assert_eq!(
                results[0].code,
                0.into(),
                "{path} [{label}]: baseline (project) exited {:?}",
                results[0].code
            );

            // Every other cwd must produce the same output and db state.
            for (i, r) in results[1..].iter().enumerate() {
                assert_eq!(
                    (r.code, &r.stdout, &r.stderr, &r.db),
                    (
                        results[0].code,
                        &results[0].stdout,
                        &results[0].stderr,
                        &results[0].db
                    ),
                    "{path} [{label}]: result from '{}' differs from project baseline",
                    dirs[i + 1].0
                );
            }

            // A writes command must actually change the database.
            if spec.writes {
                assert_ne!(
                    results[0].db, pre_dump,
                    "{path} [{label}]: writes spec but the db did not change"
                );
            }
        }

        tested += 1;
    }
    assert!(tested > 0, "no needs_dir=false commands were tested");
}

/// Verify that `web` and `web status` behave identically regardless of cwd.
/// These are handled separately because a server holds the database open.
#[test]
fn web_and_web_status_ignore_the_working_directory() {
    // Use two separate environments so each can have its own server without
    // the "one server per database" rule causing conflicts.
    let e1 = Env::with_flags(FLAGS);
    let e2 = Env::with_flags(FLAGS);

    // Set up identical state in both: create a ticket via a project repo.
    let repo1 = make_repo(e1.path(), "my-app");
    e1.ok_at(&repo1, &["add", "Hello", "--status", "ready"]);

    // For e2, use the same repo name so the Project key matches.
    let repo2 = make_repo(e2.path(), "my-app");
    e2.ok_at(&repo2, &["add", "Hello", "--status", "ready"]);

    // Spawn web in e1 from the project dir; in e2 from a plain non-repo dir.
    let plain = e2.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();

    let web_project = e1.spawn_web_at(&repo1, &[], &[]);
    let web_plain = e2.spawn_web_at(&plain, &[], &[]);

    // Fetch the list page from each server and compare redacted bodies.
    let page = "/";
    let body_project = redact(&web_project.get(page).body);
    let body_plain = redact(&web_plain.get(page).body);
    assert_eq!(
        body_project, body_plain,
        "web: page body differs between project cwd and plain cwd"
    );

    // Kill both servers.
    drop(web_project);
    drop(web_plain);

    // Now verify `web status` from different cwds when no server is running.
    // Both should report the same exit code and output for their own db.
    let out_from_project = e1.run_at(&repo1, &["web", "status"]);
    let out_from_plain = e1.run_at(&plain, &["web", "status"]);
    assert_eq!(
        out_from_project.status.code(),
        out_from_plain.status.code(),
        "web status: exit code differs between cwds"
    );
    assert_eq!(
        redact(&String::from_utf8_lossy(&out_from_project.stdout)),
        redact(&String::from_utf8_lossy(&out_from_plain.stdout)),
        "web status: stdout differs between cwds"
    );
}
