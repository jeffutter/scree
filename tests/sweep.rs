//! Sweep and archive tests against real throwaway repos and worktrees.

mod common;

use std::path::{Path, PathBuf};

use common::{Env, git_cmd};
use serde_json::Value;

/// Every sweep command pins a session: the archive rules key a claim on it.
fn env() -> Env {
    Env::with_flags(&["--session", "s1"])
}

impl Env {
    fn repo(&self, name: &str) -> PathBuf {
        let dir = self.path().join("repos").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        dir
    }

    fn worktree(&self, repo: &Path, name: &str) -> PathBuf {
        let wt = self.path().join("wts").join(name);
        std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
        git(
            repo,
            &["worktree", "add", "-q", "-b", name, wt.to_str().unwrap()],
        );
        std::fs::canonicalize(wt).unwrap()
    }

    fn q<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    fn status(&self, id: &str) -> String {
        self.ok_at(self.path(), &["show", id])["status"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn archived(&self, id: &str) -> bool {
        !self.ok_at(self.path(), &["show", id])["archived_at"].is_null()
    }

    /// A worktree `name` of `repo` holding: a done ticket, a ready ticket,
    /// an active ticket, and a ready subtask. Ids are MA-<n> in a repo
    /// named `my-app` that already holds one root-checkout ticket MA-1.
    fn populated(&self, repo: &Path, name: &str) -> PathBuf {
        let wt = self.worktree(repo, name);
        self.ok_at(repo, &["add", "root ticket", "--status", "ready"]);
        for (i, title) in ["done one", "ready one", "active one"].iter().enumerate() {
            self.ok_at(&wt, &["add", title, "--status", "ready"]);
            let id = format!("MA-{}", i + 2);
            match i {
                0 => {
                    self.ok_at(&wt, &["start", &id]);
                    self.ok_at(&wt, &["done", &id, "--force"]);
                }
                2 => {
                    self.ok_at(&wt, &["start", &id]);
                }
                _ => {}
            }
        }
        self.ok_at(
            &wt,
            &["add", "sub", "--parent", "MA-3", "--status", "ready"],
        );
        wt
    }
}

fn my_app(e: &Env) -> PathBuf {
    e.repo("my-app")
}

#[test]
fn removed_worktree_is_swept_on_list() {
    let e = env();
    let repo = my_app(&e);
    let wt = e.populated(&repo, "feat");
    git(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let out = e.run_at(&repo, &["list"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        Env::stderr(&out).contains("swept 1 closed worktree: 1 archived, 3 abandoned"),
        "{}",
        Env::stderr(&out)
    );
    assert!(e.archived("MA-2"));
    assert_eq!(e.status("MA-2"), "done");
    for id in ["MA-3", "MA-4", "MA-3.1"] {
        assert!(e.archived(id), "{id}");
        assert_eq!(e.status(id), "abandoned", "{id}");
    }
    let n: i64 = e.q("SELECT COUNT(*) FROM comments WHERE author = 'scree'
         AND body LIKE 'Worktree % no longer exists'");
    assert_eq!(n, 3);
    // The root-checkout ticket is untouched.
    assert!(!e.archived("MA-1"));
    assert_eq!(e.status("MA-1"), "ready");
    // A second run has nothing to do.
    let out = e.run_at(&repo, &["list"]);
    assert!(!Env::stderr(&out).contains("swept"));
}

#[test]
fn prunable_is_closed_locked_and_merged_are_open() {
    let e = env();
    let repo = my_app(&e);
    let pruned = e.worktree(&repo, "gone");
    let locked = e.worktree(&repo, "locked");
    let merged = e.worktree(&repo, "merged");
    for wt in [&pruned, &locked, &merged] {
        e.ok_at(wt, &["add", "t", "--status", "ready"]);
    }
    std::fs::remove_dir_all(&pruned).unwrap();
    git(&repo, &["worktree", "lock", locked.to_str().unwrap()]);
    // `merged` shares HEAD with main, so its branch is merged, dir exists.
    e.ok_at(&repo, &["list"]);
    assert_eq!(e.status("MA-1"), "abandoned");
    assert!(e.archived("MA-1"));
    assert_eq!(e.status("MA-2"), "ready");
    assert_eq!(e.status("MA-3"), "ready");
    assert!(!e.archived("MA-2") && !e.archived("MA-3"));
}

#[test]
fn local_tickets_are_never_swept() {
    let e = env();
    let repo = my_app(&e);
    let outside = e.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let t = e.ok_at(&outside, &["add", "local one", "--status", "ready"]);
    let id = t["id"].as_str().unwrap().to_string();
    e.ok_at(&repo, &["list"]);
    e.ok_at(&outside, &["list"]);
    let out = e.run_at(&outside, &["sweep"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!e.archived(&id));
}

#[test]
fn root_missing_skips_and_sweep_fails() {
    let e = env();
    let repo = my_app(&e);
    let wt = e.populated(&repo, "feat");
    git(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let moved = e.path().join("moved");
    std::fs::rename(&repo, &moved).unwrap();
    let out = e.run_at(e.path(), &["--project", repo.to_str().unwrap(), "sweep"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["skipped"].as_array().unwrap().len(), 1);
    assert!(
        v["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("missing")
    );
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM tickets WHERE archived_at IS NOT NULL"),
        0
    );
    // All Projects, no --project: still skipped, still non-zero.
    assert_eq!(e.run_at(e.path(), &["sweep"]).status.code(), Some(1));
}

#[test]
fn git_failing_skips_with_warning() {
    let e = env();
    let repo = my_app(&e);
    let wt = e.populated(&repo, "feat");
    git(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    // An empty PATH makes git unrunnable. Scope detection needs git, so the
    // command stops with an unavailable error (exit 6) before sweeping: the scope
    // is unknown, and the old binary read it as "no repository" (exit 1 after
    // skipping every Project with a warning).
    let out = e.run_env_at(e.path(), &[("PATH", "")], &["sweep"]);
    assert_eq!(out.status.code(), Some(6), "{out:?}");
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM tickets WHERE archived_at IS NOT NULL"),
        0
    );
    // A root that is no longer a git repo: also skipped.
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    let out = e.run_at(e.path(), &["sweep"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM tickets WHERE archived_at IS NOT NULL"),
        0
    );
}

/// Create a fake git script that fails on `git worktree list` but passes
/// through everything else, so the automatic sweep encounters a skip while
/// scope detection still succeeds.
fn fake_git_that_fails_on_worktree_list(dir: &Path) -> PathBuf {
    let bin = dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let real_git = which_git();
    let script = bin.join("git");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = worktree ]; then exit 128; fi\ndone\nexec {} \"$@\"\n",
            real_git.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn which_git() -> PathBuf {
    let out = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("cannot find git");
    PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
}

/// When the automatic sweep skips a Project (because git's worktree list
/// fails), the advisory appears as a contract warning on stderr in both
/// formats, independent of SCREE_LOG.
#[test]
fn sweep_advisory_is_contract_warning() {
    for cmd_args in [
        vec!["list"],
        vec!["next"],
        vec!["add", "x"],
        vec!["start", "--next"],
        vec!["graph"],
        vec!["streams"],
        vec!["decisions"],
    ] {
        for fmt in ["--json", "--text"] {
            let e = env();
            let repo = my_app(&e);
            e.ok_at(&repo, &["add", "ticket", "--status", "ready"]);
            let fake_bin = fake_git_that_fails_on_worktree_list(e.path());
            let new_path = format!(
                "{}:{}",
                fake_bin.display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let mut args: Vec<&str> = cmd_args.to_vec();
            args.push(fmt);
            let out = e.run_env_at(&repo, &[("PATH", &new_path)], &args);
            assert_eq!(
                out.status.code(),
                Some(0),
                "{cmd_args:?} {fmt}: {:?}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stderr = Env::stderr(&out);
            assert!(
                stderr.contains("warning: sweep skipped MA:"),
                "{cmd_args:?} {fmt} missing warning: {stderr}"
            );
            // stdout parses as JSON regardless of format flag.
            if fmt == "--json" {
                let _: Value = serde_json::from_slice(&out.stdout)
                    .unwrap_or_else(|e| panic!("{cmd_args:?} bad json: {e}"));
            }
        }
    }
}

/// `done` only records HEAD: a git that fails there warns and the ticket is
/// still done.
#[test]
fn done_with_a_failing_git_warns_and_records_no_commit() {
    let e = env();
    let repo = my_app(&e);
    e.ok_at(&repo, &["add", "ticket", "--status", "ready"]);
    e.ok_at(&repo, &["start", "MA-1"]);
    let bin = e.path().join("brokenbin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("git");
    std::fs::write(&script, "#!/bin/sh\necho 'fatal: refused' >&2\nexit 128\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = bin.display().to_string();
    let out = e.run_env_at(&repo, &[("PATH", &path)], &["done", "MA-1"]);
    assert!(out.status.success(), "{}", Env::stderr(&out));
    let stderr = Env::stderr(&out);
    assert!(stderr.contains("warning: HEAD not recorded:"), "{stderr}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "done");
}

/// The warning survives SCREE_LOG=off: it is a contract warning, not a log line.
#[test]
fn sweep_warning_survives_log_off() {
    let e = env();
    let repo = my_app(&e);
    e.ok_at(&repo, &["add", "ticket", "--status", "ready"]);
    let fake_bin = fake_git_that_fails_on_worktree_list(e.path());
    let new_path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = e.run_env_at(
        &repo,
        &[("PATH", &new_path), ("SCREE_LOG", "off")],
        &["list"],
    );
    assert_eq!(out.status.code(), Some(0));
    let stderr = Env::stderr(&out);
    assert!(
        stderr.contains("warning: sweep skipped MA:"),
        "warning lost with SCREE_LOG=off: {stderr}"
    );
    // The info line is gone (it is a tracing event suppressed by off).
    assert!(!stderr.contains("swept "), "info leaked: {stderr}");
}

/// With default logging, both the warning and the info line appear.
#[test]
fn sweep_warning_and_info_with_default_logging() {
    let e = env();
    let repo = my_app(&e);
    let wt = e.populated(&repo, "feat");
    close(&repo, &wt);
    // Normal sweep: closed worktree produces info line, no skip → no warning.
    let out = e.run_at(&repo, &["list"]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = Env::stderr(&out);
    assert!(
        stderr.contains("swept 1 closed worktree"),
        "missing info: {stderr}"
    );
    assert!(!stderr.contains("warning:"), "unexpected warning: {stderr}");
}

/// `scree sweep` reports skips in its own result and emits no duplicate
/// `warning:` line.
#[test]
fn scree_sweep_has_no_duplicate_warning() {
    let e = env();
    let repo = my_app(&e);
    e.ok_at(&repo, &["add", "ticket", "--status", "ready"]);
    let fake_bin = fake_git_that_fails_on_worktree_list(e.path());
    let new_path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = e.run_env_at(&repo, &[("PATH", &new_path)], &["sweep"]);
    // scree sweep exits 1 (Findings) because it skipped a project.
    assert_eq!(out.status.code(), Some(1));
    let stderr = Env::stderr(&out);
    assert!(
        !stderr.contains("warning:"),
        "scree sweep should not emit contract warnings: {stderr}"
    );
    // The skip is in stdout's JSON result.
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!v["skipped"].as_array().unwrap().is_empty());
}

fn setup_closed(e: &Env) -> (PathBuf, PathBuf) {
    let repo = my_app(e);
    let wt = e.populated(&repo, "feat");
    (repo, wt)
}

fn close(repo: &Path, wt: &Path) {
    git(
        repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
}

#[test]
fn triggers() {
    for cmd in ["next", "list", "add", "start", "done"] {
        let e = env();
        let (repo, wt) = setup_closed(&e);
        e.ok_at(&repo, &["add", "trigger", "--status", "ready"]);
        if cmd == "done" {
            e.ok_at(&repo, &["start", "MA-1"]);
        }
        close(&repo, &wt);
        let args: Vec<&str> = match cmd {
            "next" => vec!["next"],
            "list" => vec!["list"],
            "add" => vec!["add", "another"],
            "start" => vec!["start", "--next"],
            _ => vec!["done", "MA-1", "--force"],
        };
        let out = e.run_at(&repo, &args);
        assert_eq!(out.status.code(), Some(0), "{cmd}: {out:?}");
        assert!(
            Env::stderr(&out).contains("swept 1"),
            "{cmd}: {}",
            Env::stderr(&out)
        );
        // A closed worktree is not a skip: no warning line.
        assert!(
            !Env::stderr(&out).contains("warning:"),
            "{cmd} should have no warning: {}",
            Env::stderr(&out)
        );
        assert!(e.archived("MA-2"), "{cmd}");
    }
}

#[test]
fn show_all_projects_and_env_do_not_sweep() {
    let e = env();
    let (repo, wt) = setup_closed(&e);
    close(&repo, &wt);
    for args in [vec!["show", "MA-1"], vec!["list", "--all-projects"]] {
        let out = e.run_at(&repo, &args);
        assert_eq!(out.status.code(), Some(0));
        assert!(!e.archived("MA-2"), "{args:?}");
    }
    let out = e.run_env_at(&repo, &[("SCREE_NO_SWEEP", "1")], &["list"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!e.archived("MA-2"));
    let out = e.run_at(&repo, &["list"]);
    assert!(Env::stderr(&out).contains("swept"));
    assert!(e.archived("MA-2"));
}

#[test]
fn dry_run_reports_and_writes_nothing() {
    let e = env();
    let (repo, wt) = setup_closed(&e);
    close(&repo, &wt);
    let v = e.ok_at(&repo, &["sweep", "--dry-run"]);
    assert_eq!(v["dry_run"], true);
    let w = &v["worktrees"][0];
    assert_eq!(w["project"], "MA");
    assert_eq!(w["path"], wt.to_str().unwrap());
    assert_eq!(w["archived"], 1);
    assert_eq!(w["abandoned"], 3);
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM tickets WHERE archived_at IS NOT NULL"),
        0
    );
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM comments WHERE author = 'scree'"),
        0
    );
    // The real run, from outside any repo, via --project.
    let v = e.ok_at(e.path(), &["--project", repo.to_str().unwrap(), "sweep"]);
    assert_eq!(v["worktrees"][0]["abandoned"], 3);
    assert_eq!(
        e.q::<i64>("SELECT COUNT(*) FROM tickets WHERE archived_at IS NOT NULL"),
        4
    );
    let text = String::from_utf8(e.run_at(&repo, &["--text", "sweep"]).stdout).unwrap();
    assert!(text.contains("nothing to sweep"), "{text}");
}

#[test]
fn archive_and_unarchive() {
    let e = env();
    let repo = my_app(&e);
    e.ok_at(&repo, &["add", "parent", "--status", "ready"]);
    e.ok_at(
        &repo,
        &["add", "kid", "--parent", "MA-1", "--status", "ready"],
    );
    e.ok_at(&repo, &["start", "MA-1.1"]);
    e.ok_at(&repo, &["done", "MA-1.1", "--force"]);
    e.ok_at(&repo, &["start", "MA-1"]);
    e.ok_at(&repo, &["done", "MA-1", "--force"]);
    let t = e.ok_at(&repo, &["archive", "MA-1"]);
    assert!(!t["archived_at"].is_null());
    assert!(e.archived("MA-1.1"));
    let listed = |extra: &[&str]| {
        let mut a = vec!["list", "--status", "done"];
        a.extend_from_slice(extra);
        e.ok_at(&repo, &a)["tickets"].as_array().unwrap().len()
    };
    assert_eq!(listed(&[]), 0);
    assert_eq!(listed(&["--archived"]), 2);
    // Archiving twice is fine.
    e.ok_at(&repo, &["archive", "MA-1"]);
    // A subtask cannot leave an archived parent alone.
    assert_eq!(
        e.run_at(&repo, &["unarchive", "MA-1.1"]).status.code(),
        Some(4)
    );
    let t = e.ok_at(&repo, &["unarchive", "MA-1"]);
    assert!(t["archived_at"].is_null());
    assert!(!e.archived("MA-1.1"));
    assert_eq!(listed(&[]), 2);
    e.ok_at(&repo, &["unarchive", "MA-1"]);
    assert_eq!(e.run_at(&repo, &["archive", "MA-9"]).status.code(), Some(3));
}

/// A configured `git` run in `dir`, through the shared scrub.
fn git(dir: &Path, args: &[&str]) {
    let out = git_cmd(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}
