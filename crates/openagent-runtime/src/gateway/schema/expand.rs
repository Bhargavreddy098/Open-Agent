//! Bounded local `$ref` expansion, cycle detection, and pre/post-expansion
//! size/depth/node limit enforcement for JSON Schemas (`G2`, `GRA-1`, `GRA-7`).

use super::{MAX_SCHEMA_DEPTH, MAX_SCHEMA_NODES, MAX_SCHEMA_SERIALIZED_BYTES, schema_err};
use crate::gateway::CompileError;
use serde_json::{Map, Value};
use std::io::{self, Write};

/// Writer that counts serialized bytes and aborts immediately past a cap so
/// oversized schemas never allocate unbounded buffers just to be measured.
struct CountingWriter {
    written: usize,
    limit: usize,
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self
            .written
            .checked_add(buf.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "schema size overflow"))?;
        if next > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "schema serialized size limit exceeded",
            ));
        }
        self.written = next;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn exceeds_serialized_limit(value: &Value, limit: usize) -> bool {
    let mut writer = CountingWriter { written: 0, limit };
    serde_json::to_writer(&mut writer, value).is_err()
}

/// Validates schema bounds, expands local `#/$defs/...` and `#/definitions/...`
/// references with cycle detection, strips definition maps, and enforces byte,
/// node, and depth limits both before/during and after expansion.
pub(crate) fn expand_local_refs_bounded(
    tool_name: &str,
    schema: &Value,
) -> Result<Value, CompileError> {
    if !schema.is_object() {
        let kw = if schema.is_boolean() {
            "boolean_schema"
        } else {
            "type"
        };
        return Err(schema_err(
            tool_name,
            kw,
            "schema root must be a JSON object",
        ));
    }
    if exceeds_serialized_limit(schema, MAX_SCHEMA_SERIALIZED_BYTES) {
        return Err(schema_err(
            tool_name,
            "size",
            format!("schema exceeds {MAX_SCHEMA_SERIALIZED_BYTES} serialized bytes"),
        ));
    }

    let mut raw_nodes = 0usize;
    prevalidate_raw_node(tool_name, schema, 0, &mut raw_nodes)?;

    let mut state = ExpandState {
        tool_name,
        root: schema,
        active_refs: Vec::new(),
        nodes: 0,
        approx_bytes: 0,
    };
    let expanded = state.expand_node(schema, 0)?;

    if exceeds_serialized_limit(&expanded, MAX_SCHEMA_SERIALIZED_BYTES) {
        return Err(schema_err(
            tool_name,
            "size",
            format!("expanded schema exceeds {MAX_SCHEMA_SERIALIZED_BYTES} serialized bytes"),
        ));
    }
    Ok(expanded)
}

pub(super) fn check_depth(tool_name: &str, depth: usize) -> Result<(), CompileError> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(schema_err(
            tool_name,
            "depth",
            format!("schema nesting exceeds {MAX_SCHEMA_DEPTH}"),
        ));
    }
    Ok(())
}

fn check_node_budget(tool_name: &str, nodes: &mut usize) -> Result<(), CompileError> {
    *nodes = nodes.saturating_add(1);
    if *nodes > MAX_SCHEMA_NODES {
        return Err(schema_err(
            tool_name,
            "nodes",
            format!("schema node count exceeds {MAX_SCHEMA_NODES}"),
        ));
    }
    Ok(())
}

fn check_local_ref_pointer(tool_name: &str, pointer: &str) -> Result<(), CompileError> {
    if !(pointer.starts_with("#/$defs/") || pointer.starts_with("#/definitions/")) {
        return Err(schema_err(
            tool_name,
            "$ref",
            format!(
                "only local `#/$defs/...` and `#/definitions/...` references are allowed, got `{pointer}`"
            ),
        ));
    }
    if pointer.ends_with('/') {
        return Err(schema_err(
            tool_name,
            "$ref",
            format!("empty segment in local reference `{pointer}`"),
        ));
    }
    Ok(())
}

