//! Tests of the crate dependency rule check (ADR 0010).

use std::path::Path;

use cargo_metadata::MetadataCommand;
use xtask::{Edge, Rule, Violation, check, internal_graph};

const TEST_RULES: &[Rule] = &[
    Rule {
        krate: "argus-a",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-b",
        allowed: &["argus-a"],
        optional_only: &[],
    },
];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        optional: false,
    }
}

fn optional_edge(from: &str, to: &str) -> Edge {
    Edge {
        optional: true,
        ..edge(from, to)
    }
}

#[test]
fn allowed_graph_has_no_violations() {
    let members = names(&["argus-a", "argus-b"]);
    let edges = [edge("argus-b", "argus-a")];
    assert_eq!(check(&members, &edges, TEST_RULES), vec![]);
}

#[test]
fn forbidden_edge_is_reported() {
    let members = names(&["argus-a", "argus-b"]);
    let edges = [edge("argus-a", "argus-b")];
    let violations = check(&members, &edges, TEST_RULES);
    assert_eq!(violations.len(), 1);
    assert_eq!(
        violations[0].to_string(),
        "argus-a must not depend on argus-b (allowed: nothing)"
    );
}

#[test]
fn forbidden_edge_lists_what_is_allowed() {
    let members = names(&["argus-a", "argus-b", "argus-c"]);
    let rules = &[
        TEST_RULES[0],
        TEST_RULES[1],
        Rule {
            krate: "argus-c",
            allowed: &[],
            optional_only: &[],
        },
    ];
    let violations = check(&members, &[edge("argus-b", "argus-c")], rules);
    assert_eq!(
        violations[0].to_string(),
        "argus-b must not depend on argus-c (allowed: argus-a)"
    );
}

const OPTIONAL_RULES: &[Rule] = &[
    Rule {
        krate: "argus-a",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-g",
        allowed: &[],
        optional_only: &["argus-a"],
    },
];

#[test]
fn optional_only_target_is_allowed_as_optional() {
    let members = names(&["argus-a", "argus-g"]);
    let edges = [optional_edge("argus-g", "argus-a")];
    assert_eq!(check(&members, &edges, OPTIONAL_RULES), vec![]);
}

#[test]
fn optional_only_target_is_forbidden_as_plain_dependency() {
    let members = names(&["argus-a", "argus-g"]);
    let edges = [
        edge("argus-g", "argus-a"),
        optional_edge("argus-g", "argus-a"),
    ];
    let texts: Vec<String> = check(&members, &edges, OPTIONAL_RULES)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        texts,
        vec!["argus-g must not depend on argus-a (allowed: argus-a only as optional)"]
    );
}

#[test]
fn missing_rule_is_reported() {
    let members = names(&["argus-a", "argus-b", "argus-new"]);
    let violations = check(&members, &[], TEST_RULES);
    assert_eq!(
        violations,
        vec![Violation::MissingRule {
            krate: "argus-new".to_owned()
        }]
    );
    assert_eq!(
        violations[0].to_string(),
        "argus-new has no dependency rule in xtask/src/rules.rs"
    );
}

#[test]
fn non_member_targets_are_ignored() {
    let members = names(&["argus-a", "argus-b"]);
    let edges = [edge("argus-a", "serde")];
    assert_eq!(check(&members, &edges, TEST_RULES), vec![]);
}

#[test]
fn violations_are_sorted_and_deduplicated() {
    let members = names(&["argus-a", "argus-b", "argus-z"]);
    let edges = [
        edge("argus-a", "argus-b"),
        edge("argus-a", "argus-b"),
        edge("argus-a", "argus-a"),
    ];
    let violations = check(&members, &edges, TEST_RULES);
    let texts: Vec<String> = violations.iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        vec![
            "argus-a must not depend on argus-a (allowed: nothing)",
            "argus-a must not depend on argus-b (allowed: nothing)",
            "argus-z has no dependency rule in xtask/src/rules.rs",
        ]
    );
}

