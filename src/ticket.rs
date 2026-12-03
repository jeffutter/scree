//! Tickets: create, read and list. Ids are `KEY-n` or `KEY-n.m`, composed at read time.

use std::path::Path;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::cli::{ForWho, NewStatus, Status};
use crate::db;
use crate::error::{Error, Result};
use crate::model::{
    Blocked, Blocker, BlockingDecision, Claimer, Comment, Commit, CriteriaSummary, Criterion,
    Decision, ListResult, NextResult, NextTicket, ProjectRef, Stats, Subtask, Ticket, TicketDetail,
};
use crate::project::{self, Project};
use crate::scope::{ScopeSel, path_str};
use belay_core::Caller;
use belay_git::Scope;
use uuid::Uuid;

/// SQL for a ticket's display id; needs aliases `t` (ticket) and `p` (its
/// project).
pub(crate) const ID_EXPR: &str = "p.key || '-' || t.label";

/// SQL for a ticket (alias `t`) with a blocker that is not done. An abandoned
/// blocker still blocks.
const OPEN_BLOCKER_SQL: &str = "EXISTS (SELECT 1 FROM dependencies d
    JOIN tickets b ON b.id = d.blocked_by_id
    WHERE d.ticket_id = t.id AND b.status <> 'done')";

/// SQL for a ticket (alias `t`) linked to a Decision that is still open.
/// Decided and superseded Decisions never block.
const OPEN_DECISION_SQL: &str = "EXISTS (SELECT 1 FROM decision_tickets dt
    JOIN decisions d ON d.id = dt.decision_id
    WHERE dt.ticket_id = t.id AND d.status = 'open')";

/// SQL for a parent (alias `t`) with a subtask that is not settled.
fn open_subtask_sql() -> String {
    format!(
        "EXISTS (SELECT 1 FROM tickets c
    WHERE c.parent_id = t.id AND c.status IN ({}))",
        Status::sql_list(&Status::OPEN)
    )
}

/// Blocked, for a ticket aliased `t`: an unfinished blocker, an unsettled
/// subtask or an open Decision. `start`, `next`, `list` and `show` all use this, so they cannot
/// disagree about what is Available.
fn blocked_sql() -> String {
    format!(
        "({OPEN_BLOCKER_SQL} OR {OPEN_DECISION_SQL} OR {})",
        open_subtask_sql()
    )
}

/// Available, for a ticket aliased `t`, apart from being blocked: ready,
/// not archived, and either top-level or the first unsettled sibling by
/// position among its parent's subtasks. An agent ticket does not queue
/// behind an earlier `--for human` sibling (an agent could never take it, so
/// it would stall the rest); a human ticket still waits on every earlier
/// sibling. Caller-independent, so `list`, `show`, `next` and `start` agree.
fn ready_first_sql() -> String {
    format!(
        "t.status = 'ready' AND t.archived_at IS NULL
    AND (t.parent_id IS NULL OR t.id = (
        SELECT c.id FROM tickets c
        WHERE c.parent_id = t.parent_id AND c.archived_at IS NULL
          AND c.status IN ({})
          AND (t.\"for\" = 'human' OR c.\"for\" = 'agent')
        ORDER BY c.position, c.number LIMIT 1))",
        Status::sql_list(&Status::OPEN)
    )
}

pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// A parsed display id: `SCR-12` has `sub: None`, `SCR-12.3` has `Some(3)`.
#[derive(Debug, PartialEq, Eq)]
pub struct TicketId {
    pub key: String,
    pub number: i64,
    pub sub: Option<i64>,
}

/// Split a display id into its upper-cased key, ticket number and optional
/// subtask number. A bare number, a third level or anything malformed is a
/// usage error.
pub fn parse_id(s: &str) -> Result<TicketId> {
    let bad = || {
        Error::Usage(format!(
            "{s:?} is not a ticket id; ids look like SCR-12 or SCR-12.3 and a bare number is refused"
        ))
    };
    let up = s.trim().to_ascii_uppercase();
    let (key, num) = up.split_once('-').ok_or_else(bad)?;
    if !project::valid_key(key) {
        return Err(bad());
    }
    let mut parts = num.split('.').map(|p| {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        p.parse::<i64>().map_err(|_| bad())
    });
    let number = parts.next().ok_or_else(bad)??;
    let sub = parts.next().transpose()?;
    if parts.next().is_some() {
        return Err(Error::Usage(format!(
            "{s:?} has three levels; tickets nest two deep (SCR-12.3)"
        )));
    }
    Ok(TicketId {
        key: key.to_string(),
        number,
        sub,
    })
}

/// What a list read asks for. The command line, the web UI and the TUI each
/// build one; nothing here parses.
#[derive(Debug, Default)]
pub struct ListRequest {
    /// Default draft, ready and active
    pub status: Vec<Status>,
    pub for_who: Option<ForWho>,
    /// Only tickets claimed by this caller
    pub mine: bool,
    /// Default 50
    pub limit: Option<u32>,
    /// Only tickets done at or after this time: `Nd`, `Nh`, `Nm` or an RFC 3339
    /// timestamp. Applies before `limit`.
    pub done_since: Option<String>,
    pub scope: ScopeSel,
    /// Include archived tickets
    pub archived: bool,
    /// Only the subtasks of this ticket
    pub parent: Option<String>,
    /// Only blocked tickets
    pub blocked: bool,
    /// Only Available tickets: ready, unblocked and first among siblings
    pub available: bool,
    /// Only active tickets whose claim has not been touched for `older_than`
    pub stale: bool,
    /// With `stale`: `Nd`, `Nh`, `Nm` or an RFC 3339 timestamp. Default 4h
    pub older_than: Option<String>,
    /// Only tickets whose id, title or description contains this text.
    /// Case-insensitive for ASCII letters; `%` and `_` match themselves.
    /// Blank means no filter.
    pub search: Option<String>,
}

/// What `next` asks for.
#[derive(Debug, Default)]
pub struct StatsRequest {
    pub scope: ScopeSel,
    /// Count archived tickets too
    pub archived: bool,
}

pub struct NextRequest {
    /// Whose tickets to pick from; defaults to the caller's Role
    pub for_who: Option<ForWho>,
    /// Default 1
    pub limit: Option<u32>,
    pub scope: ScopeSel,
}

pub struct NewTicket<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub plan: &'a str,
    pub criteria: &'a [String],
    pub for_who: ForWho,
    pub status: NewStatus,
    pub key: Option<&'a str>,
    /// Display id of the parent: makes this a subtask.
    pub parent: Option<&'a str>,
    /// Display ids of tickets that must be done first.
    pub blocked_by: &'a [String],
}

/// Create a ticket in the Project and Worktree `scope` names (`Unscoped`
/// means the `LOCAL` Project). With a parent, the ticket is a subtask: it
/// takes the parent's Project and Worktree, and `scope` may only confirm
/// that Project. Numbers come from a counter (the Project's, or the
/// parent's for subtasks) inside the same write transaction and are never
/// handed out twice.
pub fn add(conn: &mut Connection, scope: &Scope, t: &NewTicket) -> Result<TicketDetail> {
    if t.title.trim().is_empty() {
        return Err(Error::Usage("title must not be empty".into()));
    }
    db::write(conn, |tx| {
        let (project_id, parent, number, worktree, label) = if let Some(pid) = t.parent {
            if t.key.is_some() {
                return Err(Error::Usage(
                    "--key applies to a new Project, not to a subtask".into(),
                ));
            }
            let prow = resolve(tx, pid)?;
            let (project_id, grand, status, worktree, plabel): (
                i64,
                Option<i64>,
                String,
                Option<String>,
                String,
            ) = tx.query_row(
                "SELECT project_id, parent_id, status, worktree_path, label FROM tickets WHERE id = ?1",
                [prow],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            if grand.is_some() {
                return Err(Error::Refused(format!(
                    "{pid} is a subtask; tickets nest two levels deep"
                )));
            }
            if Status::is_settled(&status) {
                return Err(Error::Refused(format!(
                    "cannot add a subtask to {pid}, which is {status}"
                )));
            }
            if let Some(root) = scope.root() {
                let named = project::find_by_root(tx, &path_str(root)?)?;
                if named.is_none_or(|p| p.id != project_id) {
                    return Err(Error::Refused(format!(
                        "{pid} belongs to another Project than the one named here"
                    )));
                }
            }
            let number = next_subtask_number(tx, prow)?;
            let label = child_label(tx, project_id, &plabel, number)?;
            (project_id, Some(prow), number, worktree, label)
        } else {
            let (project, worktree) = match scope {
                Scope::None => {
                    if t.key.is_some() {
                        return Err(Error::Usage(
                            "--key applies to a repository Project, not LOCAL tickets".into(),
                        ));
                    }
                    (project::local(tx)?, None)
                }
                Scope::Checkout { root } => {
                    (project::find_or_create(tx, &path_str(root)?, t.key)?, None)
                }
                Scope::Worktree { root, worktree } => (
                    project::find_or_create(tx, &path_str(root)?, t.key)?,
                    Some(path_str(worktree)?),
                ),
            };
            let number = next_ticket_number(tx, project.id)?;
            (project.id, None, number, worktree, number.to_string())
        };
        let position = end_position(tx, project_id, parent, worktree.as_deref(), None)?;
        tx.execute(
            &format!(
                "INSERT INTO tickets (project_id, parent_id, number, label, title, description, plan, status,
                    \"for\", position, worktree_path, next_criterion_number, created_at, updated_at, uuid)
                 VALUES (?1, ?2, ?3, ?12, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, {NOW}, {NOW}, ?13)"
            ),
            params![
                project_id,
                parent,
                number,
                t.title.trim(),
                t.description,
                t.plan,
                t.status.as_str(),
                t.for_who.as_str(),
                position,
                worktree,
                t.criteria.len() as i64 + 1,
                label,
                Uuid::now_v7().to_string(),
            ],
        )?;
        let id = tx.last_insert_rowid();
        for blocker in t.blocked_by {
            // A top-level ticket has no dependents, but a subtask's parent
            // waits on it, so a blocker that waits on the parent is a cycle.
            let b = resolve(tx, blocker)?;
            insert_edge(tx, id, b, blocker)?;
            if waits_for(tx, b, id)? {
                return Err(Error::Refused(format!(
                    "blocked by {blocker} would make a dependency cycle"
                )));
            }
        }
        for (i, text) in t.criteria.iter().enumerate() {
            let n = i as i64 + 1;
            tx.execute(
                "INSERT INTO acceptance_criteria (ticket_id, number, position, text)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, n, n * 1000, text],
            )?;
        }
        build(tx, id)
    })
}

/// The row id of the ticket a display id names; NotFound (exit 3) if none.
pub(crate) fn resolve(conn: &Connection, id: &str) -> Result<i64> {
    let parsed = parse_id(id)?;
    let label = match parsed.sub {
        None => parsed.number.to_string(),
        Some(sub) => format!("{}.{sub}", parsed.number),
    };
    conn.query_row(
        "SELECT t.id FROM tickets t JOIN projects p ON p.id = t.project_id
         WHERE p.key = ?1 AND t.label = ?2",
        params![parsed.key, label],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("no ticket {}-{label}", parsed.key)))
}

