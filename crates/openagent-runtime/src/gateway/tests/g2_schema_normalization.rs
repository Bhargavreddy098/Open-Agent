//! Task 4.6.3 (`G2`, `GRA-1`, `GRA-5`, `GRA-7`): provider-aware MCP JSON Schema
//! normalization, bounded local `$ref` expansion, fail-closed keyword checks,
//! and alias-map identity preservation across all four `ApiKind`s.

use super::target_for;
use crate::gateway::alias::{ToolAliasMap, is_valid_wire_name};
use crate::gateway::{CompileError, CompileOptions, ProviderAdapter};
use openagent_protocol::messages::ApiKind;
use serde_json::{Value, json};

const ALL_APIS: [ApiKind; 4] = [
    ApiKind::OpenAiChatCompletions,
    ApiKind::OpenAiResponses,
    ApiKind::AnthropicMessages,
    ApiKind::GeminiGenerateContent,
];

fn tool_with_schema(name: &str, schema: &Value) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": "fixture tool",
            "parameters": schema
        }
    })
}

fn extracted_schema(api_kind: ApiKind, body: &Value, supports_json_schema: bool) -> &Value {
    match api_kind {
        ApiKind::OpenAiChatCompletions => body
            .pointer("/tools/0/function/parameters")
            .unwrap_or(&Value::Null),
        ApiKind::OpenAiResponses => body.pointer("/tools/0/parameters").unwrap_or(&Value::Null),
        ApiKind::AnthropicMessages => body
            .pointer("/tools/0/input_schema")
            .unwrap_or(&Value::Null),
        ApiKind::GeminiGenerateContent if supports_json_schema => body
            .pointer("/tools/0/functionDeclarations/0/parametersJsonSchema")
            .unwrap_or(&Value::Null),
        ApiKind::GeminiGenerateContent => body
            .pointer("/tools/0/functionDeclarations/0/parameters")
            .unwrap_or(&Value::Null),
    }
}

fn nested_object_schema(depth: usize) -> Value {
    let mut node = json!({ "type": "string" });
    for _ in 0..depth {
        node = json!({
            "type": "object",
            "properties": { "a": node }
        });
    }
    node
}

fn wide_schema(prop_count: usize) -> Value {
    let mut props = serde_json::Map::new();
    for i in 0..prop_count {
        props.insert(format!("p{i}"), json!({ "type": "string" }));
    }
    json!({ "type": "object", "properties": props })
}

