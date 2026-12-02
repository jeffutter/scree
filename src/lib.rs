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

use std::path::{Path, PathBuf};

use belay_core::Role;
use cli::{
    Command, CommentCommand, CriteriaCommand, DecisionCommand, DepCommand, ProjectCommand, Root,
    WebCommand,
};
use error::{Error, Result, TextField};
use identity::{Env, Identity};
use output::{GraphOut, ImportOut, RelinkOut, Reply, StreamsOut, SweepOut};
use scope::ScopeSel;
use ticket::ListRequest;

fn ticket_out(t: model::TicketDetail) -> Result<Reply> {
    Ok(Reply::new(t))
}

/// The TUI's Scope and the Project override it loads with, resolved once with
/// the same rule as every other command.
fn tui_scope(project: Option<&Path>, cwd: &Path) -> Result<(scope::Scope, Option<PathBuf>)> {
    let mut args = ScopeSel::default();
    args.with_project_override(project, cwd)?;
    let at = args
        .project_root
        .as_deref()
        .map_or_else(|| cwd.to_path_buf(), |p| cwd.join(p));
    Ok((scope::detect(&at)?, args.project_root))
}

/// Starts the TUI. It is a human surface: the caller passes the Identity (Role
/// human unless `--role` / `SCREE_ROLE` says otherwise). Refuses before the
/// database or terminal is touched, then sweeps once like the other commands.
fn start_tui(
    db: Option<PathBuf>,
    project: Option<&Path>,
    identity: &identity::Identity,
    env: &Env,
    cwd: &Path,
) -> Result<()> {
    tui::check_tty(env)?;
    let path = db::resolve_path_from_env(db)?;
    let mut conn = db::open(&path)?;
    sweep::sweep_auto(&mut conn, env, cwd, None, project)?;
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
/// caller must pass a human Identity (`--role` and `SCREE_ROLE` are ignored by
/// the caller), so a browser page can never act as an agent.
fn start_web(
    db: Option<PathBuf>,
    identity: &identity::Identity,
    bind: &str,
    port: u16,
    i_know_this_is_open: bool,
) -> Result<()> {
    debug_assert_eq!(identity.role, Role::Human);
    let config = web::config::Config::parse(bind, port, i_know_this_is_open)?;
    let path = db::resolve_path_from_env(db)?;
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
            None => forced_caller(cli, belay_core::Role::Human)?,
        };
        start_tui(db, project.as_deref(), &Identity::from(&caller), env, cwd)?;
        return Ok(Reply::quiet());
    }
    if let Some(Command::Web {
        command: Some(WebCommand::Status),
        ..
    }) = &command
    {
        // Anyone may ask, whatever the Role. The database is neither opened
        // nor created: only its path names the server.
        let path = db::resolve_path_from_env(db)?;
        let status = web::control::query(&path)?.ok_or_else(|| {
            Error::NotFound(format!(
                "no scree web server is running for {}",
                path.display()
            ))
        })?;
        return Ok(Reply::new(status));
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
        let identity = Identity::from(&forced_caller(cli, belay_core::Role::Human)?);
        start_web(db, &identity, bind, *port, *i_know_this_is_open)?;
        return Ok(Reply::quiet());
    }
    let identity = Identity::from(&caller_of(cli)?);
    // The skill is raw text and needs no database: handle it before db::open.
    if let Some(Command::Skill { check }) = &command {
        let skill = skill::skill();
        return Ok(match check {
            None => Reply::new(skill.generate()?),
            Some(p) => Reply::new(skill.check(&cwd.join(p))?),
        });
    }

    // belay already folded SCREE_DB into the global db; the XDG fallback lives in db.
    let path = db::resolve_path_from_env(db)?;
    let mut conn = db::open(&path)?;
    // Standard input can be read once per command, whichever field asks.
    let mut stdin = belay_cli::Input::stdin();
    let ctx = lifecycle::Ctx {
        identity: &identity,
        env,
        cwd,
        project: project.as_deref(),
    };
    match command.unwrap_or(Command::List(cli::ListArgs::default())) {
        Command::List(args) => Ok(Reply::new(lifecycle::list(&mut conn, &ctx, args.into())?)),
        Command::Graph(a) => {
            let mut scope = ScopeSel::from(&a.scope);
            scope.with_project_override(project.as_deref(), cwd)?;
            if a.format == cli::GraphFormat::Mermaid && globals.json {
                return Err(Error::Usage("--format mermaid and --json conflict".into()));
            }
            sweep::sweep_auto(&mut conn, env, cwd, Some(&scope), None)?;
            // A graph must not drop tickets silently, so there is no limit.
            let list_args = ListRequest {
                status: a.status,
                for_who: a.for_who,
                scope,
                archived: a.archived,
                limit: Some(u32::MAX),
                ..ListRequest::default()
            };
            let list = ticket::list(&conn, cwd, &list_args, &identity)?;
            let g = graph::build(&list)?;
            if a.format == cli::GraphFormat::Mermaid {
                return Ok(Reply::raw_line(&graph::render_mermaid(&g)));
            }
            Ok(Reply::new(GraphOut {
                graph: g,
                unicode: graph::use_unicode(a.ascii, env),
            }))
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
            sweep::sweep_auto(&mut conn, env, cwd, Some(&scope), None)?;
            // A plan must not drop tickets silently, so there is no limit.
            let list_args = ListRequest {
                status: a.status,
                for_who: a.for_who,
                scope,
                archived: a.archived,
                limit: Some(u32::MAX),
                ..ListRequest::default()
            };
            let list = ticket::list(&conn, cwd, &list_args, &identity)?;
            let g = graph::build(&list)?;
            let s = streams::build(&list, &g, a.agents)?;
            Ok(Reply::new(StreamsOut {
                streams: s,
                unicode: graph::use_unicode(a.ascii, env),
            }))
        }
        Command::Next(a) => Ok(Reply::new(lifecycle::next(&mut conn, &ctx, a.into())?)),
        Command::Show { id } => ticket_out(lifecycle::show(&conn, &id)?),
        Command::Export(a) => {
            if globals.text {
                return Err(Error::Usage("export writes JSON only; drop --text".into()));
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
            Ok(Reply::new(file))
        }
        Command::Import { file } => {
            // No sweep: a refused file or a failed import changes nothing.
            let path = cwd.join(&file);
            let text = std::fs::read_to_string(&path)
                .map_err(|e| Error::Usage(format!("cannot import {}: {e}", path.display())))?;
            let file = import::parse(&text, &path.display().to_string())?;
            let report = import::import(&mut conn, cwd, project.as_deref(), &identity, &file)?;
            Ok(Reply::new(ImportOut::new(report)))
        }
        Command::Add(a) => {
            let input = lifecycle::AddInput {
                title: a.title.resolve(&mut stdin).field("title")?,
                description: a
                    .description
                    .resolve(&mut stdin)
                    .field("--description")?
                    .unwrap_or_default(),
                plan: a
                    .plan
                    .resolve(&mut stdin)
                    .field("--plan")?
                    .unwrap_or_default(),
                criteria: a.criteria.resolve(&mut stdin).field("--criterion")?,
                for_who: a.for_who,
                status: a.status,
                key: a.key,
                parent: a.parent,
                blocked_by: a.blocked_by,
            };
            ticket_out(lifecycle::add(&mut conn, &ctx, &input)?)
        }
        Command::Edit(a) => {
            let input = lifecycle::EditInput {
                title: a.title.resolve(&mut stdin).field("--title")?,
                description: a.description.resolve(&mut stdin).field("--description")?,
                plan: a.plan.resolve(&mut stdin).field("--plan")?,
                append: a.append,
                for_who: a.for_who,
                parent: match (a.parent, a.no_parent) {
                    (Some(p), _) => Some(lifecycle::Reparent::Under(p)),
                    (None, true) => Some(lifecycle::Reparent::Detach),
                    (None, false) => None,
                },
                id: a.id,
            };
            ticket_out(lifecycle::edit(&mut conn, &ctx, &input)?)
        }
        Command::Ready { id } => ticket_out(lifecycle::ready(&mut conn, &ctx, &id)?),
        Command::Draft { id } => ticket_out(lifecycle::draft(&mut conn, &ctx, &id)?),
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
            ticket_out(lifecycle::start(&mut conn, &ctx, input)?)
        }
        Command::Reorder(a) => {
            let place = match (a.before, a.after, a.first) {
                (Some(o), _, _) => lifecycle::Placement::Before(o),
                (_, Some(o), _) => lifecycle::Placement::After(o),
                (_, _, true) => lifecycle::Placement::First,
                _ => lifecycle::Placement::Last,
            };
            ticket_out(lifecycle::reorder(&mut conn, &a.id, &place)?)
        }
        Command::Move(a) => ticket_out(lifecycle::move_tree(
            &mut conn,
            &ctx,
            &a.id,
            a.worktree.as_deref(),
        )?),
        Command::Release(a) => {
            let handoff = a.handoff.resolve(&mut stdin).field("--handoff")?;
            ticket_out(lifecycle::release(&mut conn, &ctx, &a.id, handoff)?)
        }
        Command::Done { id, force, commits } => {
            ticket_out(lifecycle::done(&mut conn, &ctx, &id, force, &commits)?)
        }
        Command::Link { id, shas } => ticket_out(lifecycle::link(&mut conn, &ctx, &id, &shas)?),
        Command::Tui | Command::Web { .. } => unreachable!("handled before identity resolves"),
        Command::Skill { .. } => unreachable!("handled before the database opens"),
        Command::Sweep { dry_run } => {
            let r = sweep::sweep_command(&mut conn, cwd, project.as_deref(), dry_run)?;
            Ok(Reply::new(SweepOut(r)))
        }
        Command::Archive { id } => ticket_out(lifecycle::archive(&mut conn, &id, true)?),
        Command::Unarchive { id } => ticket_out(lifecycle::archive(&mut conn, &id, false)?),
        Command::Abandon { id, reason } => {
            let reason = reason.resolve(&mut stdin).field("abandon reason")?;
            ticket_out(lifecycle::abandon(&mut conn, &ctx, &id, reason)?)
        }
        Command::Reopen { id } => ticket_out(lifecycle::reopen(&mut conn, &ctx, &id)?),
        Command::Dep(DepCommand::Add { id, blocker }) => {
            let t = notes::dep_add(&mut conn, &identity, &id, &blocker)?;
            ticket_out(t)
        }
        Command::Dep(DepCommand::Rm { id, blocker }) => {
            let t = notes::dep_rm(&mut conn, &identity, &id, &blocker)?;
            ticket_out(t)
        }
        Command::Criteria(CriteriaCommand::Add { id, criterion }) => {
            let criterion = criterion.resolve(&mut stdin).field("criterion text")?;
            let t = notes::criteria_add(&mut conn, &identity, &id, &criterion)?;
            ticket_out(t)
        }
        Command::Criteria(CriteriaCommand::Rm { target }) => {
            let t = notes::criteria_rm(&mut conn, &identity, &target)?;
            ticket_out(t)
        }
        Command::Check { target, evidence } => {
            let evidence = evidence.resolve(&mut stdin).field("--evidence")?;
            let t = notes::check(&mut conn, &identity, &target, evidence.as_deref())?;
            ticket_out(t)
        }
        Command::Uncheck { target } => {
            let t = notes::uncheck(&mut conn, &identity, &target)?;
            ticket_out(t)
        }
        Command::Comment(CommentCommand::Add { id, body }) => {
            let body = body.resolve(&mut stdin).field("comment body")?;
            let t = notes::comment_add(&mut conn, &identity, &id, &body)?;
            ticket_out(t)
        }
        Command::Comment(CommentCommand::Rm { id, comment_id }) => {
            let t = notes::comment_rm(&mut conn, &identity, &id, comment_id)?;
            ticket_out(t)
        }
        Command::Comment(CommentCommand::Edit {
            id,
            comment_id,
            body,
        }) => {
            let body = body.resolve(&mut stdin).field("comment body")?;
            let t = notes::comment_edit(&mut conn, &identity, &id, comment_id, &body)?;
            ticket_out(t)
        }
        Command::Decisions(a) => {
            let ctx = decision::Ctx {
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
            Ok(
                match decision::queue(&mut conn, env, &ctx, ScopeSel::from(&a.scope), req)? {
                    decision::QueueResult::Decided(q) => Reply::new(q),
                    decision::QueueResult::Open(q) => Reply::new(q),
                },
            )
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
                    let question = question.resolve(&mut stdin).field("question")?;
                    let options = options.resolve(&mut stdin).field("--option")?;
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
                    let text = answer.resolve(&mut stdin).field("answer")?;
                    let rationale = rationale.resolve(&mut stdin).field("--rationale")?;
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

fn caller_of(cli: &belay_cli::Cli) -> Result<belay_core::Caller> {
    cli.caller()
        .cloned()
        .ok_or_else(|| Error::Invalid("belay resolved no caller".into()))
}

fn forced_caller(cli: &belay_cli::Cli, role: belay_core::Role) -> Result<belay_core::Caller> {
    cli.caller_with_role(role)
        .ok_or_else(|| Error::Invalid("belay resolved no caller".into()))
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
        assert_eq!(s, scope::detect(&b).unwrap());
        assert_ne!(s, scope::detect(&plain).unwrap());
        assert_eq!(root.as_deref(), Some(b.as_path()));

        // Relative override from another repo.
        let (s, _) = tui_scope(Some(Path::new("../b")), &a).unwrap();
        assert_eq!(s, scope::detect(&b).unwrap());

        // Override naming the repo cwd is already in changes nothing.
        let (s, root) = tui_scope(Some(&a), &a).unwrap();
        assert_eq!(s, scope::detect(&a).unwrap());
        assert!(root.is_none());

        // No override: cwd scope.
        let (s, root) = tui_scope(None, &a).unwrap();
        assert_eq!(s, scope::detect(&a).unwrap());
        assert!(root.is_none());
    }
}
