//! The Ticket wire shape from `docs/cli.md` as typed values.
//! `ticket::build` is the only producer; `output` renders from these and the
//! TUI and tests read them back with `Deserialize`.
//!
//! The JSON key order is part of the contract. serde_json has no
//! `preserve_order`, so the old `Value` output was alphabetical; derived
//! structs write keys in declaration order, so fields here are declared
//! alphabetically. `tests/golden.rs` pins the exact bytes.

use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Who did something: the author and an optional session label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claimer {
    pub author: String,
    pub session: Option<String>,
}

/// A dependency or unsettled subtask holding a ticket back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blocker {
    pub id: String,
    pub status: String,
    pub title: String,
    pub worktree: Option<String>,
}

/// A ticket held up by another: the reverse of [`Blocker`]. `holding` says
/// whether the edge holds it up right now; a done blocker keeps its
/// dependents listed with `holding: false`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blocked {
    pub holding: bool,
    pub id: String,
    pub status: String,
    pub title: String,
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtask {
    pub id: String,
    pub status: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub checked: bool,
    pub checked_at: Option<String>,
    pub checked_by: Option<Claimer>,
    pub evidence: Option<String>,
    pub number: i64,
    #[serde(rename = "ref")]
    pub ref_: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub edited_at: Option<String>,
    pub id: i64,
    pub role: Option<String>,
    pub session: Option<String>,
}

/// How many acceptance criteria a ticket has and how many are checked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CriteriaSummary {
    pub checked: i64,
    pub total: i64,
}

/// The Project a ticket belongs to. `root` is the Project's canonical root
/// checkout path, null for the unscoped LOCAL project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectRef {
    pub key: String,
    pub root: Option<String>,
}

/// Open tickets of one Worktree of a Project. `path` is the stored canonical
/// path string, compared exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeCount {
    pub open: u32,
    pub path: String,
}

/// One Project with its open-ticket counts. `open` is the total, `root_open`
/// the part in the root checkout (no Worktree), and `worktrees` the distinct
/// Worktrees ordered by path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectOverview {
    pub key: String,
    pub open: u32,
    pub root: String,
    pub root_open: u32,
    pub worktrees: Vec<WorktreeCount>,
}

/// Every Project and Worktree with open counts, from
/// `project::list_with_counts`. `unscoped_open` counts the unscoped (LOCAL)
/// tickets, which have no root and so are not in `projects`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopeOverview {
    pub projects: Vec<ProjectOverview>,
    pub unscoped_open: u32,
}

/// An open Decision that blocks a ticket. `id` is `D-<n>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockingDecision {
    pub id: String,
    pub question: String,
}

/// The list shape: a ticket without description, plan, criteria detail or
/// comments. `criteria` is only the `{checked, total}` summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub archived_at: Option<String>,
    pub available: bool,
    pub blocked: bool,
    pub blocked_by: Vec<Blocker>,
    /// Open Decisions linked to this ticket; while any exist it is Blocked.
    #[serde(default)]
    pub blocking_decisions: Vec<BlockingDecision>,
    pub claim_touched_at: Option<String>,
    pub claimed_by: Option<Claimer>,
    pub created_at: String,
    #[serde(default)]
    pub criteria: CriteriaSummary,
    pub done_at: Option<String>,
    #[serde(rename = "for")]
    pub for_who: String,
    pub id: String,
    pub parent: Option<String>,
    #[serde(default)]
    pub project: ProjectRef,
    pub status: String,
    pub subtasks: Vec<Subtask>,
    pub title: String,
    pub updated_at: String,
    pub worktree: Option<String>,
}

/// A commit linked to a ticket. `branch` is what the checkout was on when the
/// link was made (`null` when detached or unknown).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub branch: Option<String>,
    pub linked_at: String,
    pub sha: String,
}

/// A question a human must answer, shared by the tickets it is linked to.
/// `id` is `D-<n>` per Project; `superseded_by` is the `D-<n>` of the
/// decision that replaced this one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub answer: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub id: String,
    pub number: i64,
    pub options: Vec<String>,
    pub question: String,
    pub rationale: Option<String>,
    pub recommendation: Option<String>,
    pub status: String,
    pub superseded_by: Option<String>,
}

/// A row of the open-decisions queue. `unblocks` counts the linked tickets
/// that are unfinished (draft, ready or active) and not archived; `tickets`
/// lists them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenDecision {
    pub created_at: String,
    pub id: String,
    pub number: i64,
    pub options: Vec<String>,
    pub project: ProjectRef,
    pub question: String,
    pub recommendation: Option<String>,
    pub tickets: Vec<String>,
    pub unblocks: i64,
}