#[test]
fn g2_schema_expands_local_defs_and_rejects_cycles_remote_refs_and_oversized_schemas()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Diamond DAG local $defs/$ref expands cleanly and strips $defs across all 4 APIs.
    let diamond = json!({
        "type": "object",
        "$defs": {
            "Leaf": { "type": "string", "minLength": 1 }
        },
        "properties": {
            "left": { "$ref": "#/$defs/Leaf" },
            "right": { "$ref": "#/$defs/Leaf" }
        },
        "required": ["left"]
    });
    let defs_legacy = json!({
        "type": "object",
        "definitions": {
            "Item": { "type": "integer", "minimum": 0 }
        },
        "properties": {
            "items": { "type": "array", "items": { "$ref": "#/definitions/Item" } }
        }
    });
    for api_kind in ALL_APIS {
        let target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
        for schema in [&diamond, &defs_legacy] {
            let opts = CompileOptions {
                tools: vec![tool_with_schema("mcp__srv__diamond", schema)],
                ..Default::default()
            };
            let compiled = ProviderAdapter::for_api_kind(api_kind)
                .compile_checked(&target, &[], &opts, None)
                .map_err(|err| {
                    format!("{api_kind:?} should expand valid local $ref DAG: {err:?}")
                })?;
            let wire_schema = extracted_schema(api_kind, &compiled.body, false);
            assert!(
                wire_schema.get("$defs").is_none() && wire_schema.get("definitions").is_none(),
                "{api_kind:?} must strip resolved $defs/definitions: {wire_schema}"
            );
            let serialized = wire_schema.to_string();
            assert!(
                !serialized.contains("$ref"),
                "{api_kind:?} must expand all local $ref entries: {wire_schema}"
            );
        }
    }

    // 2. Depth 32 succeeds; depth 33 is rejected on all 4 APIs.
    let ok_depth = nested_object_schema(32);
    let bad_depth = nested_object_schema(33);
    for api_kind in ALL_APIS {
        let target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
        let ok_opts = CompileOptions {
            tools: vec![tool_with_schema("depth_ok", &ok_depth)],
            ..Default::default()
        };
        assert!(
            ProviderAdapter::for_api_kind(api_kind)
                .compile_checked(&target, &[], &ok_opts, None)
                .is_ok(),
            "{api_kind:?} must allow schema depth 32"
        );
        let bad_opts = CompileOptions {
            tools: vec![tool_with_schema("depth_bad", &bad_depth)],
            ..Default::default()
        };
        assert!(
            matches!(
                ProviderAdapter::for_api_kind(api_kind).compile_checked(
                    &target,
                    &[],
                    &bad_opts,
                    None
                ),
                Err(CompileError::UnsupportedSchema { .. })
            ),
            "{api_kind:?} must reject schema depth 33"
        );
    }

    // 3. Reject remote $ref, local cycles, node count > 512, and post-expansion > 64 KiB.
    let remote_https = json!({
        "type": "object",
        "properties": { "x": { "$ref": "https://evil.example/schema.json" } }
    });
    let remote_file = json!({
        "type": "object",
        "properties": { "x": { "$ref": "file:///etc/passwd" } }
    });
    let local_cycle = json!({
        "type": "object",
        "$defs": {
            "Node": {
                "type": "object",
                "properties": { "next": { "$ref": "#/$defs/Node" } }
            }
        },
        "properties": { "root": { "$ref": "#/$defs/Node" } }
    });
    let too_many_nodes = wide_schema(520);
    // Small source schema (~1.2 KiB) whose bounded DAG expansion stays under 512 nodes
    // but blows past 64 KiB serialized bytes!
    let big_desc = "x".repeat(4_000);
    let mut bomb_props = serde_json::Map::new();
    for i in 0..20 {
        bomb_props.insert(format!("f{i}"), json!({ "$ref": "#/$defs/Blob" }));
    }
    let post_expand_oversized = json!({
        "type": "object",
        "$defs": {
            "Blob": { "type": "string", "description": big_desc }
        },
        "properties": bomb_props
    });
    for (label, bad_schema) in [
        ("remote_https", remote_https),
        ("remote_file", remote_file),
        ("local_cycle", local_cycle),
        ("too_many_nodes", too_many_nodes),
        ("post_expand_oversized", post_expand_oversized),
    ] {
        for api_kind in ALL_APIS {
            let target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
            let opts = CompileOptions {
                tools: vec![tool_with_schema("bad_mcp", &bad_schema)],
                ..Default::default()
            };
            let res =
                ProviderAdapter::for_api_kind(api_kind).compile_checked(&target, &[], &opts, None);
            assert!(
                matches!(res, Err(CompileError::UnsupportedSchema { .. })),
                "{api_kind:?} must reject {label} with UnsupportedSchema, got {res:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn g2_schema_never_silently_strips_unsupported_keywords_across_all_four_apikinds()
-> Result<(), Box<dyn std::error::Error>> {
    let github_fixture: Value =
        serde_json::from_str(include_str!("schema_fixtures/github_create_issue.json"))
            .unwrap_or(Value::Null);
    let fs_fixture: Value =
        serde_json::from_str(include_str!("schema_fixtures/filesystem_search.json"))
            .unwrap_or(Value::Null);
    let sql_fixture: Value =
        serde_json::from_str(include_str!("schema_fixtures/sql_query.json")).unwrap_or(Value::Null);
    let search_fixture: Value =
        serde_json::from_str(include_str!("schema_fixtures/search_code.json"))
            .unwrap_or(Value::Null);

    // Non-Gemini JSON Schema APIs preserve constraints (including additionalProperties,
    // pattern, oneOf, allOf, const, exclusiveMinimum). OpenAI strict: true is validated
    // strictly (IMP-19), so this non-strict fixture must not falsely claim strict: true.
    for api_kind in [
        ApiKind::OpenAiChatCompletions,
        ApiKind::OpenAiResponses,
        ApiKind::AnthropicMessages,
        ApiKind::GeminiGenerateContent,
    ] {
        let mut target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
        if api_kind == ApiKind::GeminiGenerateContent {
            target.capabilities.supports_parameters_json_schema = true;
        }
        let tool = tool_with_schema("mcp__search__code", &search_fixture);
        let opts = CompileOptions {
            tools: vec![tool],
            ..Default::default()
        };
        let compiled = ProviderAdapter::for_api_kind(api_kind)
            .compile_checked(&target, &[], &opts, None)
            .map_err(|err| format!("{api_kind:?} json-schema compile failed: {err:?}"))?;
        let ws = extracted_schema(api_kind, &compiled.body, true);
        assert_eq!(
            ws.pointer("/properties/path_filter/pattern")
                .and_then(Value::as_str),
            Some("^[a-zA-Z0-9_./-]+$"),
            "{api_kind:?} must not strip pattern constraint"
        );
        assert!(
            ws.pointer("/properties/scope/oneOf").is_some(),
            "{api_kind:?} must not strip oneOf"
        );
        assert!(
            ws.pointer("/properties/constraints/allOf").is_some(),
            "{api_kind:?} must not strip allOf"
        );
    }

    // Gemini OpenAPI 3.0 mode fails closed on lossy fixtures without silently stripping.
    let gemini_openapi = target_for(
        "p1",
        ApiKind::GeminiGenerateContent,
        "https://example.invalid/v1",
        "gemini-2.5-flash",
    );
    for (name, fixture) in [
        ("github", &github_fixture),
        ("sql", &sql_fixture),
        ("search", &search_fixture),
    ] {
        let opts = CompileOptions {
            tools: vec![tool_with_schema(name, fixture)],
            ..Default::default()
        };
        let res = ProviderAdapter::GeminiGenerateContent.compile_checked(
            &gemini_openapi,
            &[],
            &opts,
            None,
        );
        assert!(
            matches!(res, Err(CompileError::UnsupportedSchema { .. })),
            "Gemini OpenAPI mode must reject lossy fixture `{name}`, got {res:?}"
        );
    }

    // Filesystem fixture uses definitions/$ref + anyOf + type:[integer,null] — all lossless on Gemini!
    let fs_opts = CompileOptions {
        tools: vec![tool_with_schema("mcp__fs__search", &fs_fixture)],
        ..Default::default()
    };
    let fs_compiled = ProviderAdapter::GeminiGenerateContent
        .compile_checked(&gemini_openapi, &[], &fs_opts, None)
        .map_err(|err| format!("Gemini should expand lossless fs fixture: {err:?}"))?;
    let fs_wire = extracted_schema(ApiKind::GeminiGenerateContent, &fs_compiled.body, false);
    assert_eq!(fs_wire["type"], "OBJECT");
    assert_eq!(
        fs_wire.pointer("/properties/max_depth/nullable"),
        Some(&json!(true))
    );
    assert!(fs_wire.get("definitions").is_none());

    // Boolean sub-schema fails closed across all 4 APIs (and Gemini JSON Schema mode).
    let bool_prop_schema = json!({
        "type": "object",
        "properties": { "flag": true }
    });
    for api_kind in ALL_APIS {
        let target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
        let opts = CompileOptions {
            tools: vec![tool_with_schema("bool_sub", &bool_prop_schema)],
            ..Default::default()
        };
        let res =
            ProviderAdapter::for_api_kind(api_kind).compile_checked(&target, &[], &opts, None);
        assert!(
            matches!(res, Err(CompileError::UnsupportedSchema { .. })),
            "{api_kind:?} must fail closed on boolean sub-schema, got {res:?}"
        );
    }

    // `pattern` constraint fails closed in pre-approval argument validation (no regex crate).
    let pattern_res = crate::gateway::schema::validate_args_against_schema(
        "mcp__search__code",
        &search_fixture,
        &json!({ "query": "foo", "path_filter": "src/main.rs" }),
    );
    assert!(
        matches!(
            pattern_res,
            Err(crate::gateway::schema::SchemaValidationError::UnsupportedConstraint {
                ref keyword,
                ..
            }) if keyword == "pattern"
        ),
        "expected fail-closed UnsupportedConstraint for pattern, got {pattern_res:?}"
    );
    Ok(())
}

#[test]
fn g2_alias_map_identity_preserved_across_normalization_and_dispatch()
-> Result<(), Box<dyn std::error::Error>> {
    let long_name = format!(
        "mcp__github_prod__{}",
        "create_issue_with_labels_".repeat(4)
    );
    assert!(long_name.len() > 64);
    let github_fixture: Value =
        serde_json::from_str(include_str!("schema_fixtures/github_create_issue.json"))
            .unwrap_or(Value::Null);
    let tools = vec![tool_with_schema(&long_name, &github_fixture)];
    let expected_map = ToolAliasMap::build_from_tools_and_history(&tools, &[]);
    let expected_wire = expected_map.to_wire(&long_name).to_owned();
    assert!(is_valid_wire_name(&expected_wire));
    assert_ne!(expected_wire, long_name);

    for api_kind in ALL_APIS {
        let mut target = target_for("p1", api_kind, "https://example.invalid/v1", "test-model");
        if api_kind == ApiKind::GeminiGenerateContent {
            target.capabilities.supports_parameters_json_schema = true;
        }
        let opts = CompileOptions {
            tools: tools.clone(),
            ..Default::default()
        };
        let compiled = ProviderAdapter::for_api_kind(api_kind)
            .compile_checked(&target, &[], &opts, Some(&expected_map))
            .map_err(|err| format!("{api_kind:?} compile failed: {err:?}"))?;
        let wire_name = match api_kind {
            ApiKind::OpenAiChatCompletions => compiled
                .body
                .pointer("/tools/0/function/name")
                .and_then(Value::as_str),
            ApiKind::OpenAiResponses | ApiKind::AnthropicMessages => compiled
                .body
                .pointer("/tools/0/name")
                .and_then(Value::as_str),
            ApiKind::GeminiGenerateContent => compiled
                .body
                .pointer("/tools/0/functionDeclarations/0/name")
                .and_then(Value::as_str),
        };
        assert_eq!(wire_name, Some(expected_wire.as_str()));
        assert_eq!(
            compiled.aliases.resolve_wire_strict(&expected_wire).ok(),
            Some(long_name.as_str()),
            "{api_kind:?} must preserve ToolAliasMap reverse identity after schema normalization"
        );
        let ws = extracted_schema(api_kind, &compiled.body, true);
        assert!(ws.get("$defs").is_none());
        assert!(!ws.to_string().contains("$ref"));
    }
    Ok(())
}

#[test]
fn imp19_openai_strict_mode_rejects_non_compliant_schemas_and_accepts_valid_ones() {
    use crate::gateway::ResponseFormat;

    let valid_strict = json!({
        "type": "object",
        "properties": {
            "query": { "type": "string" },
            "limit": { "type": ["integer", "null"] },
            "nested": {
                "type": "object",
                "properties": { "flag": { "type": "boolean" } },
                "required": ["flag"],
                "additionalProperties": false
            }
        },
        "required": ["query", "limit", "nested"],
        "additionalProperties": false
    });
    let invalid_schemas = [
        (
            "missing_additional_properties",
            json!({
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"]
            }),
        ),
        (
            "optional_property_not_required",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "opt": { "type": "string" }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        ),
        (
            "nested_missing_additional_properties",
            json!({
                "type": "object",
                "properties": {
                    "nested": {
                        "type": "object",
                        "properties": { "x": { "type": "integer" } },
                        "required": ["x"]
                    }
                },
                "required": ["nested"],
                "additionalProperties": false
            }),
        ),
        (
            "unsupported_one_of",
            json!({
                "type": "object",
                "properties": {
                    "scope": { "oneOf": [{ "type": "string" }, { "type": "null" }] }
                },
                "required": ["scope"],
                "additionalProperties": false
            }),
        ),
    ];

    for api_kind in [ApiKind::OpenAiChatCompletions, ApiKind::OpenAiResponses] {
        let target = target_for("p1", api_kind, "https://api.openai.com/v1", "gpt-4o");
        let mut valid_tool = tool_with_schema("valid_strict_tool", &valid_strict);
        if let Some(func) = valid_tool
            .get_mut("function")
            .and_then(Value::as_object_mut)
        {
            func.insert("strict".to_owned(), Value::Bool(true));
        }
        let ok_res = ProviderAdapter::for_api_kind(api_kind).compile_checked(
            &target,
            &[],
            &CompileOptions {
                tools: vec![valid_tool],
                ..Default::default()
            },
            None,
        );
        assert!(
            ok_res.is_ok(),
            "IMP-19: valid strict schema must compile cleanly on {api_kind:?}: {ok_res:?}"
        );

        for (label, bad_schema) in &invalid_schemas {
            let mut bad_tool = tool_with_schema("bad_strict_tool", bad_schema);
            if let Some(func) = bad_tool.get_mut("function").and_then(Value::as_object_mut) {
                func.insert("strict".to_owned(), Value::Bool(true));
            }
            let err = ProviderAdapter::for_api_kind(api_kind).compile_checked(
                &target,
                &[],
                &CompileOptions {
                    tools: vec![bad_tool],
                    ..Default::default()
                },
                None,
            );
            assert!(
                matches!(err, Err(CompileError::UnsupportedSchema { .. })),
                "IMP-19 {api_kind:?} tool {label} must fail with UnsupportedSchema, got {err:?}"
            );

            let rf_err = ProviderAdapter::for_api_kind(api_kind).compile_checked(
                &target,
                &[],
                &CompileOptions {
                    response_format: Some(ResponseFormat::JsonSchema {
                        name: "bad_rf".to_owned(),
                        schema: bad_schema.clone(),
                        strict: true,
                    }),
                    ..Default::default()
                },
                None,
            );
            assert!(
                matches!(rf_err, Err(CompileError::UnsupportedSchema { .. })),
                "IMP-19 {api_kind:?} response_format {label} must fail with UnsupportedSchema, got {rf_err:?}"
            );
        }
    }
}
