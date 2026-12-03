//! The command records derived on `scree::cli::Command` (belay's `Specs`)
//! against the clap tree and against the behavior of the binary.

mod common;

use clap::CommandFactory;
use scree::cli::{Command, Root};

use belay_core::{Category, CommandSpec, RolesAllowed, Specs};
use belay_test::assert_error;
use common::{Env, dump};

/// Every command that runs by itself, as a space-joined path. A group (a
/// command whose subcommand is required) is not one; `web` is, because it
/// serves with no subcommand and also has `web status`. `help` is clap's.
fn runnable(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        let path = if prefix.is_empty() {
            sub.get_name().to_string()
        } else {
            format!("{prefix} {}", sub.get_name())
        };
        if !sub.is_subcommand_required_set() {
            out.push(path.clone());
        }
        runnable(sub, &path, out);
    }
}

fn names(specs: &[CommandSpec]) -> Vec<String> {
    let mut v: Vec<String> = specs.iter().map(|s| s.path.join(" ")).collect();
    v.sort();
    v
}

#[test]
fn specs_name_every_command_of_the_clap_tree() {
    let mut tree = Vec::new();
    runnable(&Root::command(), "", &mut tree);
    tree.sort();
    assert_eq!(
        names(&Command::specs()),
        tree,
        "a command has no record, or a record names no command"
    );
}

/// The classification, pinned: one row per record as
/// `path: writes|reads|local, needs_dir, human_only, in_skill`.
#[test]
fn specs_are_pinned_to_their_classification() {
    let mut actual: Vec<String> = Command::specs()
        .iter()
        .map(|s| {
            let kind = if s.local {
                "local"
            } else if s.writes {
                "writes"
            } else {
                "reads"
            };
            let roles = match s.roles {
                RolesAllowed::Any => "any",
                RolesAllowed::HumanOnly => "human_only",
                RolesAllowed::AgentOnly => "agent_only",
            };
            format!(
                "{}: {kind} dir={} roles={roles} skill={} mcp={}",
                s.path.join(" "),
                s.needs_dir,
                s.in_skill,
                s.mcp
            )
        })
        .collect();
    actual.sort();

    let writes_dir = [
        "add",
        "decisions",
        "decision link",
        "decision unlink",
        "decision supersede",
        "done",
        "import",
        "link",
        "list",
        "graph",
        "move",
        "next",
        "start",
        "streams",
    ];
    let writes = [
        "abandon",
        "check",
        "comment add",
        "comment edit",
        "comment rm",
        "criteria add",
        "criteria rm",
        "decision add",
        "dep add",
        "dep rm",
        "draft",
        "edit",
        "ready",
        "release",
        "reopen",
        "reorder",
        "uncheck",
    ];
    let mut expected: Vec<String> = Vec::new();
    for p in writes_dir {
        expected.push(format!(
            "{p}: writes dir=true roles=any skill=true mcp=false"
        ));
    }
    for p in writes {
        expected.push(format!(
            "{p}: writes dir=false roles=any skill=true mcp=false"
        ));
    }
    expected.extend(
        [
            "decision answer: writes dir=true roles=human_only skill=true mcp=false",
            "doctor: reads dir=true roles=any skill=true mcp=false",
            "export: reads dir=true roles=any skill=true mcp=false",
            "show: reads dir=false roles=any skill=true mcp=false",
            "web status: reads dir=false roles=any skill=true mcp=false",
            "web: local dir=false roles=any skill=true mcp=false",
            "tui: local dir=true roles=any skill=true mcp=false",
            "skill: local dir=true roles=any skill=false mcp=false",
            "project relink: writes dir=true roles=any skill=false mcp=false",
            "sweep: writes dir=true roles=any skill=false mcp=false",
            "archive: writes dir=false roles=any skill=false mcp=false",
            "unarchive: writes dir=false roles=any skill=false mcp=false",
        ]
        .map(String::from),
    );
    expected.sort();
    assert_eq!(actual, expected);
}

/// A command line for each restricted command, run as the role it refuses. A
/// restricted command with no line here fails the test, so adding one means
/// writing its line.
fn refusal_args(path: &str) -> Vec<&'static str> {
    match path {
        "decision answer" => vec!["decision", "answer", "D-1", "yes"],
        other => panic!("no command line for the restricted command `{other}`"),
    }
}

#[test]
fn specs_restricted_commands_refuse_the_other_role_and_change_nothing() {
    let mut restricted = 0;
    for spec in Command::specs() {
        let (refused_role, args) = match spec.roles {
            RolesAllowed::Any => continue,
            RolesAllowed::HumanOnly => ("agent", refusal_args(&spec.path.join(" "))),
            RolesAllowed::AgentOnly => ("human", refusal_args(&spec.path.join(" "))),
        };
        restricted += 1;
        let env = Env::new();
        // Settle the database so the Project is registered; a brand-new db
        // would differ by exactly that row after any command.
        env.run(&["list"]);
        let before = dump(&env.db());
        let mut full = vec!["--role", refused_role];
        full.extend(args);
        let out = env.run(&full);
        assert_error(&out, Category::Refused);
        assert_eq!(
            before,
            dump(&env.db()),
            "{}: the refusal changed something",
            spec.path.join(" ")
        );
    }
    assert!(restricted > 0, "no restricted command left to check");
}
