//! Tests of the crate dependency rule check (ADR 0010).

use std::path::Path;

use cargo_metadata::MetadataCommand;
use xtask::{Edge, Rule, Violation, check, internal_graph};

const TEST_RULES: &[Rule] = &[
    Rule {
        krate: "argus-a",
        allowed: &[],
    },
    Rule {
        krate: "argus-b",
        allowed: &["argus-a"],
    },
];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.to_owned(),
        to: to.to_owned(),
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
        },
    ];
    let violations = check(&members, &[edge("argus-b", "argus-c")], rules);
    assert_eq!(
        violations[0].to_string(),
        "argus-b must not depend on argus-c (allowed: argus-a)"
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
    },
    Rule {
        krate: "argus-renamed",
        allowed: &[],
    },
    Rule {
        krate: "argus-targeted",
        allowed: &[],
    },
    Rule {
        krate: "argus-optional",
        allowed: &[],
    },
    Rule {
        krate: "argus-devonly",
        allowed: &[],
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
fn fixture_members_are_all_argus_crates() {
    let (members, _) = fixture_graph();
    assert_eq!(
        members,
        names(&[
            "argus-base",
            "argus-devonly",
            "argus-optional",
            "argus-renamed",
            "argus-targeted",
        ])
    );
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
    assert!(edges.contains(&edge("argus-optional", "argus-base")));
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
    assert_eq!(
        get("argus-gui"),
        &["argus-core", "argus-io", "argus-engine"]
    );
}