/// The label (the id without the Project key) of a new subtask. A subtask of
/// a ticket with a plain label `12` is `12.<n>`. A ticket promoted out of
/// another parent keeps its dotted label, and ids nest two deep, so its
/// subtasks take a fresh Project number instead.
pub(crate) fn child_label(
    tx: &Connection,
    project_id: i64,
    parent_label: &str,
    n: i64,
) -> Result<String> {
    if !parent_label.contains('.') {
        return Ok(format!("{parent_label}.{n}"));
    }
    Ok(next_ticket_number(tx, project_id)?.to_string())
}

/// Take the Project's next ticket number; it is never handed out again.
pub(crate) fn next_ticket_number(tx: &Connection, project_id: i64) -> Result<i64> {
    Ok(tx.query_row(
        "UPDATE projects SET next_ticket_number = next_ticket_number + 1
         WHERE id = ?1 RETURNING next_ticket_number - 1",
        [project_id],
        |r| r.get(0),
    )?)
}

/// Take the parent's next subtask number; it is never handed out again.
pub(crate) fn next_subtask_number(tx: &Connection, parent: i64) -> Result<i64> {
    Ok(tx.query_row(
        "UPDATE tickets SET next_subtask_number = next_subtask_number + 1
         WHERE id = ?1 RETURNING next_subtask_number - 1",
        [parent],
        |r| r.get(0),
    )?)
}

/// The position that puts a ticket last in a sibling set. `moving` is the row
/// being placed when it is already stored, so it does not count itself.
pub(crate) fn end_position(
    tx: &Connection,
    project_id: i64,
    parent: Option<i64>,
    worktree: Option<&str>,
    moving: Option<i64>,
) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT coalesce(max(position), 0) + 1000 FROM tickets
         WHERE project_id = ?1 AND parent_id IS ?2 AND worktree_path IS ?3 AND id IS NOT ?4",
        params![project_id, parent, worktree, moving],
        |r| r.get(0),
    )?)
}

/// Insert `row` blocked-by `blocker` after the Project check. `label` names
/// the blocker in errors. Idempotent. Does not check for cycles.
pub(crate) fn insert_edge(tx: &Connection, row: i64, blocker: i64, label: &str) -> Result<()> {
    let project_of = |r: i64| {
        tx.query_row("SELECT project_id FROM tickets WHERE id = ?1", [r], |x| {
            x.get::<_, i64>(0)
        })
    };
    if project_of(row)? != project_of(blocker)? {
        return Err(Error::Refused(format!(
            "{label} belongs to another Project; dependencies stay within one Project"
        )));
    }
    tx.execute(
        "INSERT OR IGNORE INTO dependencies (ticket_id, blocked_by_id) VALUES (?1, ?2)",
        [row, blocker],
    )?;
    Ok(())
}

/// Whether `target` can be reached from `from` by following "waits for"
/// edges: explicit dependencies, a parent waiting on each subtask, and a
/// subtask waiting on its earlier siblings (`start` enforces that order).
/// A new edge `target` -> `from` closes a cycle exactly when this holds.
pub(crate) fn waits_for(tx: &Connection, from: i64, target: i64) -> Result<bool> {
    Ok(tx.query_row(
        "WITH RECURSIVE edges(a, b) AS (
             SELECT ticket_id, blocked_by_id FROM dependencies
             UNION SELECT parent_id, id FROM tickets WHERE parent_id IS NOT NULL
             UNION SELECT c.id, e.id FROM tickets c
                 JOIN tickets e ON e.parent_id = c.parent_id
                 WHERE (e.position, e.number) < (c.position, c.number)
         ), reach(id) AS (
             SELECT ?1 UNION SELECT edges.b FROM reach JOIN edges ON edges.a = reach.id
         ) SELECT EXISTS (SELECT 1 FROM reach WHERE id = ?2)",
        [from, target],
        |r| r.get(0),
    )?)
}

/// `id` becomes blocked by `blocker`. Refused (exit 4) for a self edge, a
/// different Project, or a cycle. Worktrees of one Project may be mixed.
/// Adding an existing edge changes nothing.
pub fn dep_add(
    conn: &mut Connection,
    id: &str,
    blocker: &str,
    who: &Caller,
) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let (row, b) = (resolve(tx, id)?, resolve(tx, blocker)?);
        if row == b {
            return Err(Error::Refused(format!("{id} cannot be blocked by itself")));
        }
        insert_edge(tx, row, b, blocker)?;
        if waits_for(tx, b, row)? {
            return Err(Error::Refused(format!(
                "{id} blocked by {blocker} would make a dependency cycle"
            )));
        }
        touch(tx, row, who)?;
        build(tx, row)
    })
}

/// Remove the edge; removing one that does not exist is a no-op.
pub fn dep_rm(
    conn: &mut Connection,
    id: &str,
    blocker: &str,
    who: &Caller,
) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let (row, b) = (resolve(tx, id)?, resolve(tx, blocker)?);
        if tx.execute(
            "DELETE FROM dependencies WHERE ticket_id = ?1 AND blocked_by_id = ?2",
            [row, b],
        )? > 0
        {
            touch(tx, row, who)?;
        }
        build(tx, row)
    })
}

pub fn show(conn: &Connection, id: &str) -> Result<TicketDetail> {
    build(conn, resolve(conn, id)?)
}

/// The tickets `id` holds up: its direct dependents, and its parent when it is
/// a subtask. The reverse of the blockers in [`show`], read from the database
/// directly so it sees dependents in other Worktrees, archived or done ones,
/// which a listed set (and so `scree graph`) can miss. `holding` copies the
/// rule of `blocked_by`: a dependency edge holds while this ticket is not
/// `done` (abandoned still holds); a subtask edge holds while this ticket is
/// in an open status.
pub fn blocks(conn: &Connection, id: &str) -> Result<Vec<Blocked>> {
    let row = resolve(conn, id)?;
    let open_sql = Status::sql_list(&Status::OPEN);
    let out = conn
        .prepare(&format!(
            "SELECT * FROM (
               SELECT {ID_EXPR}, t.title, t.status, t.worktree_path,
                      me.status <> 'done' AS holding, t.number AS o1, t.id AS o2
               FROM dependencies d JOIN tickets t ON t.id = d.ticket_id
               JOIN projects p ON p.id = t.project_id
               JOIN tickets me ON me.id = d.blocked_by_id
               WHERE d.blocked_by_id = ?1
               UNION ALL
               SELECT {ID_EXPR}, t.title, t.status, t.worktree_path,
                      me.status IN ({open_sql}), t.number, t.id
               FROM tickets me JOIN tickets t ON t.id = me.parent_id
               JOIN projects p ON p.id = t.project_id
               WHERE me.id = ?1
             ) ORDER BY o1, o2"
        ))?
        .query_map([row], |r| {
            Ok(Blocked {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
                worktree: r.get(3)?,
                holding: r.get(4)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(out)
}

/// Archive or unarchive a ticket, whatever its status (archived is separate
/// from status). Archiving a parent archives its subtasks; unarchiving a
/// parent restores them. A subtask of an archived parent cannot be
/// unarchived alone (Refused). Repeating the request is a no-op.
pub fn archive(conn: &mut Connection, id: &str, archived: bool) -> Result<TicketDetail> {
    let row = resolve(conn, id)?;
    db::write(conn, |tx| {
        if !archived {
            let parent_archived: bool = tx.query_row(
                "SELECT COALESCE(pt.archived_at IS NOT NULL, 0) FROM tickets t
                 LEFT JOIN tickets pt ON pt.id = t.parent_id WHERE t.id = ?1",
                [row],
                |r| r.get(0),
            )?;
            if parent_archived {
                return Err(Error::Refused(format!(
                    "{id} is a subtask of an archived ticket; unarchive the parent"
                )));
            }
        }
        let set = if archived {
            format!("COALESCE(archived_at, {NOW})")
        } else {
            "NULL".to_string()
        };
        tx.execute(
            &format!(
                "UPDATE tickets SET archived_at = {set}, updated_at = {NOW}
                 WHERE (id = ?1 OR parent_id = ?1) AND (archived_at IS NOT NULL) <> ?2"
            ),
            params![row, i64::from(archived)],
        )?;
        build(tx, row)
    })
}

/// A commit to link to a ticket; the caller has already resolved `sha` to a
/// full sha through git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLink {
    pub sha: String,
    pub branch: Option<String>,
}

/// Link commits to a ticket. Linking a sha again keeps the first link.
fn insert_commits(tx: &Connection, row: i64, links: &[CommitLink]) -> Result<()> {
    for l in links {
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO ticket_commits (ticket_id, sha, branch, linked_at)
                 VALUES (?1, ?2, ?3, {NOW})"
            ),
            params![row, l.sha, l.branch],
        )?;
    }
    Ok(())
}

/// Link commits to a ticket in any state.
pub fn link(conn: &mut Connection, id: &str, links: &[CommitLink]) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        insert_commits(tx, row, links)?;
        tx.execute(
            &format!("UPDATE tickets SET updated_at = {NOW} WHERE id = ?1"),
            [row],
        )?;
        build(tx, row)
    })
}

/// One lifecycle move a ticket can be offered, without the inputs the later
/// action call needs (reason, handoff, commits). Reclaim is left out: it needs
/// a stale cutoff and a comparison with the current claimant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Ready,
    Start,
    Release,
    Done,
    ForceDone,
    Abandon,
    Reopen,
    Archive,
    Unarchive,
}

/// The moves worth offering for `d` to a caller with `role`, mirroring the
/// rules in [`transition`] and `tui::state::allowed` (which has a different
/// shape: key labels, no Role). Advisory only: `transition` stays the
/// authority. For example Reopen is listed for any closed ticket but is still
/// refused when its parent is settled, which the detail does not carry.
pub fn available_actions(d: &TicketDetail, role: belay_core::Role) -> Vec<Move> {
    let t = &d.ticket;
    let mut v = vec![];
    match t.status.as_str() {
        "draft" => v.push(Move::Ready),
        "ready" => {
            let human_only = role == belay_core::Role::Agent && t.for_who == "human";
            if t.available && !human_only {
                v.push(Move::Start);
            }
        }
        "active" => v.push(Move::Release),
        _ => {}
    }
    if Status::is_open(&t.status) {
        v.extend([Move::Done, Move::ForceDone, Move::Abandon]);
    } else {
        v.push(Move::Reopen);
    }
    v.push(if t.archived_at.is_some() {
        Move::Unarchive
    } else {
        Move::Archive
    });
    v
}

