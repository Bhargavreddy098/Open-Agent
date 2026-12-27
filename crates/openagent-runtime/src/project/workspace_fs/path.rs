use super::FsError;

fn is_reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .to_ascii_uppercase();
    let stem = stem.trim_end_matches(' ');
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = stem.as_bytes();
    if bytes.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) {
        return matches!(bytes[3], b'1'..=b'9');
    }
    false
}

fn validate_component(component: &str) -> Result<(), FsError> {
    if component.is_empty() || component == "." || component == ".." {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} is not allowed"
        )));
    }
    if component.contains('\0') {
        return Err(FsError::InvalidPath("path contains a NUL byte".to_owned()));
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} ends with a dot or space"
        )));
    }
    if component.contains(':') {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} contains ':' (drive or alternate data stream)"
        )));
    }
    if component
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} contains a Windows-invalid character"
        )));
    }
    if is_reserved_device_name(component) {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} is a reserved device name"
        )));
    }
    Ok(())
}

/// Validates a workspace-relative path and returns its components.
///
/// Both `/` and `\` are treated as separators on every platform so a path
/// accepted on Unix cannot smuggle a traversal onto Windows.
///
/// # Errors
///
/// Returns [`FsError::InvalidPath`] when the path is empty, absolute, rooted,
/// drive-prefixed, contains a `.`/`..`/empty component, a NUL byte, a Windows
/// invalid character, an alternate-data-stream colon, a trailing dot or space,
/// or a reserved device name.
pub fn validate_relative(path: &str) -> Result<Vec<String>, FsError> {
    if path.is_empty() {
        return Err(FsError::InvalidPath("path is empty".to_owned()));
    }
    if path.contains('\0') {
        return Err(FsError::InvalidPath("path contains a NUL byte".to_owned()));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(FsError::InvalidPath(format!(
            "path {path:?} is rooted or UNC"
        )));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Err(FsError::InvalidPath(format!(
            "path {path:?} has a drive prefix"
        )));
    }
    let mut components = Vec::new();
    for component in path.split(['/', '\\']) {
        validate_component(component)?;
        components.push(component.to_owned());
    }
    Ok(components)
}

pub(super) fn join_components(components: &[String]) -> String {
    components.join("/")
}
