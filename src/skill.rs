//! The generated agent skill: `scree skill` and `scree skill --check PATH`.
//!
//! belay-skill fills a template from the hand-written prose files under
//! `skill/`, adds the global flags and the exit table read from the clap tree,
//! and writes the header and hash. See `docs/skill.md`.
//!
//! The command list is scree's own (`skill/commands.md`), not belay's
//! per-argument reference: every agent session loads this file, and belay's
//! form spends a heading and a bullet per argument, repeating the stdin, `<WHEN>`
//! and scope wording on each command. The tests below keep the hand-written list
//! in step with the clap tree.

use belay_cli::Contract;
use belay_core::{CommandSpec, Specs};
use belay_skill::Skill;
use clap::CommandFactory;

use crate::TOOL;
use crate::cli::{Command, Root};

const TEMPLATE: &str = include_str!("../skill/template.md");

/// Prose slots, hand-written. Each `{{name}}` in the template names one.
const SLOTS: [(&str, &str); 8] = [
    ("purpose", include_str!("../skill/purpose.md")),
    ("output", include_str!("../skill/output.md")),
    ("workflow", include_str!("../skill/workflow.md")),
    ("decisions", include_str!("../skill/decisions.md")),
    ("empty-next", include_str!("../skill/empty-next.md")),
    ("human-tickets", include_str!("../skill/human-tickets.md")),
    ("scoping", include_str!("../skill/scoping.md")),
    ("commands", include_str!("../skill/commands.md")),
];

const DESCRIPTION: &str = "Track and work tickets and decisions with scree. Use when picking up, creating or finishing work items, or recording a question or decision.";

/// Prose an agent needs only now and then, served by `scree docs` so that the
/// skill, which every session loads, stays short. `(topic, summary, text)`.
const TOPICS: [(&str, &str, &str); 1] = [(
    "decisions",
    "The steps to raise a Decision",
    include_str!("../skill/topics/decisions.md"),
)];

/// What `scree docs` answers from.
pub fn topics() -> Contract {
    TOPICS
        .iter()
        .fold(Contract::new(), |all, &(name, summary, text)| {
            all.doc(name, summary, text)
        })
}

/// Where scree's exit statuses mean more than belay's wording says. The table
/// is the one place the skill says what to do for each code.
const ADVICE: [(u8, &str); 5] = [
    (0, "Read the result. An empty `next` also exits 0."),
    (1, "Report the error."),
    (3, "Check the id."),
    (
        4,
        "Read the message and fix the cause (blocked, open criteria, open subtasks, human-only, cycle, cross-Project). Use `--force` only when the human told you to.",
    ),
    (
        5,
        "Already active, or your claim was lost. Pick another ticket.",
    ),
];

