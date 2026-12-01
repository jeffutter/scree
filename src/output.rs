use std::fmt::Write;

use belay_core::{Render, Report, Status as Exit, Style, Warning};

use crate::cli::Status;
use crate::graph::{self, Graph};
use crate::identity::Env;
use crate::model::{
    DecidedResult, DecisionDetail, DecisionsResult, ListResult, NextResult, TicketDetail,
};
use crate::streams::{self, Streams};
use crate::{export, import, sweep, web};

macro_rules! render_raw {
    ($ty:ty) => {
        impl Render for $ty {
            fn json(&self) -> serde_json::Result<String> {
                Ok(String::new())
            }
            fn text(&self, _: &Style) -> String {
                String::new()
            }
            fn raw(&self) -> Option<&[u8]> {
                Some(&self.0)
            }
        }
    };
}

/// A finished command's result, whichever type it is. `main` hands it to
/// belay, which picks the format and writes it.
pub struct Reply(Box<dyn Render>);

impl Reply {
    pub fn new<T: Render + 'static>(result: T) -> Self {
        Reply(Box::new(result))
    }

    /// A command that prints nothing (`tui`, `web`).
    pub fn quiet() -> Self {
        Self::new(Raw(Vec::new()))
    }

    /// Text written as it is in both formats, followed by a newline.
    pub fn raw_line(text: &str) -> Self {
        Self::new(Raw(format!("{text}\n").into_bytes()))
    }

    /// Like [`Reply::raw_line`], and the command ends with status 1.
    pub fn raw_line_failing(text: &str) -> Self {
        Self::new(RawFailing(Raw(format!("{text}\n").into_bytes())))
    }
}

impl Report for Reply {
    fn status(&self) -> Exit {
        self.0.status()
    }
    fn warnings(&self) -> &[Warning] {
        self.0.warnings()
    }
}

impl Render for Reply {
    fn json(&self) -> serde_json::Result<String> {
        self.0.json()
    }
    fn text(&self, style: &Style) -> String {
        self.0.text(style)
    }
    fn raw(&self) -> Option<&[u8]> {
        self.0.raw()
    }
}

/// Bytes written unchanged in both formats.
#[derive(belay_core::Report)]
#[report(done)]
struct Raw(Vec<u8>);

render_raw!(Raw);

struct RawFailing(Raw);

impl Report for RawFailing {
    fn status(&self) -> Exit {
        Exit::Findings
    }
    fn warnings(&self) -> &[Warning] {
        &[]
    }
}

impl Render for RawFailing {
    fn json(&self) -> serde_json::Result<String> {
        self.0.json()
    }
    fn text(&self, style: &Style) -> String {
        self.0.text(style)
    }
    fn raw(&self) -> Option<&[u8]> {
        self.0.raw()
    }
}

/// Text output that is empty is still a line: the old output printed it with
/// `println!`.
fn line(text: String) -> String {
    if text.is_empty() { "\n".into() } else { text }
}

/// `Render` for a result that serializes to its JSON and has a text view.
macro_rules! render {
    ($ty:ty, |$v:ident, $style:ident| $text:expr) => {
        impl Render for $ty {
            fn json(&self) -> serde_json::Result<String> {
                serde_json::to_string(self)
            }
            fn text(&self, $style: &Style) -> String {
                let $v = self;
                line($text)
            }
            fn raw(&self) -> Option<&[u8]> {
                None
            }
        }
    };
}

render!(TicketDetail, |d, _s| render_text_ticket(d));
render!(ListResult, |l, s| render_text_list(l, s.color));
render!(DecisionDetail, |d, _s| render_text_decision(d));
render!(DecisionsResult, |q, _s| render_text_decisions(q));
render!(DecidedResult, |q, _s| render_text_decided(q));
render!(web::control::Reply, |v, _s| v.0.app.url.clone());

// `export` has one format, JSON, whatever the terminal.
render!(export::ExportFile, |f, _s| serde_json::to_string(f)
    .unwrap_or_default());

