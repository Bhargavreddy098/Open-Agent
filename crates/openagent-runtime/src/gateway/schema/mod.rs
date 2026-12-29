//! Tool-definition extraction, bounded local `$ref` expansion, and strict
//! provider-aware JSON Schema normalization (`G2`, `GRA-1`, `GRA-7`).

mod expand;
mod validate;

use expand::check_depth;
pub(crate) use expand::expand_local_refs_bounded;
#[cfg(test)]
pub(crate) use validate::SchemaValidationError;
pub(crate) use validate::validate_args_against_schema;

use crate::gateway::CompileError;
use openagent_protocol::messages::ApiKind;
use serde_json::{Map, Value, json};

/// Maximum JSON Schema nesting depth (0-indexed `0..=32`; depth `33` is rejected).
pub(crate) const MAX_SCHEMA_DEPTH: usize = 32;

/// Maximum JSON Schema node count permitted before and after local `$ref` expansion.
pub(crate) const MAX_SCHEMA_NODES: usize = 512;

/// Maximum serialized JSON Schema size in bytes (64 KiB) before and after expansion.
pub(crate) const MAX_SCHEMA_SERIALIZED_BYTES: usize = 64 * 1024;

/// Keywords that cannot be represented faithfully in Gemini's `OpenAPI` 3.0 subset
/// without silently weakening schema constraints.
const UNSUPPORTED_GEMINI_KEYWORDS: &[&str] = &[
    "$schema",
    "$id",
    "$ref",
    "$defs",
    "definitions",
    "additionalProperties",
    "patternProperties",
    "oneOf",
    "allOf",
    "not",
    "dependentRequired",
    "dependentSchemas",
    "dependencies",
    "if",
    "then",
    "else",
    "const",
    "prefixItems",
    "unevaluatedProperties",
];

pub(super) fn schema_err(
    tool_name: &str,
    keyword: &str,
    detail: impl Into<String>,
) -> CompileError {
    CompileError::UnsupportedSchema {
        tool_name: tool_name.to_owned(),
        keyword: keyword.to_owned(),
        detail: detail.into(),
    }
}

/// Converts an OpenAI-style function tool JSON definition into
/// `(name, description, parameters)`.
///
/// Rejects empty/whitespace names, explicit `parameters: null`, and non-object
/// `parameters`. Missing `parameters` defaults to an empty JSON object schema.
pub(crate) fn extract_function_tool(tool: &Value) -> Option<(&str, &str, Value)> {
    let func = tool.get("function").unwrap_or(tool);
    let name = func.get("name")?.as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let description = func
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let parameters = match func.get("parameters") {
        None => json!({ "type": "object", "properties": {} }),
        Some(val @ Value::Object(_)) => val.clone(),
        Some(_) => return None,
    };
    Some((name, description, parameters))
}

/// Normalizes a tool or structured-output JSON Schema for the target `ApiKind`.
///
/// Pipeline (`GRA-1`, `GRA-7`):
/// 1. Reject boolean/non-object schemas, remote/non-local `$ref`s, and cyclic
///    `$ref` chains; enforce depth (`<= 32`), node (`<= 512`), and serialized
///    byte (`<= 64 KiB`) caps both before/during and after expansion.
/// 2. Expand local `#/$defs/...` and `#/definitions/...` references (diamond
///    DAGs permitted) and strip resolved `$defs`/`definitions` maps.
/// 3. For `GeminiGenerateContent` without `supports_parameters_json_schema`,
///    run [`translate_schema_for_gemini`]; otherwise preserve the validated
///    JSON Schema verbatim without silently stripping constraints.
pub(crate) fn normalize_schema_for_api(
    tool_name: &str,
    schema: &Value,
    api_kind: ApiKind,
    supports_parameters_json_schema: bool,
) -> Result<Value, CompileError> {
    let expanded = expand_local_refs_bounded(tool_name, schema)?;
    match (api_kind, supports_parameters_json_schema) {
        (ApiKind::GeminiGenerateContent, false) => {
            translate_schema_for_gemini(tool_name, &expanded)
        }
        (ApiKind::GeminiGenerateContent, true)
        | (
            ApiKind::AnthropicMessages | ApiKind::OpenAiChatCompletions | ApiKind::OpenAiResponses,
            _,
        ) => Ok(expanded),
    }
}

/// Strictly translates a JSON Schema document into Gemini's `OpenAPI` 3.0 subset.
///
/// Never silently drops or weakens constraints: any unsupported keyword returns
/// [`CompileError::UnsupportedSchema`].
pub(crate) fn translate_schema_for_gemini(
    tool_name: &str,
    schema: &Value,
) -> Result<Value, CompileError> {
    translate_node(tool_name, schema, 0)
}

