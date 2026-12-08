use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::error::{TypedError, TypedErrorCode};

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

    for ch in trimmed.chars() {
        if ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '|' | ';' | '$' | '<' | '>' | '`' | '\\' | '\'' | '"')
        {
            return Err(TypedError::new(
                TypedErrorCode::InvalidExternalUrl,
                "External URL contains forbidden control, whitespace, or shell characters",
            ));
        }
    }

    let rest = if let Some(prefix) = trimmed.get(..8) {
        if !prefix.eq_ignore_ascii_case("https://") {
            return Err(TypedError::new(
                TypedErrorCode::InvalidExternalUrl,
                "External URL must use the https:// scheme",
            ));
        }
        trimmed.get(8..).unwrap_or("")
    } else {
        return Err(TypedError::new(
            TypedErrorCode::InvalidExternalUrl,
            "External URL must use the https:// scheme",
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']'))
    {
        return Err(TypedError::new(
            TypedErrorCode::InvalidExternalUrl,
            "External URL contains an invalid or empty hostname",
        ));
    }

    Ok(format!("https://{rest}"))
}

pub trait ExternalUrlOpener: Send + Sync {
    fn open_validated(&self, raw_url: &str) -> Result<(), TypedError>;
}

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
        let spawn_res = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &validated])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        #[cfg(target_os = "macos")]
        let spawn_res = Command::new("open")
            .arg(&validated)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        #[cfg(all(unix, not(target_os = "macos")))]
        let spawn_res = Command::new("xdg-open")
            .arg(&validated)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        spawn_res.map(|_child| ()).map_err(|err| {
            TypedError::new(
                TypedErrorCode::BrowserOpenFailed,
                format!("Failed to launch system browser: {err}"),
            )
        })
    }
}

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