/// A status change `scree` offers as its own command.
pub enum Action {
    Ready,
    Draft,
    Start,
    /// Take over an active ticket whose claim was last touched before `cutoff`
    /// (an `YYYY-MM-DDTHH:MM:SSZ` timestamp).
    Reclaim {
        cutoff: String,
    },
    /// `handoff` replaces the stored note when given; `None` keeps it.
    Release {
        handoff: Option<String>,
    },
    Done {
        force: bool,
        commits: Vec<CommitLink>,
    },
    Abandon {
        reason: String,
    },
    Reopen,
}

/// Move a ready ticket to active for `who`. The `status = 'ready'` guard
/// makes a lost race a Conflict instead of a double claim.
fn claim(tx: &Connection, row: i64, id: &str, who: &Caller) -> Result<()> {
    // The CHECK needs a non-null session whenever the ticket is
    // active; '' stands for "no session" and reads back as null.
    let n = tx.execute(
        &format!(
            "UPDATE tickets SET status = 'active', claimed_by_author = ?2,
                claimed_by_session = ?3, claim_touched_at = {NOW}, updated_at = {NOW}
             WHERE id = ?1 AND status = 'ready'"
        ),
        params![row, who.author, who.session.as_deref().unwrap_or("")],
    )?;
    if n == 0 {
        return Err(Error::Conflict(format!(
            "{id} was claimed by another caller"
        )));
    }
    Ok(())
}

/// Refuse (Conflict, exit 5) when `who` carries a session and the active
/// claim on `row` belongs to a different one: the claim was reclaimed.
/// Callers without a session (humans, plain shells) may release or finish
/// any ticket.
fn require_claim(tx: &Connection, row: i64, id: &str, who: &Caller) -> Result<()> {
    let Some(mine) = who.session.as_deref() else {
        return Ok(());
    };
    let held: Option<String> = tx.query_row(
        "SELECT claimed_by_session FROM tickets WHERE id = ?1",
        [row],
        |r| r.get(0),
    )?;
    // A sessionless holder (empty session, e.g. a reclaim) owns the claim
    // against every session-carrying caller, whatever its author: authors
    // default to the role name, so two agents share one.
    let lost = match held.as_deref() {
        Some(h) => h != mine,
        None => false,
    };
    if lost {
        return Err(Error::Conflict(format!(
            "{id} is claimed by another session; your claim was lost"
        )));
    }
    Ok(())
}

/// Apply one status transition atomically and return the updated ticket.
/// `db::write` is `BEGIN IMMEDIATE`, so the status check and the update
/// cannot interleave with another writer: two `start`s have one winner.
pub fn transition(
    conn: &mut Connection,
    id: &str,
    action: Action,
    who: &Caller,
) -> Result<TicketDetail> {
    if let Action::Abandon { reason } = &action
        && reason.trim().is_empty()
    {
        return Err(Error::Usage("an abandon reason is required".into()));
    }
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        let (status, for_who): (String, String) = tx.query_row(
            "SELECT status, \"for\" FROM tickets WHERE id = ?1",
            [row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let refuse = |what: &str| {
            Err(Error::Refused(format!(
                "cannot {what} a ticket that is {status}"
            )))
        };
        let open = Status::is_open(&status);
        match action {
            Action::Ready => {
                if status != "draft" {
                    return refuse("ready");
                }
                tx.execute(
                    &format!(
                        "UPDATE tickets SET status = 'ready', updated_at = {NOW} WHERE id = ?1"
                    ),
                    [row],
                )?;
            }
            Action::Draft => {
                if status != "ready" {
                    return refuse("draft");
                }
                tx.execute(
                    &format!(
                        "UPDATE tickets SET status = 'draft', updated_at = {NOW} WHERE id = ?1"
                    ),
                    [row],
                )?;
            }
            Action::Start => {
                if status == "active" {
                    return Err(Error::Conflict(format!("{id} is already active")));
                }
                if status != "ready" {
                    return refuse("start");
                }
                let blocked: bool = tx.query_row(
                    &format!("SELECT {} FROM tickets t WHERE t.id = ?1", blocked_sql()),
                    [row],
                    |r| r.get(0),
                )?;
                if blocked {
                    return Err(Error::Refused(format!("{id} is blocked and not Available")));
                }
                let first: bool = tx.query_row(
                    &format!(
                        "SELECT {} FROM tickets t WHERE t.id = ?1",
                        ready_first_sql()
                    ),
                    [row],
                    |r| r.get(0),
                )?;
                if !first {
                    let waits_on = if for_who == "human" {
                        "subtask"
                    } else {
                        "agent subtask (human subtasks do not hold it up)"
                    };
                    return Err(Error::Refused(format!(
                        "{id} is not the first unsettled {waits_on} of its parent"
                    )));
                }
                if who.role == belay_core::Role::Agent && for_who == "human" {
                    return Err(Error::Refused(format!("{id} is for a human")));
                }
                claim(tx, row, id, who)?;
            }
            Action::Reclaim { cutoff } => {
                if status != "active" {
                    return refuse("reclaim");
                }
                if who.role == belay_core::Role::Agent && for_who == "human" {
                    return Err(Error::Refused(format!("{id} is for a human")));
                }
                let (author, session, touched): (String, String, Option<String>) = tx.query_row(
                    "SELECT claimed_by_author, claimed_by_session, claim_touched_at
                     FROM tickets WHERE id = ?1",
                    [row],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                if !touched.as_deref().is_some_and(|t| t < cutoff.as_str()) {
                    return Err(Error::Refused(format!("{id}: claim is not stale")));
                }
                // The guard repeats the staleness test so the update, not the
                // read above, decides a race.
                let n = tx.execute(
                    &format!(
                        "UPDATE tickets SET claimed_by_author = ?2, claimed_by_session = ?3,
                            claim_touched_at = {NOW}, updated_at = {NOW}
                         WHERE id = ?1 AND status = 'active' AND claim_touched_at < ?4"
                    ),
                    params![
                        row,
                        who.author,
                        who.session.as_deref().unwrap_or(""),
                        cutoff
                    ],
                )?;
                if n == 0 {
                    return Err(Error::Conflict(format!(
                        "{id} was reclaimed by another caller"
                    )));
                }
                let prev = if session.is_empty() {
                    author
                } else {
                    format!("{author}/{session}")
                };
                tx.execute(
                    &format!(
                        "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
                    ),
                    params![
                        row,
                        who.author,
                        who.session,
                        who.role_label,
                        format!("reclaimed stale claim from {prev}")
                    ],
                )?;
            }
            Action::Release { handoff } => {
                if status != "active" {
                    return refuse("release");
                }
                require_claim(tx, row, id, who)?;
                tx.execute(
                    &format!(
                        "UPDATE tickets SET status = 'ready', claimed_by_author = NULL,
                            claimed_by_session = NULL, claim_touched_at = NULL,
                            handoff = coalesce(?2, handoff), updated_at = {NOW} WHERE id = ?1"
                    ),
                    params![row, handoff],
                )?;
            }
            Action::Done { force, commits } => {
                if !open {
                    return refuse("finish");
                }
                if status == "active" {
                    require_claim(tx, row, id, who)?;
                }
                let open_children: i64 = tx.query_row(
                    &format!(
                        "SELECT count(*) FROM tickets
                     WHERE parent_id = ?1 AND status IN ({})",
                        Status::sql_list(&Status::OPEN)
                    ),
                    [row],
                    |r| r.get(0),
                )?;
                if open_children > 0 {
                    return Err(Error::Refused(format!(
                        "{id} has {open_children} open subtasks; settle them first (--force does not skip this)"
                    )));
                }
                let unchecked: i64 = tx.query_row(
                    "SELECT count(*) FROM acceptance_criteria WHERE ticket_id = ?1 AND checked = 0",
                    [row],
                    |r| r.get(0),
                )?;
                if unchecked > 0 && !force {
                    return Err(Error::Refused(format!(
                        "{id} has {unchecked} unchecked criteria; check them or pass --force"
                    )));
                }
                tx.execute(
                    &format!(
                        "UPDATE tickets SET status = 'done', done_at = {NOW},
                            claimed_by_author = NULL, claimed_by_session = NULL, claim_touched_at = NULL,
                            handoff = '', updated_at = {NOW} WHERE id = ?1"
                    ),
                    [row],
                )?;
                insert_commits(tx, row, &commits)?;
            }
            Action::Abandon { reason } => {
                if !open {
                    return refuse("abandon");
                }
                tx.execute(
                    &format!(
                        "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
                    ),
                    params![row, who.author, who.session, who.role_label, reason],
                )?;
                let children: Vec<i64> = tx
                    .prepare(&format!(
                        "SELECT id FROM tickets
                         WHERE parent_id = ?1 AND status IN ({})",
                        Status::sql_list(&Status::OPEN)
                    ))?
                    .query_map([row], |r| r.get(0))?
                    .collect::<std::result::Result<_, _>>()?;
                let parent_id = display_id(tx, row)?;
                // The parent and each open subtask: a comment, then abandoned.
                for (target, body) in std::iter::once((row, None)).chain(
                    children
                        .into_iter()
                        .map(|c| (c, Some(format!("Parent {parent_id} abandoned")))),
                ) {
                    if let Some(body) = body {
                        tx.execute(
                            &format!(
                                "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
                                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
                            ),
                            params![target, who.author, who.session, who.role_label, body],
                        )?;
                    }
                    tx.execute(
                        &format!(
                            "UPDATE tickets SET status = 'abandoned', claimed_by_author = NULL,
                                claimed_by_session = NULL, claim_touched_at = NULL, updated_at = {NOW} WHERE id = ?1"
                        ),
                        [target],
                    )?;
                }
            }
            Action::Reopen => {
                if open {
                    return refuse("reopen");
                }
                let parent_status: Option<String> = tx
                    .query_row(
                        "SELECT pt.status FROM tickets t JOIN tickets pt ON pt.id = t.parent_id
                         WHERE t.id = ?1",
                        [row],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(ps) = parent_status
                    && Status::is_settled(&ps)
                {
                    return Err(Error::Refused(format!(
                        "cannot reopen {id}: its parent is {ps}; reopen the parent first"
                    )));
                }
                tx.execute(
                    &format!(
                        "UPDATE tickets SET status = 'ready', done_at = NULL,
                            updated_at = {NOW} WHERE id = ?1"
                    ),
                    [row],
                )?;
            }
        }
        build(tx, row)
    })
}

/// Split `SCR-12#2` at the last `#` into the ticket id and criterion number.
pub fn parse_criterion_ref(s: &str) -> Result<(&str, i64)> {
    let bad = || {
        Error::Usage(format!(
            "{s:?} is not a criterion reference; refs look like SCR-12#2"
        ))
    };
    let (id, n) = s.trim().rsplit_once('#').ok_or_else(bad)?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    parse_id(id)?;
    Ok((id, n.parse().map_err(|_| bad())?))
}

/// The display id (`SCR-12` or `SCR-12.3`) of a ticket row.
pub(crate) fn display_id(conn: &Connection, row: i64) -> Result<String> {
    Ok(conn.query_row(
        &format!(
            "SELECT {ID_EXPR} FROM tickets t JOIN projects p ON p.id = t.project_id
             LEFT JOIN tickets pt ON pt.id = t.parent_id WHERE t.id = ?1"
        ),
        [row],
        |r| r.get(0),
    )?)
}

/// Bump `updated_at` only. A reorder changes the ticket but is not the
/// claimant working, so it must not reset the stale-claim clock.
fn bump_updated(tx: &Connection, row: i64) -> Result<()> {
    tx.execute(
        &format!("UPDATE tickets SET updated_at = {NOW} WHERE id = ?1"),
        [row],
    )?;
    Ok(())
}

/// Bump `updated_at`. `claim_touched_at` is refreshed only when the ticket is
/// active and `who` is the claim holder (same author and session, a missing
/// session being `''`); anyone else's change leaves the stale clock alone, so a
/// crashed agent's ticket stays reclaimable.
pub(crate) fn touch(tx: &Connection, row: i64, who: &Caller) -> Result<()> {
    tx.execute(
        &format!(
            "UPDATE tickets SET updated_at = {NOW},
                claim_touched_at = CASE WHEN status = 'active'
                    AND claimed_by_author = ?2 AND coalesce(claimed_by_session, '') = ?3
                    THEN {NOW} ELSE claim_touched_at END
             WHERE id = ?1"
        ),
        params![row, who.author, who.session.as_deref().unwrap_or("")],
    )?;
    Ok(())
}

/// Append a criterion. The ticket's counter only grows, so a removed
/// number is never handed out again. Allowed on closed tickets: criteria
/// and comments are notes.
pub fn criteria_add(
    conn: &mut Connection,
    id: &str,
    text: &str,
    who: &Caller,
) -> Result<TicketDetail> {
    if text.trim().is_empty() {
        return Err(Error::Usage("criterion text must not be empty".into()));
    }
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        let n: i64 = tx.query_row(
            "UPDATE tickets SET next_criterion_number = next_criterion_number + 1
             WHERE id = ?1 RETURNING next_criterion_number - 1",
            [row],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO acceptance_criteria (ticket_id, number, position, text)
             VALUES (?1, ?2, (SELECT coalesce(max(position), 0) + 1000
                              FROM acceptance_criteria WHERE ticket_id = ?1), ?3)",
            params![row, n, text.trim()],
        )?;
        touch(tx, row, who)?;
        build(tx, row)
    })
}