/// Validates that a locally expanded JSON Schema satisfies `OpenAI` strict mode (`"strict": true`).
///
/// Fails closed with [`CompileError::UnsupportedSchema`] when any node is non-object,
/// uses unsupported composition/conditional keywords (`oneOf`, `allOf`, `not`,
/// `patternProperties`, `unevaluatedProperties`, `if`/`then`/`else`, `dependent*`,
/// `dependencies`, `prefixItems`), omits `"additionalProperties": false` on an object,
/// or leaves any key in `"properties"` out of `"required"`.
pub(crate) fn validate_openai_strict_schema(
    tool_name: &str,
    schema: &Value,
) -> Result<(), CompileError> {
    validate_openai_strict_node(tool_name, schema, 0)
}

fn validate_openai_strict_node(
    tool_name: &str,
    node: &Value,
    depth: usize,
) -> Result<(), CompileError> {
    const UNSUPPORTED_STRICT_KEYWORDS: &[&str] = &[
        "oneOf",
        "allOf",
        "not",
        "patternProperties",
        "unevaluatedProperties",
        "if",
        "then",
        "else",
        "dependentRequired",
        "dependentSchemas",
        "dependencies",
        "prefixItems",
    ];
    check_depth(tool_name, depth)?;
    let Some(obj) = node.as_object() else {
        let kw = if node.is_boolean() {
            "boolean_schema"
        } else {
            "type"
        };
        return Err(schema_err(
            tool_name,
            kw,
            "OpenAI strict schema node must be a JSON object",
        ));
    };
    for &kw in UNSUPPORTED_STRICT_KEYWORDS {
        if obj.contains_key(kw) {
            return Err(schema_err(
                tool_name,
                kw,
                format!("keyword `{kw}` is not supported with OpenAI strict: true"),
            ));
        }
    }
    let declared_types: Vec<&str> = match obj.get("type") {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(schema_err(
                        tool_name,
                        "type",
                        "OpenAI strict schema type array entries must be strings",
                    ));
                };
                out.push(s);
            }
            out
        }
        Some(_) => {
            return Err(schema_err(
                tool_name,
                "type",
                "OpenAI strict schema type must be a string or array of strings",
            ));
        }
        None => Vec::new(),
    };
    let is_object = declared_types.contains(&"object")
        || obj.contains_key("properties")
        || obj.contains_key("required")
        || obj.contains_key("additionalProperties");
    let is_array = declared_types.contains(&"array") || obj.contains_key("items");
    let has_any_of = obj.contains_key("anyOf");
    if declared_types.is_empty()
        && !is_object
        && !is_array
        && !has_any_of
        && !obj.contains_key("enum")
        && !obj.contains_key("const")
    {
        return Err(schema_err(
            tool_name,
            "type",
            "OpenAI strict schema node is ambiguous and missing type/anyOf/enum/const",
        ));
    }
    if is_object {
        if obj.get("additionalProperties") != Some(&Value::Bool(false)) {
            return Err(schema_err(
                tool_name,
                "additionalProperties",
                "OpenAI strict: true requires `\"additionalProperties\": false` on every object",
            ));
        }
        let Some(props) = obj.get("properties").and_then(Value::as_object) else {
            return Err(schema_err(
                tool_name,
                "properties",
                "OpenAI strict: true requires an explicit `properties` object on every object",
            ));
        };
        let reqs: Vec<&str> = match obj.get("required") {
            Some(Value::Array(arr)) => {
                let mut names = Vec::with_capacity(arr.len());
                for entry in arr {
                    let Some(s) = entry.as_str() else {
                        return Err(schema_err(
                            tool_name,
                            "required",
                            "required entries must be strings under OpenAI strict: true",
                        ));
                    };
                    names.push(s);
                }
                names
            }
            Some(_) => {
                return Err(schema_err(
                    tool_name,
                    "required",
                    "required must be an array of strings under OpenAI strict: true",
                ));
            }
            None => Vec::new(),
        };
        for prop_name in props.keys() {
            if !reqs.contains(&prop_name.as_str()) {
                return Err(schema_err(
                    tool_name,
                    "required",
                    format!(
                        "OpenAI strict: true requires property `{prop_name}` to be listed in `required`"
                    ),
                ));
            }
        }
        for req in &reqs {
            if !props.contains_key(*req) {
                return Err(schema_err(
                    tool_name,
                    "required",
                    format!("required property `{req}` is not declared in properties"),
                ));
            }
        }
        for prop_schema in props.values() {
            validate_openai_strict_node(tool_name, prop_schema, depth + 1)?;
        }
    }
    if is_array {
        let Some(items) = obj.get("items") else {
            return Err(schema_err(
                tool_name,
                "items",
                "OpenAI strict: true requires `items` schema on arrays",
            ));
        };
        validate_openai_strict_node(tool_name, items, depth + 1)?;
    }
    if let Some(any_of) = obj.get("anyOf") {
        let Some(variants) = any_of.as_array() else {
            return Err(schema_err(
                tool_name,
                "anyOf",
                "anyOf must be a non-empty array of schema objects",
            ));
        };
        if variants.is_empty() {
            return Err(schema_err(tool_name, "anyOf", "anyOf must not be empty"));
        }
        for variant in variants {
            validate_openai_strict_node(tool_name, variant, depth + 1)?;
        }
    }
    Ok(())
}

