use std::cell::RefCell;
use std::fmt::Write;

use belay_core::{Category, Env, RawText, Render, Reply, Report, Status as Exit, Style, Warning};

use crate::cli::Status;
use crate::error::{Error, Result};
use crate::graph::{self, Graph};
use crate::model::{
    DecidedResult, DecisionDetail, DecisionsResult, ListResult, NextResult, Stats, TicketDetail,
};
use crate::streams::{self, Streams};
use crate::{import, sweep};

/// `Render` for a result that serializes to its JSON and has a text view.
macro_rules! render {
    ($ty:ty, |$v:ident, $style:ident| $text:expr) => {
        impl Render for $ty {
            fn json(&self) -> serde_json::Result<String> {
                serde_json::to_string(self)
            }
            fn text(&self, $style: &Style) -> String {
                let $v = self;
                $text
            }
        }
    };
}

render!(TicketDetail, |d, _s| render_text_ticket(d));
render!(ListResult, |l, s| render_text_list(l, s.color));
render!(DecisionDetail, |d, _s| render_text_decision(d));
render!(DecisionsResult, |q, _s| render_text_decisions(q));
render!(DecidedResult, |q, _s| render_text_decided(q));

render!(NextResult, |r, s| {
    let list = ListResult {
        tickets: r.tickets.iter().map(|t| t.ticket.clone()).collect(),
    };
    let mut text = render_text_list(&list, s.color);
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

render!(Stats, |r, _s| {
    let active = if r.active.is_empty() {
        "-".to_string()
    } else {
        r.active.join(" ")
    };
    format!(
        "ready {}  draft {}  done {}  abandoned {}\nactive {active}\nhuman_pending {}  blocked_pending {}",
        r.ready, r.draft, r.done, r.abandoned, r.human_pending, r.blocked_pending
    )
});

/// The result for a command that prints its JSON whatever the terminal: the
/// bytes are made once here, so a value that cannot serialize is a failure
/// (status 1) rather than silence.
pub fn json_out<T: serde::Serialize>(value: &T) -> Result<RawText> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| {
        // Failure: our own struct failing to serialize is a bug.
        Error::caused(Category::Failure, "cannot serialize the result", e)
    })?;
    bytes.push(b'\n');
    Ok(RawText::done(bytes))
}

/// A graph with whether its text view draws with Unicode.
#[derive(belay_core::Report)]
#[report(done)]
pub struct GraphOut {
    pub graph: Graph,
    pub unicode: bool,
}

/// A stream plan with whether its text view draws with Unicode.
#[derive(belay_core::Report)]
#[report(done)]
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

/// A result with the advisories another part of the call gathered. The JSON
/// and text bytes are the inner result's; only the warnings are added.
pub struct Advisored<T> {
    pub value: T,
    pub warnings: Vec<Warning>,
}

impl<T: Report> Report for Advisored<T> {
    fn status(&self) -> Exit {
        self.value.status()
    }
    fn warnings(&self) -> &[Warning] {
        &self.warnings
    }
}

impl<T: Render> Render for Advisored<T> {
    fn json(&self) -> serde_json::Result<String> {
        self.value.json()
    }
    fn text(&self, style: &Style) -> String {
        self.value.text(style)
    }
    fn raw(&self) -> Option<&[u8]> {
        self.value.raw()
    }
}

/// A reply with the advisories gathered during the call, taken once.
pub fn advised<T: Render + 'static>(value: T, warnings: &mut Vec<Warning>) -> Reply {
    Reply::new(Advisored {
        value,
        warnings: std::mem::take(warnings),
    })
}

/// Drain advisories from `advisor` into immediate stderr writes, for a command
/// that swept and then failed: the contract says the error is the last thing
/// on standard error, so each advisory must precede it.
pub fn drain_advisories(warn: &mut dyn FnMut(&Warning), advisor: &RefCell<Vec<Warning>>) {
    for w in advisor.borrow_mut().drain(..) {
        warn(&w);
    }
}

/// What `sweep` did. Skipped Projects are reported in its own result and
/// end the command with status 1 (`is_clean`); adding warnings here would
/// print the same fact twice.
pub struct SweepOut(pub sweep::Report);

