//! Space-Track credentials.

use std::fmt;

/// The environment variable holding the Space-Track login.
const IDENTITY_VAR: &str = "SPACETRACK_IDENTITY";
/// The environment variable holding the Space-Track password.
const PASSWORD_VAR: &str = "SPACETRACK_PASSWORD";

/// A Space-Track login. The password never appears in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct SpaceTrackCredentials {
    identity: String,
    password: String,
}

impl SpaceTrackCredentials {
    /// Credentials from an identity (the account e-mail) and a password.
    #[must_use]
    pub fn new(identity: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            identity: identity.into(),
            password: password.into(),
        }
    }

    /// Credentials from `SPACETRACK_IDENTITY` and `SPACETRACK_PASSWORD`, or
    /// `None` if either is unset, empty or not Unicode.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        Some(Self::new(var(IDENTITY_VAR)?, var(PASSWORD_VAR)?))
    }

    /// The login form fields, `identity` and `password`.
    pub(super) fn form(&self) -> [(&'static str, &str); 2] {
        [("identity", &self.identity), ("password", &self.password)]
    }
}

impl fmt::Debug for SpaceTrackCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpaceTrackCredentials")
            .field("identity", &self.identity)
            .field("password", &"***")
            .finish()
    }
}
