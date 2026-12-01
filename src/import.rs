//! `scree import`: load a `scree export` file into one Project as new records.
//!
//! A one-way copy. A record whose uuid the database already holds is skipped
//! and never changed; everything else gets new ids from the target Project's
//! counters. The whole file is checked before anything is written, and all
//! writes share one transaction, so a failed import changes nothing.
//!
//! As in `export.rs`, serde writes keys in declaration order, so the report's
//! fields are declared alphabetically.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cli::{ForWho, Status};
use crate::db;
use crate::decision;
use crate::error::{Error, Result};
use crate::export::{Decision, ExportFile, FORMAT_VERSION, Ticket};
use crate::identity::Identity;
use crate::project;
use crate::scope::{self, Scope, path_str};
use crate::ticket::{self, NOW};

/// What an import did. Ids are display ids; `source_id` is the one in the file.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// Decisions created.
    pub decisions: Vec<Created>,
    /// Records of the file that were not imported.
    pub skipped: Vec<Skipped>,
    /// Tickets created.
    pub tickets: Vec<Created>,
    /// Links of new records that could not be made.
    pub unlinked: Vec<Unlinked>,
}

#[derive(Debug, Serialize)]
pub struct Created {
    pub id: String,
    pub source_id: String,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    /// The record already here with the same uuid, if that is why.
    pub local_id: Option<String>,
    pub reason: String,
    pub source_id: String,
}

#[derive(Debug, Serialize)]
pub struct Unlinked {
    /// The new record that lost the link.
    pub id: String,
    pub kind: LinkKind,
    pub reason: String,
    /// The source id of what was not linked, or its uuid when the file does
    /// not carry it.
    pub target: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    Blocker,
    Decision,
    Supersession,
}

impl LinkKind {
    fn as_str(self) -> &'static str {
        match self {
            LinkKind::Blocker => "blocker",
            LinkKind::Decision => "decision",
            LinkKind::Supersession => "supersession",
        }
    }
}

impl Skipped {
    fn line(&self) -> String {
        let local = match &self.local_id {
            Some(id) => format!(" (here {id})"),
            None => String::new(),
        };
        format!("{}{local}: {}", self.source_id, self.reason)
    }
}

impl Report {
    pub fn render_text(&self) -> String {
        let mut lines: Vec<String> = self
            .tickets
            .iter()
            .chain(&self.decisions)
            .map(|c| format!("{} -> {}", c.source_id, c.id))
            .collect();
        lines.extend(self.skipped.iter().map(|s| format!("skipped {}", s.line())));
        lines.extend(self.unlinked.iter().map(|u| {
            format!(
                "{}  {} {} not linked: {}",
                u.id,
                u.kind.as_str(),
                u.target,
                u.reason
            )
        }));
        if lines.is_empty() {
            lines.push("nothing to import".into());
        }
        lines.join("\n")
    }

    /// The warning for a run that skipped records, which also exits 1. belay
    /// writes the `warning: ` prefix.
    pub fn warning(&self) -> Option<String> {
        if self.skipped.is_empty() {
            return None;
        }
        let mut out = format!("import skipped {} record(s)", self.skipped.len());
        for s in &self.skipped {
            out.push_str("\n  ");
            out.push_str(&s.line());
        }
        Some(out)
    }
}

/// Parse and check an export file. Every problem is a usage error, so that
/// nothing wrong with the file reaches the database.
///
/// `text` is the file's content, read by the caller; `name` is only for
/// error messages.
pub fn parse(text: &str, name: &str) -> Result<ExportFile> {
    let bad = |why: String| Error::Usage(format!("cannot import {name}: {why}"));
    // The version first: another version may not parse as this one at all.
    #[derive(Deserialize)]
    struct Version {
        format_version: u32,
    }
    let version: Version = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
    if version.format_version != FORMAT_VERSION {
        return Err(bad(format!(
            "it has format version {}, and this scree reads version {FORMAT_VERSION}",
            version.format_version
        )));
    }
    let file: ExportFile = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
    validate(&file).map_err(bad)?;
    Ok(file)
}

