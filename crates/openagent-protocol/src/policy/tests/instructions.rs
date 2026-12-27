use super::{JsonExt, sample_bundle, sample_instruction};
use crate::policy::*;
use serde_json::Value;

#[test]
fn instruction_bundle_hash_is_deterministic() {
    let skills_a = vec![
        PinnedSkill::new("rust-pro", "aaaa"),
        PinnedSkill::new("alpha", "bbbb"),
    ];
    let skills_b = vec![
        PinnedSkill::new("alpha", "bbbb"),
        PinnedSkill::new("rust-pro", "aaaa"),
    ];
    let bundle = sample_bundle("System prompt.", TrustLevel::Trusted, skills_a);
    let reordered = sample_bundle("System prompt.", TrustLevel::Trusted, skills_b);

    assert_eq!(bundle.content_hash(), reordered.content_hash());
    assert_eq!(bundle.pinned_skills(), reordered.pinned_skills());
    assert_eq!(bundle.content_hash().len(), 64);
    assert!(
        bundle
            .content_hash()
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    assert_eq!(bundle.bundle_id(), "bundle-1");
    assert_eq!(bundle.version(), 3);
    assert_eq!(bundle.system_prompt(), "System prompt.");
    assert_eq!(bundle.global_memory(), "Global memory.");
    assert_eq!(bundle.policy_summary(), "Sandbox required; network denied.");
    assert_eq!(bundle.workspace_instructions().len(), 1);
    assert_eq!(bundle.pinned_skills()[0].name, "alpha");
}

#[test]
fn instruction_bundle_hash_changes_with_any_field() {
    let skills = || vec![PinnedSkill::new("rust-pro", "aaaa")];
    let base = sample_bundle("System prompt.", TrustLevel::Trusted, skills());
    let other_prompt = sample_bundle("System prompt!", TrustLevel::Trusted, skills());
    let other_trust = sample_bundle("System prompt.", TrustLevel::Untrusted, skills());
    let other_skill = sample_bundle(
        "System prompt.",
        TrustLevel::Trusted,
        vec![PinnedSkill::new("rust-pro", "bbbb")],
    );
    let other_version = InstructionBundle::new(
        "bundle-1",
        4,
        "System prompt.",
        "Global memory.",
        vec![sample_instruction(TrustLevel::Trusted)],
        skills(),
        "Sandbox required; network denied.",
    );
    let other_id = InstructionBundle::new(
        "bundle-2",
        3,
        "System prompt.",
        "Global memory.",
        vec![sample_instruction(TrustLevel::Trusted)],
        skills(),
        "Sandbox required; network denied.",
    );
    let other_summary = InstructionBundle::new(
        "bundle-1",
        3,
        "System prompt.",
        "Global memory.",
        vec![sample_instruction(TrustLevel::Trusted)],
        skills(),
        "Host execution allowed.",
    );
    let other_memory = InstructionBundle::new(
        "bundle-1",
        3,
        "System prompt.",
        "Other memory.",
        vec![sample_instruction(TrustLevel::Trusted)],
        skills(),
        "Sandbox required; network denied.",
    );
    let other_instructions = InstructionBundle::new(
        "bundle-1",
        3,
        "System prompt.",
        "Global memory.",
        Vec::new(),
        skills(),
        "Sandbox required; network denied.",
    );
    for other in [
        &other_prompt,
        &other_trust,
        &other_skill,
        &other_version,
        &other_id,
        &other_summary,
        &other_memory,
        &other_instructions,
    ] {
        assert_ne!(base.content_hash(), other.content_hash());
    }
}

#[test]
fn instruction_bundle_serde_round_trips_and_rejects_tampering() -> Result<(), String> {
    let bundle = sample_bundle(
        "System prompt.",
        TrustLevel::Untrusted,
        vec![PinnedSkill::new("rust-pro", "aaaa")],
    );
    assert!(!bundle.workspace_instructions()[0].is_trusted_authority());
    assert_eq!(
        bundle.workspace_instructions()[0].trust_label(),
        "untrusted workspace guidance"
    );
    let trusted = sample_bundle("System prompt.", TrustLevel::Trusted, Vec::new());
    assert!(trusted.workspace_instructions()[0].is_trusted_authority());
    assert_eq!(
        trusted.workspace_instructions()[0].trust_label(),
        "trusted workspace instructions"
    );

    let encoded = serde_json::to_string(&bundle).json_err()?;
    let decoded: InstructionBundle = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, bundle);

    let mut tampered: Value = serde_json::from_str(&encoded).json_err()?;
    tampered["systemPrompt"] = Value::String("Injected system prompt.".to_owned());
    let tampered_text = serde_json::to_string(&tampered).json_err()?;
    assert!(serde_json::from_str::<InstructionBundle>(&tampered_text).is_err());

    let mut wrong_hash: Value = serde_json::from_str(&encoded).json_err()?;
    wrong_hash["contentHash"] = Value::String("0".repeat(64));
    let wrong_hash_text = serde_json::to_string(&wrong_hash).json_err()?;
    assert!(serde_json::from_str::<InstructionBundle>(&wrong_hash_text).is_err());
    Ok(())
}

#[test]
fn workspace_instructions_round_trip_and_label_trust() -> Result<(), String> {
    let instruction = sample_instruction(TrustLevel::Untrusted);
    assert_eq!(instruction.content(), "Follow repository conventions.");
    assert_eq!(instruction.trust(), TrustLevel::Untrusted);
    assert_eq!(instruction.origin().label(), "fileContent");
    assert!(!instruction.is_trusted_authority());
    let encoded = serde_json::to_string(&instruction).json_err()?;
    let decoded: WorkspaceInstructions = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, instruction);
    Ok(())
}

#[test]
fn content_origin_trust_classification() -> Result<(), String> {
    let cases: Vec<(ContentOrigin, bool, &str)> = vec![
        (ContentOrigin::User, true, "user"),
        (
            ContentOrigin::AgentTool {
                run_id: "run-1".to_owned(),
                tool_call_id: "call-1".to_owned(),
            },
            false,
            "agentTool",
        ),
        (
            ContentOrigin::Subagent {
                run_id: "run-2".to_owned(),
            },
            false,
            "subagent",
        ),
        (ContentOrigin::External, false, "external"),
        (ContentOrigin::Git, false, "git"),
        (
            ContentOrigin::McpResource {
                server_id: "github".to_owned(),
                uri: "repo://issue/1".to_owned(),
            },
            false,
            "mcpResource",
        ),
        (
            ContentOrigin::FileContent {
                path: "src/main.rs".to_owned(),
            },
            false,
            "fileContent",
        ),
    ];
    for (origin, trusted, label) in &cases {
        assert_eq!(origin.is_trusted_authority(), *trusted);
        assert_eq!(origin.label(), *label);
        assert!(origin.canonical_label().starts_with(*label));
        let encoded = serde_json::to_string(origin).json_err()?;
        let decoded: ContentOrigin = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(&decoded, origin);
    }
    assert_ne!(
        ContentOrigin::AgentTool {
            run_id: "run-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
        }
        .canonical_label(),
        ContentOrigin::AgentTool {
            run_id: "run-1".to_owned(),
            tool_call_id: "call-2".to_owned(),
        }
        .canonical_label()
    );
    Ok(())
}
