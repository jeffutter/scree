//! The shared belay CLI contract, checked against the built binary: parse
//! errors, format choice, the skill file, and the error and status categories
//! that scree's own commands map to.

mod common;

use std::path::Path;

use belay_core::{Category, Status};
use belay_test::{Binary, assert_error, assert_status};
use common::Env;

#[test]
fn belay_test_check_binary() {
    belay_test::check_binary(Binary {
        path: Path::new(env!("CARGO_BIN_EXE_scree")),
        tool: &scree::TOOL,
        ok: &["streams"],
        bad: &["--nope"],
    });
}

#[test]
fn unknown_ticket_is_not_found() {
    let env = Env::new();
    assert_error(&env.run(&["show", "SCR-999", "--json"]), Category::NotFound);
}

#[test]
fn blocked_start_is_refused_and_changes_nothing() {
    let env = Env::new();
    let a = env.run(&["add", "a", "--criterion", "c", "--json"]);
    let b = env.run(&["add", "b", "--criterion", "c", "--json"]);
    let id = |o: &std::process::Output| {
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v["id"].as_str().unwrap().to_string()
    };
    let (a, b) = (id(&a), id(&b));
    env.run(&["ready", &a]);
    env.run(&["ready", &b]);
    env.run(&["dep", "add", &b, &a]);
    let before = common::dump(&env.db());
    assert_error(&env.run(&["start", &b, "--json"]), Category::Refused);
    assert_eq!(before, common::dump(&env.db()), "a refusal changes nothing");
}

#[test]
fn lost_claim_is_a_conflict_and_changes_nothing() {
    let env = Env::new();
    let o = env.run(&["add", "a", "--criterion", "c", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    env.run(&["ready", &id]);
    assert_status(
        &env.run(&["start", &id, "--session", "one", "--json"]),
        Status::Done,
    );
    let before = common::dump(&env.db());
    assert_error(
        &env.run(&["start", &id, "--session", "two", "--json"]),
        Category::Conflict,
    );
    assert_eq!(
        before,
        common::dump(&env.db()),
        "a lost claim changes nothing"
    );
}
