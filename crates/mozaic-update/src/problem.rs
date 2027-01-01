use std::fmt::{self, Display, Formatter};
use std::io::ErrorKind;

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Updating,
    Other,
}

#[derive(Debug, Serialize)]
pub struct Problem {
    #[serde(rename = "problem")]
    pub sentence: String,
    pub kind: Kind,
}

impl Problem {
    pub fn updating() -> Self {
        Problem {
            sentence: "Mozaic is already updating.".to_owned(),
            kind: Kind::Updating,
        }
    }

    pub fn other(sentence: impl Into<String>) -> Self {
        Problem {
            sentence: sentence.into(),
            kind: Kind::Other,
        }
    }

    pub fn mismatch() -> Self {
        Self::other("The download didn't match, so it was thrown away.")
    }

    pub fn of(error: anyhow::Error, log: &str) -> Self {
        let full = error.chain().any(|cause| {
            cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|cause| cause.kind() == ErrorKind::StorageFull)
        });
        error.downcast().unwrap_or_else(|_| {
            Self::other(if full {
                "Mozaic needs 2 GB free to update.".to_owned()
            } else {
                format!("Mozaic's update helper ran into a problem. What went wrong is in {log}.")
            })
        })
    }
}

impl Display for Problem {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sentence)
    }
}

impl std::error::Error for Problem {}