render!(NextResult, |r, s| {
    let mut text = render_text_list(&r.list, s.color);
    let mut note = |n: String| {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&n);
    };
    if r.human_pending > 0 {
        note(format!(
            "{} ticket(s) for a human not shown",
            r.human_pending
        ));
    }
    if let Some(n) = r.blocked_pending
        && n > 0
    {
        note(format!("{n} ticket(s) waiting on blockers"));
    }
    text
});

/// A graph with whether its text view draws with Unicode.
pub struct GraphOut {
    pub graph: Graph,
    pub unicode: bool,
}

/// A stream plan with whether its text view draws with Unicode.
pub struct StreamsOut {
    pub streams: Streams,
    pub unicode: bool,
}

/// What `import` did. Skipped records are a warning and end the command with
/// status 1.
pub struct ImportOut {
    pub report: import::Report,
    warnings: Vec<Warning>,
}

impl ImportOut {
    pub fn new(report: import::Report) -> Self {
        let warnings = report.warning().into_iter().map(Warning).collect();
        ImportOut { report, warnings }
    }
}

/// What `project relink` changed, as the JSON it prints.
pub struct RelinkOut(pub serde_json::Value);

/// `sweep` ends with status 1 when it skipped a Project.
pub struct SweepOut(pub sweep::Report);

macro_rules! done {
    ($($ty:ty),*) => {$(
        impl Report for $ty {
            fn status(&self) -> Exit { Exit::Done }
            fn warnings(&self) -> &[Warning] { &[] }
        }
    )*};
}
done!(
    TicketDetail,
    ListResult,
    NextResult,
    DecisionDetail,
    DecisionsResult,
    DecidedResult
);
done!(
    web::control::Reply,
    export::ExportFile,
    GraphOut,
    StreamsOut,
    RelinkOut
);

impl Report for ImportOut {
    fn status(&self) -> Exit {
        if self.report.skipped.is_empty() {
            Exit::Done
        } else {
            Exit::Findings
        }
    }
    fn warnings(&self) -> &[Warning] {
        &self.warnings
    }
}

impl Report for SweepOut {
    fn status(&self) -> Exit {
        if self.0.is_clean() {
            Exit::Done
        } else {
            Exit::Findings
        }
    }
    fn warnings(&self) -> &[Warning] {
        &[]
    }
}

impl Render for GraphOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.graph)
    }
    fn text(&self, style: &Style) -> String {
        line(graph::render_text(&self.graph, self.unicode, style.color))
    }
    fn raw(&self) -> Option<&[u8]> {
        None
    }
}

impl Render for StreamsOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.streams)
    }
    fn text(&self, style: &Style) -> String {
        line(streams::render_text(
            &self.streams,
            self.unicode,
            style.color,
        ))
    }
    fn raw(&self) -> Option<&[u8]> {
        None
    }
}

impl Render for ImportOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.report)
    }
    fn text(&self, _: &Style) -> String {
        line(self.report.render_text())
    }
    fn raw(&self) -> Option<&[u8]> {
        None
    }
}

impl Render for SweepOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.0.to_json())
    }
    fn text(&self, _: &Style) -> String {
        line(self.0.render_text())
    }
    fn raw(&self) -> Option<&[u8]> {
        None
    }
}

impl Render for RelinkOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.0)
    }
    fn text(&self, _: &Style) -> String {
        let p = &self.0["project"];
        line(format!(
            "{}  {}",
            p["key"].as_str().unwrap_or(""),
            p["root_path"].as_str().unwrap_or("")
        ))
    }
    fn raw(&self) -> Option<&[u8]> {
        None
    }
}

/// Colour only on a terminal, and never when `NO_COLOR` is set non-empty.
pub fn use_color(env: &Env) -> bool {
    env.stdout_tty && env.get("NO_COLOR").is_none()
}