fn translate_node(tool_name: &str, node: &Value, depth: usize) -> Result<Value, CompileError> {
    check_depth(tool_name, depth)?;
    let Some(obj) = node.as_object() else {
        let kw = if node.is_boolean() {
            "boolean_schema"
        } else {
            "type"
        };
        return Err(schema_err(
            tool_name,
            kw,
            "schema node must be a JSON object",
        ));
    };

    for &kw in UNSUPPORTED_GEMINI_KEYWORDS {
        if obj.contains_key(kw) {
            return Err(schema_err(
                tool_name,
                kw,
                format!(
                    "keyword `{kw}` cannot be translated without weakening constraints; enable `supports_parameters_json_schema` only where verified supported"
                ),
            ));
        }
    }

    let mut out = Map::new();
    let explicit_nullable = obj.get("nullable").and_then(Value::as_bool);
    let declared_props = obj.get("properties").and_then(Value::as_object);
    for (key, val) in obj {
        match key.as_str() {
            "type" => {
                translate_type_keyword(tool_name, val, explicit_nullable, &mut out)?;
            }
            "properties" => {
                let Some(props) = val.as_object() else {
                    return Err(schema_err(
                        tool_name,
                        "properties",
                        "properties must be an object",
                    ));
                };
                let mut translated = Map::new();
                for (prop_name, prop_schema) in props {
                    translated.insert(
                        prop_name.clone(),
                        translate_node(tool_name, prop_schema, depth + 1)?,
                    );
                }
                out.insert("properties".to_owned(), Value::Object(translated));
            }
            "items" => {
                out.insert(
                    "items".to_owned(),
                    translate_node(tool_name, val, depth + 1).map_err(|mut err| {
                        if let CompileError::UnsupportedSchema { keyword, .. } = &mut err
                            && keyword == "type"
                        {
                            "items".clone_into(keyword);
                        }
                        err
                    })?,
                );
            }
            "anyOf" => {
                let Some(variants) = val.as_array() else {
                    return Err(schema_err(tool_name, "anyOf", "anyOf must be an array"));
                };
                if variants.is_empty() {
                    return Err(schema_err(tool_name, "anyOf", "anyOf must not be empty"));
                }
                let mut translated = Vec::with_capacity(variants.len());
                for variant in variants {
                    translated.push(translate_node(tool_name, variant, depth + 1)?);
                }
                out.insert("anyOf".to_owned(), Value::Array(translated));
            }
            "enum" => {
                let Some(values) = val.as_array() else {
                    return Err(schema_err(
                        tool_name,
                        "enum",
                        "enum must be a non-empty array of strings",
                    ));
                };
                if values.is_empty() || !values.iter().all(Value::is_string) {
                    return Err(schema_err(
                        tool_name,
                        "enum",
                        "Gemini OpenAPI 3.0 enum must be a non-empty array of strings",
                    ));
                }
                out.insert(key.clone(), val.clone());
            }
            "required" => {
                let Some(reqs) = val.as_array() else {
                    return Err(schema_err(
                        tool_name,
                        "required",
                        "required must be an array of strings",
                    ));
                };
                for entry in reqs {
                    let Some(name) = entry.as_str() else {
                        return Err(schema_err(
                            tool_name,
                            "required",
                            "required entries must be strings",
                        ));
                    };
                    if let Some(props) = declared_props
                        && !props.contains_key(name)
                    {
                        return Err(schema_err(
                            tool_name,
                            "required",
                            format!("required property `{name}` is not declared in properties"),
                        ));
                    }
                }
                out.insert(key.clone(), val.clone());
            }
            "nullable" => {
                if !val.is_boolean() {
                    return Err(schema_err(
                        tool_name,
                        "nullable",
                        "nullable must be a boolean",
                    ));
                }
                out.entry(key.clone()).or_insert_with(|| val.clone());
            }
            "description" | "format" | "pattern" => {
                if !val.is_string() {
                    return Err(schema_err(
                        tool_name,
                        key,
                        format!("{key} must be a string"),
                    ));
                }
                out.insert(key.clone(), val.clone());
            }
            "minimum" | "maximum" | "minLength" | "maxLength" | "minItems" | "maxItems" => {
                if !val.is_number() {
                    return Err(schema_err(
                        tool_name,
                        key,
                        format!("{key} must be a number"),
                    ));
                }
                out.insert(key.clone(), val.clone());
            }
            other => {
                return Err(schema_err(
                    tool_name,
                    other,
                    format!("unrecognized JSON Schema keyword `{other}`"),
                ));
            }
        }
    }
    Ok(Value::Object(out))
}

