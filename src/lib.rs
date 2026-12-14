pub mod actions;
pub mod cli;
pub mod db;

/// The fixed facts about scree that belay needs: name, env prefix, version.
pub const TOOL: belay_core::ToolInfo = belay_core::ToolInfo {
    name: "scree",
    env_prefix: "SCREE",
    human_role: Some("human"),
    version: env!("CARGO_PKG_VERSION"),
};
pub mod decision;
pub mod error;
pub mod export;
pub mod graph;
pub mod identity;
pub mod import;
pub mod lifecycle;
pub mod model;
pub mod notes;
pub mod output;
pub mod project;
pub mod scope;
pub mod skill;
pub mod streams;
pub mod sweep;
pub mod ticket;
pub mod tui;
pub mod watch;
pub mod web;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use belay_core::Role;
use belay_core::{Caller, Env};
use belay_core::{Diagnostics, FormatReport, RoleReport, ServerReport};
use belay_core::{Format, FormatReason, RawText, Reply, Warning};
use cli::{
    Command, CommentCommand, CriteriaCommand, DecisionCommand, DepCommand, ProjectCommand, Root,
    WebCommand,
};
use error::{Error, Result};
use output::{GraphOut, ImportOut, RelinkOut, StreamsOut, SweepOut, json_out};
use scope::ScopeSel;
use ticket::ListRequest;

/// Wrap a command result that may have gathered sweep advisories during its
/// execution. On success the advisories become contract warnings on the reply.
/// On failure they are written to stderr before the error, so the contract's
/// rule holds: the error is the last thing on standard error.
fn advised<T: belay_core::Render + 'static>(
    cli: &belay_cli::Cli,
    advisor: &RefCell<Vec<Warning>>,
    result: Result<T>,
) -> Result<Reply> {
    match result {
        Ok(value) => Ok(output::advised(value, &mut advisor.borrow_mut())),
        Err(e) => {
            for w in advisor.borrow_mut().drain(..) {
                cli.warn(&w);
            }
            Err(e)
        }
    }
}

/// belay resolves a caller for any tool with a human role, which scree has.
const HUMAN_ROLE: &str = "scree defines a human role, so belay resolves a caller";

/// The TUI's Scope and the Project override it loads with, resolved once with
/// the same rule as every other command.
fn tui_scope(project: Option<&Path>, cwd: &Path) -> Result<(belay_git::Scope, Option<PathBuf>)> {
    let mut args = ScopeSel::default();
    args.with_project_override(project, cwd)?;
    let at = args
        .project_root
        .as_deref()
        .map_or_else(|| cwd.to_path_buf(), |p| cwd.join(p));
    Ok((belay_git::detect(&at)?, args.project_root))
}

/// Starts the TUI. It is a human surface: the caller passes the Caller (Role
/// human unless `--role` / `SCREE_ROLE` says otherwise). Refuses before the
/// database or terminal is touched, then sweeps once like the other commands.
/// Sweep advisories are pushed into `advisor` so the caller can attach them to
/// the reply.
fn start_tui(
    db: Option<PathBuf>,
    project: Option<&Path>,
    identity: &Caller,
    env: &Env,
    cwd: &Path,
    advisor: &RefCell<Vec<Warning>>,
) -> Result<()> {
    tui::check_tty(env)?;
    let path = belay_sqlite::resolve_path(&TOOL, db.as_deref(), env)?;
    let mut conn = db::open(&path)?;
    let advisories = sweep::sweep_auto(&mut conn, env, cwd, None, project)?;
    advisor
        .borrow_mut()
        .extend(advisories.into_iter().map(Warning));
    let (tui_scope, project_root) = tui_scope(project, cwd)?;
    tui::run(
        &mut conn,
        &path,
        cwd,
        tui_scope,
        project_root.as_deref(),
        identity,
        env,
    )
}

