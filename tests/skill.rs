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
fn docs_lists_topics_and_prints_one_as_prose() {
    let e = Env::new();
    let index = e.ok(&["docs"]);
    assert_eq!(index[0]["name"], "decisions");
    let text = e.stdout(&["docs", "decisions"]);
    assert!(text.starts_with("# Raising a Decision\n"), "{text}");
    let unknown = e.run(&["docs", "nope"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(Env::stderr(&unknown).contains("valid: decisions"));
    assert!(!e.db().exists(), "docs must not create the database");
}

#[test]
fn import_help_states_json_not_html_bundle() {
    let e = Env::new();
    let help = String::from_utf8(e.run(&["import", "--help"]).stdout).unwrap();
    let line = help
        .lines()
        .find(|l| l.trim_start().starts_with("<PATH>"))
        .expect("import --help lists PATH");
    assert!(line.contains("JSON file to import"), "{line}");
    assert!(!line.contains("html Bundle"), "{line}");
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
    assert!(skill.contains("with `scree decision add`, however it is phrased"));
    assert!(skill.contains("goes in `decision add`, not in a ticket or criterion"));
}
