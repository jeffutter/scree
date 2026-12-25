//! What the ticket commands do, apart from the command line: typed input in,
//! typed output out. Nothing here parses arguments, prints, exits, or reads
//! stdin, the environment or the current directory; the caller hands in
//! everything through [`Ctx`] and the input structs. A second adapter (the
//! web UI, a test) could call these as they are.
//!
//! Covers add, show, list, edit, ready, draft, start, next, reorder, move,
//! release, done, link, abandon, reopen, archive and unarchive. The queries
//! and edits themselves live in `ticket`; this layer adds the sweep, the
//! `--project` override, git lookups and the argument rules that belong to the
//! command rather than to the database.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::cli::{ForWho, NewStatus};
use crate::error::{Error, Result};
use crate::model::{ListResult, NextResult, Stats, TicketDetail};
use crate::scope::{self, ScopeSel};
use crate::sweep;
use crate::ticket::{self, ListRequest, NextRequest, StatsRequest};
use belay_core::{Caller, Env, Warning};

/// What a call acts with. The caller reads the process (identity, environment,
/// working directory, global `--project`) once and passes it here.
pub struct Ctx<'a> {
    pub identity: &'a Caller,
    pub env: &'a Env,
    /// The caller's directory.
    pub cwd: &'a Path,
    /// The global `--project`.
    pub project: Option<&'a Path>,
    /// Advisories gathered by the automatic sweep during this call, drained
    /// into the result's warnings at the dispatch boundary.
    pub advisor: RefCell<Vec<Warning>>,
}

impl Ctx<'_> {
    /// The automatic sweep of closed worktrees that most commands run first.
    /// Its advisories are pushed into `self.advisor`; the info line stays a
    /// tracing event.
    fn sweep(&self, conn: &mut Connection, scope: Option<&ScopeSel>, project: bool) -> Result<()> {
        let advisories = sweep::sweep_auto(
            conn,
            self.env,
            self.cwd,
            scope,
            if project { self.project } else { None },
        )?;
        self.advisor
            .borrow_mut()
            .extend(advisories.into_iter().map(Warning));
        Ok(())
    }

    /// Drain the advisories gathered so far in this call.
    pub fn take_advisories(&self) -> Vec<Warning> {
        std::mem::take(&mut *self.advisor.borrow_mut())
    }
}

/// `scree list` and the bare `scree`.
pub fn list(conn: &mut Connection, ctx: &Ctx, mut q: ListRequest) -> Result<ListResult> {
    q.scope.with_project_override(ctx.project, ctx.cwd)?;
    ctx.sweep(conn, Some(&q.scope), false)?;
    ticket::list(conn, ctx.cwd, &q, ctx.identity)
}

pub fn next(conn: &mut Connection, ctx: &Ctx, mut q: NextRequest) -> Result<NextResult> {
    q.scope.with_project_override(ctx.project, ctx.cwd)?;
    ctx.sweep(conn, Some(&q.scope), false)?;
    ticket::next(conn, ctx.cwd, &q, ctx.identity)
}

/// `scree stats`: sweeps like `list`, then counts.
pub fn stats(conn: &mut Connection, ctx: &Ctx, mut q: StatsRequest) -> Result<Stats> {
    q.scope.with_project_override(ctx.project, ctx.cwd)?;
    ctx.sweep(conn, Some(&q.scope), false)?;
    ticket::stats(conn, ctx.cwd, &q, ctx.identity)
}

pub fn show(conn: &Connection, id: &str) -> Result<TicketDetail> {
    ticket::show(conn, id)
}

/// Text fields are already read and trimmed (`-` means stdin to the adapter).
pub struct AddInput {
    pub title: String,
    pub description: String,
    pub plan: String,
    pub criteria: Vec<String>,
    pub for_who: ForWho,
    pub status: NewStatus,
    pub key: Option<String>,
    pub parent: Option<String>,
    pub blocked_by: Vec<String>,
}

pub fn add(conn: &mut Connection, ctx: &Ctx, a: &AddInput) -> Result<TicketDetail> {
    ctx.sweep(conn, None, true)?;
    let scope = scope::for_write(ctx.cwd, ctx.project)?;
    ticket::add(
        conn,
        &scope,
        &ticket::NewTicket {
            title: &a.title,
            description: &a.description,
            plan: &a.plan,
            criteria: &a.criteria,
            for_who: a.for_who,
            status: a.status,
            key: a.key.as_deref(),
            parent: a.parent.as_deref(),
            blocked_by: &a.blocked_by,
        },
    )
}

/// A re-parent asked of `edit`.
pub enum Reparent {
    Under(String),
    Detach,
}

/// `None` leaves a field alone.
pub struct EditInput {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub plan: Option<String>,
    pub append: bool,
    pub for_who: Option<ForWho>,
    pub parent: Option<Reparent>,
}

pub fn edit(conn: &mut Connection, ctx: &Ctx, a: &EditInput) -> Result<TicketDetail> {
    ticket::edit(
        conn,
        &a.id,
        &ticket::EditFields {
            title: a.title.as_deref(),
            description: a.description.as_deref(),
            plan: a.plan.as_deref(),
            append: a.append,
            for_who: a.for_who,
            parent: a.parent.as_ref().map(|p| match p {
                Reparent::Under(id) => ticket::ParentChange::Under(id),
                Reparent::Detach => ticket::ParentChange::Detach,
            }),
            expected_updated_at: None,
        },
        ctx.identity,
    )
}

fn transition(
    conn: &mut Connection,
    ctx: &Ctx,
    id: &str,
    action: ticket::Action,
) -> Result<TicketDetail> {
    ticket::transition(conn, id, action, ctx.identity)
}

