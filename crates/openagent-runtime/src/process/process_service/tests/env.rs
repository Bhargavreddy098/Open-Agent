use super::super::{ProcessError, ProcessService, build_env};
use super::{
    baseline_env_names, cleanup, echo_program, env_dump_program, has_env_entry, has_env_name,
    parent_canary, policy_for, request, test_dir,
};
use openagent_protocol::policy::{EnvPolicy, HostExecution, SandboxRequirement};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

#[test]
fn build_env_excludes_canary_and_honors_allowlist() {
    let mut parent = BTreeMap::new();
    parent.insert("PATH".to_owned(), "/usr/bin".to_owned());
    parent.insert("CANARY_SECRET".to_owned(), "top-secret".to_owned());

    let policy = EnvPolicy::new(["PATH"]);
    let env = build_env(&policy, &parent);
    assert_eq!(env.len(), 1);
    assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
    assert!(!env.contains_key("CANARY_SECRET"));

    let empty = build_env(&EnvPolicy::empty(), &parent);
    assert!(empty.is_empty());

    let missing = build_env(&EnvPolicy::new(["NOT_PRESENT"]), &parent);
    assert!(missing.is_empty());

    let explicit_canary = build_env(&EnvPolicy::new(["CANARY_SECRET"]), &parent);
    assert_eq!(
        explicit_canary.get("CANARY_SECRET").map(String::as_str),
        Some("top-secret")
    );

    let mut case_parent = BTreeMap::new();
    case_parent.insert("Path".to_owned(), "C:\\Windows".to_owned());
    let case_env = build_env(&EnvPolicy::new(["PATH"]), &case_parent);
    if cfg!(windows) {
        assert_eq!(
            case_env.get("PATH").map(String::as_str),
            Some("C:\\Windows"),
            "Windows env name matching must be case-insensitive"
        );
    } else {
        assert!(
            case_env.is_empty(),
            "non-Windows env name matching must be exact"
        );
    }
}

#[test]
fn extra_env_is_passed_and_non_allowlisted_parent_canary_is_absent() -> Result<(), String> {
    let dir = test_dir("extra-env")?;
    let (canary_name, canary_value) = parent_canary()?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 65_536);
    req.extra_env
        .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert_eq!(outcome.exit_code, Some(0));
    assert!(
        has_env_entry(&outcome.stdout, "FREEHAND_SESSION", "marker-value"),
        "extra_env must reach the child; stdout was: {}",
        outcome.stdout
    );
    assert!(
        !has_env_name(&outcome.stdout, &canary_name),
        "non-allowlisted parent variable {canary_name} must not be inherited; stdout was: {}",
        outcome.stdout
    );
    assert!(
        !has_env_entry(&outcome.stdout, &canary_name, &canary_value),
        "the parent canary value must never appear under its own name"
    );
    Ok(())
}

#[test]
fn extra_env_overrides_allowlisted_parent_variable() -> Result<(), String> {
    let dir = test_dir("extra-env-override")?;
    let (canary_name, canary_value) = parent_canary()?;
    let mut env_names: Vec<&str> = baseline_env_names();
    env_names.push(canary_name.as_str());
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &env_names,
    )?;
    let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 65_536);
    req.extra_env
        .insert(canary_name.clone(), "override-marker-value".to_owned());
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert_eq!(outcome.exit_code, Some(0));
    assert!(
        has_env_entry(&outcome.stdout, &canary_name, "override-marker-value"),
        "extra_env override must reach the child; stdout was: {}",
        outcome.stdout
    );
    assert!(
        !has_env_entry(&outcome.stdout, &canary_name, &canary_value),
        "extra_env must override the allowlisted parent value of {canary_name}; stdout was: {}",
        outcome.stdout
    );
    Ok(())
}

#[test]
fn extra_env_does_not_bypass_request_validation() -> Result<(), String> {
    let dir = test_dir("extra-env-validation")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let service = ProcessService::new();

    let mut relative_req = request(
        echo_program("nope"),
        Path::new("relative/workdir"),
        Duration::from_secs(5),
        4096,
    );
    relative_req
        .extra_env
        .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
    match service.run(&relative_req, &policy, None) {
        Err(ProcessError::InvalidRequest { .. }) => {}
        other => {
            cleanup(&dir);
            return Err(format!("expected InvalidRequest, got {other:?}"));
        }
    }

    let mut empty_req = request(echo_program("nope"), &dir, Duration::from_secs(5), 4096);
    empty_req.program = String::new();
    empty_req
        .extra_env
        .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
    let result = service.run(&empty_req, &policy, None);
    cleanup(&dir);
    match result {
        Err(ProcessError::InvalidRequest { .. }) => Ok(()),
        other => Err(format!("expected InvalidRequest, got {other:?}")),
    }
}
