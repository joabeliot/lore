// LOR-11: feature docs as contracts — listed, and enforced through inspect.

mod common;

use common::{stdout, text, Sandbox};

fn project() -> Sandbox {
    let sb = Sandbox::new();
    sb.create_project("C");
    sb.lore(&["ticket", "add", "--name", "catalog endpoint", "--verify", "unit: true"]);
    sb.lore(&["ticket", "add", "--name", "unrelated", "--verify", "unit: true"]);
    sb.write("tests/fml/catalog.fml", "@nodes\n  a = api\n");
    sb.write("test/catalog/a_test.dart", "");
    sb.write("test/catalog/b_test.dart", "");
    sb.write(
        "lore/features/catalog.md",
        "---\npaths: [lib/catalog/**]\ntests: [test/catalog/**]\nflows: [tests/fml/catalog.fml]\ntickets: [C-1]\nchecks: [\"flow passes: test -f tests/fml/catalog.fml\"]\nverified_at: abc123\n---\n# Catalog\n",
    );
    sb.git_init();
    sb
}

#[test]
fn contracts_lists_doc_flows_tests_and_ticket_status() {
    let sb = project();
    sb.lore(&["ticket", "start", "C-1", "--agent", "agy"]);
    let out = stdout(&sb.lore(&["contracts"]));
    assert!(
        out.contains("features/catalog.md") && out.contains("verified at abc123"),
        "{out}"
    );
    assert!(
        out.contains("tests/fml/catalog.fml") && !out.contains("missing"),
        "{out}"
    );
    assert!(out.contains("(2 file(s))"), "{out}");
    assert!(out.contains("C-1 [inprogress]"), "{out}");
    let json: serde_json::Value = serde_json::from_str(&stdout(&sb.lore(&["contracts", "--json"]))).unwrap();
    assert_eq!(json[0]["tickets"][0]["status"], "inprogress");
    assert_eq!(json[0]["flows"][0]["exists"], true);
}

#[test]
fn inspect_runs_the_contract_checks_for_its_tickets_only() {
    let sb = project();
    let out = sb.lore(&["inspect", "C-1"]);
    assert!(text(&out).contains("Contract checks"), "{}", text(&out));
    assert!(text(&out).contains("features/catalog.md: flow passes"));
    let other = sb.lore(&["inspect", "C-2"]);
    assert!(!text(&other).contains("Contract checks"), "C-2 isn't in the contract");
}

#[test]
fn a_broken_contract_makes_the_inspect_red() {
    let sb = project();
    std::fs::remove_file(sb.repo().join("tests/fml/catalog.fml")).unwrap();
    sb.git(&["commit", "-qam", "flow deleted"]);
    let out = sb.lore_fails(&["inspect", "C-1"]);
    assert!(text(&out).contains("doesn't exist"), "{}", text(&out));
    assert!(stdout(&sb.lore(&["contracts"])).contains("❌ missing"));
}

#[test]
fn no_contracts_says_how_to_make_one() {
    let sb = Sandbox::new();
    sb.create_project("N");
    assert!(stdout(&sb.lore(&["contracts"])).contains("front matter"));
}