fn resolve_local_ref<'a>(
    tool_name: &str,
    root: &'a Value,
    pointer: &str,
) -> Result<&'a Value, CompileError> {
    check_local_ref_pointer(tool_name, pointer)?;
    let mut current = root;
    for raw_seg in pointer[2..].split('/') {
        let seg = raw_seg.replace("~1", "/").replace("~0", "~");
        current = current
            .as_object()
            .and_then(|obj| obj.get(&seg))
            .ok_or_else(|| {
                schema_err(
                    tool_name,
                    "$ref",
                    format!("unresolved local reference `{pointer}`"),
                )
            })?;
    }
    if !current.is_object() {
        let kw = if current.is_boolean() {
            "boolean_schema"
        } else {
            "$ref"
        };
        return Err(schema_err(
            tool_name,
            kw,
            format!("local reference `{pointer}` must resolve to a JSON object schema"),
        ));
    }
    Ok(current)
}

fn prevalidate_raw_node(
    tool_name: &str,
    node: &Value,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), CompileError> {
    check_depth(tool_name, depth)?;
    check_node_budget(tool_name, nodes)?;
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

    for (key, val) in obj {
        match key.as_str() {
            "$recursiveRef" | "$dynamicRef" => {
                return Err(schema_err(
                    tool_name,
                    key,
                    format!("keyword `{key}` is not supported"),
                ));
            }
            "$ref" => {
                let Some(pointer) = val.as_str() else {
                    return Err(schema_err(tool_name, "$ref", "$ref must be a string"));
                };
                check_local_ref_pointer(tool_name, pointer)?;
            }
            "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas" => {
                let Some(map) = val.as_object() else {
                    return Err(schema_err(
                        tool_name,
                        key,
                        format!("{key} must be an object"),
                    ));
                };
                for sub in map.values() {
                    prevalidate_raw_node(tool_name, sub, depth + 1, nodes)?;
                }
            }
            "items" | "additionalItems" | "contains" | "propertyNames" | "not" | "if" | "then"
            | "else" => {
                prevalidate_raw_node(tool_name, val, depth + 1, nodes)?;
            }
            "additionalProperties" | "unevaluatedProperties" => {
                if !val.is_boolean() {
                    prevalidate_raw_node(tool_name, val, depth + 1, nodes)?;
                }
            }
            "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                let Some(arr) = val.as_array() else {
                    return Err(schema_err(
                        tool_name,
                        key,
                        format!("{key} must be an array"),
                    ));
                };
                for sub in arr {
                    prevalidate_raw_node(tool_name, sub, depth + 1, nodes)?;
                }
            }
            "dependencies" => {
                let Some(map) = val.as_object() else {
                    return Err(schema_err(tool_name, key, "dependencies must be an object"));
                };
                for sub in map.values() {
                    if !sub.is_array() {
                        prevalidate_raw_node(tool_name, sub, depth + 1, nodes)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

struct ExpandState<'a> {
    tool_name: &'a str,
    root: &'a Value,
    active_refs: Vec<String>,
    nodes: usize,
    approx_bytes: usize,
}

impl ExpandState<'_> {
    fn account_bytes(&mut self, add: usize) -> Result<(), CompileError> {
        self.approx_bytes = self.approx_bytes.saturating_add(add);
        if self.approx_bytes > MAX_SCHEMA_SERIALIZED_BYTES {
            return Err(schema_err(
                self.tool_name,
                "size",
                format!("expanded schema exceeds {MAX_SCHEMA_SERIALIZED_BYTES} serialized bytes"),
            ));
        }
        Ok(())
    }

    fn expand_node(&mut self, node: &Value, depth: usize) -> Result<Value, CompileError> {
        check_depth(self.tool_name, depth)?;
        check_node_budget(self.tool_name, &mut self.nodes)?;
        let Some(obj) = node.as_object() else {
            let kw = if node.is_boolean() {
                "boolean_schema"
            } else {
                "type"
            };
            return Err(schema_err(
                self.tool_name,
                kw,
                "schema node must be a JSON object",
            ));
        };

        if let Some(ref_val) = obj.get("$ref") {
            return self.expand_ref(obj, ref_val, depth);
        }

        let mut out = Map::with_capacity(obj.len());
        self.account_bytes(2)?;
        for (key, val) in obj {
            if key == "$defs" || key == "definitions" {
                continue;
            }
            self.account_bytes(key.len().saturating_add(4))?;
            let expanded_val = self.expand_entry(key, val, depth)?;
            out.insert(key.clone(), expanded_val);
        }
        Ok(Value::Object(out))
    }

    fn expand_entry(
        &mut self,
        key: &str,
        val: &Value,
        depth: usize,
    ) -> Result<Value, CompileError> {
        match key {
            "properties" | "patternProperties" | "dependentSchemas" => {
                let Some(map) = val.as_object() else {
                    return Err(schema_err(
                        self.tool_name,
                        key,
                        format!("{key} must be an object"),
                    ));
                };
                let mut next = Map::with_capacity(map.len());
                for (prop_name, prop_schema) in map {
                    self.account_bytes(prop_name.len().saturating_add(4))?;
                    next.insert(prop_name.clone(), self.expand_node(prop_schema, depth + 1)?);
                }
                Ok(Value::Object(next))
            }
            "items" | "additionalItems" | "contains" | "propertyNames" | "not" | "if" | "then"
            | "else" => self.expand_node(val, depth + 1),
            "additionalProperties" | "unevaluatedProperties" => {
                if val.is_boolean() {
                    self.account_bytes(5)?;
                    Ok(val.clone())
                } else {
                    self.expand_node(val, depth + 1)
                }
            }
            "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                let Some(arr) = val.as_array() else {
                    return Err(schema_err(
                        self.tool_name,
                        key,
                        format!("{key} must be an array"),
                    ));
                };
                let mut next = Vec::with_capacity(arr.len());
                for sub in arr {
                    next.push(self.expand_node(sub, depth + 1)?);
                }
                Ok(Value::Array(next))
            }
            "dependencies" => {
                let Some(map) = val.as_object() else {
                    return Err(schema_err(
                        self.tool_name,
                        key,
                        "dependencies must be an object",
                    ));
                };
                let mut next = Map::with_capacity(map.len());
                for (dep_key, dep_val) in map {
                    self.account_bytes(dep_key.len().saturating_add(4))?;
                    let expanded_dep = if dep_val.is_array() {
                        self.account_leaf_bytes(dep_val)?;
                        dep_val.clone()
                    } else {
                        self.expand_node(dep_val, depth + 1)?
                    };
                    next.insert(dep_key.clone(), expanded_dep);
                }
                Ok(Value::Object(next))
            }
            _ => {
                self.account_leaf_bytes(val)?;
                Ok(val.clone())
            }
        }
    }

    fn expand_ref(
        &mut self,
        obj: &Map<String, Value>,
        ref_val: &Value,
        depth: usize,
    ) -> Result<Value, CompileError> {
        let Some(pointer) = ref_val.as_str() else {
            return Err(schema_err(self.tool_name, "$ref", "$ref must be a string"));
        };
        if self.active_refs.iter().any(|r| r == pointer) {
            return Err(schema_err(
                self.tool_name,
                "$ref",
                format!("cyclic local $ref `{pointer}`"),
            ));
        }
        for (sibling_key, sibling_val) in obj {
            if sibling_key == "$ref" {
                continue;
            }
            if !matches!(sibling_key.as_str(), "description" | "title") || !sibling_val.is_string()
            {
                return Err(schema_err(
                    self.tool_name,
                    "$ref",
                    format!("unsupported sibling keyword `{sibling_key}` alongside $ref"),
                ));
            }
        }
        let target = resolve_local_ref(self.tool_name, self.root, pointer)?;
        self.active_refs.push(pointer.to_owned());
        let expanded = self.expand_node(target, depth);
        self.active_refs.pop();
        let mut expanded = expanded?;
        if let Some(map) = expanded.as_object_mut() {
            for annotation in ["description", "title"] {
                if let Some(val) = obj.get(annotation) {
                    self.account_bytes(annotation.len().saturating_add(4))?;
                    self.account_leaf_bytes(val)?;
                    map.insert(annotation.to_owned(), val.clone());
                }
            }
        }
        Ok(expanded)
    }

    fn account_leaf_bytes(&mut self, value: &Value) -> Result<(), CompileError> {
        let mut writer = CountingWriter {
            written: self.approx_bytes,
            limit: MAX_SCHEMA_SERIALIZED_BYTES,
        };
        serde_json::to_writer(&mut writer, value).map_err(|_| {
            schema_err(
                self.tool_name,
                "size",
                format!("expanded schema exceeds {MAX_SCHEMA_SERIALIZED_BYTES} serialized bytes"),
            )
        })?;
        self.approx_bytes = writer.written;
        Ok(())
    }
}
