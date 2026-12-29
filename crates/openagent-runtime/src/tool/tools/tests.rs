use super::*;
use serde_json::{Value, json};

#[test]
fn builtin_tools_and_definitions_stay_in_sync() {
    let infos = builtin_tools();
    let defs = tool_definitions_json();
    let Some(arr) = defs.as_array() else {
        assert!(
            defs.is_array(),
            "tool_definitions_json must return an array"
        );
        return;
    };

    assert_eq!(infos.len(), arr.len());
    for (info, def) in infos.iter().zip(arr.iter()) {
        let def_name = def
            .get("function")
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str);
        assert_eq!(def_name, Some(info.name.as_str()));
        assert_eq!(info.read_only, is_read_only_tool(&info.name));
    }

    let spawn_params = arr
        .iter()
        .find(|d| {
            d.get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                == Some("spawn_subagent")
        })
        .and_then(|d| d.get("function"))
        .and_then(|f| f.get("parameters"));
    let mode_schema = spawn_params
        .and_then(|p| p.get("properties"))
        .and_then(|p| p.get("mode"));
    assert_eq!(
        mode_schema
            .and_then(|m| m.get("type"))
            .and_then(Value::as_str),
        Some("string")
    );
    assert_eq!(
        mode_schema.and_then(|m| m.get("enum")),
        Some(&json!(["read_only", "write"]))
    );
    let required = spawn_params
        .and_then(|p| p.get("required"))
        .and_then(Value::as_array);
    assert!(required.is_some_and(|req| {
        !req.iter().any(|v| v.as_str() == Some("mode"))
            && req.iter().any(|v| v.as_str() == Some("role"))
            && req.iter().any(|v| v.as_str() == Some("task"))
    }));
}

#[test]
fn read_only_bash_guard_allows_inspection_commands() {
    let allowed = [
        "",
        "ls -la",
        "dir",
        "cat crates/openagent-runtime/src/tools.rs",
        "head -n 20 Cargo.toml",
        "tail -n 20 Cargo.toml",
        "Get-Content Cargo.toml",
        "rg \"spawn_subagent\" crates/",
        "rg \"a > b\" crates/",
        "rg \"git commit\" crates/",
        "grep -rn \"fn main\" apps/",
        "find . -name '*.rs'",
        "sed -n '1,40p' Cargo.toml",
        "git status",
        "git diff --stat",
        "git log -n 10 --oneline",
        "git branch",
        "git worktree list",
        "git -C /repo status",
        "cargo check",
        "cargo test --workspace",
        "cargo fmt --check",
        "rg foo crates/ 2>/dev/null",
        "cargo check 2>&1",
        "git status 1>&2",
        "ls >/dev/null",
        "echo ok >> /dev/null",
        "echo ok >nul",
        "echo ok >$null",
        "cat Cargo.toml | grep openagent",
        "git log -n 5 --oneline 2>&1 | head -n 5",
    ];
    for cmd in allowed {
        assert!(
            !is_likely_mutating_bash_command(cmd),
            "expected read-only command to be allowed: {cmd}"
        );
    }
}

#[test]
fn read_only_bash_guard_blocks_mutating_commands() {
    let blocked = [
        "echo hi > out.txt",
        "echo hi >> out.txt",
        "cat a.txt > b.txt",
        "echo hi &> out.txt",
        "echo hi >/dev/null/extra",
        "rm -rf target/tmp",
        "/usr/bin/rm foo.txt",
        "FOO=bar env cp a.txt b.txt",
        "mv a.txt b.txt",
        "cp a.txt b.txt",
        "mkdir new_dir",
        "touch foo.rs",
        "chmod +x script.sh",
        "chown user:group file",
        "cat a.txt | tee b.txt",
        "sed -i 's/a/b/' file.rs",
        "sed --in-place 's/a/b/' file.rs",
        "perl -pi -e 's/a/b/' file.rs",
        "find . -name '*.tmp' -delete",
        "git commit -m 'msg'",
        "git -C /repo commit -m 'msg'",
        "git push origin main",
        "git checkout -- .",
        "git reset --hard",
        "git apply patch.diff",
        "git stash",
        "git worktree add ../wt",
        "git branch -D old",
        "git tag v1.0",
        "cargo fix --allow-dirty",
        "cargo fmt",
        "npm install lodash",
        "Set-Content foo.txt 'hi'",
        "Out-File foo.txt",
        "Remove-Item foo.txt",
        "New-Item foo.txt",
        "powershell -NoProfile -Command \"[System.IO.File]::WriteAllText('a.txt','b')\"",
        "bash -lc \"rm -f temp.txt\"",
        "git status && rm foo.txt",
        "node -e \"require('fs').writeFileSync('a','b')\"",
    ];
    for cmd in blocked {
        assert!(
            is_likely_mutating_bash_command(cmd),
            "expected mutating command to be blocked: {cmd}"
        );
    }
}

#[test]
fn mcp_long_tool_name_fits_within_64_chars() {
    use openagent_protocol::{McpConnectionState, McpServerStatus, McpToolInfo};
    let status = McpServerStatus {
        id: "very_long_server_identifier_for_mcp_integration".to_owned(),
        name: "Long MCP Server".to_owned(),
        status: "connected".to_owned(),
        state: McpConnectionState::Connected,
        latency_ms: None,
        server_version: None,
        protocol_version: None,
        plugin_id: None,
        error: None,
        tools: vec![McpToolInfo {
            name: "execute_complex_repository_wide_static_analysis_query".to_owned(),
            description: "Analyze repo".to_owned(),
            input_schema: serde_json::json!({ "type": "object", "properties": {} }),
        }],
    };
    let (_, resolved) = build_extension_tool_definitions(&[status], false);
    assert_eq!(resolved.len(), 1);
    assert!(
        resolved[0].fn_name.len() <= 64,
        "expected MCP tool alias <= 64 chars, got {} chars: {}",
        resolved[0].fn_name.len(),
        resolved[0].fn_name
    );
}

#[test]
fn min10_evaluate_mcp_permission_rejects_blanket_wildcards() {
    use openagent_protocol::{
        McpServerConfig, McpTransportKind, PermissionMode, ToolApprovalDefault,
    };
    use std::collections::BTreeSet;
    let server = McpServerConfig {
        id: "srv".to_owned(),
        name: "Srv".to_owned(),
        transport: McpTransportKind::Stdio,
        command: String::new(),
        args: Vec::new(),
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms: 5_000,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    };
    let empty_session = BTreeSet::new();
    for rule in ["*", "mcp__*"] {
        let decision = evaluate_mcp_permission(
            PermissionMode::Ask,
            false,
            &server,
            "write_file",
            "mcp__srv__write_file",
            None,
            &empty_session,
            &[rule.to_owned()],
        );
        assert_eq!(
            decision,
            ToolPolicy::Ask,
            "MIN-10: blanket wildcard rule `{rule}` must return Ask"
        );
    }
    let scoped = evaluate_mcp_permission(
        PermissionMode::Ask,
        false,
        &server,
        "read_file",
        "mcp__srv__read_file",
        None,
        &empty_session,
        &["mcp__srv:*".to_owned()],
    );
    assert_eq!(
        scoped,
        ToolPolicy::Allow,
        "scoped server rule stays allowed"
    );
}