/// The rules the types cannot express; the error says which one broke.
fn validate(file: &ExportFile) -> std::result::Result<(), String> {
    let uuid = |value: &str, of: &str| match Uuid::parse_str(value) {
        Ok(u) if u.to_string() == value => Ok(()),
        _ => Err(format!(
            "{of}: {value:?} is not a uuid in hyphenated lowercase"
        )),
    };
    // Each uuid seen so far, and whether it is a top-level ticket.
    let mut tickets: HashMap<&str, bool> = HashMap::new();
    for t in &file.tickets {
        let id = &t.id;
        uuid(&t.uuid, id)?;
        if t.title.trim().is_empty() {
            return Err(format!("{id}: the title is empty"));
        }
        if !Status::ALL.iter().any(|s| s.as_str() == t.status) {
            return Err(format!("{id}: unknown status {:?}", t.status));
        }
        if ![ForWho::Agent, ForWho::Human]
            .iter()
            .any(|f| f.as_str() == t.for_who)
        {
            return Err(format!("{id}: unknown \"for\" {:?}", t.for_who));
        }
        if let Some(parent) = &t.parent
            && tickets.get(parent.as_str()) != Some(&true)
        {
            return Err(format!(
                "{id}: its parent is not an earlier top-level ticket of the file"
            ));
        }
        if tickets.insert(&t.uuid, t.parent.is_none()).is_some() {
            return Err(format!("{id}: uuid {} appears twice", t.uuid));
        }
        for b in &t.blockers {
            uuid(&b.uuid, id)?;
        }
        let mut numbers = HashSet::new();
        for c in &t.criteria {
            // The upper bound leaves room for the next number.
            if c.number < 1 || c.number == i64::MAX || !numbers.insert(c.number) {
                return Err(format!(
                    "{id}: criterion number {} is out of range or repeated",
                    c.number
                ));
            }
        }
        let mut shas = HashSet::new();
        for c in &t.commits {
            if !shas.insert(&c.sha) {
                return Err(format!("{id}: commit {} appears twice", c.sha));
            }
        }
    }
    let mut decisions = HashSet::new();
    for d in &file.decisions {
        let id = &d.id;
        uuid(&d.uuid, id)?;
        if !decisions.insert(&d.uuid) {
            return Err(format!("{id}: uuid {} appears twice", d.uuid));
        }
        let decided = match d.status.as_str() {
            "open" => false,
            "decided" => true,
            other => return Err(format!("{id}: unknown status {other:?}")),
        };
        if d.answer.is_some() != decided || d.decided_at.is_some() != decided {
            return Err(format!(
                "{id}: a decided Decision has an answer and decided_at, an open one neither"
            ));
        }
        if let Some(by) = &d.superseded_by {
            uuid(by, id)?;
            if !decided {
                return Err(format!("{id}: only a decided Decision can be superseded"));
            }
        }
        if let Some(t) = d.tickets.iter().find(|t| !tickets.contains_key(t.as_str())) {
            return Err(format!("{id}: linked ticket {t} is not in the file"));
        }
    }
    Ok(())
}

/// Write a file that [`read`] accepted into the Project a write from `cwd`
/// targets, which is created only if there is a record to put in it. Nothing
/// sweeps.
pub fn import(
    conn: &mut Connection,
    cwd: &Path,
    project_flag: Option<&Path>,
    who: &Identity,
    file: &ExportFile,
) -> Result<Report> {
    let root = match scope::for_write(cwd, project_flag)? {
        Scope::Unscoped => None,
        Scope::Checkout { root } | Scope::Worktree { root, .. } => Some(path_str(&root)?),
    };
    db::write(conn, |tx| {
        let project = match &root {
            None => Some(project::local(tx)?.id),
            Some(root) => project::find_by_root(tx, root)?.map(|p| p.id),
        };
        let mut import = Import {
            tx,
            who,
            root: root.as_deref(),
            project,
            new_tickets: HashMap::new(),
            report: Report::default(),
        };
        for t in &file.tickets {
            import.ticket(t)?;
        }
        import.decisions(&file.decisions)?;
        // Last, when every ticket a blocker might name is stored.
        for t in &file.tickets {
            import.blockers(t)?;
        }
        Ok(import.report)
    })
}

/// A stored record matched by uuid.
#[derive(Clone, Copy)]
struct Row {
    id: i64,
    project: i64,
}

