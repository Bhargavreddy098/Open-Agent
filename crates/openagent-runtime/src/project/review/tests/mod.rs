mod apply_and_revert;
mod parsing;

use super::*;
use std::error::Error;
use std::fmt::Write as _;

pub(super) type TestResult = Result<(), Box<dyn Error>>;

pub(super) fn test_error(message: &str) -> Box<dyn Error> {
    Box::new(std::io::Error::other(message.to_owned()))
}

pub(super) fn agent_origin() -> ChangeOrigin {
    ChangeOrigin::AgentTool {
        run_id: "run-1".to_owned(),
        tool_call_id: "call-1".to_owned(),
    }
}

pub(super) fn modified_change(path: &str, base: &[u8], observed: &[u8]) -> FileChange {
    FileChange::from_bytes(
        path,
        FileChangeKind::Modified,
        Some(base),
        Some(observed),
        agent_origin(),
    )
}