fn translate_type_keyword(
    tool_name: &str,
    val: &Value,
    explicit_nullable: Option<bool>,
    out: &mut Map<String, Value>,
) -> Result<(), CompileError> {
    const ALLOWED_TYPES: &[&str] = &["string", "number", "integer", "boolean", "array", "object"];
    if let Some(arr) = val.as_array() {
        let mut non_null = Vec::new();
        let mut nullable = false;
        for item in arr {
            match item.as_str() {
                Some("null") => nullable = true,
                Some(other) if ALLOWED_TYPES.contains(&other) => non_null.push(other),
                _ => {
                    return Err(schema_err(
                        tool_name,
                        "type",
                        "type array must contain valid OpenAPI types and optional \"null\"",
                    ));
                }
            }
        }
        if non_null.len() != 1 {
            return Err(schema_err(
                tool_name,
                "type",
                "multi-type or null-only union cannot be represented losslessly",
            ));
        }
        if nullable && explicit_nullable == Some(false) {
            return Err(schema_err(
                tool_name,
                "nullable",
                "conflicting `nullable: false` with `type: [T, \"null\"]`",
            ));
        }
        out.insert("type".to_owned(), json!(non_null[0].to_ascii_uppercase()));
        if nullable {
            out.insert("nullable".to_owned(), Value::Bool(true));
        }
    } else if let Some(s) = val.as_str() {
        if !ALLOWED_TYPES.contains(&s) {
            return Err(schema_err(
                tool_name,
                "type",
                format!("unsupported OpenAPI schema type `{s}`"),
            ));
        }
        out.insert("type".to_owned(), json!(s.to_ascii_uppercase()));
    } else {
        return Err(schema_err(
            tool_name,
            "type",
            "type must be string or [T, \"null\"]",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_function_tool_handles_missing_and_rejects_null_or_non_object() {
        let missing = json!({ "type": "function", "function": { "name": "ping" } });
        assert!(extract_function_tool(&missing).is_some());

        let null_params = json!({
            "type": "function",
            "function": { "name": "bad", "parameters": null }
        });
        assert!(extract_function_tool(&null_params).is_none());

        let arr_params = json!({
            "type": "function",
            "function": { "name": "bad", "parameters": [] }
        });
        assert!(extract_function_tool(&arr_params).is_none());
    }

    #[test]
    fn schema_translator_rejects_lossy_keywords_without_weakening() {
        for bad in [
            json!({ "type": "object", "oneOf": [{ "type": "string" }] }),
            json!({ "type": "object", "patternProperties": { "^x-": { "type": "string" } } }),
            json!({ "$ref": "#/$defs/foo" }),
            json!({ "type": "object", "additionalProperties": false }),
            json!({ "type": ["string", "null"], "nullable": false }),
            json!({ "anyOf": [] }),
            json!({ "type": "null" }),
            json!({ "type": "string", "enum": [1, 2] }),
            json!({ "type": "object", "properties": {}, "required": ["missing"] }),
        ] {
            assert!(
                matches!(
                    translate_schema_for_gemini("t", &bad),
                    Err(CompileError::UnsupportedSchema { .. })
                ),
                "expected UnsupportedSchema for {bad}"
            );
        }
    }

    #[test]
    fn schema_translator_preserves_supported_openapi_fields_and_nullable_type() {
        let input = json!({
            "type": "object",
            "properties": {
                "cmd": { "type": "string", "minLength": 1 },
                "opt": { "type": ["integer", "null"], "minimum": 1 }
            },
            "required": ["cmd"]
        });
        let translated = translate_schema_for_gemini("bash", &input);
        assert!(translated.is_ok());
        if let Ok(out) = translated {
            assert_eq!(out["type"], "OBJECT");
            assert_eq!(out["properties"]["cmd"]["type"], "STRING");
            assert_eq!(out["properties"]["opt"]["type"], "INTEGER");
            assert_eq!(out["properties"]["opt"]["nullable"], true);
        }
    }
}