/// One line per ticket: `SCR-12  active  Title [blocked] [human]`, columns
/// aligned, and a `[blocked by ...]` line under a blocked ticket.
pub fn render_text_list(list: &ListResult, color: bool) -> String {
    let id_w = list.tickets.iter().map(|t| t.id.len()).max().unwrap_or(0);
    let st_w = list
        .tickets
        .iter()
        .map(|t| t.status.len())
        .max()
        .unwrap_or(0);

    let mut out = String::new();
    for t in &list.tickets {
        let mut line = format!("{:<id_w$}  {:<st_w$}  {}", t.id, t.status, t.title);
        if t.blocked {
            line.push_str(" [blocked]");
        }
        if t.for_who == "human" {
            line.push_str(" [human]");
        }
        let dim = color && Status::is_settled(&t.status);
        if dim {
            let _ = writeln!(out, "\x1b[2m{}\x1b[0m", line.trim_end());
        } else {
            let _ = writeln!(out, "{}", line.trim_end());
        }
        if t.blocked {
            let names: Vec<String> = t
                .blocked_by
                .iter()
                .map(|b| {
                    let mut s = b.id.clone();
                    // The JSON carries the full path; text names the directory.
                    let full = b.worktree.as_deref().unwrap_or("");
                    let wt = std::path::Path::new(full)
                        .file_name()
                        .map_or(full.to_string(), |n| n.to_string_lossy().into_owned());
                    if !wt.is_empty() {
                        let _ = write!(s, " in {wt}");
                    }
                    if b.status == "abandoned" {
                        s.push_str(" (abandoned)");
                    }
                    s
                })
                .collect();
            let names: Vec<String> = names
                .into_iter()
                .chain(t.blocking_decisions.iter().map(|d| d.id.clone()))
                .collect();
            if !names.is_empty() {
                let _ = writeln!(out, "  [blocked by {}]", names.join(", "));
            }
        }
    }
    out.trim_end_matches('\n').to_string()
}

/// The `show` view: header, description, plan, checklist, blockers,
/// subtasks and comments.
pub fn render_text_ticket(d: &TicketDetail) -> String {
    let t = &d.ticket;
    let mut out = String::new();
    let mut head = format!("{}  {}  {}", t.id, t.status, t.title);
    if t.blocked {
        head.push_str(" [blocked]");
    }
    if t.for_who == "human" {
        head.push_str(" [human]");
    }
    let _ = writeln!(out, "{head}");
    let _ = writeln!(out, "for: {}", t.for_who);
    // LOCAL tickets belong to no repository, so they have no worktree to name.
    if !t.id.starts_with("LOCAL-") {
        let wt = t.worktree.as_deref().unwrap_or("");
        let _ = writeln!(
            out,
            "worktree: {}",
            if wt.is_empty() { "(root checkout)" } else { wt }
        );
    }
    if let Some(c) = &t.claimed_by {
        let _ = writeln!(
            out,
            "claimed by: {} ({})",
            c.author,
            c.session.as_deref().unwrap_or("")
        );
        if let Some(at) = &t.claim_touched_at {
            let _ = writeln!(out, "claim touched: {at}");
        }
    }
    let _ = writeln!(out, "created: {}  updated: {}", t.created_at, t.updated_at);
    for (label, body) in [
        ("Description", &d.description),
        ("Plan", &d.plan),
        ("Handoff", &d.handoff),
    ] {
        if !body.is_empty() {
            let _ = write!(out, "\n{label}:\n{body}\n");
        }
    }
    if !d.criteria.is_empty() {
        let _ = writeln!(out, "\nAcceptance criteria:");
        for c in &d.criteria {
            let mark = if c.checked { "x" } else { " " };
            let _ = write!(out, "[{mark}] #{} {}", c.number, c.text);
            if let Some(ev) = c.evidence.as_deref().filter(|e| !e.is_empty()) {
                let _ = write!(out, " ({ev})");
            }
            let _ = writeln!(out);
        }
    }
    if !d.commits.is_empty() {
        let _ = writeln!(out, "\nCommits:");
        for c in &d.commits {
            let _ = writeln!(
                out,
                "{}  {}  {}",
                c.sha.get(..7).unwrap_or(&c.sha),
                c.branch.as_deref().unwrap_or("(detached)"),
                c.linked_at
            );
        }
    }
    if !t.blocked_by.is_empty() {
        let _ = writeln!(out, "\nBlocked by:");
        for x in &t.blocked_by {
            let _ = writeln!(out, "{}  {}  {}", x.id, x.status, x.title);
        }
    }
    if !t.blocking_decisions.is_empty() {
        let _ = writeln!(out, "\nBlocked by decisions:");
        for x in &t.blocking_decisions {
            let _ = writeln!(out, "{}  {}", x.id, x.question);
        }
    }
    if !t.subtasks.is_empty() {
        let _ = writeln!(out, "\nSubtasks:");
        for x in &t.subtasks {
            let _ = writeln!(out, "{}  {}  {}", x.id, x.status, x.title);
        }
    }
    if !d.comments.is_empty() {
        let _ = writeln!(out, "\nComments:");
        for c in &d.comments {
            let edited = if c.edited_at.is_some() {
                " (edited)"
            } else {
                ""
            };
            let _ = writeln!(out, "{} {}{edited}: {}", c.created_at, c.author, c.body);
        }
    }
    out.trim_end_matches('\n').to_string()
}

