use std::error::Error;
use std::fmt;

use crate::db::SqliteError;

/// Error returned by [`super::BillingService`] and billing pricing helpers.
#[derive(Debug)]
pub enum BillingError {
    /// Underlying `SQLite` authority error from [`crate::db::SqliteStore`].
    Database(SqliteError),
    /// Caller-supplied billing request or pricing fields failed validation.
    InvalidRequest {
        /// Human-readable validation failure reason.
        reason: String,
    },
    /// A stored aggregate revision could not be represented as a non-negative `u64`.
    InvalidStoredValue {
        /// Human-readable conversion failure reason.
        reason: String,
    },
}

impl fmt::Display for BillingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(err) => write!(formatter, "billing database error: {err}"),
            Self::InvalidRequest { reason } => {
                write!(formatter, "invalid billing request: {reason}")
            }
            Self::InvalidStoredValue { reason } => {
                write!(formatter, "invalid stored billing value: {reason}")
            }
        }
    }
}

impl Error for BillingError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Database(err) => Some(err),
            Self::InvalidRequest { .. } | Self::InvalidStoredValue { .. } => None,
        }
    }
}

impl From<SqliteError> for BillingError {
    fn from(value: SqliteError) -> Self {
        Self::Database(value)
    }
}