pub fn ready(conn: &mut Connection, ctx: &Ctx, id: &str) -> Result<TicketDetail> {
    transition(conn, ctx, id, ticket::Action::Ready)
}

pub fn draft(conn: &mut Connection, ctx: &Ctx, id: &str) -> Result<TicketDetail> {
    transition(conn, ctx, id, ticket::Action::Draft)
}

pub fn reopen(conn: &mut Connection, ctx: &Ctx, id: &str) -> Result<TicketDetail> {
    transition(conn, ctx, id, ticket::Action::Reopen)
}

pub fn abandon(conn: &mut Connection, ctx: &Ctx, id: &str, reason: String) -> Result<TicketDetail> {
    transition(conn, ctx, id, ticket::Action::Abandon { reason })
}

/// `handoff` replaces the stored note when given.
pub fn release(
    conn: &mut Connection,
    ctx: &Ctx,
    id: &str,
    handoff: Option<String>,
) -> Result<TicketDetail> {
    transition(conn, ctx, id, ticket::Action::Release { handoff })
}

/// Which ticket `start` claims.
pub enum StartInput {
    /// This one.
    Id(String),
    /// Take over this one if its claim is stale. `older_than` is `Nd`, `Nh`,
    /// `Nm` or an RFC 3339 timestamp; `None` means the default.
    Reclaim {
        id: String,
        older_than: Option<String>,
    },
    /// The first Available ticket, for `for_who` or the caller's Role.
    Next { for_who: Option<ForWho> },
}

/// The claim is one write transaction in `ticket`, so two processes racing for
/// a ticket never both win.
pub fn start(conn: &mut Connection, ctx: &Ctx, input: StartInput) -> Result<TicketDetail> {
    ctx.sweep(conn, None, true)?;
    match input {
        StartInput::Id(id) => transition(conn, ctx, &id, ticket::Action::Start),
        StartInput::Reclaim { id, older_than } => {
            let cutoff = ticket::stale_cutoff(conn, older_than.as_deref())?;
            transition(conn, ctx, &id, ticket::Action::Reclaim { cutoff })
        }
        StartInput::Next { for_who } => {
            let mut scope = ScopeSel::default();
            scope.with_project_override(ctx.project, ctx.cwd)?;
            ticket::start_next(conn, ctx.cwd, &scope, for_who, ctx.identity)
        }
    }
}

/// `done`: the commits made on the way are linked too. `commits` are
/// revisions as the user typed them; git resolves them from `ctx.cwd`.
pub fn done(
    conn: &mut Connection,
    ctx: &Ctx,
    id: &str,
    force: bool,
    commits: &[String],
) -> Result<TicketDetail> {
    ctx.sweep(conn, None, true)?;
    // `done` only records HEAD, so a git that fails (a `safe.directory`
    // refusal, say) costs the link and not the transition.
    let head = match belay_git::head(ctx.cwd) {
        Err(e @ belay_git::Error::Git { .. }) => {
            ctx.advisor
                .borrow_mut()
                .push(Warning(format!("HEAD not recorded: {e}")));
            None
        }
        other => other?,
    };
    let mut links: Vec<ticket::CommitLink> = head
        .iter()
        .map(|h| ticket::CommitLink {
            sha: h.sha.clone(),
            branch: h.branch.clone(),
        })
        .collect();
    links.extend(resolve_links(ctx.cwd, commits, head.as_ref())?);
    transition(
        conn,
        ctx,
        id,
        ticket::Action::Done {
            force,
            commits: links,
        },
    )
}

pub fn link(conn: &mut Connection, ctx: &Ctx, id: &str, shas: &[String]) -> Result<TicketDetail> {
    let head = belay_git::head(ctx.cwd)?;
    let links = resolve_links(ctx.cwd, shas, head.as_ref())?;
    ticket::link(conn, id, &links)
}

/// Resolve user-given revisions to full commit shas through git. A commit that
/// is the current HEAD carries its branch; others carry none. An unknown
/// revision is a usage error.
fn resolve_links(
    cwd: &Path,
    revs: &[String],
    head: Option<&belay_git::Head>,
) -> Result<Vec<ticket::CommitLink>> {
    revs.iter()
        .map(|r| {
            let sha = belay_git::resolve_commit(cwd, r)?
                .ok_or_else(|| Error::Usage(format!("{r} is not a commit in this repository")))?;
            let branch = head.filter(|h| h.sha == sha).and_then(|h| h.branch.clone());
            Ok(ticket::CommitLink { sha, branch })
        })
        .collect()
}

/// Where a reordered ticket goes among its siblings.
pub enum Placement {
    First,
    Last,
    Before(String),
    After(String),
}

pub fn reorder(conn: &mut Connection, id: &str, place: &Placement) -> Result<TicketDetail> {
    ticket::reorder(
        conn,
        id,
        match place {
            Placement::First => ticket::Place::First,
            Placement::Last => ticket::Place::Last,
            Placement::Before(o) => ticket::Place::Before(o),
            Placement::After(o) => ticket::Place::After(o),
        },
    )
}

/// Move a ticket tree to `worktree` (relative to `ctx.cwd`), or to the root
/// checkout when `None`.
pub fn move_tree(
    conn: &mut Connection,
    ctx: &Ctx,
    id: &str,
    worktree: Option<&Path>,
) -> Result<TicketDetail> {
    let worktree: Option<PathBuf> = worktree.map(|p| ctx.cwd.join(p));
    let target = match &worktree {
        Some(p) => ticket::MoveTarget::Worktree(p),
        None => ticket::MoveTarget::Root,
    };
    ticket::move_tree(conn, id, target)
}

pub fn archive(conn: &mut Connection, id: &str, archived: bool) -> Result<TicketDetail> {
    ticket::archive(conn, id, archived)
}
