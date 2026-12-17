//! Credential boundary: the only code in the crate that holds secrets.
//!
//! `keychain` stores provider credentials in the OS keychain, `vault` bridges
//! them to the sidecar over authenticated loopback, and `token` mints the
//! per-session bearer secrets both loopback bridges use.

pub mod keychain;
pub mod token;
pub mod vault;
