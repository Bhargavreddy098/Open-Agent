//! Pre-approval JSON Schema argument validator (`G2`, `GRA-5`).
//!
//! Validates canonical tool arguments against locally expanded JSON Schemas
//! without adding `jsonschema` or `regex` dependencies. Explicitly fails
//! closed on unsupported constraint keywords (including `pattern`,
//! `patternProperties`, `unevaluatedProperties`, `if`/`then`/`else`, `not`,
//! boolean schemas, and unexpanded `$ref`).

use super::{MAX_SCHEMA_DEPTH, expand_local_refs_bounded};
use crate::gateway::CompileError;
use serde_json::{Map, Value};
use std::fmt;

/// Constraint keywords that cannot be faithfully verified locally without
/// adding external `regex`/`jsonschema` crates; validation fails closed.
const UNSUPPORTED_VALIDATION_KEYWORDS: &[&str] = &[
    "$ref",
    "$recursiveRef",
    "$dynamicRef",
    "pattern",
    "patternProperties",
    "unevaluatedProperties",
    "if",
    "then",
    "else",
    "not",
    "dependentRequired",
    "dependentSchemas",
    "dependencies",
    "prefixItems",
];

/// Typed error returned when pre-approval MCP argument validation fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SchemaValidationError {
    /// The schema itself is malformed or exceeds size/depth/node limits.
    InvalidSchema {
        /// Tool name whose schema failed validation.
        tool_name: String,
        /// Human-readable reason.
        detail: String,
    },
    /// The schema uses a constraint keyword that cannot be verified locally.
    UnsupportedConstraint {
        /// Tool name whose schema contained the keyword.
        tool_name: String,
        /// Keyword that caused fail-closed rejection.
        keyword: String,
        /// Human-readable reason.
        detail: String,
    },
    /// The supplied tool arguments violate a supported schema constraint.
    ConstraintViolation {
        /// Tool name whose arguments were rejected.
        tool_name: String,
        /// JSONPath-style location (e.g. `$.items[0].name`).
        path: String,
        /// Human-readable reason.
        detail: String,
    },
}

impl fmt::Display for SchemaValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSchema { tool_name, detail } => {
                write!(f, "Invalid schema for tool `{tool_name}`: {detail}")
            }
            Self::UnsupportedConstraint {
                tool_name,
                keyword,
                detail,
            } => write!(
                f,
                "Unsupported schema constraint `{keyword}` for tool `{tool_name}` (fail-closed): {detail}"
            ),
            Self::ConstraintViolation {
                tool_name,
                path,
                detail,
            } => write!(
                f,
                "Arguments for tool `{tool_name}` failed schema validation at `{path}`: {detail}"
            ),
        }
    }
}

impl std::error::Error for SchemaValidationError {}

/// Validates canonical (pre-alias) tool arguments against `schema`.
///
/// Expands local `#/$defs/...` and `#/definitions/...` references under depth,
/// node, and serialized-byte caps before validating. Fails closed on
/// unsupported constraints such as `pattern`, `patternProperties`,
/// `unevaluatedProperties`, `if`/`then`/`else`, `not`, and boolean schemas.
pub(crate) fn validate_args_against_schema(
    tool_name: &str,
    schema: &Value,
    args: &Value,
) -> Result<(), SchemaValidationError> {
    let expanded = expand_local_refs_bounded(tool_name, schema).map_err(|err| match err {
        CompileError::UnsupportedSchema {
            tool_name,
            keyword,
            detail,
        } if matches!(
            keyword.as_str(),
            "$ref" | "$recursiveRef" | "$dynamicRef" | "boolean_schema"
        ) =>
        {
            SchemaValidationError::UnsupportedConstraint {
                tool_name,
                keyword,
                detail,
            }
        }
        other => SchemaValidationError::InvalidSchema {
            tool_name: tool_name.to_owned(),
            detail: other.to_string(),
        },
    })?;
    reject_unsupported_keywords(tool_name, &expanded)?;
    validate_node(tool_name, &expanded, args, "$", 0)
}