/// Resolve a criterion ref to the ticket row, then run `f` on (ticket, number)
/// and require that it changed exactly one criterion.
fn on_criterion(
    conn: &mut Connection,
    target: &str,
    who: &Caller,
    f: impl FnOnce(&Connection, i64, i64) -> Result<usize>,
) -> Result<TicketDetail> {
    let (id, n) = parse_criterion_ref(target)?;
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        if f(tx, row, n)? == 0 {
            return Err(Error::NotFound(format!("no criterion {target}")));
        }
        touch(tx, row, who)?;
        build(tx, row)
    })
}

pub fn criteria_rm(conn: &mut Connection, target: &str, who: &Caller) -> Result<TicketDetail> {
    on_criterion(conn, target, who, |tx, row, n| {
        Ok(tx.execute(
            "DELETE FROM acceptance_criteria WHERE ticket_id = ?1 AND number = ?2",
            params![row, n],
        )?)
    })
}

/// Mark checked. Checking again overwrites the checker, time and evidence.
pub fn check(
    conn: &mut Connection,
    target: &str,
    evidence: Option<&str>,
    who: &Caller,
) -> Result<TicketDetail> {
    if evidence.is_some_and(|e| e.trim().is_empty()) {
        return Err(Error::Usage("evidence must not be empty".into()));
    }
    on_criterion(conn, target, who, |tx, row, n| {
        Ok(tx.execute(
            &format!(
                "UPDATE acceptance_criteria SET checked = 1, evidence = ?3,
                    checked_by_author = ?4, checked_by_session = ?5, checked_at = {NOW}
                 WHERE ticket_id = ?1 AND number = ?2"
            ),
            params![row, n, evidence, who.author, who.session],
        )?)
    })
}

pub fn uncheck(conn: &mut Connection, target: &str, who: &Caller) -> Result<TicketDetail> {
    on_criterion(conn, target, who, |tx, row, n| {
        Ok(tx.execute(
            "UPDATE acceptance_criteria SET checked = 0, evidence = NULL,
                checked_by_author = NULL, checked_by_session = NULL, checked_at = NULL
             WHERE ticket_id = ?1 AND number = ?2",
            params![row, n],
        )?)
    })
}

pub fn comment_add(
    conn: &mut Connection,
    id: &str,
    body: &str,
    who: &Caller,
) -> Result<TicketDetail> {
    if body.trim().is_empty() {
        return Err(Error::Usage("comment body must not be empty".into()));
    }
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        tx.execute(
            &format!(
                "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
            ),
            params![row, who.author, who.session, who.role_label, body],
        )?;
        touch(tx, row, who)?;
        build(tx, row)
    })
}

/// Any caller may delete any comment, including ones scree wrote.
pub fn comment_rm(
    conn: &mut Connection,
    id: &str,
    comment_id: i64,
    who: &Caller,
) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        let n = tx.execute(
            "DELETE FROM comments WHERE id = ?1 AND ticket_id = ?2",
            params![comment_id, row],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("no comment {comment_id} on {id}")));
        }
        touch(tx, row, who)?;
        build(tx, row)
    })
}

/// Refuse (Conflict, exit 5) when the caller passed the `updated_at` it
/// loaded and the ticket row has moved since. `None` skips the check. Call it
/// inside the write transaction before any change. `updated_at` has one-second
/// resolution, so a change within the same second as the load goes unseen.
fn check_fresh(tx: &Connection, row: i64, id: &str, expected: Option<&str>) -> Result<()> {
    let Some(exp) = expected else { return Ok(()) };
    let cur: String = tx.query_row("SELECT updated_at FROM tickets WHERE id = ?1", [row], |r| {
        r.get(0)
    })?;
    if cur != exp {
        return Err(Error::Conflict(format!(
            "{id} changed since you loaded it (updated_at is now {cur}, expected {exp}); reload and retry"
        )));
    }
    Ok(())
}

/// Replace a comment's body in place. Id, author, session, role and
/// created_at are kept; `edited_at` records the edit. Any caller may edit any
/// comment, as with `comment_rm`.
///
/// `expected_updated_at` is the ticket's `updated_at` from a prior
/// `TicketDetail`: when it no longer matches, nothing changes and the result
/// is `Error::Conflict`. `None` skips the check.
pub fn comment_edit(
    conn: &mut Connection,
    id: &str,
    comment_id: i64,
    body: &str,
    who: &Caller,
    expected_updated_at: Option<&str>,
) -> Result<TicketDetail> {
    if body.trim().is_empty() {
        return Err(Error::Usage("comment body must not be empty".into()));
    }
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        check_fresh(tx, row, id, expected_updated_at)?;
        let n = tx.execute(
            &format!(
                "UPDATE comments SET body = ?1, edited_at = {NOW}
                 WHERE id = ?2 AND ticket_id = ?3"
            ),
            params![body, comment_id, row],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("no comment {comment_id} on {id}")));
        }
        touch(tx, row, who)?;
        build(tx, row)
    })
}

/// What `edit` may change; `None` leaves a field alone.
pub struct EditFields<'a> {
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub plan: Option<&'a str>,
    /// Add to description and plan instead of replacing them.
    pub append: bool,
    pub for_who: Option<ForWho>,
    pub parent: Option<ParentChange<'a>>,
    /// The ticket's `updated_at` from a prior `TicketDetail`. When it no
    /// longer matches, `edit` changes nothing and returns `Error::Conflict`.
    /// `None` skips the check.
    pub expected_updated_at: Option<&'a str>,
}

/// A re-parent requested through `edit`.
#[derive(Clone, Copy)]
pub enum ParentChange<'a> {
    /// `--no-parent`: promote a subtask to a top-level ticket.
    Detach,
    /// `--parent ID`: make the ticket a subtask of another top-level ticket.
    Under(&'a str),
}

