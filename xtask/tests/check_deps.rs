//! Tests of the crate dependency rule check (ADR 0010).

#![expect(
    clippy::expect_used,
    reason = "a failed test setup should panic loudly"
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use assert_cmd::Command;
use cargo_metadata::MetadataCommand;
use predicates::str::{contains, is_empty};
use xtask::{Edge, Graph, RULES, Rule, TOOLING, Violation, check, internal_graph};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        opt_in: false,
    }
}

fn opt_in(from: &str, to: &str) -> Edge {
    Edge {
        opt_in: true,
        ..edge(from, to)
    }
}

fn graph(members: &[&str], edges: &[Edge]) -> Graph {
    Graph {
        members: set(members),
        edges: edges.iter().cloned().collect(),
        ..Graph::default()
    }
}

fn messages(violations: &[Violation<'_>]) -> Vec<String> {
    violations.iter().map(ToString::to_string).collect()
}

// --- check: the rule logic on hand-built graphs ---

const RULES_AB: &[Rule] = &[
    Rule::new("argus-a", &[]),
    Rule::new("argus-b", &["argus-a"]),
];

#[test]
fn allowed_graph_has_no_violations() {
    let g = graph(&["argus-a", "argus-b"], &[edge("argus-b", "argus-a")]);
    assert_eq!(check(&g, RULES_AB), vec![]);
}

#[test]
fn forbidden_edge_names_what_is_allowed() {
    let g = graph(
        &["argus-a", "argus-b"],
        &[edge("argus-a", "argus-b"), edge("argus-b", "argus-b")],
    );
    assert_eq!(
        messages(&check(&g, RULES_AB)),
        [
            "argus-a must not depend on argus-b (allowed: nothing)",
            "argus-b must not depend on argus-b (allowed: argus-a)",
        ]
    );
}

#[test]
fn opt_in_target_is_allowed_only_as_opt_in() {
    let rules = &[
        Rule::new("argus-a", &[]),
        Rule::new("argus-g", &[]).optional_only(&["argus-a"]),
    ];
    let ok = graph(&["argus-a", "argus-g"], &[opt_in("argus-g", "argus-a")]);
    assert_eq!(check(&ok, rules), vec![]);

    let plain = graph(&["argus-a", "argus-g"], &[edge("argus-g", "argus-a")]);
    assert_eq!(
        messages(&check(&plain, rules)),
        ["argus-g may depend on argus-a only as an optional dependency that is off by default"]
    );
}

#[test]
fn missing_rule_is_reported() {
    let g = graph(&["argus-a", "argus-b", "argus-new"], &[]);
    assert_eq!(
        messages(&check(&g, RULES_AB)),
        ["argus-new has no dependency rule; add one to xtask/src/rules.rs"]
    );
}

#[test]
fn duplicate_and_unknown_rules_are_reported() {
    let rules = &[
        Rule::new("argus-a", &[]),
        Rule::new("argus-a", &["argus-b"]),
        Rule::new("argus-gone", &[]),
    ];
    let g = graph(&["argus-a"], &[]);
    assert_eq!(
        messages(&check(&g, rules)),
        [
            "argus-a has more than one rule in xtask/src/rules.rs",
            "the rule for argus-gone names no workspace member",
        ]
    );
}

#[test]
fn dependency_on_tooling_is_forbidden() {
    let g = Graph {
        tooling: set(&["xtask"]),
        ..graph(&["argus-a"], &[edge("argus-a", "xtask")])
    };
    assert_eq!(
        messages(&check(&g, &RULES_AB[..1])),
        ["argus-a must not depend on xtask (allowed: nothing)"]
    );
}

#[test]
fn foreign_path_dependency_is_reported() {
    let g = Graph {
        foreign_paths: [edge("argus-a", "shim")].into(),
        ..graph(&["argus-a"], &[])
    };
    assert_eq!(
        messages(&check(&g, &RULES_AB[..1])),
        ["argus-a has a path dependency on shim, which is not a workspace member"]
    );
}

#[test]
fn violations_list_rule_problems_first_then_edges_sorted() {
    let g = graph(
        &["argus-a", "argus-b", "argus-z"],
        &[edge("argus-a", "argus-b"), edge("argus-a", "argus-a")],
    );
    assert_eq!(
        messages(&check(&g, RULES_AB)),
        [
            "argus-z has no dependency rule; add one to xtask/src/rules.rs",
            "argus-a must not depend on argus-a (allowed: nothing)",
            "argus-a must not depend on argus-b (allowed: nothing)",
        ]
    );
}

// --- internal_graph: reading cargo metadata (fixture workspace) ---

fn fixture_manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rules/Cargo.toml")
}

