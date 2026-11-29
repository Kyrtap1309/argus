//! Identifiers for catalogued objects.

use std::fmt;

/// A NORAD catalogue number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoradId(pub u64);

impl fmt::Display for NoradId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norad_id_displays_bare_number() {
        assert_eq!(NoradId(25544).to_string(), "25544");
    }
}