/// The skill of scree: the hand-written prose and the command tree.
pub fn skill() -> Skill<'static> {
    // Every record is marked as not shown, so belay's reference keeps only the
    // global flags and the exit table; `skill/commands.md` lists the commands.
    // `in_skill` in `src/cli.rs` still decides which commands that list covers.
    let specs = <Command as Specs>::specs()
        .into_iter()
        .map(|spec| CommandSpec {
            in_skill: false,
            ..spec
        })
        .collect();
    Skill {
        tool: &TOOL,
        description: DESCRIPTION,
        template: TEMPLATE,
        slots: &SLOTS,
        command: Root::command(),
        specs,
        advice: &ADVICE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMANDS: &str = include_str!("../skill/commands.md");

    /// The scope flags that `skill/commands.md` states once as "scope flags".
    const SCOPE: [&str; 3] = ["all-worktrees", "all-projects", "project-root"];

    /// One bullet of `skill/commands.md`: the command path, the positionals of
    /// its usage, and the `--flags` the line names.
    struct Entry<'a> {
        path: Vec<&'a str>,
        positionals: Vec<String>,
        flags: Vec<&'a str>,
        line: &'a str,
    }

    fn entries() -> Vec<Entry<'static>> {
        COMMANDS
            .lines()
            .filter_map(|line| {
                let rest = line.strip_prefix("- `scree ")?;
                let (usage, _) = rest.split_once('`').expect("closing backtick");
                let words: Vec<&str> = usage.split_whitespace().collect();
                let split = words
                    .iter()
                    .position(|w| w.starts_with(['<', '[']))
                    .unwrap_or(words.len());
                let positionals = words[split..]
                    .iter()
                    .map(|w| w.trim_matches(['<', '>', '[', ']', '.']).to_owned())
                    .collect();
                let flags = line
                    .match_indices("--")
                    .filter_map(|(at, _)| {
                        let name = &line[at + 2..];
                        let end = name
                            .find(|c: char| !(c.is_ascii_lowercase() || c == '-'))
                            .unwrap_or(name.len());
                        (end > 0).then(|| &name[..end])
                    })
                    .collect();
                Some(Entry {
                    path: words[..split].to_vec(),
                    positionals,
                    flags,
                    line,
                })
            })
            .collect()
    }

    fn find<'a>(root: &'a clap::Command, path: &[&str]) -> &'a clap::Command {
        path.iter().fold(root, |command, name| {
            command
                .find_subcommand(name)
                .unwrap_or_else(|| panic!("no command {path:?}"))
        })
    }

    /// The hand-written command list covers every command `in_skill` and no
    /// other, shows each one's positionals, names each of its flags (the
    /// `--<field>-file` forms and the scope flags are stated once), and names
    /// no flag the command lacks.
    #[test]
    fn command_list_matches_the_cli() {
        let mut root = Root::command();
        root.build();
        let entries = entries();
        let specs = <Command as Specs>::specs();
        for entry in &entries {
            let spec = specs
                .iter()
                .find(|s| s.path == entry.path)
                .unwrap_or_else(|| panic!("{:?} has no record", entry.path));
            assert!(spec.in_skill, "{:?} is hidden from the skill", entry.path);
        }
        for spec in specs.iter().filter(|s| s.in_skill) {
            let found: Vec<_> = entries.iter().filter(|e| e.path == spec.path).collect();
            let [entry] = found[..] else {
                panic!("{:?} needs exactly one line", spec.path)
            };
            let command = find(&root, &spec.path);
            let args: Vec<_> = command
                .get_arguments()
                .filter(|a| !a.is_hide_set() && !matches!(a.get_action(), clap::ArgAction::Help))
                .collect();
            let longs: Vec<&str> = args.iter().filter_map(|a| a.get_long()).collect();
            for flag in &entry.flags {
                assert!(longs.contains(flag), "{}: no flag --{flag}", entry.line);
                assert!(!SCOPE.contains(flag), "{}: say scope flags", entry.line);
            }
            let mut scoped = false;
            for arg in args.iter().filter(|a| !a.is_global_set()) {
                if arg.is_positional() {
                    let name = arg.get_value_names().unwrap()[0].as_str();
                    assert!(
                        entry.positionals.iter().any(|p| p == name),
                        "{}: missing <{name}>",
                        entry.line
                    );
                    continue;
                }
                let long = arg.get_long().unwrap();
                if SCOPE.contains(&long) {
                    scoped = true;
                } else if !long.ends_with("-file") {
                    assert!(
                        entry.flags.contains(&long),
                        "{}: missing --{long}",
                        entry.line
                    );
                }
            }
            assert_eq!(
                scoped,
                entry.line.contains("scope flags") || entry.line.contains("Scope flags"),
                "{}: scope flags",
                entry.line
            );
        }
    }

    #[test]
    fn belay_keeps_only_globals_and_exits() {
        let text = skill().generate().unwrap().0;
        assert!(!text.contains("### `scree"));
        assert!(text.contains("Global flags, accepted by every command:"));
        assert!(text.contains("| 5 |"));
    }

    /// Every `scree ...` command in the prose must parse against the clap tree.
    #[test]
    fn prose_commands_parse() {
        belay_skill::testing::assert_prose_parses(&skill());
    }

    /// The topics are prose too: their commands must parse.
    #[test]
    fn topic_commands_parse() {
        for (_, _, text) in TOPICS {
            belay_skill::testing::assert_prose_parses(&Skill {
                template: "{{topic}}\n{{reference}}\n{{input}}",
                slots: &[("topic", text)],
                ..skill()
            });
        }
    }

    /// Prose that points at a topic must name one that exists.
    #[test]
    fn referenced_topics_exist() {
        let text = skill().generate().unwrap().0;
        let referenced: Vec<&str> = text
            .split("`scree docs ")
            .skip(1)
            .filter_map(|rest| rest.split_once('`').map(|(name, _)| name))
            .filter(|name| !name.starts_with('['))
            .collect();
        assert!(!referenced.is_empty());
        for name in referenced {
            assert!(topics().docs_reply(Some(name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn snapshot() {
        let text = skill().generate().unwrap().0;
        // Version and hash change on bump; their shape is asserted elsewhere.
        let (front, body) = text.split_once("\n---\n").unwrap();
        let front: Vec<_> = front
            .lines()
            .map(|l| {
                if l.starts_with("scree_version:") || l.starts_with("hash:") {
                    format!("{}: <redacted>", l.split(':').next().unwrap())
                } else {
                    l.to_string()
                }
            })
            .collect();
        insta::assert_snapshot!(format!("{}\n---\n{body}", front.join("\n")));
    }
}
