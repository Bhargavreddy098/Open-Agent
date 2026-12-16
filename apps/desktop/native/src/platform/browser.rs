//! Validated `https:`-only launching of the system browser.
//!
//! Provider OAuth and device-code flows hand the user an authorization URL.
//! Only a strictly `https://` URL with a sane host and no shell metacharacters
//! is ever passed to the OS, so a compromised provider response cannot smuggle
//! a `file:`, `javascript:`, or command-injection payload into the shell.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::contracts::{TypedError, TypedErrorCode};

const MAX_EXTERNAL_URL_LEN: usize = 2048;

/// Validates that an external auth URL uses strictly https://, has a valid host,
/// and contains zero whitespace, control chars, quotes, or shell metacharacters.
pub fn validate_external_https_url(raw: &str) -> Result<String, TypedError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_EXTERNAL_URL_LEN {
        return Err(TypedError::new(
            TypedErrorCode::InvalidExternalUrl,
            "External URL is empty or exceeds maximum length",
        ));
    }

    for character in trimmed.chars() {
        if character.is_control()
            || character.is_whitespace()
            || matches!(
                character,
                '|' | ';' | '$' | '<' | '>' | '`' | '\\' | '\'' | '"'
            )
        {
            return Err(TypedError::new(
                TypedErrorCode::InvalidExternalUrl,
                "External URL contains forbidden control, whitespace, or shell characters",
            ));
        }
    }

    let rest = match trimmed.get(..8) {
        Some(prefix) if prefix.eq_ignore_ascii_case("https://") => trimmed.get(8..).unwrap_or(""),
        _ => {
            return Err(TypedError::new(
                TypedErrorCode::InvalidExternalUrl,
                "External URL must use the https:// scheme",
            ));
        }
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    let host_is_valid = !host.is_empty()
        && host.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '[' | ']')
        });
    if !host_is_valid {
        return Err(TypedError::new(
            TypedErrorCode::InvalidExternalUrl,
            "External URL contains an invalid or empty hostname",
        ));
    }

    Ok(format!("https://{rest}"))
}

/// Seam so tests and previews never launch a real browser.
pub trait ExternalUrlOpener: Send + Sync {
    fn open_validated(&self, raw_url: &str) -> Result<(), TypedError>;
}

/// Opens the validated URL in the platform browser handler.
#[derive(Debug, Default)]
pub struct OsExternalUrlOpener;

impl OsExternalUrlOpener {
    pub fn new() -> Self {
        Self
    }
}

impl ExternalUrlOpener for OsExternalUrlOpener {
    fn open_validated(&self, raw_url: &str) -> Result<(), TypedError> {
        let validated = validate_external_https_url(raw_url)?;

        #[cfg(target_os = "windows")]
        let spawn_result = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &validated])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        #[cfg(target_os = "macos")]
        let spawn_result = Command::new("open")
            .arg(&validated)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        #[cfg(all(unix, not(target_os = "macos")))]
        let spawn_result = Command::new("xdg-open")
            .arg(&validated)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        spawn_result.map(|_child| ()).map_err(|error| {
            TypedError::new(
                TypedErrorCode::BrowserOpenFailed,
                format!("Failed to launch system browser: {error}"),
            )
        })
    }
}

/// Records validated URLs instead of spawning a browser.
#[derive(Debug, Default, Clone)]
pub struct MockExternalUrlOpener {
    opened: Arc<Mutex<Vec<String>>>,
}

impl MockExternalUrlOpener {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn opened_urls(&self) -> Vec<String> {
        self.opened
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl ExternalUrlOpener for MockExternalUrlOpener {
    fn open_validated(&self, raw_url: &str) -> Result<(), TypedError> {
        let validated = validate_external_https_url(raw_url)?;
        let mut guard = self.opened.lock().map_err(|_| {
            TypedError::new(
                TypedErrorCode::LockPoisoned,
                "Mock browser opener lock poisoned",
            )
        })?;
        guard.push(validated);
        Ok(())
    }
}