/// Re-parent `row` inside the caller's write transaction. The row (plan,
/// criteria, comments, status, commits, dependency edges) and its label, so
/// its id, are kept; only the parent, the internal sibling number, the
/// worktree and the position change, and a comment records the move. Every refusal is
/// `Error::Refused` (exit 4) and the caller's transaction rolls back.
fn reparent(tx: &Connection, row: i64, change: ParentChange, who: &Caller) -> Result<()> {
    let old_id = display_id(tx, row)?;
    let (project_id, old_parent, status, for_who, archived, worktree): (
        i64,
        Option<i64>,
        String,
        String,
        bool,
        Option<String>,
    ) = tx.query_row(
        "SELECT project_id, parent_id, status, \"for\", archived_at IS NOT NULL, worktree_path
         FROM tickets WHERE id = ?1",
        [row],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;
    if status == "active" {
        return Err(Error::Refused(format!(
            "{old_id} is active and claimed; release it before changing its parent"
        )));
    }
    if archived {
        return Err(Error::Refused(format!(
            "{old_id} is archived and cannot be re-parented"
        )));
    }
    if who.role == belay_core::Role::Agent && for_who == "human" {
        return Err(Error::Refused(format!(
            "{old_id} is for a human; an agent may only re-parent tickets for agent"
        )));
    }
    let (new_parent, number, worktree) = match change {
        ParentChange::Detach => {
            if old_parent.is_none() {
                return Err(Error::Refused(format!("{old_id} is already top-level")));
            }
            (None, next_ticket_number(tx, project_id)?, worktree)
        }
        ParentChange::Under(pid) => {
            let prow = resolve(tx, pid)?;
            if prow == row {
                return Err(Error::Refused(format!("{old_id} cannot be its own parent")));
            }
            let (p_project, p_grand, p_status, p_worktree): (
                i64,
                Option<i64>,
                String,
                Option<String>,
            ) = tx.query_row(
                "SELECT project_id, parent_id, status, worktree_path FROM tickets WHERE id = ?1",
                [prow],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            if p_grand.is_some() {
                return Err(Error::Refused(format!(
                    "{pid} is a subtask; tickets nest two levels deep"
                )));
            }
            if p_project != project_id {
                return Err(Error::Refused(format!(
                    "{pid} is in a different Project than {old_id}; tickets never change Project"
                )));
            }
            if Status::is_settled(&p_status) {
                return Err(Error::Refused(format!(
                    "cannot move {old_id} under {pid}, which is {p_status}"
                )));
            }
            if old_parent == Some(prow) {
                return Err(Error::Refused(format!("{old_id} is already under {pid}")));
            }
            let has_children: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM tickets WHERE parent_id = ?1)",
                [row],
                |r| r.get(0),
            )?;
            if has_children {
                return Err(Error::Refused(format!(
                    "{old_id} has subtasks and cannot become a subtask; move or promote its subtasks first"
                )));
            }
            (Some(prow), next_subtask_number(tx, prow)?, p_worktree)
        }
    };
    let position = end_position(tx, project_id, new_parent, worktree.as_deref(), Some(row))?;
    tx.execute(
        &format!(
            "UPDATE tickets SET parent_id = ?2, number = ?3, worktree_path = ?4, position = ?5,
                updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![row, new_parent, number, worktree, position],
    )?;
    // Every new cycle passes through `row`, the only ticket whose edges changed:
    // it waits on its blockers and earlier siblings.
    let successors: Vec<i64> = tx
        .prepare(
            "SELECT blocked_by_id FROM dependencies WHERE ticket_id = ?1
             UNION SELECT e.id FROM tickets c JOIN tickets e ON e.parent_id = c.parent_id
                 WHERE c.id = ?1 AND (e.position, e.number) < (c.position, c.number)",
        )?
        .query_map([row], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    for s in successors {
        if waits_for(tx, s, row)? {
            return Err(Error::Refused(format!(
                "re-parenting {old_id} would make a dependency cycle"
            )));
        }
    }
    let note = match new_parent {
        Some(p) => format!(
            "Re-parented: {old_id} is now a subtask of {}",
            display_id(tx, p)?
        ),
        None => format!("Re-parented: {old_id} is now a top-level ticket"),
    };
    tx.execute(
        &format!(
            "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
        ),
        params![row, who.author, who.session, who.role_label, note],
    )?;
    Ok(())
}

/// `old` followed by `new`, separated by a blank line.
/// Trims both sides so whitespace already in the stored row cannot produce a stray blank line.
/// Callers guard against an empty `new` before reaching here (the adapter's stdin read,
/// `edit()` for `--append`); the `new.is_empty()` branch normalises whitespace-only input.
fn appended(old: &str, new: &str) -> String {
    let old = old.trim();
    let new = new.trim();
    if old.is_empty() {
        new.to_string()
    } else if new.is_empty() {
        old.to_string()
    } else {
        format!("{old}\n\n{new}")
    }
}

pub fn edit(conn: &mut Connection, id: &str, f: &EditFields, who: &Caller) -> Result<TicketDetail> {
    if f.title.is_none()
        && f.description.is_none()
        && f.plan.is_none()
        && f.for_who.is_none()
        && f.parent.is_none()
    {
        return Err(Error::Usage(
            "nothing to edit; pass --title, --description, --plan, --for, --parent or --no-parent"
                .into(),
        ));
    }
    if f.append && f.description.is_none() && f.plan.is_none() {
        return Err(Error::Usage(
            "--append needs --description or --plan".into(),
        ));
    }
    if f.append
        && [f.description, f.plan]
            .into_iter()
            .flatten()
            .any(|t| t.trim().is_empty())
    {
        return Err(Error::Usage("--append needs text to append".into()));
    }
    if f.title.is_some_and(|t| t.trim().is_empty()) {
        return Err(Error::Usage("title must not be empty".into()));
    }
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        check_fresh(tx, row, id, f.expected_updated_at)?;
        if let Some(change) = f.parent {
            reparent(tx, row, change, who)?;
        }
        let (status, for_who, description, plan): (String, String, String, String) = tx.query_row(
            "SELECT status, \"for\", description, plan FROM tickets WHERE id = ?1",
            [row],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let pick = |old: &str, new: Option<&str>| match new {
            None => old.to_string(),
            Some(n) if f.append => appended(old, n),
            Some(n) => n.to_string(),
        };
        let mut new_for = for_who.clone();
        let mut release = false;
        if let Some(w) = f.for_who
            && w.as_str() != for_who
        {
            if who.role == belay_core::Role::Agent && w != ForWho::Human {
                return Err(Error::Refused(
                    "an agent may only reassign a ticket to human".into(),
                ));
            }
            new_for = w.as_str().to_string();
            release = status == "active";
        }
        tx.execute(
            &format!(
                "UPDATE tickets SET title = coalesce(?2, title), description = ?3, plan = ?4,
                    \"for\" = ?5,
                    status = CASE WHEN ?6 THEN 'ready' ELSE status END,
                    claimed_by_author = CASE WHEN ?6 THEN NULL ELSE claimed_by_author END,
                    claimed_by_session = CASE WHEN ?6 THEN NULL ELSE claimed_by_session END,
                    claim_touched_at = CASE WHEN ?6 THEN NULL
                        WHEN status = 'active' AND claimed_by_author = ?7
                            AND coalesce(claimed_by_session, '') = ?8 THEN {NOW}
                        ELSE claim_touched_at END,
                    updated_at = {NOW}
                 WHERE id = ?1"
            ),
            params![
                row,
                f.title.map(str::trim),
                pick(&description, f.description),
                pick(&plan, f.plan),
                new_for,
                release,
                who.author,
                who.session.as_deref().unwrap_or(""),
            ],
        )?;
        build(tx, row)
    })
}

/// Which tickets a `list` looks at.
pub(crate) enum Where {
    /// One Worktree of a Project (`None` is the root checkout).
    Worktree(i64, Option<String>),
    Project(i64),
    All,
}

/// An explicit scope for callers with no working directory (the web UI):
/// which rows a read looks at, named by Project key and Worktree path as
/// `list_with_counts` reports them. The CLI never builds one; it derives its
/// scope from the cwd and flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeFilter {
    /// Every Project.
    All,
    /// One Project, every Worktree.
    Project { key: String },
    /// One Worktree of a Project; `path: None` is the root checkout.
    Worktree { key: String, path: Option<String> },
}

/// Turn an explicit [`ScopeFilter`] into a [`Where`]. An unknown Project key,
/// or a Worktree path no unarchived ticket of that Project carries (the same
/// test `list_with_counts` uses to list a Worktree), is NotFound. Reads only
/// the database: no git call, so a Worktree removed on disk still resolves
/// until a sweep has archived its tickets.
fn resolve_filter(conn: &Connection, f: &ScopeFilter) -> Result<Where> {
    let (key, path) = match f {
        ScopeFilter::All => return Ok(Where::All),
        ScopeFilter::Project { key } => (key, None),
        ScopeFilter::Worktree { key, path } => (key, path.as_ref()),
    };
    let project = project::find_by_key(conn, key)?
        .ok_or_else(|| Error::NotFound(format!("no Project {key}")))?;
    let Some(path) = path else {
        return Ok(if matches!(f, ScopeFilter::Project { .. }) {
            Where::Project(project.id)
        } else {
            Where::Worktree(project.id, None)
        });
    };
    let known: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tickets
         WHERE project_id = ?1 AND worktree_path = ?2 AND archived_at IS NULL)",
        params![project.id, path],
        |r| r.get(0),
    )?;
    if known {
        Ok(Where::Worktree(project.id, Some(path.clone())))
    } else {
        Err(Error::NotFound(format!("no Worktree {path} in {key}")))
    }
}

fn root_project(conn: &Connection, root: &Path) -> Result<Option<Project>> {
    project::find_by_root(conn, &path_str(root)?)
}

fn resolve_where(conn: &Connection, cwd: &Path, a: &ScopeSel) -> Result<Option<Where>> {
    if a.all_projects {
        return Ok(Some(Where::All));
    }
    if let Some(p) = &a.project_root {
        let full = cwd.join(p);
        let found = match belay_git::detect(&full)? {
            Scope::Checkout { root } | Scope::Worktree { root, .. } => root_project(conn, &root)?,
            Scope::None => project::find_by_path(conn, &full)?,
        };
        return match found {
            Some(pr) => Ok(Some(Where::Project(pr.id))),
            None => Err(Error::NotFound(format!("no Project at {}", p.display()))),
        };
    }
    let (project, worktree) = match belay_git::detect(cwd)? {
        Scope::None => (Some(project::local(conn)?), None),
        Scope::Checkout { root } => (root_project(conn, &root)?, None),
        Scope::Worktree { root, worktree } => {
            (root_project(conn, &root)?, Some(path_str(&worktree)?))
        }
    };
    // A repository never seen before has no tickets, and a read creates nothing.
    Ok(project.map(|p| {
        if a.all_worktrees {
            Where::Project(p.id)
        } else {
            Where::Worktree(p.id, worktree)
        }
    }))
}

/// The Project ids `a`'s scope reaches: `Some(None)` for every Project,
/// `Some(Some(id))` for one, `None` when the scope holds nothing (a repository
/// never seen before). Worktrees do not narrow it: a Decision belongs to a
/// Project, so `--all-worktrees` equals the default.
pub(crate) fn scope_project(
    conn: &Connection,
    cwd: &Path,
    a: &ScopeSel,
) -> Result<Option<Option<i64>>> {
    Ok(resolve_where(conn, cwd, a)?.map(|w| where_project(&w)))
}

/// The Project a [`Where`] reaches (`None` for every Project).
pub(crate) fn where_project(w: &Where) -> Option<i64> {
    match w {
        Where::All => None,
        Where::Project(id) | Where::Worktree(id, _) => Some(*id),
    }
}

/// Like [`scope_project`] for an explicit [`ScopeFilter`].
pub(crate) fn filter_project(conn: &Connection, f: &ScopeFilter) -> Result<Option<i64>> {
    Ok(where_project(&resolve_filter(conn, f)?))
}

/// The WHERE conditions and arguments that restrict a query on `tickets t`
/// to `scope`.
fn where_conds(scope: &Where) -> (Vec<String>, Vec<Sql>) {
    let mut conds: Vec<String> = vec![];
    let mut args: Vec<Sql> = vec![];
    match scope {
        Where::All => {}
        Where::Project(id) => {
            conds.push("t.project_id = ?".into());
            args.push(Sql::Integer(*id));
        }
        Where::Worktree(id, wt) => {
            conds.push("t.project_id = ?".into());
            args.push(Sql::Integer(*id));
            conds.push("t.worktree_path IS ?".into());
            args.push(wt.clone().map_or(Sql::Null, Sql::Text));
        }
    }
    (conds, args)
}