/// `D-1  open  <question>`, then options, recommendation, the answer and the
/// linked tickets.
pub fn render_text_decision(d: &DecisionDetail) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}  {}  {}", d.id, d.status, d.question);
    for (i, o) in d.options.iter().enumerate() {
        let _ = writeln!(out, "  {}. {o}", i + 1);
    }
    if let Some(r) = &d.recommendation {
        let _ = writeln!(out, "recommended: {r}");
    }
    if let Some(a) = &d.answer {
        let _ = writeln!(out, "answer: {a}");
    }
    if let Some(r) = &d.rationale {
        let _ = writeln!(out, "rationale: {r}");
    }
    if let (Some(by), Some(at)) = (&d.decided_by, &d.decided_at) {
        let _ = writeln!(out, "decided by: {by} at {at}");
    }
    if let Some(s) = &d.superseded_by {
        let _ = writeln!(out, "superseded by: {s}");
    }
    if !d.tickets.is_empty() {
        let _ = writeln!(out, "tickets: {}", d.tickets.join(", "));
    }
    let open: Vec<_> = d.similar.iter().filter(|s| s.status == "open").collect();
    if !open.is_empty() {
        let _ = writeln!(
            out,
            "similar open decisions - use `scree decision link <id> <ticket>` instead:"
        );
        for s in open {
            let _ = writeln!(
                out,
                "  {}  {}  [{}]",
                s.id,
                s.question,
                s.tickets.join(", ")
            );
        }
    }
    let decided: Vec<_> = d.similar.iter().filter(|s| s.status != "open").collect();
    if !decided.is_empty() {
        let _ = writeln!(out, "already decided:");
        for s in decided {
            let _ = writeln!(
                out,
                "  {}  {}  answer: {}",
                s.id,
                s.question,
                s.answer.as_deref().unwrap_or("")
            );
        }
    }
    out.trim_end_matches('\n').to_string()
}

/// One block per open decision: `D-3  unblocks 2 tickets  <question>`, the
/// numbered options with the recommended one marked, then its age. The id is
/// qualified `KEY-D-3` when the rows span several Projects.
pub fn render_text_decisions(q: &DecisionsResult) -> String {
    let multi = q
        .decisions
        .windows(2)
        .any(|w| w[0].project.key != w[1].project.key);
    let mut out = String::new();
    for d in &q.decisions {
        let id = if multi {
            format!("{}-{}", d.project.key, d.id)
        } else {
            d.id.clone()
        };
        let noun = if d.unblocks == 1 { "ticket" } else { "tickets" };
        let _ = writeln!(out, "{id}  unblocks {} {noun}  {}", d.unblocks, d.question);
        for (i, o) in d.options.iter().enumerate() {
            let mark = if d.recommendation.as_deref() == Some(o) {
                " (recommended)"
            } else {
                ""
            };
            let _ = writeln!(out, "  {}. {o}{mark}", i + 1);
        }
        if let Some(r) = &d.recommendation
            && !d.options.contains(r)
        {
            let _ = writeln!(out, "  recommended: {r}");
        }
        let _ = writeln!(out, "  created {}", d.created_at);
    }
    out.trim_end_matches('\n').to_string()
}

