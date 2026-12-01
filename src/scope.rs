//! Where the caller is: not in a repo, in a repo's root checkout, or in a
//! linked worktree. Git does the detection; nothing here parses `.git`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Outside any repository (also bare repos, which have no root checkout
    /// to scope tickets to).
    Unscoped,
    /// The root checkout of a repository.
    Checkout { root: PathBuf },
    /// A linked worktree; `root` is the repository's root checkout.
    Worktree { root: PathBuf, worktree: PathBuf },
}

/// Which tickets a read looks at; the default is the caller's Worktree. The
/// command line fills it from flags, the web and the TUI from their own state.
#[derive(Debug, Default, Clone)]
pub struct ScopeSel {
    /// Every Worktree of the Project
    pub all_worktrees: bool,
    /// Every Project
    pub all_projects: bool,
    /// Narrow to the Project at this root
    pub project_root: Option<PathBuf>,
}

/// The `--project` override, when it applies: it names the Project unless
/// `cwd` is already inside that same repository.
pub fn project_override(project: Option<&Path>, cwd: &Path) -> Result<Option<PathBuf>> {
    let Some(p) = project else { return Ok(None) };
    let here = detect(cwd)?;
    let there = detect(&cwd.join(p))?;
    Ok((root_of(&here).is_none() || root_of(&here) != root_of(&there)).then(|| p.to_path_buf()))
}

impl ScopeSel {
    /// Apply the global `--project` unless the selection already names a Project.
    pub fn with_project_override(&mut self, project: Option<&Path>, cwd: &Path) -> Result<()> {
        if self.project_root.is_none() && !self.all_projects {
            self.project_root = project_override(project, cwd)?;
        }
        Ok(())
    }
}

/// Run git in `dir` and return trimmed stdout, or `None` on any failure.
fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// The commit a checkout is on: full sha and branch (`None` when detached).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub sha: String,
    pub branch: Option<String>,
}

/// HEAD of the checkout containing `dir`, through the git CLI. `None` outside
/// a repo, in a repo with no commits, or when git fails.
pub fn head(dir: &Path) -> Option<Head> {
    let sha = git_out(dir, &["rev-parse", "--verify", "-q", "HEAD^{commit}"])?;
    let branch = git_out(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    Some(Head { sha, branch })
}

/// Resolve `rev` to a full commit sha in the repo containing `dir`.
pub fn resolve_commit(dir: &Path, rev: &str) -> Option<String> {
    if rev.starts_with('-') {
        return None;
    }
    git_out(
        dir,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
    )
}

/// Detect the scope of `dir` with belay-git. Outside a repository, in a bare
/// repository and in a linked worktree whose root checkout git does not
/// record, the answer is `Unscoped`. A submodule is its own Project. An error
/// (exit 8, storage) means git could not run or reported a path that cannot be
/// made canonical (a directory that does not exist is `Unscoped`, not an
/// error): the scope is unknown, and a write must not guess `LOCAL`.
pub fn detect(dir: &Path) -> Result<Scope> {
    // A directory that is gone has no scope. belay-git calls that an error
    // (git cannot start there), but callers name gone Project roots on purpose
    // (`--project-root`, `sweep --project`, `relink`) and fall back to a lookup
    // by stored path, which an error would skip.
    if !dir.exists() {
        return Ok(Scope::Unscoped);
    }
    Ok(match belay_git::detect(dir)? {
        belay_git::Scope::None => Scope::Unscoped,
        belay_git::Scope::Checkout { root } => Scope::Checkout { root },
        belay_git::Scope::Worktree { root, worktree } => Scope::Worktree { root, worktree },
    })
}

/// The scope a write targets: the caller's own repo when inside one, else
/// the repo named by `--project`, else `Unscoped` (the `LOCAL` Project).
/// The root checkout a scope belongs to, if any.
pub fn root_of(s: &Scope) -> Option<&Path> {
    match s {
        Scope::Checkout { root } | Scope::Worktree { root, .. } => Some(root),
        Scope::Unscoped => None,
    }
}

pub fn for_write(cwd: &Path, project: Option<&Path>) -> Result<Scope> {
    let here = detect(cwd)?;
    if here != Scope::Unscoped {
        return Ok(here);
    }
    let Some(p) = project else {
        return Ok(Scope::Unscoped);
    };
    match detect(&cwd.join(p))? {
        Scope::Unscoped => Err(Error::Invalid(format!(
            "{} is not inside a git repository",
            p.display()
        ))),
        s => Ok(s),
    }
}

/// Paths are stored as text; refuse a path that is not valid UTF-8.
pub fn path_str(p: &Path) -> Result<String> {
    p.to_str()
        .map(String::from)
        .ok_or_else(|| Error::Invalid(format!("path is not valid UTF-8: {}", p.display())))
}