/// Starts the web server. The web UI is a human surface and never sweeps; the
/// caller must pass a human Caller (`--role` and `SCREE_ROLE` are ignored by
/// the caller), so a browser page can never act as an agent.
fn start_web(
    db: Option<PathBuf>,
    env: &Env,
    identity: &Caller,
    bind: &str,
    port: u16,
    i_know_this_is_open: bool,
) -> Result<()> {
    debug_assert_eq!(identity.role, Role::Human);
    let config = web::config::Config::parse(bind, port, i_know_this_is_open)?;
    let path = belay_sqlite::resolve_path(&TOOL, db.as_deref(), env)?;
    drop(db::open(&path)?);
    web::run(path, identity, config)
}

/// `cwd` is the caller's directory, injected so tests need not chdir. `cli`
/// holds what belay resolved: the caller, the global flags, the environment.
pub fn run(root: Root, cli: &belay_cli::Cli, env: &Env, cwd: &Path) -> Result<Reply> {
    let globals = cli.globals();
    let db = globals.db.clone();
    let project = root.project;
    let command = root.command;
    if let Some(Command::Tui) = command {
        // A human surface: human unless the caller stated a Role.
        let caller = match cli.caller().filter(|c| {
            matches!(
                c.role_reason,
                belay_core::RoleReason::Flag | belay_core::RoleReason::Variable
            )
        }) {
            Some(c) => c.clone(),
            None => cli.caller_with_role(Role::Human).expect(HUMAN_ROLE),
        };
        let advisor: RefCell<Vec<Warning>> = Default::default();
        let result = start_tui(db, project.as_deref(), &caller, env, cwd, &advisor);
        return advised(cli, &advisor, result.map(|()| RawText::empty()));
    }
    if let Some(Command::Web {
        command: Some(WebCommand::Status),
        ..
    }) = &command
    {
        // Anyone may ask, whatever the Role. The database is neither opened
        // nor created: only its path names the server.
        let path = belay_sqlite::resolve_path(&TOOL, db.as_deref(), env)?;
        let status = web::control::query(&path)?.ok_or_else(|| {
            Error::NotFound(format!(
                "no scree web server is running for {}",
                path.display()
            ))
        })?;
        return Ok(Reply::new(status));
    }
    if let Some(Command::Doctor) = command {
        // Diagnostic only: opens the database read-only, never creates it,
        // never migrates it. When no live WAL needs joining, reads the schema
        // version from the file header without opening through SQLite.
        let path = belay_sqlite::resolve_path(&TOOL, db.as_deref(), env)?;
        let caller = cli.caller().expect(HUMAN_ROLE);
        let (format, format_reason) = cli.format();
        // A broken setup is a finding, not a failure: the other parts are
        // still reported. A missing or older database is neither, as the next
        // command creates or upgrades it.
        let mut problems = Vec::new();
        let scope = match belay_git::detect(cwd) {
            Ok(scope) => Some(scope.report()),
            Err(e) => {
                problems.push(format!("scope: {}", Error::from(e).detail()));
                None
            }
        };
        let database = db::read_only_report(&path);
        if let Some(p) = &database.problem
            && !matches!(p.as_str(), "missing" | "behind")
        {
            problems.push(format!("database: {p}"));
        }
        let server = belay_discovery::report::<web::control::Status>(&path, |s| s.url.clone());
        if let ServerReport::Unreachable { problem } = &server {
            problems.push(format!("server: {problem}"));
        }
        return Ok(Reply::new(Diagnostics {
            role: Some(RoleReport {
                role: caller.role_label,
                reason: caller.role_reason,
            }),
            format: Some(FormatReport {
                format,
                reason: format_reason,
            }),
            database: Some(database),
            scope,
            server: Some(server),
            problems,
            ..Diagnostics::default()
        }));
    }
    if let Some(Command::Web {
        command: None,
        port,
        bind,
        i_know_this_is_open,
    }) = &command
    {
        // Always human: --role and SCREE_ROLE are ignored, so a browser page
        // can never act as an agent.
        let identity = cli.caller_with_role(Role::Human).expect(HUMAN_ROLE);
        start_web(db, env, &identity, bind, *port, *i_know_this_is_open)?;
        return Ok(Reply::new(RawText::empty()));
    }
    let identity = cli.caller().expect(HUMAN_ROLE).clone();
    // Completions come from the clap tree alone and need no database.
    if let Some(Command::Completions { shell }) = &command {
        use clap::CommandFactory;
        return Ok(Reply::new(belay_cli::Completions::new(
            cli::Root::command(),
            *shell,
            TOOL.name,
        )));
    }
    if let Some(Command::Docs { topic }) = &command {
        return Ok(Reply::new(skill::topics().docs_reply(topic.as_deref())?));
    }
    // The skill is raw text and needs no database: handle it before db::open.
    if let Some(Command::Skill { check }) = &command {
        let skill = skill::skill();
        return Ok(match check {
            None => Reply::new(skill.generate()?),
            Some(p) => Reply::new(skill.check(&cwd.join(p))?),
        });
    }

    // belay already folded SCREE_DB into the global db; the XDG fallback lives in db.
    let path = belay_sqlite::resolve_path(&TOOL, db.as_deref(), env)?;
    let mut conn = db::open(&path)?;
    // Standard input can be read once per command, whichever field asks.
    let mut stdin = belay_cli::Input::stdin();
    let ctx = lifecycle::Ctx {
        identity: &identity,
        env,
        cwd,
        project: project.as_deref(),
        advisor: Default::default(),
    };
    match command.unwrap_or(Command::List(cli::ListArgs::default())) {
        Command::List(args) => advised(
            cli,
            &ctx.advisor,
            lifecycle::list(&mut conn, &ctx, args.into()),
        ),
        Command::Graph(a) => {
            let mut scope = ScopeSel::from(&a.scope);
            scope.with_project_override(project.as_deref(), cwd)?;
            let (format, reason) = cli.format();
            if a.format == cli::GraphFormat::Mermaid
                && format == Format::Json
                && matches!(reason, FormatReason::Flag | FormatReason::Variable)
            {
                return Err(Error::Usage(
                    "--format mermaid conflicts with --json or SCREE_FORMAT=json".into(),
                ));
            }
            let advisories = sweep::sweep_auto(&mut conn, env, cwd, Some(&scope), None)?;
            ctx.advisor
                .borrow_mut()
                .extend(advisories.into_iter().map(Warning));
            // A graph must not drop tickets silently, so there is no limit.
            let list_args = ListRequest {
                status: a.status,
                for_who: a.for_who,
                scope,
                archived: a.archived,
                limit: Some(u32::MAX),
                ..ListRequest::default()
            };
            let result = (|| -> Result<Reply> {
                let list = ticket::list(&conn, cwd, &list_args, &identity)?;
                let g = graph::build(&list)?;
                if a.format == cli::GraphFormat::Mermaid {
                    return Ok(Reply::new(RawText::line(&graph::render_mermaid(&g))));
                }
                Ok(Reply::new(GraphOut {
                    graph: g,
                    unicode: !a.ascii && output::use_unicode(env),
                }))
            })();
            advised(cli, &ctx.advisor, result)
        }
        Command::Streams(a) => {
            let mut scope = ScopeSel::from(&a.scope);
            scope.with_project_override(project.as_deref(), cwd)?;
            if a.agents == Some(0) {
                return Err(Error::Usage("--agents must be at least 1".into()));
            }
            // The plan spans the Project: one Worktree's backlog says nothing
            // about parallelism. resolve_where only widens past the current
            // Worktree in the all_worktrees branch (src/ticket.rs), so set it.
            scope.all_worktrees = true;
            let advisories = sweep::sweep_auto(&mut conn, env, cwd, Some(&scope), None)?;
            ctx.advisor
                .borrow_mut()
                .extend(advisories.into_iter().map(Warning));
            // A plan must not drop tickets silently, so there is no limit.
            let list_args = ListRequest {
                status: a.status,
                for_who: a.for_who,
                scope,
                archived: a.archived,
                limit: Some(u32::MAX),
                ..ListRequest::default()
            };
            let result = (|| -> Result<StreamsOut> {
                let list = ticket::list(&conn, cwd, &list_args, &identity)?;
                let g = graph::build(&list)?;
                let s = streams::build(&list, &g, a.agents)?;
                Ok(StreamsOut {
                    streams: s,
                    unicode: !a.ascii && output::use_unicode(env),
                })
            })();
            advised(cli, &ctx.advisor, result)
        }
        Command::Next(a) => advised(
            cli,
            &ctx.advisor,
            lifecycle::next(&mut conn, &ctx, a.into()),
        ),
        Command::Stats(a) => advised(
            cli,
            &ctx.advisor,
            lifecycle::stats(&mut conn, &ctx, a.into()),
        ),
        Command::Show { id } => Ok(Reply::new(lifecycle::show(&conn, &id)?)),
        Command::Export(a) => {
            let (format, reason) = cli.format();
            if format == Format::Text
                && matches!(reason, FormatReason::Flag | FormatReason::Variable)
            {
                return Err(Error::Usage(
                    "export writes JSON only; drop --text or SCREE_FORMAT=text".into(),
                ));
            }
            // No sweep: an export changes nothing.
            let mut scope = ScopeSel::default();
            let selection = if a.all {
                scope.with_project_override(project.as_deref(), cwd)?;
                export::Selection::All(&scope)
            } else {
                export::Selection::Ids(&a.ids)
            };
            let file = export::export(&mut conn, cwd, selection)?;
            Ok(Reply::new(json_out(&file)?))
        }
        Command::Import(a) => {
            // No sweep: a refused file or a failed import changes nothing.
            let source = a.source.resolve(&mut stdin, import::LIMIT)?;
            let content = import::load(source, cwd)?;
            let file = import::parse(&content.text, &content.name)?;
            let report = import::import(&mut conn, cwd, project.as_deref(), &identity, &file)?;
            Ok(Reply::new(ImportOut::new(report)))
        }
        Command::Add(a) => {
            let input = lifecycle::AddInput {
                title: a.title.resolve(&mut stdin)?,
                description: a.description.resolve(&mut stdin)?.unwrap_or_default(),
                plan: a.plan.resolve(&mut stdin)?.unwrap_or_default(),
                criteria: a.criteria.resolve(&mut stdin)?,
                for_who: a.for_who,
                status: a.status,
                key: a.key,
                parent: a.parent,
                blocked_by: a.blocked_by,
            };
            advised(cli, &ctx.advisor, lifecycle::add(&mut conn, &ctx, &input))
        }
        Command::Edit(a) => {
            let input = lifecycle::EditInput {
                title: a.title.resolve(&mut stdin)?,
                description: a.description.resolve(&mut stdin)?,
                plan: a.plan.resolve(&mut stdin)?,
                append: a.append,
                for_who: a.for_who,
                parent: match (a.parent, a.no_parent) {
                    (Some(p), _) => Some(lifecycle::Reparent::Under(p)),
                    (None, true) => Some(lifecycle::Reparent::Detach),
                    (None, false) => None,
                },
                id: a.id,
            };
            Ok(Reply::new(lifecycle::edit(&mut conn, &ctx, &input)?))
        }
        Command::Ready { id } => Ok(Reply::new(lifecycle::ready(&mut conn, &ctx, &id)?)),
        Command::Draft { id } => Ok(Reply::new(lifecycle::draft(&mut conn, &ctx, &id)?)),
        Command::Start(a) => {
            let input = match a.id {
                Some(_) if a.for_who.is_some() => {
                    return Err(Error::Usage("--for applies only to start --next".into()));
                }
                Some(id) if a.reclaim => lifecycle::StartInput::Reclaim {
                    id,
                    older_than: a.older_than,
                },
                Some(id) => lifecycle::StartInput::Id(id),
                None => lifecycle::StartInput::Next { for_who: a.for_who },
            };
            advised(cli, &ctx.advisor, lifecycle::start(&mut conn, &ctx, input))
        }
        Command::Reorder(a) => {
            let place = match (a.before, a.after, a.first) {
                (Some(o), _, _) => lifecycle::Placement::Before(o),
                (_, Some(o), _) => lifecycle::Placement::After(o),
                (_, _, true) => lifecycle::Placement::First,
                _ => lifecycle::Placement::Last,
            };
            Ok(Reply::new(lifecycle::reorder(&mut conn, &a.id, &place)?))
        }
        Command::Move(a) => Ok(Reply::new(lifecycle::move_tree(
            &mut conn,
            &ctx,
            &a.id,
            a.worktree.as_deref(),
        )?)),
        Command::Release(a) => {
            let handoff = a.handoff.resolve(&mut stdin)?;
            Ok(Reply::new(lifecycle::release(
                &mut conn, &ctx, &a.id, handoff,
            )?))
        }
        Command::Done { id, force, commits } => advised(
            cli,
            &ctx.advisor,
            lifecycle::done(&mut conn, &ctx, &id, force, &commits),
        ),
        Command::Link { id, shas } => Ok(Reply::new(lifecycle::link(&mut conn, &ctx, &id, &shas)?)),
        Command::Tui | Command::Web { .. } | Command::Doctor => {
            unreachable!("handled before identity resolves")
        }
        Command::Skill { .. } | Command::Completions { .. } | Command::Docs { .. } => {
            unreachable!("handled before the database opens")
        }
        Command::Sweep { dry_run } => {
            let r = sweep::sweep_command(&mut conn, cwd, project.as_deref(), dry_run)?;
            Ok(Reply::new(SweepOut(r)))
        }
        Command::Archive { id } => Ok(Reply::new(lifecycle::archive(&mut conn, &id, true)?)),
        Command::Unarchive { id } => Ok(Reply::new(lifecycle::archive(&mut conn, &id, false)?)),
        Command::Abandon { id, reason } => {
            let reason = reason.resolve(&mut stdin)?;
            Ok(Reply::new(lifecycle::abandon(
                &mut conn, &ctx, &id, reason,
            )?))
        }
        Command::Reopen { id } => Ok(Reply::new(lifecycle::reopen(&mut conn, &ctx, &id)?)),
        Command::Dep(DepCommand::Add { id, blocker }) => {
            let t = notes::dep_add(&mut conn, &identity, &id, &blocker)?;
            Ok(Reply::new(t))
        }
        Command::Dep(DepCommand::Rm { id, blocker }) => {
            let t = notes::dep_rm(&mut conn, &identity, &id, &blocker)?;
            Ok(Reply::new(t))
        }
        Command::Criteria(CriteriaCommand::Add { id, criterion }) => {
            let criterion = criterion.resolve(&mut stdin)?;
            let t = notes::criteria_add(&mut conn, &identity, &id, &criterion)?;
            Ok(Reply::new(t))
        }
        Command::Criteria(CriteriaCommand::Rm { target }) => {
            let t = notes::criteria_rm(&mut conn, &identity, &target)?;
            Ok(Reply::new(t))
        }
        Command::Check { target, evidence } => {
            let evidence = evidence.resolve(&mut stdin)?;
            let t = notes::check(&mut conn, &identity, &target, evidence.as_deref())?;
            Ok(Reply::new(t))
        }
        Command::Uncheck { target } => {
            let t = notes::uncheck(&mut conn, &identity, &target)?;
            Ok(Reply::new(t))
        }
        Command::Comment(CommentCommand::Add { id, body }) => {
            let body = body.resolve(&mut stdin)?;
            let t = notes::comment_add(&mut conn, &identity, &id, &body)?;
            Ok(Reply::new(t))
        }
        Command::Comment(CommentCommand::Rm { id, comment_id }) => {
            let t = notes::comment_rm(&mut conn, &identity, &id, comment_id)?;
            Ok(Reply::new(t))
        }
        Command::Comment(CommentCommand::Edit {
            id,
            comment_id,
            body,
        }) => {
            let body = body.resolve(&mut stdin)?;
            let t = notes::comment_edit(&mut conn, &identity, &id, comment_id, &body)?;
            Ok(Reply::new(t))
        }
        Command::Decisions(a) => {
            let dctx = decision::Ctx {
                cwd,
                project: project.as_deref(),
            };
            let req = if a.decided {
                decision::QueueRequest::Decided {
                    since: a.since.as_deref(),
                    search: a.search.as_deref(),
                    limit: a.limit,
                    include_superseded: a.include_superseded,
                }
            } else {
                decision::QueueRequest::Open
            };
            let result = decision::queue(
                &mut conn,
                env,
                &dctx,
                ScopeSel::from(&a.scope),
                req,
                &ctx.advisor,
            )
            .map(|qr| match qr {
                decision::QueueResult::Decided(q) => Reply::new(q),
                decision::QueueResult::Open(q) => Reply::new(q),
            });
            advised(cli, &ctx.advisor, result)
        }
        Command::Decision(c) => {
            let ctx = decision::Ctx {
                cwd,
                project: project.as_deref(),
            };
            let d = match c {
                DecisionCommand::Add {
                    ticket,
                    question,
                    options,
                    recommend,
                } => {
                    let question = question.resolve(&mut stdin)?;
                    let options = options.resolve(&mut stdin)?;
                    decision::add(
                        &mut conn, &ticket, &question, &options, recommend, &identity,
                    )?
                }
                DecisionCommand::Link { id, ticket } => {
                    decision::link(&mut conn, &ctx, &id, &ticket, &identity)?
                }
                DecisionCommand::Unlink { id, ticket } => {
                    decision::unlink(&mut conn, &ctx, &id, &ticket, &identity)?
                }
                DecisionCommand::Answer {
                    id,
                    answer,
                    option,
                    rationale,
                    accept,
                } => {
                    // Refuse an agent before reading any input or the database.
                    decision::require_human(&identity)?;
                    let text = answer.resolve(&mut stdin)?;
                    let rationale = rationale.resolve(&mut stdin)?;
                    let how = decision::Resolution::choose(text.as_deref(), option, accept)?;
                    decision::answer(&mut conn, &ctx, &id, how, rationale.as_deref(), &identity)?
                }
                DecisionCommand::Supersede { id, by } => {
                    decision::supersede(&mut conn, &ctx, &id, &by)?
                }
            };
            Ok(Reply::new(d))
        }
        Command::Project(ProjectCommand::Relink { old, new }) => {
            let v = db::write(&mut conn, |tx| {
                project::relink(tx, &cwd.join(&old), &cwd.join(&new))
            })?;
            Ok(Reply::new(RelinkOut(v)))
        }
    }
}

