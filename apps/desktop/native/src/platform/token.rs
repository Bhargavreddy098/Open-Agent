//! Per-session bearer secrets for the sidecar and vault loopback bridges.

use std::fmt::Write as _;

use crate::contracts::{TypedError, TypedErrorCode};

/// Generates a fresh 32-byte CSPRNG per-session bearer secret encoded as 64 lowercase hex chars.
pub fn generate_session_token() -> Result<String, TypedError> {
    let mut entropy = [0_u8; 32];
    getrandom::getrandom(&mut entropy).map_err(|error| {
        TypedError::new(
            TypedErrorCode::StartupFailed,
            format!("Failed to read OS CSPRNG entropy for session token: {error}"),
        )
    })?;

    let mut hex = String::with_capacity(entropy.len() * 2);
    for byte in entropy {
        write!(&mut hex, "{byte:02x}").map_err(|error| {
            TypedError::new(
                TypedErrorCode::StartupFailed,
                format!("Failed to format session token: {error}"),
            )
        })?;
    }
    Ok(hex)
}
