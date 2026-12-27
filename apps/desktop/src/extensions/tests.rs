use super::{hooks_for_workspace_trust, skills_for_workspace_trust};
use openagent_protocol::{HookConfig, HookId, HookTrigger, SkillInfo, SkillMode};
use std::collections::BTreeMap;

fn skill(id: &str, scope: &str) -> SkillInfo {
    SkillInfo {
        id: id.to_owned(),
        name: id.to_owned(),
        description: String::new(),
        scope: scope.to_owned(),
        path: String::new(),
        enabled: true,
        active: false,
        mode: SkillMode::Auto,
        plugin_id: None,
        license: None,
        compatibility: None,
        metadata: BTreeMap::new(),
        allowed_tools: Vec::new(),
        has_scripts: false,
        has_references: false,
        has_assets: false,
    }
}

fn hook(id: &str) -> HookConfig {
    HookConfig {
        id: HookId::new(id.to_owned()),
        name: id.to_owned(),
        trigger: HookTrigger::PostToolUse,
        matcher: String::new(),
        command: "echo test".to_owned(),
        enabled: true,
        plugin_id: None,
    }
}

#[test]
fn untrusted_workspace_drops_workspace_skills_and_keeps_global() {
    let input = vec![
        skill("ws", "workspace"),
        skill("global", "global"),
        skill("plugin", "plugin"),
    ];
    let kept = skills_for_workspace_trust(input, false);
    let ids: Vec<&str> = kept.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["global", "plugin"]);
}

#[test]
fn untrusted_workspace_drops_all_hooks() {
    let input = vec![hook("hook-1"), hook("hook-2")];
    let kept = hooks_for_workspace_trust(input, false);
    assert_eq!(kept, Vec::<HookConfig>::new());
}

#[test]
fn trusted_workspace_keeps_skills_and_hooks_unchanged() {
    let skills = vec![
        skill("ws", "workspace"),
        skill("global", "global"),
        skill("plugin", "plugin"),
    ];
    let kept_skills = skills_for_workspace_trust(skills.clone(), true);
    assert_eq!(kept_skills, skills);

    let hooks = vec![hook("hook-1"), hook("hook-2")];
    let kept_hooks = hooks_for_workspace_trust(hooks.clone(), true);
    assert_eq!(kept_hooks, hooks);
}
