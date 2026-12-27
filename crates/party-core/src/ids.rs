//! Deterministic identifier newtypes used across the party domain.
//!
//! The core never generates random identifiers; callers (application layer, tests)
//! supply them so every rule remains reproducible.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Creates a new identifier from any string-like value.
            #[must_use]
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Returns the identifier as a string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

id_type!(
    /// Party-scoped participant identity (one per guest session).
    ParticipantId
);
id_type!(
    /// Unique identifier of a proposal submitted by a participant.
    ProposalId
);
id_type!(
    /// Identity of one concrete playback of a track (scopes skip motions).
    PlaybackId
);
id_type!(
    /// Provider-scoped track identifier (e.g. YouTube/SoundCloud source id).
    TrackId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_serde() {
        let id = ParticipantId::new("p-1");
        let json = serde_json::to_string(&id).expect("serialize");
        assert_eq!(json, "\"p-1\"");
        let back: ParticipantId = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, id);
        assert_eq!(back.as_str(), "p-1");
        assert_eq!(back.to_string(), "p-1");
    }
}
