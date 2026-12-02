use std::process::ExitCode;

use belay_cli::{Cli, Parsed, args_from_process, clear_empty_vars, env_from_process};
use clap::{CommandFactory, Parser};
use scree::cli::{Cli as OldCli, Command};
use scree::identity::{self, Env, Role};

use scree::TOOL;

// The same prefix and human name as in `TOOL`.
belay_cli::global_args!("SCREE", human = "human");

/// Local ticket tracker
#[derive(Parser)]
#[command(name = "scree", version)]
struct Root {
    #[command(flatten)]
    global: GlobalArgs,

    /// Project for writes made outside a repo. belay's shared flags have no
    /// project, so it stays scree's own global (see docs/belay-findings.md).
    #[arg(long, global = true, env = "SCREE_PROJECT")]
    project: Option<std::path::PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

impl Parsed for Root {
    fn globals(&self) -> belay_cli::Globals {
        self.global.values()
    }
}

fn main() -> ExitCode {
    // SAFETY: first in `main`, so no other thread exists.
    unsafe { clear_empty_vars(TOOL.env_prefix) };
    let (cli, root) = match Cli::parse::<Root>(&TOOL, args_from_process(), env_from_process()) {
        Ok(parsed) => parsed,
        Err(status) => return status,
    };
    // Sweep warnings and the web server's lines are `tracing` events; belay
    // sends them to standard error.
    cli.init_logging();
    shim(cli, root)
}

/// The Role from `--role` or `SCREE_ROLE`, if either was given.
fn explicit_role(cli: &Cli, env: &Env) -> Option<Role> {
    let flags = cli.globals().identity.clone().unwrap_or_default();
    // belay's globals hold only what the command line typed; the old code let
    // clap fold the environment variable into the same field.
    flags
        .role
        .map(|r| match r {
            belay_core::Role::Agent => Role::Agent,
            belay_core::Role::Human => Role::Human,
        })
        .or_else(|| match env.get("SCREE_ROLE") {
            Some("agent") => Some(Role::Agent),
            Some("human") => Some(Role::Human),
            _ => None,
        })
}

/// Runs the old `scree::run` from what belay parsed. Output and exit codes
/// are still the old ones; later tickets move each command onto belay.
fn shim(cli: Cli, root: Root) -> ExitCode {
    let cwd = match cli.cwd() {
        Ok(c) => c,
        Err(e) => return cli.finish::<scree::output::Reply, _>(Err(e)),
    };
    let env = cli.env().clone();
    let globals = cli.globals();
    let flags = globals.identity.clone().unwrap_or_default();
    let role = explicit_role(&cli, &env);
    // Bare `scree` lists tickets for a human at a terminal; anyone else gets
    // the usage text.
    if root.command.is_none()
        && !(identity::resolve_role(role, &env) == Role::Human && env.stdout_tty)
    {
        return cli.help_as_usage(Root::command());
    }
    let old = OldCli {
        db: globals.db.clone(),
        role,
        author: flags
            .author
            .or_else(|| env.get("SCREE_AUTHOR").map(String::from)),
        session: flags
            .session
            .or_else(|| env.get("SCREE_SESSION").map(String::from)),
        project: root.project,
        json: globals.json,
        text: globals.text,
        command: root.command,
    };
    cli.finish(scree::run(old, &env, &cwd))
}