/// Ticket row ids matching `conds` in `(project key, position, number)`
/// order, so a read across Projects groups by Project key first.
fn select_ids(
    conn: &Connection,
    conds: &[String],
    mut args: Vec<Sql>,
    limit: u32,
) -> Result<Vec<i64>> {
    args.push(Sql::Integer(i64::from(limit)));
    let sql = format!(
        "SELECT t.id FROM tickets t JOIN projects p ON p.id = t.project_id
         WHERE {} ORDER BY p.key, t.position, t.number LIMIT ?",
        if conds.is_empty() {
            "1".to_string()
        } else {
            conds.join(" AND ")
        }
    );
    Ok(conn
        .prepare(&sql)?
        .query_map(params_from_iter(args), |r| r.get::<_, i64>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

/// Resolve a time bound (`Nd`, `Nh`, `Nm` ago, or an RFC 3339 timestamp) to
/// the `YYYY-MM-DDTHH:MM:SSZ` form timestamps are stored in, using SQLite's
/// date functions so no time dependency is needed. `flag` names the option
/// in the error.
pub(crate) fn time_bound(conn: &Connection, flag: &str, when: &str) -> Result<String> {
    let bad = || {
        Error::Usage(format!(
            "invalid {flag} {when:?}: use an RFC 3339 timestamp or Nd, Nh or Nm (ago)"
        ))
    };
    let when = when.trim();
    let ago = ['d', 'h', 'm'].iter().find_map(|&u| {
        let n: u32 = when.strip_suffix(u)?.parse().ok()?;
        let unit = match u {
            'd' => "days",
            'h' => "hours",
            _ => "minutes",
        };
        Some(format!("-{n} {unit}"))
    });
    let (expr, arg) = match ago {
        Some(a) => ("strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)", a),
        None => ("strftime('%Y-%m-%dT%H:%M:%SZ', ?)", when.to_string()),
    };
    let bound: Option<String> = conn.query_row(&format!("SELECT {expr}"), [arg], |r| r.get(0))?;
    bound.ok_or_else(bad)
}

/// A claim untouched for this long is stale unless `--older-than` says otherwise.
pub const DEFAULT_STALE_AFTER: &str = "4h";

/// The cutoff before which a claim counts as stale.
pub fn stale_cutoff(conn: &Connection, older_than: Option<&str>) -> Result<String> {
    time_bound(
        conn,
        "--older-than",
        older_than.unwrap_or(DEFAULT_STALE_AFTER),
    )
}

pub fn list(
    conn: &Connection,
    cwd: &Path,
    a: &ListRequest,
    identity: &Caller,
) -> Result<ListResult> {
    let scope = resolve_where(conn, cwd, &a.scope)?;
    list_where(conn, scope.as_ref(), a, identity)
}

/// `list` for an explicit scope. `a.scope` is ignored: `filter` decides which
/// tickets are read. The board and the dependency graph are built from this
/// result too.
pub fn list_in(
    conn: &Connection,
    filter: &ScopeFilter,
    a: &ListRequest,
    identity: &Caller,
) -> Result<ListResult> {
    let scope = resolve_filter(conn, filter)?;
    list_where(conn, Some(&scope), a, identity)
}

fn list_where(
    conn: &Connection,
    scope: Option<&Where>,
    a: &ListRequest,
    identity: &Caller,
) -> Result<ListResult> {
    let Some((conds, args)) = list_conds(conn, scope, a, identity)? else {
        return Ok(ListResult { tickets: vec![] });
    };
    let ids = select_ids(conn, &conds, args, a.limit.unwrap_or(50))?;
    let tickets = ids
        .into_iter()
        .map(|id| build_summary(conn, id))
        .collect::<Result<Vec<_>>>()?;
    Ok(ListResult { tickets })
}

/// The number of tickets `list_in` would return for `a` if `a.limit` were
/// unset: the same conditions, no cap. `a.scope` is ignored.
pub fn count_in(
    conn: &Connection,
    filter: &ScopeFilter,
    a: &ListRequest,
    identity: &Caller,
) -> Result<u64> {
    let scope = resolve_filter(conn, filter)?;
    let Some((conds, args)) = list_conds(conn, Some(&scope), a, identity)? else {
        return Ok(0);
    };
    let n: i64 = conn.query_row(
        &format!(
            "SELECT count(*) FROM tickets t JOIN projects p ON p.id = t.project_id WHERE {}",
            if conds.is_empty() {
                "1".to_string()
            } else {
                conds.join(" AND ")
            }
        ),
        params_from_iter(args),
        |r| r.get(0),
    )?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// The conditions of a list read, shared by the list and its count so they
/// cannot drift apart. `None` is an empty scope. `a.limit` is not a condition.
/// `a.search` matches the display id, title or description with `instr`, so
/// `%` and `_` are literal; SQLite `lower` folds ASCII letters only.
fn list_conds(
    conn: &Connection,
    scope: Option<&Where>,
    a: &ListRequest,
    identity: &Caller,
) -> Result<Option<(Vec<String>, Vec<Sql>)>> {
    let Some((mut conds, mut args)) = scope.map(where_conds) else {
        return Ok(None);
    };
    let statuses: Vec<&str> = if a.status.is_empty() {
        Status::OPEN.iter().copied().map(Status::as_str).collect()
    } else {
        a.status.iter().map(|s| s.as_str()).collect()
    };
    conds.push(format!(
        "t.status IN ({})",
        vec!["?"; statuses.len()].join(", ")
    ));
    args.extend(statuses.into_iter().map(|s| Sql::Text(s.to_string())));
    if let Some(f) = a.for_who {
        conds.push("t.\"for\" = ?".into());
        args.push(Sql::Text(f.as_str().to_string()));
    }
    if a.mine {
        conds.push("t.claimed_by_author = ?".into());
        args.push(Sql::Text(identity.author.clone()));
        if let Some(s) = &identity.session {
            conds.push("t.claimed_by_session = ?".into());
            args.push(Sql::Text(s.clone()));
        }
    }
    if !a.archived {
        conds.push("t.archived_at IS NULL".into());
    }
    if let Some(when) = &a.done_since {
        conds.push("t.done_at >= ?".into());
        args.push(Sql::Text(time_bound(conn, "--done-since", when)?));
    }
    if a.stale {
        conds.push("t.status = 'active' AND t.claim_touched_at < ?".into());
        args.push(Sql::Text(stale_cutoff(conn, a.older_than.as_deref())?));
    }
    if a.blocked {
        conds.push(blocked_sql());
    }
    if a.available {
        conds.push(format!("{} AND NOT {}", ready_first_sql(), blocked_sql()));
    }
    if let Some(parent) = &a.parent {
        conds.push("t.parent_id = ?".into());
        args.push(Sql::Integer(resolve(conn, parent)?));
    }
    if let Some(needle) = a.search.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        conds.push(
            "(instr(lower(p.key || '-' || t.label), lower(?)) > 0
              OR instr(lower(t.title), lower(?)) > 0
              OR instr(lower(t.description), lower(?)) > 0)"
                .into(),
        );
        for _ in 0..3 {
            args.push(Sql::Text(needle.to_string()));
        }
    }
    Ok(Some((conds, args)))
}

fn role_default(who: &Caller) -> ForWho {
    match who.role {
        belay_core::Role::Agent => ForWho::Agent,
        belay_core::Role::Human => ForWho::Human,
    }
}

/// Conditions for ready, in-scope tickets whose `for` is `for_who`, with
/// blocked ones kept (`blocked`) or left out (`!blocked`).
fn pool_conds(
    conn: &Connection,
    cwd: &Path,
    scope: &ScopeSel,
    for_who: ForWho,
    blocked: bool,
) -> Result<Option<(Vec<String>, Vec<Sql>)>> {
    Ok(resolve_where(conn, cwd, scope)?.map(|w| pool_conds_where(&w, for_who, blocked)))
}

fn pool_conds_where(scope: &Where, for_who: ForWho, blocked: bool) -> (Vec<String>, Vec<Sql>) {
    let (mut conds, mut args) = where_conds(scope);
    conds.push(ready_first_sql());
    conds.push(if blocked {
        blocked_sql()
    } else {
        format!("NOT {}", blocked_sql())
    });
    conds.push("t.\"for\" = ?".into());
    args.push(Sql::Text(for_who.as_str().into()));
    (conds, args)
}

fn count(conn: &Connection, conds: &[String], args: Vec<Sql>) -> Result<i64> {
    Ok(conn.query_row(
        &format!(
            "SELECT count(*) FROM tickets t WHERE {}",
            conds.join(" AND ")
        ),
        params_from_iter(args),
        |r| r.get(0),
    )?)
}

/// The first Available tickets in the caller's scope. `human_pending`
/// counts Available human tickets an agent is not shown; `blocked_pending`
/// (only when nothing is Available) counts tickets held back by a blocker
/// alone.
pub fn next(conn: &Connection, cwd: &Path, a: &NextRequest, who: &Caller) -> Result<NextResult> {
    let scope = resolve_where(conn, cwd, &a.scope)?;
    next_where(conn, scope.as_ref(), a, who)
}

/// `next` for an explicit scope; `a.scope` is ignored.
pub fn next_in(
    conn: &Connection,
    filter: &ScopeFilter,
    a: &NextRequest,
    who: &Caller,
) -> Result<NextResult> {
    let scope = resolve_filter(conn, filter)?;
    next_where(conn, Some(&scope), a, who)
}

fn next_where(
    conn: &Connection,
    scope: Option<&Where>,
    a: &NextRequest,
    who: &Caller,
) -> Result<NextResult> {
    let for_who = a.for_who.unwrap_or_else(|| role_default(who));
    let Some(scope) = scope else {
        return Ok(NextResult {
            tickets: vec![],
            human_pending: 0,
            blocked_pending: Some(0),
        });
    };
    let (conds, args) = pool_conds_where(scope, for_who, false);
    let tickets = select_ids(conn, &conds, args, a.limit.unwrap_or(1))?
        .into_iter()
        .map(|id| {
            let (ticket, _, plan, _) = load(conn, id)?;
            Ok(NextTicket {
                criteria_count: ticket.criteria.total,
                has_plan: !plan.trim().is_empty(),
                ticket,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let human_pending = human_pending(conn, scope, for_who)?;
    let blocked_pending = if tickets.is_empty() {
        Some(blocked_pending(conn, scope, for_who)?)
    } else {
        None
    };
    Ok(NextResult {
        tickets,
        human_pending,
        blocked_pending,
    })
}

/// Available human tickets that `next` does not show an agent; 0 when
/// `for_who` is human.
fn human_pending(conn: &Connection, scope: &Where, for_who: ForWho) -> Result<i64> {
    if for_who != ForWho::Agent {
        return Ok(0);
    }
    let (conds, args) = pool_conds_where(scope, ForWho::Human, false);
    count(conn, &conds, args)
}

/// Tickets for `for_who` that would be Available but for a blocker or an open
/// Decision.
fn blocked_pending(conn: &Connection, scope: &Where, for_who: ForWho) -> Result<i64> {
    let (conds, args) = pool_conds_where(scope, for_who, true);
    count(conn, &conds, args)
}

/// `scree stats`: the tickets `list` would read with every status, counted
/// without a cap, and `next`'s held-back counts for the caller's Role.
pub fn stats(conn: &Connection, cwd: &Path, a: &StatsRequest, who: &Caller) -> Result<Stats> {
    let scope = resolve_where(conn, cwd, &a.scope)?;
    let request = ListRequest {
        status: Status::ALL.to_vec(),
        archived: a.archived,
        ..ListRequest::default()
    };
    let (Some(scope), Some((conds, args))) = (
        scope.as_ref(),
        list_conds(conn, scope.as_ref(), &request, who)?,
    ) else {
        return Ok(Stats::default());
    };
    let from = format!(
        "FROM tickets t JOIN projects p ON p.id = t.project_id WHERE {}",
        conds.join(" AND ")
    );
    let mut stats = Stats::default();
    let mut by_status = conn.prepare(&format!(
        "SELECT t.status, count(*) {from} GROUP BY t.status"
    ))?;
    let rows = by_status.query_map(params_from_iter(args.clone()), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (status, n) = row?;
        match status.as_str() {
            "ready" => stats.ready = n,
            "draft" => stats.draft = n,
            "done" => stats.done = n,
            "abandoned" => stats.abandoned = n,
            // Active tickets are listed by id below.
            _ => {}
        }
    }
    stats.active = conn
        .prepare(&format!(
            "SELECT {ID_EXPR} {from} AND t.status = 'active' ORDER BY p.key, t.position, t.number"
        ))?
        .query_map(params_from_iter(args), |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let for_who = role_default(who);
    stats.human_pending = human_pending(conn, scope, for_who)?;
    stats.blocked_pending = blocked_pending(conn, scope, for_who)?;
    Ok(stats)
}

/// Pick the first Available ticket and claim it in one transaction, so two
/// callers never get the same one. Nothing Available is NotFound (exit 3).
pub fn start_next(
    conn: &mut Connection,
    cwd: &Path,
    scope: &ScopeSel,
    for_who: Option<ForWho>,
    who: &Caller,
) -> Result<TicketDetail> {
    let for_who = for_who.unwrap_or_else(|| role_default(who));
    if who.role == belay_core::Role::Agent && for_who == ForWho::Human {
        return Err(Error::Refused(
            "an agent cannot start a human ticket".into(),
        ));
    }
    db::write(conn, |tx| {
        let none = || Error::NotFound("no Available ticket".into());
        let (conds, args) = pool_conds(tx, cwd, scope, for_who, false)?.ok_or_else(none)?;
        let row = *select_ids(tx, &conds, args, 1)?.first().ok_or_else(none)?;
        let id = build_summary(tx, row)?.id;
        claim(tx, row, &id, who)?;
        build(tx, row)
    })
}

/// Where a reordered ticket goes among its siblings.
pub enum Place<'a> {
    First,
    Last,
    Before(&'a str),
    After(&'a str),
}

/// The position for a ticket inserted at index `at` of `others` (the
/// sibling positions without it, ascending): the midpoint of its
/// neighbours, or `max + 1000` at the end. `None` when no integer gap
/// remains, which means the set must be renumbered.
fn slot_position(others: &[i64], at: usize) -> Option<i64> {
    let lo = if at == 0 { 0 } else { others[at - 1] };
    let Some(&hi) = others.get(at) else {
        return Some(lo + 1000);
    };
    let mid = lo + (hi - lo) / 2;
    (mid > lo && mid < hi).then_some(mid)
}

/// One member of a ticket's sibling set, as the web's reorder menu lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct SiblingRef {
    pub id: String,
    pub status: String,
    pub title: String,
}

/// The tickets `reorder` accepts as an anchor for `id`: same Project, parent
/// and Worktree, excluding `id`, in position order. Done and abandoned
/// siblings are included, as they are neighbours there too. Read only.
pub fn siblings(conn: &Connection, id: &str) -> Result<Vec<SiblingRef>> {
    let row = resolve(conn, id)?;
    let (project, parent, worktree): (i64, Option<i64>, Option<String>) = conn.query_row(
        "SELECT project_id, parent_id, worktree_path FROM tickets WHERE id = ?1",
        [row],
        |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)),
    )?;
    let rows = conn
        .prepare(&format!(
            "SELECT {ID_EXPR}, t.status, t.title
             FROM tickets t JOIN projects p ON p.id = t.project_id
             LEFT JOIN tickets pt ON pt.id = t.parent_id
             WHERE t.project_id = ?1 AND t.parent_id IS ?2 AND t.worktree_path IS ?3 AND t.id <> ?4
             ORDER BY t.position, t.number"
        ))?
        .query_map(params![project, parent, worktree, row], |r| {
            Ok(SiblingRef {
                id: r.get(0)?,
                status: r.get(1)?,
                title: r.get(2)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// Move one open ticket within its sibling set (same Project, parent and
/// Worktree). Done and abandoned siblings keep their positions and count as
/// neighbours. Refused (exit 4) when a subtask's new place would close a
/// dependency cycle. The whole move, including a renumber, is one transaction.
pub fn reorder(conn: &mut Connection, id: &str, place: Place) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        let (project, parent, worktree, status): (i64, Option<i64>, Option<String>, String) = tx
            .query_row(
                "SELECT project_id, parent_id, worktree_path, status FROM tickets WHERE id = ?1",
                [row],
                |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)),
            )?;
        if Status::is_settled(&status) {
            return Err(Error::Refused(format!(
                "cannot reorder a ticket that is {status}"
            )));
        }
        let siblings: Vec<(i64, i64)> = tx
            .prepare(
                "SELECT id, position FROM tickets
                 WHERE project_id = ?1 AND parent_id IS ?2 AND worktree_path IS ?3 AND id <> ?4
                 ORDER BY position, number",
            )?
            .query_map(params![project, parent, worktree, row], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let index_of = |other: &str| -> Result<usize> {
            let o = resolve(tx, other)?;
            if o == row {
                return Err(Error::Refused(
                    "cannot reorder a ticket relative to itself".into(),
                ));
            }
            siblings
                .iter()
                .position(|(sid, _)| *sid == o)
                .ok_or_else(|| {
                    Error::Refused(format!("{other} is not in the same sibling set as {id}"))
                })
        };
        let at = match place {
            Place::First => 0,
            Place::Last => siblings.len(),
            Place::Before(o) => index_of(o)?,
            Place::After(o) => index_of(o)? + 1,
        };
        let positions: Vec<i64> = siblings.iter().map(|(_, p)| *p).collect();
        let set_pos = |r: i64, p: i64| -> Result<()> {
            tx.execute(
                "UPDATE tickets SET position = ?2 WHERE id = ?1",
                params![r, p],
            )?;
            Ok(())
        };
        match slot_position(&positions, at) {
            Some(p) => set_pos(row, p)?,
            None => {
                let mut order: Vec<i64> = siblings.iter().map(|(sid, _)| *sid).collect();
                order.insert(at, row);
                for (i, r) in order.into_iter().enumerate() {
                    set_pos(r, (i as i64 + 1) * 1000)?;
                }
            }
        }
        if parent.is_some() {
            // Only the moved row's relative order changed, so any new cycle
            // passes through one of its outgoing edges: explicit blockers
            // and (now) earlier siblings.
            let out: Vec<i64> = tx
                .prepare(
                    "SELECT blocked_by_id FROM dependencies WHERE ticket_id = ?1
                     UNION SELECT e.id FROM tickets c
                         JOIN tickets e ON e.parent_id = c.parent_id
                         WHERE c.id = ?1 AND (e.position, e.number) < (c.position, c.number)",
                )?
                .query_map([row], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            for x in out {
                if waits_for(tx, x, row)? {
                    return Err(Error::Refused(format!(
                        "reordering {id} would make a dependency cycle"
                    )));
                }
            }
        }
        bump_updated(tx, row)?;
        build(tx, row)
    })
}

/// Where `move` puts a ticket tree.
pub enum MoveTarget<'a> {
    /// A linked worktree, or the root checkout, named by a path.
    Worktree(&'a Path),
    /// The root checkout.
    Root,
}

/// Move a top-level ticket and its subtasks to another Worktree of its own
/// Project, placing the tree last there. Done and abandoned trees may move:
/// it rewrites a label on history and changes nothing else.
pub fn move_tree(conn: &mut Connection, id: &str, target: MoveTarget) -> Result<TicketDetail> {
    db::write(conn, |tx| {
        let row = resolve(tx, id)?;
        let (project_id, parent): (i64, Option<i64>) = tx.query_row(
            "SELECT project_id, parent_id FROM tickets WHERE id = ?1",
            [row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if parent.is_some() {
            return Err(Error::Refused(format!(
                "{id} is a subtask; move its parent, which takes its subtasks along"
            )));
        }
        let has_root: bool = tx.query_row(
            "SELECT root_path IS NOT NULL FROM projects WHERE id = ?1",
            [project_id],
            |r| r.get(0),
        )?;
        let worktree: Option<String> = match target {
            MoveTarget::Root if !has_root => {
                return Err(Error::Usage(
                    "LOCAL tickets have no worktrees to move between".into(),
                ));
            }
            MoveTarget::Root => None,
            MoveTarget::Worktree(path) => {
                let (root, worktree) = match belay_git::detect(path)? {
                    Scope::None => {
                        return Err(Error::Refused(format!(
                            "{} is not inside a git repository",
                            path.display()
                        )));
                    }
                    Scope::Checkout { root } => (root, None),
                    Scope::Worktree { root, worktree } => (root, Some(path_str(&worktree)?)),
                };
                let named = project::find_by_root(tx, &path_str(&root)?)?;
                if named.is_none_or(|p| p.id != project_id) {
                    return Err(Error::Refused(format!(
                        "{} is in a different Project than {id}; tickets never change Project",
                        path.display()
                    )));
                }
                worktree
            }
        };
        let position = end_position(tx, project_id, None, worktree.as_deref(), Some(row))?;
        tx.execute(
            &format!(
                "UPDATE tickets SET worktree_path = ?2, position = ?3, updated_at = {NOW}
                 WHERE id = ?1"
            ),
            params![row, worktree, position],
        )?;
        tx.execute(
            &format!(
                "UPDATE tickets SET worktree_path = ?2, updated_at = {NOW} WHERE parent_id = ?1"
            ),
            params![row, worktree],
        )?;
        build(tx, row)
    })
}

/// Every ticket's public id mapped to its description, in one query. The
/// summary shape carries no description, so the TUI search loads them here.
pub fn descriptions(conn: &Connection) -> Result<std::collections::HashMap<String, String>> {
    let rows = conn
        .prepare(&format!(
            "SELECT {ID_EXPR}, t.description FROM tickets t JOIN projects p ON p.id = t.project_id
             LEFT JOIN tickets pt ON pt.id = t.parent_id"
        ))?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// The summary shape used by `list` and `next`.
fn build_summary(conn: &Connection, id: i64) -> Result<Ticket> {
    Ok(load(conn, id)?.0)
}

/// The full shape used by `show` and every mutation: the summary plus
/// description, plan, criteria and comments.
fn build(conn: &Connection, id: i64) -> Result<TicketDetail> {
    let (ticket, description, plan, handoff) = load(conn, id)?;
    let criteria = conn
        .prepare(
            "SELECT number, text, checked, evidence, checked_by_author,
                    checked_by_session, checked_at
             FROM acceptance_criteria WHERE ticket_id = ?1 ORDER BY position, number",
        )?
        .query_map([id], |r| {
            let by = r.get::<_, Option<String>>(4)?;
            let session = r.get::<_, Option<String>>(5)?;
            let number = r.get::<_, i64>(0)?;
            Ok(Criterion {
                number,
                ref_: format!("{}#{number}", ticket.id),
                text: r.get(1)?,
                checked: r.get::<_, i64>(2)? != 0,
                evidence: r.get(3)?,
                checked_by: by.map(|author| Claimer { author, session }),
                checked_at: r.get(6)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let comments = conn
        .prepare(
            "SELECT id, author, session, role, body, created_at, edited_at
             FROM comments WHERE ticket_id = ?1 ORDER BY id",
        )?
        .query_map([id], |r| {
            Ok(Comment {
                id: r.get(0)?,
                author: r.get(1)?,
                session: r.get(2)?,
                role: r.get(3)?,
                body: r.get(4)?,
                created_at: r.get(5)?,
                edited_at: r.get(6)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let commits = conn
        .prepare(
            "SELECT sha, branch, linked_at FROM ticket_commits
             WHERE ticket_id = ?1 ORDER BY linked_at, rowid",
        )?
        .query_map([id], |r| {
            Ok(Commit {
                sha: r.get(0)?,
                branch: r.get(1)?,
                linked_at: r.get(2)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let decisions = conn
        .prepare(
            "SELECT d.number, d.question, d.options, d.recommendation, d.status, d.answer,
                    d.rationale, d.decided_by, d.decided_at, s.number, d.created_at
             FROM decision_tickets dt
             JOIN decisions d ON d.id = dt.decision_id
             LEFT JOIN decisions s ON s.id = d.superseded_by
             WHERE dt.ticket_id = ?1 ORDER BY d.number",
        )?
        .query_map([id], |r| {
            let number = r.get::<_, i64>(0)?;
            let options: String = r.get(2)?;
            Ok(Decision {
                id: format!("D-{number}"),
                number,
                question: r.get(1)?,
                options: serde_json::from_str(&options).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
                recommendation: r.get(3)?,
                status: r.get(4)?,
                answer: r.get(5)?,
                rationale: r.get(6)?,
                decided_by: r.get(7)?,
                decided_at: r.get(8)?,
                superseded_by: r.get::<_, Option<i64>>(9)?.map(|n| format!("D-{n}")),
                created_at: r.get(10)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(TicketDetail {
        ticket,
        comments,
        commits,
        criteria,
        decisions,
        description,
        handoff,
        plan,
    })
}

/// Read one ticket row with its blockers and subtasks; also returns the
/// description and plan so `build` needs no second row query.
fn load(conn: &Connection, id: i64) -> Result<(Ticket, String, String, String)> {
    struct Row {
        id: String,
        parent: Option<String>,
        title: String,
        status: String,
        for_who: String,
        worktree: Option<String>,
        project_key: String,
        project_root: Option<String>,
        author: Option<String>,
        session: Option<String>,
        touched: Option<String>,
        created: String,
        updated: String,
        done: Option<String>,
        archived: Option<String>,
        description: String,
        plan: String,
        handoff: String,
    }
    let row = conn.query_row(
        &format!(
            "SELECT {ID_EXPR}, p.key || '-' || pt.label, t.title, t.status, t.\"for\",
                    t.worktree_path, p.key, p.root_path, t.claimed_by_author, t.claimed_by_session, t.claim_touched_at,
                    t.created_at, t.updated_at, t.done_at, t.archived_at,
                    t.description, t.plan, t.handoff
             FROM tickets t JOIN projects p ON p.id = t.project_id
             LEFT JOIN tickets pt ON pt.id = t.parent_id WHERE t.id = ?1"
        ),
        [id],
        |r| {
            Ok(Row {
                id: r.get(0)?,
                parent: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                for_who: r.get(4)?,
                worktree: r.get(5)?,
                project_key: r.get(6)?,
                project_root: r.get(7)?,
                author: r.get(8)?,
                session: r.get(9)?,
                touched: r.get(10)?,
                created: r.get(11)?,
                updated: r.get(12)?,
                done: r.get(13)?,
                archived: r.get(14)?,
                description: r.get(15)?,
                plan: r.get(16)?,
                handoff: r.get(17)?,
            })
        },
    )?;

    // Blockers: unfinished dependencies, then unsettled subtasks.
    let open_sql = Status::sql_list(&Status::OPEN);
    let blocked_by: Vec<Blocker> = conn
        .prepare(&format!(
            "SELECT * FROM (
               SELECT {ID_EXPR}, t.title, t.status, t.worktree_path, 0 AS k, t.id AS o1, 0 AS o2
               FROM dependencies d JOIN tickets t ON t.id = d.blocked_by_id
               JOIN projects p ON p.id = t.project_id
               LEFT JOIN tickets pt ON pt.id = t.parent_id
               WHERE d.ticket_id = ?1 AND t.status <> 'done'
               UNION ALL
               SELECT {ID_EXPR}, t.title, t.status, t.worktree_path, 1, t.position, t.number
               FROM tickets t JOIN projects p ON p.id = t.project_id
               JOIN tickets pt ON pt.id = t.parent_id
               WHERE t.parent_id = ?1 AND t.status IN ({open_sql})
             ) ORDER BY k, o1, o2"
        ))?
        .query_map([id], |r| {
            Ok(Blocker {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
                worktree: r.get(3)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let subtasks: Vec<Subtask> = conn
        .prepare(
            "SELECT p.key || '-' || c.label, c.title, c.status
             FROM tickets c JOIN projects p ON p.id = c.project_id
             WHERE c.parent_id = ?1 ORDER BY c.position, c.number",
        )?
        .query_map([id], |r| {
            Ok(Subtask {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;

    let blocking_decisions: Vec<BlockingDecision> = conn
        .prepare(
            "SELECT d.number, d.question
             FROM decision_tickets dt JOIN decisions d ON d.id = dt.decision_id
             WHERE dt.ticket_id = ?1 AND d.status = 'open' ORDER BY d.number",
        )?
        .query_map([id], |r| {
            Ok(BlockingDecision {
                id: format!("D-{}", r.get::<_, i64>(0)?),
                question: r.get(1)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let blocked = !blocked_by.is_empty() || !blocking_decisions.is_empty();
    let available: bool = conn.query_row(
        &format!(
            "SELECT {} AND NOT {} FROM tickets t WHERE t.id = ?1",
            ready_first_sql(),
            blocked_sql()
        ),
        [id],
        |r| r.get(0),
    )?;
    let (total, checked): (i64, i64) = conn.query_row(
        "SELECT count(*), coalesce(sum(checked), 0) FROM acceptance_criteria WHERE ticket_id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let ticket = Ticket {
        criteria: CriteriaSummary { checked, total },
        id: row.id,
        title: row.title,
        parent: row.parent,
        project: ProjectRef {
            key: row.project_key,
            root: row.project_root,
        },
        status: row.status,
        for_who: row.for_who,
        blocked,
        available,
        blocked_by,
        blocking_decisions,
        subtasks,
        claimed_by: row.author.map(|author| Claimer {
            author,
            session: row.session.filter(|s| !s.is_empty()),
        }),
        worktree: row.worktree,
        claim_touched_at: row.touched,
        created_at: row.created,
        updated_at: row.updated,
        done_at: row.done,
        archived_at: row.archived,
    };
    Ok((ticket, row.description, row.plan, row.handoff))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_positions() {
        assert_eq!(slot_position(&[], 0), Some(1000));
        assert_eq!(slot_position(&[1000, 2000], 2), Some(3000));
        assert_eq!(slot_position(&[1000, 2000], 0), Some(500));
        assert_eq!(slot_position(&[1000, 2000], 1), Some(1500));
        assert_eq!(slot_position(&[1000, 1001], 1), None);
        assert_eq!(slot_position(&[1, 2000], 0), None);
        assert_eq!(slot_position(&[5, 5], 1), None);
    }

    #[test]
    fn append_joins_with_blank_line() {
        assert_eq!(appended("", "b"), "b");
        assert_eq!(appended("a", "b"), "a\n\nb");
        assert_eq!(appended("a\n \n", "b"), "a\n\nb");
        assert_eq!(appended("  \n", "b"), "b");
        assert_eq!(appended("a", ""), "a");
        assert_eq!(appended("", ""), "");
    }

    #[test]
    fn parse_criterion_refs() {
        assert_eq!(parse_criterion_ref("SCR-12#2").unwrap(), ("SCR-12", 2));
        for bad in ["SCR-12", "SCR-12#", "SCR-12#x", "#2", "12#2", "SCR-1#-1"] {
            assert!(
                matches!(parse_criterion_ref(bad), Err(Error::Usage(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn parse_ids() {
        let id = |k: &str, n, sub| TicketId {
            key: k.to_string(),
            number: n,
            sub,
        };
        assert_eq!(parse_id("scr-12").unwrap(), id("SCR", 12, None));
        assert_eq!(parse_id("SCR-1").unwrap(), id("SCR", 1, None));
        assert_eq!(parse_id("scr-12.3").unwrap(), id("SCR", 12, Some(3)));
        for bad in [
            "12",
            "SCR",
            "SCR-",
            "S-1",
            "SCR-x",
            "SCR-1x",
            "-1",
            "SCR--1",
            "",
            "SCR-1.",
            "SCR-.1",
            "SCR-1..2",
            "SCR-1.x",
            "SCR-1.2.3",
            "SCR-1.2.",
        ] {
            assert!(matches!(parse_id(bad), Err(Error::Usage(_))), "{bad}");
        }
        assert!(matches!(
            parse_id("SCR-99999999999999999999"),
            Err(Error::Usage(_))
        ));
    }

    /// The status names inside the first `IN (...)` of a SQL fragment.
    fn in_list(sql: &str) -> Vec<String> {
        let after = sql.split_once("IN (").expect("fragment has an IN list").1;
        let list = after.split_once(')').expect("the IN list closes").0;
        list.split(',')
            .map(|s| s.trim().trim_matches('\'').to_string())
            .collect()
    }

    #[test]
    fn status_sql_comes_from_the_declaration() {
        let open: Vec<String> = Status::OPEN
            .iter()
            .map(|s| s.as_str().to_string())
            .collect();
        for sql in [blocked_sql(), ready_first_sql(), open_subtask_sql()] {
            assert_eq!(in_list(&sql), open, "{sql}");
        }
        // What the guards call unfinished must be what BLOCKED selects, so a
        // sixth status cannot agree with one and not the other.
        for s in Status::ALL {
            assert_eq!(
                Status::is_open(s.as_str()),
                in_list(&blocked_sql()).iter().any(|n| n == s.as_str()),
                "{:?} disagrees between is_open and the SQL BLOCKED uses",
                s
            );
        }
    }
}