// --- fixture workspace: xtask/tests/fixtures/rules ---

const FIXTURE_RULES: &[Rule] = &[
    Rule {
        krate: "argus-base",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-renamed",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-targeted",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-optional",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-devonly",
        allowed: &[],
        optional_only: &[],
    },
];

fn fixture_graph() -> (Vec<String>, Vec<Edge>) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rules/Cargo.toml");
    let meta = MetadataCommand::new()
        .manifest_path(manifest)
        .no_deps()
        .exec()
        .expect("fixture metadata loads");
    internal_graph(&meta)
}

#[test]
fn fixture_members_include_non_prefixed_crates() {
    let (members, _) = fixture_graph();
    assert_eq!(
        members,
        names(&[
            "argus-base",
            "argus-devonly",
            "argus-optional",
            "argus-renamed",
            "argus-targeted",
            "helper",
        ])
    );
}

#[test]
fn non_prefixed_member_needs_a_rule() {
    let (members, edges) = fixture_graph();
    let violations = check(&members, &edges, FIXTURE_RULES);
    assert!(violations.contains(&Violation::MissingRule {
        krate: "helper".to_owned()
    }));
}

#[test]
fn optional_dependency_is_marked_optional() {
    let (_, edges) = fixture_graph();
    assert!(edges.contains(&optional_edge("argus-optional", "argus-base")));
    assert!(edges.contains(&edge("argus-renamed", "argus-base")));
}

#[test]
fn real_workspace_passes_and_exempts_xtask() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let meta = MetadataCommand::new()
        .manifest_path(manifest)
        .no_deps()
        .exec()
        .expect("workspace metadata loads");
    let (members, edges) = internal_graph(&meta);
    assert!(!members.iter().any(|m| m == "xtask"));
    assert_eq!(members.len(), 8);
    assert_eq!(check(&members, &edges, xtask::RULES), vec![]);
}

#[test]
fn renamed_dependency_is_keyed_by_package_name() {
    let (_, edges) = fixture_graph();
    assert!(edges.contains(&edge("argus-renamed", "argus-base")));
}

#[test]
fn target_specific_dependency_is_included() {
    let (_, edges) = fixture_graph();
    assert!(edges.contains(&edge("argus-targeted", "argus-base")));
}

#[test]
fn optional_dependency_is_included() {
    let (_, edges) = fixture_graph();
    assert!(edges.contains(&optional_edge("argus-optional", "argus-base")));
}

#[test]
fn dev_dependency_is_ignored() {
    let (_, edges) = fixture_graph();
    assert!(edges.iter().all(|e| e.from != "argus-devonly"));
}

#[test]
fn fixture_violations_match() {
    let (members, edges) = fixture_graph();
    let violations = check(&members, &edges, FIXTURE_RULES);
    let forbidden = |from: &str| Violation::ForbiddenEdge {
        from: from.to_owned(),
        to: "argus-base".to_owned(),
        allowed: vec![],
    };
    assert_eq!(
        violations,
        vec![
            forbidden("argus-optional"),
            forbidden("argus-renamed"),
            forbidden("argus-targeted"),
            Violation::MissingRule {
                krate: "helper".to_owned(),
            },
        ]
    );
}

#[test]
fn real_rules_cover_the_spec_table() {
    let get = |k: &str| {
        xtask::RULES
            .iter()
            .find(|r| r.krate == k)
            .unwrap_or_else(|| panic!("rule for {k}"))
            .allowed
    };
    assert_eq!(xtask::RULES.len(), 8);
    assert_eq!(get("argus-core"), &[] as &[&str]);
    assert_eq!(get("argus-io"), &["argus-core"]);
    assert_eq!(get("argus-gui"), &["argus-core", "argus-io"]);
    let gui = xtask::RULES
        .iter()
        .find(|r| r.krate == "argus-gui")
        .unwrap();
    assert_eq!(gui.optional_only, &["argus-engine"]);
}