fn reject_unsupported_keywords(
    tool_name: &str,
    schema: &Value,
) -> Result<(), SchemaValidationError> {
    let Some(obj) = schema.as_object() else {
        return Err(if schema.is_boolean() {
            unsupported(
                tool_name,
                "boolean_schema",
                "boolean schemas are rejected fail-closed",
            )
        } else {
            invalid(tool_name, "schema node must be a JSON object")
        });
    };
    for &kw in UNSUPPORTED_VALIDATION_KEYWORDS {
        if obj.contains_key(kw) {
            return Err(unsupported(
                tool_name,
                kw,
                format!("cannot verify `{kw}` locally without external validator/regex crate"),
            ));
        }
    }
    for (key, val) in obj {
        match key.as_str() {
            "properties" => {
                if let Some(map) = val.as_object() {
                    for sub in map.values() {
                        reject_unsupported_keywords(tool_name, sub)?;
                    }
                }
            }
            "items" => reject_unsupported_keywords(tool_name, val)?,
            "additionalProperties" => {
                if !val.is_boolean() {
                    reject_unsupported_keywords(tool_name, val)?;
                }
            }
            "anyOf" | "oneOf" | "allOf" => {
                if let Some(arr) = val.as_array() {
                    for sub in arr {
                        reject_unsupported_keywords(tool_name, sub)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn violation(tool_name: &str, path: &str, detail: impl Into<String>) -> SchemaValidationError {
    SchemaValidationError::ConstraintViolation {
        tool_name: tool_name.to_owned(),
        path: path.to_owned(),
        detail: detail.into(),
    }
}

fn unsupported(tool_name: &str, keyword: &str, detail: impl Into<String>) -> SchemaValidationError {
    SchemaValidationError::UnsupportedConstraint {
        tool_name: tool_name.to_owned(),
        keyword: keyword.to_owned(),
        detail: detail.into(),
    }
}

fn invalid(tool_name: &str, detail: impl Into<String>) -> SchemaValidationError {
    SchemaValidationError::InvalidSchema {
        tool_name: tool_name.to_owned(),
        detail: detail.into(),
    }
}

fn validate_node(
    tool_name: &str,
    schema: &Value,
    value: &Value,
    path: &str,
    depth: usize,
) -> Result<(), SchemaValidationError> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(invalid(
            tool_name,
            format!("schema nesting exceeds {MAX_SCHEMA_DEPTH}"),
        ));
    }
    let Some(obj) = schema.as_object() else {
        return Err(if schema.is_boolean() {
            unsupported(
                tool_name,
                "boolean_schema",
                "boolean schemas are rejected fail-closed",
            )
        } else {
            invalid(tool_name, "schema node must be a JSON object")
        });
    };

    for &kw in UNSUPPORTED_VALIDATION_KEYWORDS {
        if obj.contains_key(kw) {
            return Err(unsupported(
                tool_name,
                kw,
                format!("cannot verify `{kw}` locally without external validator/regex crate"),
            ));
        }
    }

    if obj.get("nullable") == Some(&Value::Bool(true)) && value.is_null() {
        return Ok(());
    }
    if let Some(type_val) = obj.get("type") {
        validate_type(tool_name, type_val, value, path)?;
    }
    if let Some(const_val) = obj.get("const")
        && value != const_val
    {
        return Err(violation(
            tool_name,
            path,
            format!("value must equal const {const_val}"),
        ));
    }
    if let Some(enum_val) = obj.get("enum") {
        let Some(variants) = enum_val.as_array() else {
            return Err(invalid(tool_name, "enum must be an array"));
        };
        if !variants.iter().any(|candidate| candidate == value) {
            return Err(violation(tool_name, path, "value is not in allowed enum"));
        }
    }

    match value {
        Value::String(s) => validate_string(tool_name, obj, s, path)?,
        Value::Number(n) => validate_number(tool_name, obj, n, path)?,
        Value::Array(arr) => validate_array(tool_name, obj, arr, path, depth)?,
        Value::Object(map) => validate_object(tool_name, obj, map, path, depth)?,
        Value::Bool(_) | Value::Null => {}
    }

    validate_combinators(tool_name, obj, value, path, depth)
}

fn matches_json_type(expected: &str, value: &Value) -> bool {
    match expected {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.as_f64().is_some_and(f64::is_finite),
        "integer" => {
            value.as_i64().is_some()
                || value.as_u64().is_some()
                || value
                    .as_f64()
                    .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
        }
        _ => false,
    }
}

fn validate_type(
    tool_name: &str,
    type_val: &Value,
    value: &Value,
    path: &str,
) -> Result<(), SchemaValidationError> {
    if let Some(expected) = type_val.as_str() {
        if !matches_json_type(expected, value) {
            return Err(violation(
                tool_name,
                path,
                format!("expected type `{expected}`"),
            ));
        }
        return Ok(());
    }
    if let Some(arr) = type_val.as_array() {
        let mut names = Vec::with_capacity(arr.len());
        for entry in arr {
            let Some(name) = entry.as_str() else {
                return Err(invalid(tool_name, "type array entries must be strings"));
            };
            if matches_json_type(name, value) {
                return Ok(());
            }
            names.push(name);
        }
        return Err(violation(
            tool_name,
            path,
            format!("expected one of types [{}]", names.join(", ")),
        ));
    }
    Err(invalid(
        tool_name,
        "type must be a string or array of strings",
    ))
}

fn parse_non_neg_usize(
    tool_name: &str,
    kw: &str,
    val: &Value,
) -> Result<usize, SchemaValidationError> {
    let Some(n) = val.as_u64() else {
        return Err(invalid(
            tool_name,
            format!("{kw} must be a non-negative integer"),
        ));
    };
    usize::try_from(n).map_err(|_| invalid(tool_name, format!("{kw} exceeds platform usize")))
}

fn parse_finite_f64(tool_name: &str, kw: &str, val: &Value) -> Result<f64, SchemaValidationError> {
    val.as_f64()
        .filter(|f| f.is_finite())
        .ok_or_else(|| invalid(tool_name, format!("{kw} must be a finite number")))
}

fn validate_string(
    tool_name: &str,
    obj: &Map<String, Value>,
    s: &str,
    path: &str,
) -> Result<(), SchemaValidationError> {
    let char_len = s.chars().count();
    if let Some(min_v) = obj.get("minLength") {
        let min = parse_non_neg_usize(tool_name, "minLength", min_v)?;
        if char_len < min {
            return Err(violation(
                tool_name,
                path,
                format!("string length {char_len} is less than minLength {min}"),
            ));
        }
    }
    if let Some(max_v) = obj.get("maxLength") {
        let max = parse_non_neg_usize(tool_name, "maxLength", max_v)?;
        if char_len > max {
            return Err(violation(
                tool_name,
                path,
                format!("string length {char_len} exceeds maxLength {max}"),
            ));
        }
    }
    Ok(())
}

fn validate_number(
    tool_name: &str,
    obj: &Map<String, Value>,
    n: &serde_json::Number,
    path: &str,
) -> Result<(), SchemaValidationError> {
    let Some(val) = n.as_f64().filter(|f| f.is_finite()) else {
        return Err(violation(tool_name, path, "number must be finite"));
    };
    if let Some(min_v) = obj.get("minimum") {
        let min = parse_finite_f64(tool_name, "minimum", min_v)?;
        if val < min {
            return Err(violation(
                tool_name,
                path,
                format!("value {val} is less than minimum {min}"),
            ));
        }
    }
    if let Some(max_v) = obj.get("maximum") {
        let max = parse_finite_f64(tool_name, "maximum", max_v)?;
        if val > max {
            return Err(violation(
                tool_name,
                path,
                format!("value {val} exceeds maximum {max}"),
            ));
        }
    }
    if let Some(ex_min_v) = obj.get("exclusiveMinimum") {
        let ex_min = parse_finite_f64(tool_name, "exclusiveMinimum", ex_min_v)?;
        if val <= ex_min {
            return Err(violation(
                tool_name,
                path,
                format!("value {val} must be greater than exclusiveMinimum {ex_min}"),
            ));
        }
    }
    if let Some(ex_max_v) = obj.get("exclusiveMaximum") {
        let ex_max = parse_finite_f64(tool_name, "exclusiveMaximum", ex_max_v)?;
        if val >= ex_max {
            return Err(violation(
                tool_name,
                path,
                format!("value {val} must be less than exclusiveMaximum {ex_max}"),
            ));
        }
    }
    Ok(())
}

fn validate_array(
    tool_name: &str,
    obj: &Map<String, Value>,
    arr: &[Value],
    path: &str,
    depth: usize,
) -> Result<(), SchemaValidationError> {
    if let Some(min_v) = obj.get("minItems") {
        let min = parse_non_neg_usize(tool_name, "minItems", min_v)?;
        if arr.len() < min {
            return Err(violation(
                tool_name,
                path,
                format!("array length {} is less than minItems {min}", arr.len()),
            ));
        }
    }
    if let Some(max_v) = obj.get("maxItems") {
        let max = parse_non_neg_usize(tool_name, "maxItems", max_v)?;
        if arr.len() > max {
            return Err(violation(
                tool_name,
                path,
                format!("array length {} exceeds maxItems {max}", arr.len()),
            ));
        }
    }
    if let Some(item_schema) = obj.get("items") {
        for (idx, item) in arr.iter().enumerate() {
            let item_path = format!("{path}[{idx}]");
            validate_node(tool_name, item_schema, item, &item_path, depth + 1)?;
        }
    }
    Ok(())
}

fn validate_object(
    tool_name: &str,
    obj: &Map<String, Value>,
    map: &Map<String, Value>,
    path: &str,
    depth: usize,
) -> Result<(), SchemaValidationError> {
    if let Some(req_val) = obj.get("required") {
        let Some(reqs) = req_val.as_array() else {
            return Err(invalid(tool_name, "required must be an array of strings"));
        };
        for req in reqs {
            let Some(req_name) = req.as_str() else {
                return Err(invalid(tool_name, "required entries must be strings"));
            };
            if !map.contains_key(req_name) {
                return Err(violation(
                    tool_name,
                    path,
                    format!("missing required property `{req_name}`"),
                ));
            }
        }
    }

    let props = match obj.get("properties") {
        None => None,
        Some(Value::Object(p)) => Some(p),
        Some(_) => return Err(invalid(tool_name, "properties must be an object")),
    };

    if let Some(props_map) = props {
        for (prop_name, prop_schema) in props_map {
            if let Some(prop_val) = map.get(prop_name) {
                let prop_path = format!("{path}.{prop_name}");
                validate_node(tool_name, prop_schema, prop_val, &prop_path, depth + 1)?;
            }
        }
    }

    if let Some(add_props) = obj.get("additionalProperties") {
        for (key, val) in map {
            if props.is_some_and(|p| p.contains_key(key)) {
                continue;
            }
            match add_props {
                Value::Bool(false) => {
                    return Err(violation(
                        tool_name,
                        path,
                        format!("unexpected additional property `{key}`"),
                    ));
                }
                Value::Bool(true) => {}
                Value::Object(_) => {
                    let key_path = format!("{path}.{key}");
                    validate_node(tool_name, add_props, val, &key_path, depth + 1)?;
                }
                _ => {
                    return Err(invalid(
                        tool_name,
                        "additionalProperties must be a boolean or object schema",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_combinators(
    tool_name: &str,
    obj: &Map<String, Value>,
    value: &Value,
    path: &str,
    depth: usize,
) -> Result<(), SchemaValidationError> {
    if let Some(all_of) = obj.get("allOf") {
        let Some(variants) = all_of.as_array() else {
            return Err(invalid(tool_name, "allOf must be an array"));
        };
        for variant in variants {
            validate_node(tool_name, variant, value, path, depth + 1)?;
        }
    }
    if let Some(any_of) = obj.get("anyOf") {
        let Some(variants) = any_of.as_array() else {
            return Err(invalid(tool_name, "anyOf must be an array"));
        };
        if variants.is_empty() {
            return Err(invalid(tool_name, "anyOf must not be empty"));
        }
        let mut matched = false;
        for variant in variants {
            match validate_node(tool_name, variant, value, path, depth + 1) {
                Ok(()) => matched = true,
                Err(SchemaValidationError::ConstraintViolation { .. }) => {}
                Err(fatal) => return Err(fatal),
            }
        }
        if !matched {
            return Err(violation(
                tool_name,
                path,
                "value did not satisfy any `anyOf` branch",
            ));
        }
    }
    if let Some(one_of) = obj.get("oneOf") {
        let Some(variants) = one_of.as_array() else {
            return Err(invalid(tool_name, "oneOf must be an array"));
        };
        if variants.is_empty() {
            return Err(invalid(tool_name, "oneOf must not be empty"));
        }
        let mut matches = 0usize;
        for variant in variants {
            match validate_node(tool_name, variant, value, path, depth + 1) {
                Ok(()) => matches += 1,
                Err(SchemaValidationError::ConstraintViolation { .. }) => {}
                Err(fatal) => return Err(fatal),
            }
        }
        if matches != 1 {
            return Err(violation(
                tool_name,
                path,
                format!("value matched {matches} `oneOf` branches; expected exactly 1"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_core_keywords_utf8_lengths_and_combinators() {
        let schema = json!({
            "type": "object",
            "$defs": {
                "Tag": { "type": "string", "minLength": 2, "maxLength": 4 }
            },
            "properties": {
                "name": { "type": "string", "minLength": 2, "maxLength": 3 },
                "tags": { "type": "array", "items": { "$ref": "#/$defs/Tag" }, "minItems": 1, "maxItems": 2 },
                "count": { "type": "integer", "exclusiveMinimum": 0, "maximum": 10 },
                "kind": { "const": "issue" },
                "mode": { "type": "string", "enum": ["a", "b"] },
                "opt": { "type": "string", "nullable": true },
                "choice": { "oneOf": [{ "type": "integer" }, { "type": "string" }] },
                "either": { "anyOf": [{ "type": "boolean" }, { "type": "null" }] },
                "both": { "allOf": [{ "type": "integer", "minimum": 2 }, { "type": "integer", "maximum": 5 }] },
                "meta": { "type": "object", "additionalProperties": { "type": "string" } }
            },
            "required": ["name", "tags"],
            "additionalProperties": false
        });

        let ok_args = json!({
            "name": "日本語", // 3 UTF-8 chars (9 bytes)
            "tags": ["ab", "ééé"],
            "count": 10,
            "kind": "issue",
            "mode": "a",
            "opt": null,
            "choice": "ok",
            "either": false,
            "both": 3,
            "meta": { "k": "v" }
        });
        assert!(validate_args_against_schema("t", &schema, &ok_args).is_ok());

        for bad in [
            json!({ "name": "a", "tags": ["ab"] }),    // minLength
            json!({ "name": "abcd", "tags": ["ab"] }), // maxLength
            json!({ "name": "ab" }),                   // missing required
            json!({ "name": "ab", "tags": ["ab"], "extra": 1 }), // additionalProperties: false
            json!({ "name": "ab", "tags": ["x"] }),    // item minLength via $ref
            json!({ "name": "ab", "tags": ["ab"], "count": 0 }), // exclusiveMinimum
            json!({ "name": "ab", "tags": ["ab"], "count": 1.5 }), // integer
            json!({ "name": "ab", "tags": ["ab"], "kind": "pr" }), // const
            json!({ "name": "ab", "tags": ["ab"], "mode": "c" }), // enum
            json!({ "name": "ab", "tags": ["ab"], "choice": true }), // oneOf
            json!({ "name": "ab", "tags": ["ab"], "both": 6 }), // allOf
            json!({ "name": "ab", "tags": ["ab"], "meta": { "k": 42 } }), // additionalProperties object schema
        ] {
            assert!(
                matches!(
                    validate_args_against_schema("t", &schema, &bad),
                    Err(SchemaValidationError::ConstraintViolation { .. })
                ),
                "expected ConstraintViolation for {bad}"
            );
        }
    }

    #[test]
    fn fails_closed_on_unsupported_keywords_and_inside_anyof() {
        for (kw, schema, args) in [
            (
                "pattern",
                json!({ "type": "object", "properties": { "s": { "type": "string", "pattern": "^a" } } }),
                json!({ "s": "abc" }),
            ),
            (
                "patternProperties",
                json!({ "type": "object", "patternProperties": { "^x-": { "type": "string" } } }),
                json!({}),
            ),
            (
                "unevaluatedProperties",
                json!({ "type": "object", "unevaluatedProperties": false }),
                json!({}),
            ),
            (
                "if",
                json!({ "type": "object", "if": { "type": "object" }, "then": { "type": "object" } }),
                json!({}),
            ),
            (
                "not",
                json!({ "type": "object", "not": { "type": "string" } }),
                json!({}),
            ),
            ("boolean_schema", json!(true), json!({})),
            (
                "pattern",
                json!({ "anyOf": [{ "type": "string" }, { "type": "object", "properties": { "s": { "type": "string", "pattern": "^a" } } }] }),
                json!("plain"),
            ),
        ] {
            let res = validate_args_against_schema("t", &schema, &args);
            assert!(
                matches!(
                    res,
                    Err(SchemaValidationError::UnsupportedConstraint { ref keyword, .. })
                        if keyword == kw
                ),
                "expected UnsupportedConstraint({kw}), got {res:?}"
            );
        }
    }
}
