//! The allowed internal dependencies of every Argus crate (spec §3.1).

use crate::Rule;

/// Workspace members exempt from needing a rule (repository tooling, not
/// product code). Product crates still must not depend on them.
pub const TOOLING: &[&str] = &["xtask"];

/// Exactly one rule per non-tooling workspace member.
pub const RULES: &[Rule] = &[
    Rule::new("argus-core", &[]),
    Rule::new("argus-metrics", &["argus-core"]),
    Rule::new("argus-astro", &["argus-core"]),
    Rule::new("argus-sensors", &["argus-core", "argus-astro"]),
    Rule::new("argus-catalog", &["argus-core", "argus-astro"]),
    Rule::new(
        "argus-engine",
        &[
            "argus-core",
            "argus-astro",
            "argus-sensors",
            "argus-catalog",
            "argus-metrics",
        ],
    ),
    Rule::new("argus-io", &["argus-core", "argus-metrics"]),
    Rule::new(
        "argus-cli",
        &[
            "argus-core",
            "argus-astro",
            "argus-sensors",
            "argus-catalog",
            "argus-engine",
            "argus-io",
            "argus-metrics",
        ],
    ),
    // The engine only behind the native editor feature (ADR 0003), so the
    // player and its WASM build never link the physics stack.
    Rule::new("argus-gui", &["argus-core", "argus-io", "argus-metrics"])
        .optional_only(&["argus-engine"]),
];