/// The `{"decisions": [...]}` shape returned by `decisions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct DecisionsResult {
    pub decisions: Vec<OpenDecision>,
}

/// One row of the decided ledger. `tickets` is every linked ticket, finished
/// or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecidedDecision {
    pub answer: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub id: String,
    pub number: i64,
    pub options: Vec<String>,
    pub project: ProjectRef,
    pub question: String,
    pub rationale: Option<String>,
    pub recommendation: Option<String>,
    pub superseded_by: Option<String>,
    pub tickets: Vec<String>,
}

/// The `{"decisions": [...]}` shape returned by `decisions --decided`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct DecidedResult {
    pub decisions: Vec<DecidedDecision>,
}

/// What every `decision` command returns: a `Decision` plus the ids of the
/// tickets it is linked to. Fields are listed out (not flattened) so the JSON
/// key order stays alphabetical.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct DecisionDetail {
    pub answer: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub id: String,
    pub number: i64,
    pub options: Vec<String>,
    pub question: String,
    pub rationale: Option<String>,
    pub recommendation: Option<String>,
    /// Hints from `decision add` only: similar decisions of the Project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar: Vec<SimilarDecision>,
    pub status: String,
    pub superseded_by: Option<String>,
    pub tickets: Vec<String>,
}

/// A decision that resembles a newly added question: open (link to it
/// instead) or decided (read its `answer`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimilarDecision {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    pub id: String,
    pub question: String,
    pub status: String,
    pub tickets: Vec<String>,
}

/// The `show` shape, also returned by every mutation.
///
/// Its `criteria` key is the full array, not the list shape's
/// `{checked, total}` summary: the serializer below overwrites the summary
/// key, and deserializing rebuilds the summary from the array.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "RawDetail")]
#[derive(belay_core::Report)]
#[report(done)]
pub struct TicketDetail {
    pub ticket: Ticket,
    pub comments: Vec<Comment>,
    pub commits: Vec<Commit>,
    pub criteria: Vec<Criterion>,
    pub decisions: Vec<Decision>,
    pub description: String,
    pub handoff: String,
    pub plan: String,
}

#[derive(Deserialize)]
struct RawDetail {
    #[serde(flatten)]
    ticket: Ticket,
    comments: Vec<Comment>,
    #[serde(default)]
    commits: Vec<Commit>,
    criteria: Vec<Criterion>,
    #[serde(default)]
    decisions: Vec<Decision>,
    description: String,
    #[serde(default)]
    handoff: String,
    plan: String,
}

impl From<RawDetail> for TicketDetail {
    fn from(mut r: RawDetail) -> Self {
        r.ticket.criteria = CriteriaSummary {
            checked: r.criteria.iter().filter(|c| c.checked).count() as i64,
            total: r.criteria.len() as i64,
        };
        TicketDetail {
            ticket: r.ticket,
            comments: r.comments,
            commits: r.commits,
            criteria: r.criteria,
            decisions: r.decisions,
            description: r.description,
            handoff: r.handoff,
            plan: r.plan,
        }
    }
}

// Flattening would write the summary keys first, then the detail keys; the
// wire shape interleaves them alphabetically, so merge through a sorted map.
impl Serialize for TicketDetail {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let to_value =
            |v: serde_json::Result<serde_json::Value>| v.map_err(serde::ser::Error::custom);
        let serde_json::Value::Object(base) = to_value(serde_json::to_value(&self.ticket))? else {
            return Err(serde::ser::Error::custom("ticket is not an object"));
        };
        let mut all: BTreeMap<String, serde_json::Value> = base.into_iter().collect();
        all.insert(
            "comments".into(),
            to_value(serde_json::to_value(&self.comments))?,
        );
        all.insert(
            "commits".into(),
            to_value(serde_json::to_value(&self.commits))?,
        );
        all.insert(
            "criteria".into(),
            to_value(serde_json::to_value(&self.criteria))?,
        );
        all.insert(
            "decisions".into(),
            to_value(serde_json::to_value(&self.decisions))?,
        );
        all.insert("description".into(), self.description.clone().into());
        all.insert("handoff".into(), self.handoff.clone().into());
        all.insert("plan".into(), self.plan.clone().into());
        let mut m = s.serialize_map(Some(all.len()))?;
        for (k, v) in &all {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

/// The `{"tickets": [...]}` shape returned by `list` and `next`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct ListResult {
    pub tickets: Vec<Ticket>,
}

/// The `next` result: the list plus what was held back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, belay_core::Report)]
#[report(done)]
pub struct NextResult {
    #[serde(flatten)]
    pub list: ListResult,
    pub human_pending: i64,
    /// Present only when `tickets` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_pending: Option<i64>,
}
