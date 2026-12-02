//! Where the caller is: not in a repo, in a repo's root checkout, or in a
//! linked worktree. Git does the detection; nothing here parses `.git`.

use belay_git::Scope;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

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

/// The scope of `dir`, through belay-git: `Scope::None` outside a repository
/// (also a bare one), for a directory that does not exist (callers name gone
/// Project roots on purpose and fall back to a lookup by stored path) and for a
/// linked worktree whose root checkout git does not record. A submodule is its
/// own Project. An error (exit 8, storage) means git could not run or reported
/// a path that cannot be made canonical: the scope is unknown, and a write
/// must not guess `LOCAL`.
pub fn detect(dir: &Path) -> Result<Scope> {
    Ok(belay_git::detect(dir)?)
}

/// The scope a write targets: the caller's own repo when inside one, else
/// the repo named by `--project`, else `Unscoped` (the `LOCAL` Project).
/// The root checkout a scope belongs to, if any.
pub fn root_of(s: &Scope) -> Option<&Path> {
    match s {
        Scope::Checkout { root } | Scope::Worktree { root, .. } => Some(root),
        Scope::None => None,
    }
}

/// The scope a write targets: the caller's own repo when inside one, else
/// the repo named by `--project`, else `None` (the `LOCAL` Project).
pub fn for_write(cwd: &Path, project: Option<&Path>) -> Result<Scope> {
    let here = detect(cwd)?;
    if here != Scope::None {
        return Ok(here);
    }
    let Some(p) = project else {
        return Ok(Scope::None);
    };
    match detect(&cwd.join(p))? {
        Scope::None => Err(Error::Invalid(format!(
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
