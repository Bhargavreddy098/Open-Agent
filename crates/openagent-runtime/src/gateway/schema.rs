//! Tool-definition extraction and strict Gemini `OpenAPI` schema translation (Q6).

use crate::gateway::CompileError;
use serde_json::{Map, Value, json};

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

const MAX_SCHEMA_DEPTH: usize = 32;

fn translate_node(tool_name: &str, node: &Value, depth: usize) -> Result<Value, CompileError> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(CompileError::UnsupportedSchema {
            tool_name: tool_name.to_owned(),
            keyword: "depth".to_owned(),
            detail: format!("schema nesting exceeds {MAX_SCHEMA_DEPTH}"),
        });
    }
    let Some(obj) = node.as_object() else {
        return Err(CompileError::UnsupportedSchema {
            tool_name: tool_name.to_owned(),
            keyword: "type".to_owned(),
            detail: "schema node must be a JSON object".to_owned(),
        });
    };

    for &kw in UNSUPPORTED_GEMINI_KEYWORDS {
        if obj.contains_key(kw) {
            return Err(CompileError::UnsupportedSchema {
                tool_name: tool_name.to_owned(),
                keyword: kw.to_owned(),
                detail: format!(
                    "keyword `{kw}` cannot be translated without weakening constraints; enable `supports_parameters_json_schema` only where verified supported"
                ),
            });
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
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "properties".to_owned(),
                        detail: "properties must be an object".to_owned(),
                    });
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
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "anyOf".to_owned(),
                        detail: "anyOf must be an array".to_owned(),
                    });
                };
                if variants.is_empty() {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "anyOf".to_owned(),
                        detail: "anyOf must not be empty".to_owned(),
                    });
                }
                let mut translated = Vec::with_capacity(variants.len());
                for variant in variants {
                    translated.push(translate_node(tool_name, variant, depth + 1)?);
                }
                out.insert("anyOf".to_owned(), Value::Array(translated));
            }
            "enum" => {
                let Some(values) = val.as_array() else {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "enum".to_owned(),
                        detail: "enum must be a non-empty array of strings".to_owned(),
                    });
                };
                if values.is_empty() || !values.iter().all(Value::is_string) {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "enum".to_owned(),
                        detail: "Gemini OpenAPI 3.0 enum must be a non-empty array of strings"
                            .to_owned(),
                    });
                }
                out.insert(key.clone(), val.clone());
            }
            "required" => {
                let Some(reqs) = val.as_array() else {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "required".to_owned(),
                        detail: "required must be an array of strings".to_owned(),
                    });
                };
                for entry in reqs {
                    let Some(name) = entry.as_str() else {
                        return Err(CompileError::UnsupportedSchema {
                            tool_name: tool_name.to_owned(),
                            keyword: "required".to_owned(),
                            detail: "required entries must be strings".to_owned(),
                        });
                    };
                    if let Some(props) = declared_props
                        && !props.contains_key(name)
                    {
                        return Err(CompileError::UnsupportedSchema {
                            tool_name: tool_name.to_owned(),
                            keyword: "required".to_owned(),
                            detail: format!(
                                "required property `{name}` is not declared in properties"
                            ),
                        });
                    }
                }
                out.insert(key.clone(), val.clone());
            }
            "nullable" => {
                if !val.is_boolean() {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "nullable".to_owned(),
                        detail: "nullable must be a boolean".to_owned(),
                    });
                }
                out.entry(key.clone()).or_insert_with(|| val.clone());
            }
            "description" | "format" | "pattern" => {
                if !val.is_string() {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: key.clone(),
                        detail: format!("{key} must be a string"),
                    });
                }
                out.insert(key.clone(), val.clone());
            }
            "minimum" | "maximum" | "minLength" | "maxLength" | "minItems" | "maxItems" => {
                if !val.is_number() {
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: key.clone(),
                        detail: format!("{key} must be a number"),
                    });
                }
                out.insert(key.clone(), val.clone());
            }
            other => {
                return Err(CompileError::UnsupportedSchema {
                    tool_name: tool_name.to_owned(),
                    keyword: other.to_owned(),
                    detail: format!("unrecognized JSON Schema keyword `{other}`"),
                });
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
                    return Err(CompileError::UnsupportedSchema {
                        tool_name: tool_name.to_owned(),
                        keyword: "type".to_owned(),
                        detail: "type array must contain valid OpenAPI types and optional \"null\""
                            .to_owned(),
                    });
                }
            }
        }
        if non_null.len() != 1 {
            return Err(CompileError::UnsupportedSchema {
                tool_name: tool_name.to_owned(),
                keyword: "type".to_owned(),
                detail: "multi-type or null-only union cannot be represented losslessly".to_owned(),
            });
        }
        if nullable && explicit_nullable == Some(false) {
            return Err(CompileError::UnsupportedSchema {
                tool_name: tool_name.to_owned(),
                keyword: "nullable".to_owned(),
                detail: "conflicting `nullable: false` with `type: [T, \"null\"]`".to_owned(),
            });
        }
        out.insert("type".to_owned(), json!(non_null[0].to_ascii_uppercase()));
        if nullable {
            out.insert("nullable".to_owned(), Value::Bool(true));
        }
    } else if let Some(s) = val.as_str() {
        if !ALLOWED_TYPES.contains(&s) {
            return Err(CompileError::UnsupportedSchema {
                tool_name: tool_name.to_owned(),
                keyword: "type".to_owned(),
                detail: format!("unsupported OpenAPI schema type `{s}`"),
            });
        }
        out.insert("type".to_owned(), json!(s.to_ascii_uppercase()));
    } else {
        return Err(CompileError::UnsupportedSchema {
            tool_name: tool_name.to_owned(),
            keyword: "type".to_owned(),
            detail: "type must be string or [T, \"null\"]".to_owned(),
        });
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
