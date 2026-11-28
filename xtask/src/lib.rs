//! Repository automation for Argus: the crate dependency rule check (ADR 0010).

use std::collections::BTreeSet;
use std::fmt;

use cargo_metadata::{DependencyKind, Metadata};

mod rules;

pub use rules::RULES;

/// Workspace members exempt from the rule (repository tooling, not product code).
const EXEMPT: &[&str] = &["xtask"];

/// The internal crates one crate may depend on.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    /// Package name of the crate the rule applies to.
    pub krate: &'static str,
    /// Package names it may depend on (normal and build dependencies).
    pub allowed: &'static [&'static str],
    /// Package names it may depend on only through an optional dependency
    /// (enabled by a feature), never a plain one.
    pub optional_only: &'static [&'static str],
}

/// A dependency between two packages, by package name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    /// The depending package.
    pub from: String,
    /// The package depended on.
    pub to: String,
    /// Whether the dependency is optional (behind a feature).
    pub optional: bool,
}

/// A breach of the dependency rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Violation {
    /// `from` depends on `to`, which its rule does not allow.
    ForbiddenEdge {
        /// The depending crate.
        from: String,
        /// The forbidden dependency.
        to: String,
        /// What the rule of `from` allows, for the message.
        allowed: Vec<String>,
    },
    /// An `argus-*` crate has no rule at all.
    MissingRule {
        /// The crate without a rule.
        krate: String,
    },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForbiddenEdge { from, to, allowed } => {
                let allowed = if allowed.is_empty() {
                    "nothing".to_owned()
                } else {
                    allowed.join(", ")
                };
                write!(f, "{from} must not depend on {to} (allowed: {allowed})")
            }
            Self::MissingRule { krate } => {
                write!(f, "{krate} has no dependency rule in xtask/src/rules.rs")
            }
        }
    }
}

/// Internal edges among workspace members, except the exempt tooling crates.
///
/// Kinds normal and build only (dev-dependencies are ignored); optional and
/// target-specific dependencies are included; edges are keyed by package
/// name, not by rename alias. Members and edges are sorted and deduplicated.
#[must_use]
pub fn internal_graph(meta: &Metadata) -> (Vec<String>, Vec<Edge>) {
    let members: BTreeSet<String> = meta
        .workspace_packages()
        .iter()
        .map(|p| p.name.to_string())
        .filter(|n| !EXEMPT.contains(&n.as_str()))
        .collect();
    let edges: BTreeSet<Edge> = meta
        .workspace_packages()
        .iter()
        .filter(|p| members.contains(p.name.as_str()))
        .flat_map(|p| {
            p.dependencies
                .iter()
                .filter(|d| matches!(d.kind, DependencyKind::Normal | DependencyKind::Build))
                .filter(|d| members.contains(&d.name))
                .map(|d| Edge {
                    from: p.name.to_string(),
                    to: d.name.clone(),
                    optional: d.optional,
                })
        })
        .collect();
    (members.into_iter().collect(), edges.into_iter().collect())
}

/// Checks `edges` among `members` against `rules`.
///
/// Edges whose target is not a member are ignored. Returns sorted,
/// deduplicated violations; an empty result means the rule holds.
#[must_use]
pub fn check(members: &[String], edges: &[Edge], rules: &[Rule]) -> Vec<Violation> {
    let rule_of = |krate: &str| rules.iter().find(|r| r.krate == krate);
    let mut violations = BTreeSet::new();
    for krate in members {
        if rule_of(krate).is_none() {
            violations.insert(Violation::MissingRule {
                krate: krate.clone(),
            });
        }
    }
    for edge in edges.iter().filter(|e| members.contains(&e.to)) {
        let Some(rule) = rule_of(&edge.from) else {
            continue;
        };
        let to = edge.to.as_str();
        let permitted =
            rule.allowed.contains(&to) || (edge.optional && rule.optional_only.contains(&to));
        if !permitted {
            violations.insert(Violation::ForbiddenEdge {
                from: edge.from.clone(),
                to: edge.to.clone(),
                allowed: allowed_text(rule),
            });
        }
    }
    violations.into_iter().collect()
}

/// The allowed dependencies of `rule`, as listed in violation messages.
fn allowed_text(rule: &Rule) -> Vec<String> {
    let plain = rule.allowed.iter().map(|s| (*s).to_owned());
    let optional = rule
        .optional_only
        .iter()
        .map(|s| format!("{s} only as optional"));
    plain.chain(optional).collect()
}