/// What `project relink` changed, as the JSON it prints.
#[derive(belay_core::Report)]
#[report(done)]
pub struct RelinkOut(pub serde_json::Value);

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
    /// `scree sweep` reports skipped Projects in its result and exits 1;
    /// adding contract warnings would print the same fact twice.
    fn warnings(&self) -> &[Warning] {
        &[]
    }
}

impl Render for GraphOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.graph)
    }
    fn text(&self, style: &Style) -> String {
        graph::render_text(&self.graph, self.unicode, style.color)
    }
}

impl Render for StreamsOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.streams)
    }
    fn text(&self, style: &Style) -> String {
        streams::render_text(&self.streams, self.unicode, style.color)
    }
}

impl Render for ImportOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.report)
    }
    fn text(&self, _: &Style) -> String {
        self.report.render_text()
    }
}

impl Render for SweepOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.0.to_json())
    }
    fn text(&self, _: &Style) -> String {
        self.0.render_text()
    }
}

impl Render for RelinkOut {
    fn json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.0)
    }
    fn text(&self, _: &Style) -> String {
        let p = &self.0["project"];
        format!(
            "{}  {}",
            p["key"].as_str().unwrap_or(""),
            p["root_path"].as_str().unwrap_or("")
        )
    }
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

/// Whether this terminal takes Unicode glyphs.
///
/// Locale: the first non-empty of `LC_ALL`, `LC_CTYPE`, `LANG`; if it names
/// UTF-8 (`utf-8` or `utf8`, case-insensitive) then Unicode; if it names anything
/// else then ASCII; if none is set then Unicode (a modern default).
///
/// TERM: ASCII when `TERM` is `linux` or `dumb`. The Linux console has no
/// Unicode font by default, so box drawing there is mojibake.
///
/// `NO_COLOR` does not affect glyphs.
pub fn use_unicode(env: &Env) -> bool {
    if matches!(env.get("TERM"), Some("linux") | Some("dumb")) {
        return false;
    }
    match ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|v| env.get(v))
    {
        None => true,
        Some(l) => {
            let l = l.to_ascii_lowercase();
            l.contains("utf-8") || l.contains("utf8")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Blocker, Ticket};
    use belay_core::Categorize;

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

    /// Helper: build an `Env` with only the given variables set.
    /// `Env::get` treats empty values as unset.
    fn env(pairs: &[(&str, &str)]) -> Env {
        Env {
            vars: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), (*v).into()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn use_unicode_table() {
        let cases: &[(&[(&str, &str)], bool)] = &[
            // No locale set → Unicode (modern default)
            (&[], true),
            // UTF-8 locales → Unicode
            (&[("LANG", "en_US.UTF-8")], true),
            (&[("LC_ALL", "C.utf8")], true),
            (&[("LC_CTYPE", "en_US.utf-8")], true),
            // Non-UTF-8 locale → ASCII
            (&[("LANG", "C")], false),
            (&[("LC_ALL", "C")], false),
            (&[("LC_CTYPE", "POSIX")], false),
            // Precedence: LC_ALL beats LANG
            (&[("LC_ALL", "C"), ("LANG", "en_US.UTF-8")], false),
            // Precedence: LC_CTYPE beats LANG
            (&[("LC_CTYPE", "C"), ("LANG", "en_US.UTF-8")], false),
            // Empty LANG falls through (Env::get treats empty as unset)
            (&[("LANG", "")], true),
            (&[("LANG", ""), ("LC_CTYPE", "C")], false),
            // TERM overrides everything
            (&[("TERM", "dumb")], false),
            (&[("TERM", "linux")], false),
            (&[("TERM", "xterm"), ("LANG", "en_US.UTF-8")], true),
            (&[("TERM", "linux"), ("LANG", "en_US.UTF-8")], false),
            // NO_COLOR does not affect glyphs
            (&[("NO_COLOR", "1")], true),
        ];
        for (vars, expected) in cases {
            let got = use_unicode(&env(vars));
            assert_eq!(got, *expected, "vars={vars:?} expected unicode={expected}");
        }
    }

    #[test]
    fn a_result_that_cannot_serialize_is_a_failure_not_silence() {
        let unserializable = std::collections::HashMap::from([((1u8, 2u8), 3u8)]);
        let err = json_out(&unserializable).unwrap_err();
        assert_eq!(err.category(), Category::Failure);
        assert_eq!(Category::Failure.exit(), 1);
    }
}
