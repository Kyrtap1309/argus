//! The allowed internal dependencies of every Argus crate (spec §3.1).

use crate::Rule;

/// One rule per workspace crate except tooling; a crate without a rule fails the check.
pub const RULES: &[Rule] = &[
    Rule {
        krate: "argus-core",
        allowed: &[],
        optional_only: &[],
    },
    Rule {
        krate: "argus-astro",
        allowed: &["argus-core"],
        optional_only: &[],
    },
    Rule {
        krate: "argus-sensors",
        allowed: &["argus-core", "argus-astro"],
        optional_only: &[],
    },
    Rule {
        krate: "argus-catalog",
        allowed: &["argus-core", "argus-astro"],
        optional_only: &[],
    },
    Rule {
        krate: "argus-engine",
        allowed: &[
            "argus-core",
            "argus-astro",
            "argus-sensors",
            "argus-catalog",
        ],
        optional_only: &[],
    },
    Rule {
        krate: "argus-io",
        allowed: &["argus-core"],
        optional_only: &[],
    },
    Rule {
        krate: "argus-cli",
        allowed: &[
            "argus-core",
            "argus-astro",
            "argus-sensors",
            "argus-catalog",
            "argus-engine",
            "argus-io",
        ],
        optional_only: &[],
    },
    Rule {
        krate: "argus-gui",
        allowed: &["argus-core", "argus-io"],
        // The native editor only (ADR 0003): never a plain dependency of the player.
        optional_only: &["argus-engine"],
    },
];
