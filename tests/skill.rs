mod common;

use common::Env;

#[test]
fn skill_and_its_check_do_not_create_the_database() {
    let e = Env::new();
    let file = e.path().join("SKILL.md");
    assert_eq!(e.run(&["skill"]).status.code(), Some(0));
    let check = e.run(&["skill", "--check", file.to_str().unwrap()]);
    assert_eq!(check.status.code(), Some(1), "a missing file is stale");
    assert!(!e.db().exists(), "skill must not create the database");
}

#[test]
fn criterion_help_keeps_the_repeatable_and_decision_add_guidance() {
    let e = Env::new();
    let help = String::from_utf8(e.run(&["add", "--help"]).stdout).unwrap();
    let line = help
        .lines()
        .find(|l| l.contains("--criterion <CRITERION>"))
        .expect("add --help lists --criterion");
    assert!(line.contains("repeatable"), "{line}");
    assert!(line.contains("goes in `decision add`"), "{line}");

    let skill = String::from_utf8(e.run(&["skill"]).stdout).unwrap();
    assert!(skill.matches("decision add").count() >= 6);
    assert!(skill.contains("goes in `decision add`, not in a ticket or criterion"));
}
