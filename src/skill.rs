//! The generated agent skill: `scree skill` and `scree skill --check PATH`.
//!
//! belay-skill fills a template from the hand-written prose files under
//! `skill/` and a reference built from the clap tree and the command records,
//! so the reference cannot drift from the CLI. See `docs/skill.md`.

use belay_core::Specs;
use belay_skill::Skill;
use clap::CommandFactory;

use crate::TOOL;
use crate::cli::{Command, Root};

const TEMPLATE: &str = include_str!("../skill/template.md");

/// Prose slots, hand-written. Each `{{name}}` in the template names one.
const SLOTS: [(&str, &str); 5] = [
    ("purpose", include_str!("../skill/purpose.md")),
    ("workflow", include_str!("../skill/workflow.md")),
    ("human-tickets", include_str!("../skill/human-tickets.md")),
    ("scoping", include_str!("../skill/scoping.md")),
    ("output", include_str!("../skill/output.md")),
];

const DESCRIPTION: &str = "Track and work tickets and decisions with scree. Use when picking up, creating or finishing work items, or recording a question or decision.";

/// Where scree's exit statuses mean more than belay's wording says.
const ADVICE: [(u8, &str); 4] = [
    (
        0,
        "Read the result. `next` with nothing available also exits 0, with an empty list.",
    ),
    (
        1,
        "With an error, report it. `skill --check` exits 1 when the file is stale and `import` when it skipped records (the rest were imported).",
    ),
    (
        4,
        "A rule forbids the action: blocked, open criteria, open subtasks, human-only, cycle, cross-Project. Read the message; do not retry with `--force`.",
    ),
    (
        5,
        "Already active, or your claim was lost. Pick another ticket.",
    ),
];

/// The skill of scree: the hand-written prose and the command tree.
pub fn skill() -> Skill<'static> {
    Skill {
        tool: &TOOL,
        description: DESCRIPTION,
        template: TEMPLATE,
        slots: &SLOTS,
        command: Root::command(),
        specs: <Command as Specs>::specs(),
        advice: &ADVICE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_with_every_slot_used() {
        let text = skill().generate().unwrap().0;
        assert!(!text.contains("{{"));
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
    }

    #[test]
    fn reference_omits_maintenance_commands() {
        let text = skill().generate().unwrap().0;
        for gone in ["skill", "project", "sweep", "archive", "unarchive"] {
            assert!(
                !text.contains(&format!("### `scree {gone}")),
                "{gone} must be omitted"
            );
        }
        for kept in [
            "scree dep add",
            "scree criteria add",
            "scree check",
            "scree comment add",
            "scree move",
            "scree reorder",
            "scree web",
        ] {
            assert!(
                text.contains(&format!("`{kept}")),
                "{kept} must be documented"
            );
        }
        assert!(text.contains("| 5 |"));
    }

    /// Every `scree ...` command in the prose must parse against the clap tree.
    #[test]
    fn prose_commands_parse() {
        belay_skill::testing::assert_prose_parses(&skill());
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