#[cfg(test)]
mod tui_scope_tests {
    use super::*;

    fn repo(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir)
                .status()
                .unwrap()
                .success()
        );
        dir.canonicalize().unwrap()
    }

    #[test]
    fn project_override_from_unrelated_cwd_uses_that_repos_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let a = repo(&tmp.path().join("a"));
        let b = repo(&tmp.path().join("b"));
        let plain = tmp.path().canonicalize().unwrap();

        let (s, root) = tui_scope(Some(&b), &plain).unwrap();
        assert_eq!(s, belay_git::detect(&b).unwrap());
        assert_ne!(s, belay_git::detect(&plain).unwrap());
        assert_eq!(root.as_deref(), Some(b.as_path()));

        // Relative override from another repo.
        let (s, _) = tui_scope(Some(Path::new("../b")), &a).unwrap();
        assert_eq!(s, belay_git::detect(&b).unwrap());

        // Override naming the repo cwd is already in changes nothing.
        let (s, root) = tui_scope(Some(&a), &a).unwrap();
        assert_eq!(s, belay_git::detect(&a).unwrap());
        assert!(root.is_none());

        // No override: cwd scope.
        let (s, root) = tui_scope(None, &a).unwrap();
        assert_eq!(s, belay_git::detect(&a).unwrap());
        assert!(root.is_none());
    }
}

#[cfg(test)]
mod tui_reply_tests {
    use super::*;
    use belay_core::Style;
    use belay_core::{Render, Report};

    /// The TUI reply carries sweep advisories as warnings while rendering as
    /// empty text, matching how every other swept command behaves.
    #[test]
    fn tui_reply_carries_sweep_advisories_as_warnings() {
        let mut advisories = vec![Warning("sweep skipped APP: reason".into())];
        let reply = output::advised(RawText::empty(), &mut advisories);

        // Report::warnings carries the advisory line.
        assert_eq!(reply.warnings().len(), 1);
        assert_eq!(reply.warnings()[0].0, "sweep skipped APP: reason");

        // Render::text stays empty (the TUI produces no textual output).
        let style = Style { color: false };
        assert!(reply.text(&style).is_empty());

        // advisories was drained by output::advised.
        assert!(advisories.is_empty());
    }
}
