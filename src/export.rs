//! `scree export`: tickets of one Project as a single portable JSON document.
//!
//! The format is its own contract (`docs/cli.md`, Export format), separate
//! from the `show` JSON in `model.rs`, so it has its own types and reads.
//! Records name each other by uuid, because display ids and numbers are
//! allocated per database.
//!
//! As in `model.rs`, serde writes keys in declaration order, so fields are
//! declared alphabetically by JSON name. `tests/golden.rs` pins the bytes.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rusqlite::{Params, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::scope::ScopeSel;
use crate::ticket;

/// Bumped when a reader of the previous version would misread a file.
pub const FORMAT_VERSION: u32 = 1;

/// What goes into the file.
pub enum Selection<'a> {
    /// These display ids, each top-level ticket with all its subtasks.
    Ids(&'a [String]),
    /// Every ticket of the Project the scope names, whatever its Worktree.
    All(&'a ScopeSel),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct ExportFile {
    /// Every Decision linked to a ticket in the file, by number.
    pub decisions: Vec<Decision>,
    pub format_version: u32,
    /// Top-level tickets in order, each followed by its subtasks in order.
    pub tickets: Vec<Ticket>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub archived_at: Option<String>,
    /// Every dependency, done ones and ones outside the file included.
    pub blockers: Vec<Blocker>,
    pub comments: Vec<Comment>,
    pub commits: Vec<Commit>,
    pub created_at: String,
    pub criteria: Vec<Criterion>,
    pub description: String,
    pub done_at: Option<String>,
    #[serde(rename = "for")]
    pub for_who: String,
    pub handoff: String,
    /// The display id in the source database.
    pub id: String,
    /// The parent's uuid.
    pub parent: Option<String>,
    pub plan: String,
    /// Orders siblings. Allocated per Worktree, so it can repeat in a file;
    /// the order of `tickets` is what says which comes first.
    pub position: i64,
    pub status: String,
    pub title: String,
    pub updated_at: String,
    pub uuid: String,
}

/// A ticket that must be done first, described well enough to be resolved or
/// named when it is not in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blocker {
    pub id: String,
    pub title: String,
    pub uuid: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub checked: bool,
    pub checked_at: Option<String>,
    pub checked_by: Option<Checker>,
    pub evidence: Option<String>,
    pub number: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checker {
    pub author: String,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub edited_at: Option<String>,
    pub role: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub branch: Option<String>,
    pub linked_at: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub answer: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    /// `KEY-D-<n>` in the source database.
    pub id: String,
    pub options: Vec<String>,
    pub question: String,
    pub rationale: Option<String>,
    pub recommendation: Option<String>,
    pub status: String,
    /// The replacing Decision's uuid; it need not be in the file.
    pub superseded_by: Option<String>,
    /// Uuids of the tickets in the file linked to this Decision, in file order.
    pub tickets: Vec<String>,
    pub uuid: String,
}

/// Read the selected tickets from one snapshot of the database. The
/// transaction is dropped, never committed, and nothing sweeps.
pub fn export(conn: &mut rusqlite::Connection, cwd: &Path, sel: Selection) -> Result<ExportFile> {
    let tx = conn.transaction()?;
    let rows = match sel {
        Selection::Ids(ids) => named_rows(&tx, ids)?,
        Selection::All(scope) => project_rows(&tx, cwd, scope)?,
    };
    let tickets = rows
        .iter()
        .map(|&row| read_ticket(&tx, row))
        .collect::<Result<Vec<_>>>()?;
    let decisions = read_decisions(&tx, &rows, &tickets)?;
    Ok(ExportFile {
        decisions,
        format_version: FORMAT_VERSION,
        tickets,
    })
}

/// The rows the named ids select, in file order. Every id is resolved before
/// any rule is applied, so an unknown id is reported as such.
fn named_rows(tx: &Transaction, ids: &[String]) -> Result<Vec<i64>> {
    let named = ids
        .iter()
        .map(|id| ticket::resolve(tx, id))
        .collect::<Result<Vec<_>>>()?;
    let wanted: HashSet<i64> = named.iter().copied().collect();
    let mut projects = HashSet::new();
    for &row in &named {
        let (project, parent): (i64, Option<i64>) = tx.query_row(
            "SELECT project_id, parent_id FROM tickets WHERE id = ?1",
            [row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if let Some(parent) = parent.filter(|p| !wanted.contains(p)) {
            let (child, parent) = (
                ticket::display_id(tx, row)?,
                ticket::display_id(tx, parent)?,
            );
            return Err(Error::Refused(format!(
                "{child} is a subtask; export its parent {parent}"
            )));
        }
        projects.insert(project);
    }
    if projects.len() > 1 {
        return Err(Error::Refused(
            "the tickets are in different Projects; an export file holds one Project".into(),
        ));
    }
    let mut rows = vec![];
    for project in projects {
        for top in top_level(tx, project)? {
            if wanted.contains(&top) {
                push_tree(tx, top, &mut rows)?;
            }
        }
    }
    Ok(rows)
}

/// Every ticket of the scope's Project, in file order.
fn project_rows(tx: &Transaction, cwd: &Path, scope: &ScopeSel) -> Result<Vec<i64>> {
    let Some(Some(project)) = ticket::scope_project(tx, cwd, scope)? else {
        return Err(Error::NotFound(
            "no Project for this repository: it has no tickets to export".into(),
        ));
    };
    let mut rows = vec![];
    for top in top_level(tx, project)? {
        push_tree(tx, top, &mut rows)?;
    }
    Ok(rows)
}

fn top_level(tx: &Transaction, project: i64) -> Result<Vec<i64>> {
    collect(
        tx,
        "SELECT id FROM tickets WHERE project_id = ?1 AND parent_id IS NULL
         ORDER BY position, number, id",
        [project],
        |r| r.get(0),
    )
}

/// Append a top-level ticket and then its subtasks.
fn push_tree(tx: &Transaction, top: i64, rows: &mut Vec<i64>) -> Result<()> {
    rows.push(top);
    rows.extend(collect(
        tx,
        "SELECT id FROM tickets WHERE parent_id = ?1 ORDER BY position, number, id",
        [top],
        |r| r.get::<_, i64>(0),
    )?);
    Ok(())
}

fn collect<T>(
    tx: &Transaction,
    sql: &str,
    params: impl Params,
    f: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    Ok(tx
        .prepare_cached(sql)?
        .query_map(params, f)?
        .collect::<rusqlite::Result<_>>()?)
}

fn read_ticket(tx: &Transaction, row: i64) -> Result<Ticket> {
    let blockers = collect(
        tx,
        &format!(
            "SELECT {}, t.title, t.uuid
             FROM dependencies d JOIN tickets t ON t.id = d.blocked_by_id
             JOIN projects p ON p.id = t.project_id
             WHERE d.ticket_id = ?1 ORDER BY t.id",
            ticket::ID_EXPR
        ),
        [row],
        |r| {
            Ok(Blocker {
                id: r.get(0)?,
                title: r.get(1)?,
                uuid: r.get(2)?,
            })
        },
    )?;
    let criteria = collect(
        tx,
        "SELECT number, text, checked, evidence, checked_by_author, checked_by_session,
                checked_at
         FROM acceptance_criteria WHERE ticket_id = ?1 ORDER BY position, number",
        [row],
        |r| {
            let session: Option<String> = r.get(5)?;
            Ok(Criterion {
                number: r.get(0)?,
                text: r.get(1)?,
                checked: r.get(2)?,
                evidence: r.get(3)?,
                checked_by: r
                    .get::<_, Option<String>>(4)?
                    .map(|author| Checker { author, session }),
                checked_at: r.get(6)?,
            })
        },
    )?;
    let comments = collect(
        tx,
        "SELECT author, session, role, body, created_at, edited_at
         FROM comments WHERE ticket_id = ?1 ORDER BY id",
        [row],
        |r| {
            Ok(Comment {
                author: r.get(0)?,
                session: r.get(1)?,
                role: r.get(2)?,
                body: r.get(3)?,
                created_at: r.get(4)?,
                edited_at: r.get(5)?,
            })
        },
    )?;
    let commits = collect(
        tx,
        "SELECT sha, branch, linked_at FROM ticket_commits
         WHERE ticket_id = ?1 ORDER BY linked_at, rowid",
        [row],
        |r| {
            Ok(Commit {
                sha: r.get(0)?,
                branch: r.get(1)?,
                linked_at: r.get(2)?,
            })
        },
    )?;
    Ok(tx.query_row(
        &format!(
            "SELECT {}, t.uuid, pt.uuid, t.title, t.description, t.plan, t.handoff, t.status,
                    t.\"for\", t.created_at, t.updated_at, t.done_at, t.archived_at, t.position
             FROM tickets t JOIN projects p ON p.id = t.project_id
             LEFT JOIN tickets pt ON pt.id = t.parent_id WHERE t.id = ?1",
            ticket::ID_EXPR
        ),
        params![row],
        |r| {
            Ok(Ticket {
                id: r.get(0)?,
                uuid: r.get(1)?,
                parent: r.get(2)?,
                title: r.get(3)?,
                description: r.get(4)?,
                plan: r.get(5)?,
                handoff: r.get(6)?,
                status: r.get(7)?,
                for_who: r.get(8)?,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
                done_at: r.get(11)?,
                archived_at: r.get(12)?,
                position: r.get(13)?,
                blockers,
                comments,
                commits,
                criteria,
            })
        },
    )?)
}

/// The Decisions linked to any of `rows`; `tickets` is parallel to `rows`.
fn read_decisions(tx: &Transaction, rows: &[i64], tickets: &[Ticket]) -> Result<Vec<Decision>> {
    // Keyed by number, which is unique within the file's one Project.
    let mut found: BTreeMap<i64, Decision> = BTreeMap::new();
    for (&row, ticket) in rows.iter().zip(tickets) {
        let linked = collect(
            tx,
            "SELECT d.number, p.key || '-D-' || d.number, d.uuid, d.question, d.options,
                    d.recommendation, d.status, d.answer, d.rationale, d.decided_by,
                    d.decided_at, d.created_at, s.uuid
             FROM decision_tickets dt
             JOIN decisions d ON d.id = dt.decision_id
             JOIN projects p ON p.id = d.project_id
             LEFT JOIN decisions s ON s.id = d.superseded_by
             WHERE dt.ticket_id = ?1",
            [row],
            |r| {
                let options: String = r.get(4)?;
                Ok((
                    r.get::<_, i64>(0)?,
                    Decision {
                        id: r.get(1)?,
                        uuid: r.get(2)?,
                        question: r.get(3)?,
                        options: serde_json::from_str(&options).map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                4,
                                rusqlite::types::Type::Text,
                                Box::new(e),
                            )
                        })?,
                        recommendation: r.get(5)?,
                        status: r.get(6)?,
                        answer: r.get(7)?,
                        rationale: r.get(8)?,
                        decided_by: r.get(9)?,
                        decided_at: r.get(10)?,
                        created_at: r.get(11)?,
                        superseded_by: r.get(12)?,
                        tickets: vec![],
                    },
                ))
            },
        )?;
        for (number, decision) in linked {
            found
                .entry(number)
                .or_insert(decision)
                .tickets
                .push(ticket.uuid.clone());
        }
    }
    Ok(found.into_values().collect())
}
