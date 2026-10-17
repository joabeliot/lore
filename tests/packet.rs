// LOR-12: `lore packet` — the work packet a builder agent gets.

mod common;

use common::{stdout, Sandbox};

fn project() -> Sandbox {
    let sb = Sandbox::new();
    sb.create_project("K");
    sb.write("lib/catalog/repo.dart", "class Repo {}\n");
    sb.write("lib/catalog/cache.dart", "class Cache {}\n");
    sb.write("lib/other/x.dart", "");
    sb.write("test/catalog/repo_test.dart", "");
    sb.write(
        "lore/features/catalog.md",
        "---\npaths: [lib/catalog/**]\ntests: [test/catalog/**]\ntickets: [K-1]\nchecks: [\"flow: fml run catalog.fml\"]\n---\n# Catalog contract\nOffline start needs the disk cache.\n",
    );
    sb.lore(&[
        "ticket",
        "add",
        "--name",
        "wire the disk cache",
        "--desc",
        "main builds Repo without a cache; pass Cache().",
        "--verify",
        "unit: flutter test test/catalog",
        "--protect",
        "test/**",
    ]);
    sb
}

#[test]
fn the_packet_has_rules_manifest_protected_tests_and_contract() {
    let sb = project();
    let out = stdout(&sb.lore(&["packet", "K-1", "--read", "lib/main.dart"]));
    for want in [
        "# Work packet: K-1 — wire the disk cache",
        "Never run shell commands",
        "Edit first, then reply with a 3-line summary",
        "**Do not touch any file not listed",
        "main builds Repo without a cache",
        "- `lib/catalog/cache.dart`",
        "- `lib/catalog/repo.dart`",
        "- `lib/main.dart`",
        "## Must not change",
        "- `test/catalog/repo_test.dart`",
        "- unit: `flutter test test/catalog`",
        "flow: fml run catalog.fml (contract `features/catalog.md`)",
        "Offline start needs the disk cache.",
    ] {
        assert!(out.contains(want), "missing {want:?}:\n{out}");
    }
    assert!(!out.contains("lib/other/x.dart"), "only the contract's paths");
}

#[test]
fn shell_allow_and_out() {
    let sb = project();
    let out = stdout(&sb.lore(&["packet", "K-1", "--shell", "--allow", "lib/other/**"]));
    assert!(out.contains("You may run shell commands"));
    assert!(out.contains("lib/other/x.dart"));
    let path = sb.root.join("packet.md");
    sb.lore(&["packet", "K-1", "--out", path.to_str().unwrap()]);
    assert!(std::fs::read_to_string(path).unwrap().starts_with("# Work packet: K-1"));
}

#[test]
fn a_failed_attempt_shows_up_as_evidence() {
    let sb = project();
    sb.git_init();
    sb.lore(&["ticket", "start", "K-1", "--agent", "agy"]);
    sb.lore(&[
        "ticket",
        "review",
        "K-1",
        "--reviewer",
        "codex",
        "--changes",
        "--notes",
        "Cache is created but never passed to Repo",
    ]);
    let out = stdout(&sb.lore(&["packet", "K-1"]));
    assert!(
        out.contains("The last attempt failed — evidence") && out.contains("never passed to Repo"),
        "{out}"
    );
}