static FIXTURE: LazyLock<Graph> = LazyLock::new(|| {
    let meta = MetadataCommand::new()
        .manifest_path(fixture_manifest())
        .no_deps()
        .exec()
        .expect("fixture metadata loads");
    internal_graph(&meta, &["fixture-tool"])
});

#[test]
fn fixture_graph_is_read_exactly() {
    let expected = Graph {
        members: set(&[
            "argus-base",
            "argus-build",
            "argus-default-on",
            "argus-devonly",
            "argus-foreign",
            "argus-optional",
            "argus-registry",
            "argus-renamed",
            "argus-targeted",
            "argus-uses-tool",
            "helper",
        ]),
        tooling: set(&["fixture-tool"]),
        edges: [
            // build-dependencies count
            edge("argus-build", "argus-base"),
            // optional, but switched on by the `default` feature
            edge("argus-default-on", "argus-base"),
            // optional and off by default
            opt_in("argus-optional", "argus-base"),
            // keyed by package name, not by the `core` alias
            edge("argus-renamed", "argus-base"),
            // target-specific dependencies count
            edge("argus-targeted", "argus-base"),
            // tooling is a target like any other
            edge("argus-uses-tool", "fixture-tool"),
            // members without the argus- prefix are checked too
            edge("helper", "argus-base"),
            // absent: argus-devonly (dev-dependency only) and
            // argus-registry (a crates.io crate sharing a member's name)
        ]
        .into(),
        foreign_paths: [edge("argus-foreign", "outside")].into(),
    };
    assert_eq!(*FIXTURE, expected);
}

// --- the real workspace ---

#[test]
fn every_real_member_has_exactly_one_rule() {
    let meta = MetadataCommand::new()
        .no_deps()
        .exec()
        .expect("metadata loads");
    let members = internal_graph(&meta, TOOLING).members;
    let ruled: BTreeSet<String> = RULES.iter().map(|r| r.krate.to_owned()).collect();
    assert_eq!(members, ruled);
}

#[test]
fn metrics_rule_exists() {
    let allowed = |name: &str| -> Option<&'static [&'static str]> {
        RULES.iter().find(|r| r.krate == name).map(|r| r.allowed)
    };
    assert_eq!(allowed("argus-metrics"), Some(&["argus-core"][..]));
    for user in ["argus-io", "argus-engine", "argus-gui"] {
        let deps = allowed(user).expect("rule exists");
        assert!(deps.contains(&"argus-metrics"), "{user} allows metrics");
    }
}

// --- the `cargo xtask` binary ---

fn xtask() -> Command {
    Command::cargo_bin("xtask").expect("xtask binary is built")
}

#[test]
fn check_deps_passes_on_the_real_workspace() {
    xtask()
        .arg("check-deps")
        .assert()
        .success()
        .stdout(contains("dependency rule: OK ("))
        .stderr(is_empty());
}

#[test]
fn check_deps_reports_violations_with_exit_code_1() {
    xtask()
        .args(["check-deps", "--manifest-path"])
        .arg(fixture_manifest())
        .assert()
        .code(1)
        .stderr(contains(
            "error: argus-base has no dependency rule; add one to xtask/src/rules.rs",
        ))
        .stderr(contains(
            "violations; rules: xtask/src/rules.rs (spec §3.1)",
        ));
}

#[test]
fn help_goes_to_stdout_with_exit_code_0() {
    xtask()
        .arg("--help")
        .assert()
        .success()
        .stdout(contains("check-deps"));
}

#[test]
fn unknown_command_is_named_with_exit_code_2() {
    xtask()
        .arg("bogus")
        .assert()
        .code(2)
        .stderr(contains("error: unrecognized subcommand 'bogus'"));
}
