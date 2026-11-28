//! The allowed internal dependencies of every Argus crate (spec §3.1).

use crate::Rule;

/// One rule per `argus-*` crate; a crate without a rule fails the check.
pub const RULES: &[Rule] = &[
    Rule {
        krate: "argus-core",
        allowed: &[],
    },
    Rule {
        krate: "argus-astro",
        allowed: &["argus-core"],
    },
    Rule {
        krate: "argus-sensors",
        allowed: &["argus-core", "argus-astro"],
    },
    Rule {
        krate: "argus-catalog",
        allowed: &["argus-core", "argus-astro"],
    },
    Rule {
        krate: "argus-engine",
        allowed: &[
            "argus-core",
            "argus-astro",
            "argus-sensors",
            "argus-catalog",
        ],
    },
    Rule {
        krate: "argus-io",
        allowed: &["argus-core"],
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
    },
    Rule {
        krate: "argus-gui",
        allowed: &["argus-core", "argus-io", "argus-engine"],
    },
];