/// One block per decided decision: `D-3  <question>`, answer, rationale,
/// who and when, linked tickets, and the replacing decision if superseded.
pub fn render_text_decided(q: &DecidedResult) -> String {
    let multi = q
        .decisions
        .windows(2)
        .any(|w| w[0].project.key != w[1].project.key);
    let mut out = String::new();
    for d in &q.decisions {
        let id = if multi {
            format!("{}-{}", d.project.key, d.id)
        } else {
            d.id.clone()
        };
        let _ = writeln!(out, "{id}  {}", d.question);
        if let Some(a) = &d.answer {
            let _ = writeln!(out, "  answer: {a}");
        }
        if let Some(r) = &d.rationale {
            let _ = writeln!(out, "  rationale: {r}");
        }
        if let (Some(by), Some(at)) = (&d.decided_by, &d.decided_at) {
            let _ = writeln!(out, "  decided {at} by {by}");
        }
        if !d.tickets.is_empty() {
            let _ = writeln!(out, "  tickets: {}", d.tickets.join(", "));
        }
        if let Some(s) = &d.superseded_by {
            let _ = writeln!(out, "  superseded by {s}");
        }
    }
    out.trim_end_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Blocker, Ticket};

    fn env(vars: &[(&str, &str)], stdout_tty: bool) -> Env {
        Env {
            vars: vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            stdin_tty: stdout_tty,
            stdout_tty,
        }
    }

    #[test]
    fn color_rules() {
        assert!(use_color(&env(&[], true)));
        assert!(!use_color(&env(&[], false)));
        assert!(!use_color(&env(&[("NO_COLOR", "1")], true)));
        assert!(use_color(&env(&[("NO_COLOR", "")], true)));
    }

    fn ticket(id: &str, status: &str, title: &str) -> Ticket {
        Ticket {
            archived_at: None,
            available: false,
            blocked: false,
            blocked_by: vec![],
            blocking_decisions: vec![],
            claim_touched_at: None,
            claimed_by: None,
            created_at: String::new(),
            criteria: Default::default(),
            done_at: None,
            for_who: "agent".into(),
            id: id.into(),
            parent: None,
            project: Default::default(),
            status: status.into(),
            subtasks: vec![],
            title: title.into(),
            updated_at: String::new(),
            worktree: None,
        }
    }

    fn blocker(id: &str, status: &str, worktree: Option<&str>) -> Blocker {
        Blocker {
            id: id.into(),
            status: status.into(),
            title: String::new(),
            worktree: worktree.map(Into::into),
        }
    }

    fn sample() -> ListResult {
        let mut first = ticket("SCR-2", "active", "First");
        first.for_who = "human".into();
        let mut second = ticket("SCR-12", "ready", "Second");
        second.blocked = true;
        second.blocked_by = vec![
            blocker("SCR-9", "ready", Some("/w/feat-b")),
            blocker("SCR-8", "abandoned", None),
        ];
        ListResult {
            tickets: vec![first, second, ticket("SCR-1", "done", "Old")],
        }
    }

    #[test]
    fn text_rendering() {
        let out = render_text_list(&sample(), false);
        assert_eq!(
            out,
            "SCR-2   active  First [human]\n\
             SCR-12  ready   Second [blocked]\n  \
             [blocked by SCR-9 in feat-b, SCR-8 (abandoned)]\n\
             SCR-1   done    Old"
        );
        assert!(!out.contains('\x1b'));
    }

    #[test]
    fn text_color_dims_done() {
        let out = render_text_list(&sample(), true);
        assert!(out.contains("\x1b[2mSCR-1   done    Old\x1b[0m"));
    }

    #[test]
    fn text_empty_list() {
        assert_eq!(render_text_list(&ListResult { tickets: vec![] }, false), "");
    }
}