/// The state of one import, inside its transaction.
struct Import<'a> {
    tx: &'a Transaction<'a>,
    who: &'a Identity,
    /// The target's root checkout; `None` is the `LOCAL` Project.
    root: Option<&'a str>,
    /// The target Project's row, `None` until something needs it to exist.
    project: Option<i64>,
    /// Rows of the tickets created by this import, by uuid.
    new_tickets: HashMap<&'a str, i64>,
    report: Report,
}

impl<'a> Import<'a> {
    fn project(&mut self) -> Result<i64> {
        if let Some(id) = self.project {
            return Ok(id);
        }
        // `LOCAL` always exists, so only a repository can get here.
        let id = match self.root {
            Some(root) => project::find_or_create(self.tx, root, None)?.id,
            None => project::local(self.tx)?.id,
        };
        self.project = Some(id);
        Ok(id)
    }

    /// The row of `table` (`tickets` or `decisions`) with this uuid.
    fn find(&self, table: &str, uuid: &str) -> Result<Option<Row>> {
        Ok(self
            .tx
            .query_row(
                &format!("SELECT id, project_id FROM {table} WHERE uuid = ?1"),
                [uuid],
                |r| {
                    Ok(Row {
                        id: r.get(0)?,
                        project: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    fn project_key(&self, project: i64) -> Result<String> {
        Ok(self
            .tx
            .query_row("SELECT key FROM projects WHERE id = ?1", [project], |r| {
                r.get(0)
            })?)
    }

    fn decision_id(&self, row: i64) -> Result<String> {
        Ok(self.tx.query_row(
            "SELECT p.key || '-D-' || d.number FROM decisions d
             JOIN projects p ON p.id = d.project_id WHERE d.id = ?1",
            [row],
            |r| r.get(0),
        )?)
    }

    /// Why a record with a known uuid was left alone.
    fn already_here(&self, found: Row) -> Result<String> {
        Ok(if self.project == Some(found.project) {
            "already in this Project".into()
        } else {
            format!("already in Project {}", self.project_key(found.project)?)
        })
    }

    fn skip(&mut self, source_id: &str, local_id: Option<String>, reason: String) {
        self.report.skipped.push(Skipped {
            local_id,
            reason,
            source_id: source_id.to_string(),
        });
    }

    /// Add a comment by the caller. `updated_at` is left as imported.
    fn comment(&self, ticket: i64, body: &str) -> Result<()> {
        self.tx.execute(
            &format!(
                "INSERT INTO comments (ticket_id, author, session, role, body, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
            ),
            params![
                ticket,
                self.who.author,
                self.who.session,
                self.who.role.as_str(),
                body
            ],
        )?;
        Ok(())
    }

    /// Report that the new record `id` lost a link, and say so in a comment on
    /// each of `tickets`.
    fn unlinked(
        &mut self,
        id: String,
        kind: LinkKind,
        target: &str,
        reason: String,
        tickets: &[i64],
        comment: &str,
    ) -> Result<()> {
        for &t in tickets {
            self.comment(t, &format!("{comment}: {reason}"))?;
        }
        self.report.unlinked.push(Unlinked {
            id,
            kind,
            reason,
            target: target.to_string(),
        });
        Ok(())
    }

    /// Store one ticket, or record why not. A parent comes before its subtasks.
    fn ticket(&mut self, t: &'a Ticket) -> Result<()> {
        if let Some(found) = self.find("tickets", &t.uuid)? {
            let local = ticket::display_id(self.tx, found.id)?;
            let reason = self.already_here(found)?;
            self.skip(&t.id, Some(local), reason);
            return Ok(());
        }
        let parent = match &t.parent {
            None => None,
            Some(uuid) => {
                // `validate` put the parent earlier in the file and top-level,
                // so it is now stored: just created, or here all along.
                let found = self.find("tickets", uuid)?.ok_or_else(|| {
                    Error::Other(format!("{}: its parent was not imported", t.id))
                })?;
                match self.refuses_subtask(found, &t.status)? {
                    Some(reason) => {
                        self.skip(&t.id, None, reason);
                        return Ok(());
                    }
                    None => Some(found.id),
                }
            }
        };
        let project = self.project()?;
        let (number, label, worktree) = match parent {
            None => {
                let number = ticket::next_ticket_number(self.tx, project)?;
                (number, number.to_string(), None)
            }
            // A subtask's scope is its parent's, which for a parent already
            // here may be a linked Worktree.
            Some(parent) => {
                let (parent_label, worktree): (String, Option<String>) = self.tx.query_row(
                    "SELECT label, worktree_path FROM tickets WHERE id = ?1",
                    [parent],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let number = ticket::next_subtask_number(self.tx, parent)?;
                let label = ticket::child_label(self.tx, project, &parent_label, number)?;
                (number, label, worktree)
            }
        };
        let position = ticket::end_position(self.tx, project, parent, worktree.as_deref(), None)?;
        // The claim belongs to the source database.
        let status = if t.status == Status::Active.as_str() {
            Status::Ready.as_str()
        } else {
            &t.status
        };
        let next_criterion = t.criteria.iter().map(|c| c.number).max().unwrap_or(0) + 1;
        self.tx.execute(
            "INSERT INTO tickets (project_id, parent_id, number, label, title, description,
                plan, handoff, status, \"for\", position, worktree_path, next_criterion_number,
                created_at, updated_at, done_at, archived_at, uuid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18)",
            params![
                project,
                parent,
                number,
                label,
                t.title,
                t.description,
                t.plan,
                t.handoff,
                status,
                t.for_who,
                position,
                worktree,
                next_criterion,
                t.created_at,
                t.updated_at,
                t.done_at,
                t.archived_at,
                t.uuid,
            ],
        )?;
        let row = self.tx.last_insert_rowid();
        for (i, c) in t.criteria.iter().enumerate() {
            self.tx.execute(
                "INSERT INTO acceptance_criteria (ticket_id, number, position, text, checked,
                    evidence, checked_by_author, checked_by_session, checked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    row,
                    c.number,
                    (i as i64 + 1) * 1000,
                    c.text,
                    c.checked,
                    c.evidence,
                    c.checked_by.as_ref().map(|by| &by.author),
                    c.checked_by.as_ref().and_then(|by| by.session.as_ref()),
                    c.checked_at,
                ],
            )?;
        }
        for c in &t.comments {
            self.tx.execute(
                "INSERT INTO comments (ticket_id, author, session, role, body, created_at,
                    edited_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    row,
                    c.author,
                    c.session,
                    c.role,
                    c.body,
                    c.created_at,
                    c.edited_at
                ],
            )?;
        }
        self.comment(row, &format!("Imported from {}", t.id))?;
        for c in &t.commits {
            self.tx.execute(
                "INSERT INTO ticket_commits (ticket_id, sha, branch, linked_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![row, c.sha, c.branch, c.linked_at],
            )?;
        }
        self.new_tickets.insert(&t.uuid, row);
        self.report.tickets.push(Created {
            id: ticket::display_id(self.tx, row)?,
            source_id: t.id.clone(),
        });
        Ok(())
    }

    /// Why a new subtask with `status` cannot go under `parent`, by the rules
    /// `add --parent` and re-parenting enforce.
    fn refuses_subtask(&self, parent: Row, status: &str) -> Result<Option<String>> {
        let id = ticket::display_id(self.tx, parent.id)?;
        let (nested, parent_status): (bool, String) = self.tx.query_row(
            "SELECT parent_id IS NOT NULL, status FROM tickets WHERE id = ?1",
            [parent.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(if self.project != Some(parent.project) {
            let key = self.project_key(parent.project)?;
            Some(format!("its parent {id} is in Project {key}"))
        } else if nested {
            Some(format!(
                "its parent {id} is a subtask; tickets nest two levels deep"
            ))
        } else if Status::is_settled(&parent_status) && Status::is_open(status) {
            Some(format!(
                "its parent {id} is {parent_status} and the subtask is {status}"
            ))
        } else {
            None
        })
    }

    /// Create or reuse each Decision, link the new tickets, then restore
    /// supersession among the created ones.
    fn decisions(&mut self, decisions: &[Decision]) -> Result<()> {
        // Each created Decision with its row and the new tickets linked to it.
        let mut created = vec![];
        for d in decisions {
            let linked: Vec<i64> = d
                .tickets
                .iter()
                .filter_map(|uuid| self.new_tickets.get(uuid.as_str()).copied())
                .collect();
            if let Some(found) = self.find("decisions", &d.uuid)? {
                let local = self.decision_id(found.id)?;
                let reason = self.already_here(found)?;
                if self.project == Some(found.project) {
                    self.link(found.id, &linked)?;
                } else {
                    for &t in &linked {
                        let id = ticket::display_id(self.tx, t)?;
                        let why = format!("{local} is in another Project");
                        let comment = format!("Not linked: Decision {} {:?}", d.id, d.question);
                        self.unlinked(id, LinkKind::Decision, &d.id, why, &[t], &comment)?;
                    }
                }
                self.skip(&d.id, Some(local), reason);
                continue;
            }
            let row = self.create_decision(d)?;
            self.link(row, &linked)?;
            self.report.decisions.push(Created {
                id: self.decision_id(row)?,
                source_id: d.id.clone(),
            });
            created.push((d, row, linked));
        }
        for (d, row, linked) in created {
            let Some(uuid) = &d.superseded_by else {
                continue;
            };
            let why = match self.find("decisions", uuid)? {
                None => "it is not in the file or this database",
                Some(by) if Some(by.project) != self.project => "it is in another Project",
                Some(by) if decision::replaced_through(self.tx, by.id, row)? => {
                    "it would make a supersession cycle"
                }
                Some(by) => {
                    self.tx.execute(
                        "UPDATE decisions SET superseded_by = ?2 WHERE id = ?1",
                        [row, by.id],
                    )?;
                    continue;
                }
            };
            let target = decisions
                .iter()
                .find(|other| &other.uuid == uuid)
                .map_or(uuid, |other| &other.id);
            let id = self.decision_id(row)?;
            let comment = format!("Not linked: {id} is superseded by {target}");
            self.unlinked(
                id,
                LinkKind::Supersession,
                target,
                why.into(),
                &linked,
                &comment,
            )?;
        }
        Ok(())
    }

    fn create_decision(&mut self, d: &Decision) -> Result<i64> {
        let project = self.project()?;
        let number = decision::next_number(self.tx, project)?;
        let options = serde_json::to_string(&d.options).map_err(|e| Error::Other(e.to_string()))?;
        self.tx.execute(
            "INSERT INTO decisions (project_id, number, question, options, recommendation,
                status, answer, rationale, decided_by, decided_at, created_at, uuid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                project,
                number,
                d.question,
                options,
                d.recommendation,
                d.status,
                d.answer,
                d.rationale,
                d.decided_by,
                d.decided_at,
                d.created_at,
                d.uuid,
            ],
        )?;
        Ok(self.tx.last_insert_rowid())
    }

    fn link(&self, decision: i64, tickets: &[i64]) -> Result<()> {
        for &t in tickets {
            self.tx.execute(
                "INSERT OR IGNORE INTO decision_tickets (decision_id, ticket_id) VALUES (?1, ?2)",
                [decision, t],
            )?;
        }
        Ok(())
    }

    /// Make the dependencies of a new ticket; a known one never gains any.
    fn blockers(&mut self, t: &Ticket) -> Result<()> {
        let Some(&row) = self.new_tickets.get(t.uuid.as_str()) else {
            return Ok(());
        };
        let mut seen = HashSet::new();
        for b in t.blockers.iter().filter(|b| seen.insert(&b.uuid)) {
            let why = match self.find("tickets", &b.uuid)? {
                None => "it was not imported and is not in this database",
                Some(found) if Some(found.project) != self.project => "it is in another Project",
                Some(found) => {
                    ticket::insert_edge(self.tx, row, found.id, &b.id)?;
                    if !ticket::waits_for(self.tx, found.id, row)? {
                        continue;
                    }
                    self.tx.execute(
                        "DELETE FROM dependencies WHERE ticket_id = ?1 AND blocked_by_id = ?2",
                        [row, found.id],
                    )?;
                    "it would make a dependency cycle"
                }
            };
            let id = ticket::display_id(self.tx, row)?;
            let comment = format!("Not linked: blocked by {} {:?}", b.id, b.title);
            self.unlinked(id, LinkKind::Blocker, &b.id, why.into(), &[row], &comment)?;
        }
        Ok(())
    }
}
