//! Repository automation for Argus: the crate dependency rule check
//! (ADR 0010), the performance gate ([`bench_gate`]) and the measurement of
//! passes missed by coarse sampling ([`pass_loss`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use cargo_metadata::{DependencyKind, Metadata, Package};

pub mod bench_gate;
pub mod cli;
pub mod pass_loss;
mod rules;

pub use rules::{RULES, TOOLING};

/// The internal crates one crate may depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    /// Package name of the crate the rule applies to.
    pub krate: &'static str,
    /// Packages it may depend on (normal and build dependencies).
    pub allowed: &'static [&'static str],
    /// Packages it may depend on only through an optional dependency that
    /// the `default` feature does not switch on.
    pub optional_only: &'static [&'static str],
}

impl Rule {
    /// A rule allowing plain dependencies on `allowed` and nothing else.
    #[must_use]
    pub const fn new(krate: &'static str, allowed: &'static [&'static str]) -> Self {
        Self {
            krate,
            allowed,
            optional_only: &[],
        }
    }

    /// Also allows `krates`, but only as opt-in (optional, off by default).
    #[must_use]
    pub const fn optional_only(self, krates: &'static [&'static str]) -> Self {
        Self {
            optional_only: krates,
            ..self
        }
    }
}

/// A path dependency of a workspace member, by package name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    /// The depending package.
    pub from: String,
    /// The package depended on.
    pub to: String,
    /// Optional and not switched on by the `default` feature.
    pub opt_in: bool,
}

/// The internal dependency graph of a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    /// Members that need a rule.
    pub members: BTreeSet<String>,
    /// Exempt tooling members: not checked, but never a valid target.
    pub tooling: BTreeSet<String>,
    /// Path dependencies of members on workspace packages.
    pub edges: BTreeSet<Edge>,
    /// Path dependencies of members on crates outside the workspace, which
    /// could carry a forbidden edge past the check.
    pub foreign_paths: BTreeSet<Edge>,
}

/// A breach of the dependency rule.
#[expect(
    missing_docs,
    reason = "fields are the crates named in each variant's doc"
)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Violation<'r> {
    /// A member has no rule.
    MissingRule { krate: String },
    /// More than one rule names the same crate.
    DuplicateRule { krate: &'r str },
    /// A rule names a crate that is not a member.
    UnknownRule { krate: &'r str },
    /// The rule of `from` does not allow `to`.
    NotAllowed {
        from: String,
        to: String,
        rule: &'r Rule,
    },
    /// `to` is allowed only as opt-in, but `from` depends on it plainly.
    RequiresOptIn { from: String, to: String },
    /// `from` has a path dependency outside the workspace.
    ForeignPath { from: String, to: String },
}

impl fmt::Display for Violation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRule { krate } => write!(
                f,
                "{krate} has no dependency rule; add one to xtask/src/rules.rs"
            ),
            Self::DuplicateRule { krate } => {
                write!(f, "{krate} has more than one rule in xtask/src/rules.rs")
            }
            Self::UnknownRule { krate } => {
                write!(f, "the rule for {krate} names no workspace member")
            }
            Self::NotAllowed { from, to, rule } => {
                let plain = if rule.allowed.is_empty() {
                    "nothing".to_owned()
                } else {
                    rule.allowed.join(", ")
                };
                write!(f, "{from} must not depend on {to} (allowed: {plain}")?;
                if !rule.optional_only.is_empty() {
                    write!(f, "; opt-in only: {}", rule.optional_only.join(", "))?;
                }
                f.write_str(")")
            }
            Self::RequiresOptIn { from, to } => write!(
                f,
                "{from} may depend on {to} only as an optional dependency that is off by default"
            ),
            Self::ForeignPath { from, to } => write!(
                f,
                "{from} has a path dependency on {to}, which is not a workspace member"
            ),
        }
    }
}

/// Reads the internal dependency graph from `cargo metadata --no-deps`.
///
/// Normal and build dependencies count, including optional and
/// target-specific ones; dev-dependencies do not. Only path dependencies
/// are internal, keyed by package name rather than rename alias.
#[must_use]
pub fn internal_graph(meta: &Metadata, tooling: &[&str]) -> Graph {
    let packages = meta.workspace_packages();
    let names: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut graph = Graph::default();
    for pkg in &packages {
        let name = pkg.name.to_string();
        if tooling.contains(&name.as_str()) {
            graph.tooling.insert(name);
            continue;
        }
        let default_on = default_enabled_deps(pkg);
        for dep in &pkg.dependencies {
            if dep.path.is_none() || dep.kind == DependencyKind::Development {
                continue;
            }
            let key = dep.rename.as_deref().unwrap_or(&dep.name);
            let edge = Edge {
                from: name.clone(),
                to: dep.name.clone(),
                opt_in: dep.optional && !default_on.contains(key),
            };
            if names.contains(dep.name.as_str()) {
                graph.edges.insert(edge);
            } else {
                graph.foreign_paths.insert(edge);
            }
        }
        graph.members.insert(name);
    }
    graph
}

/// Dependency keys (rename alias or name) that the `default` feature turns
/// on, directly or through other features. `dep?/feature` does not count.
fn default_enabled_deps(pkg: &Package) -> BTreeSet<&str> {
    let features: &BTreeMap<String, Vec<String>> = &pkg.features;
    let mut seen = BTreeSet::new();
    let mut deps = BTreeSet::new();
    let mut stack = vec!["default"];
    while let Some(feature) = stack.pop() {
        if !seen.insert(feature) {
            continue;
        }
        for value in features.get(feature).into_iter().flatten() {
            if let Some(dep) = value.strip_prefix("dep:") {
                deps.insert(dep);
            } else if let Some((dep, _)) = value.split_once('/') {
                if !dep.ends_with('?') {
                    deps.insert(dep);
                    stack.push(dep);
                }
            } else {
                stack.push(value);
            }
        }
    }
    deps
}

/// Checks `graph` against `rules`; an empty result means the rule holds.
///
/// Violations come sorted: rule-table problems first, then edges.
#[must_use]
pub fn check<'r>(graph: &Graph, rules: &'r [Rule]) -> Vec<Violation<'r>> {
    let mut violations = BTreeSet::new();
    let mut by_crate: BTreeMap<&str, &Rule> = BTreeMap::new();
    for rule in rules {
        if by_crate.insert(rule.krate, rule).is_some() {
            violations.insert(Violation::DuplicateRule { krate: rule.krate });
        }
        if !graph.members.contains(rule.krate) {
            violations.insert(Violation::UnknownRule { krate: rule.krate });
        }
    }
    for krate in &graph.members {
        if !by_crate.contains_key(krate.as_str()) {
            violations.insert(Violation::MissingRule {
                krate: krate.clone(),
            });
        }
    }
    for edge in &graph.edges {
        let Some(rule) = by_crate.get(edge.from.as_str()) else {
            continue;
        };
        let to = edge.to.as_str();
        if rule.allowed.contains(&to) {
            continue;
        }
        let (from, to) = (edge.from.clone(), edge.to.clone());
        if !rule.optional_only.contains(&edge.to.as_str()) {
            violations.insert(Violation::NotAllowed { from, to, rule });
        } else if !edge.opt_in {
            violations.insert(Violation::RequiresOptIn { from, to });
        }
    }
    for edge in &graph.foreign_paths {
        violations.insert(Violation::ForeignPath {
            from: edge.from.clone(),
            to: edge.to.clone(),
        });
    }
    violations.into_iter().collect()
}
