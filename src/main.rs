use std::process::ExitCode;

use belay_cli::{Cli, args_from_process, clear_empty_vars, env_from_process};
use clap::CommandFactory;
use scree::TOOL;
use scree::cli::Root;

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
    let cwd = match cli.cwd() {
        Ok(c) => c,
        Err(e) => return cli.finish::<scree::output::Reply, _>(Err(e)),
    };
    let env = cli.env().clone();
    // Bare `scree` lists tickets for a human at a terminal; anyone else gets
    // the usage text.
    if root.command.is_none() {
        let human = cli
            .caller()
            .is_some_and(|c| c.role == belay_core::Role::Human);
        if !(human && env.stdout_tty) {
            return cli.help_as_usage(Root::command());
        }
    }
    let result = scree::run(root, &cli, &env, &cwd);
    cli.finish(result)
}
