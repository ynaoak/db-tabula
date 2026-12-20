//! IR → JSON Schema (draft 2020-12) emitter.
//!
//! Produces a machine-/AI-friendly description of the schema: one `$defs` entry
//! per table (an object with typed `properties` and a `required` list) and one
//! per enum. LLMs and codegen tools consume this directly to emit language
//! models, validators, and DTOs. Canonical types map to JSON Schema types with
//! `format` hints (`date-time`, `uuid`, …).

use crate::ir::{CanonicalType, Column, EnumType, FloatPrecision, IntSize, Schema, Table};
use serde_json::{json, Map, Value};

/// Render a [`Schema`] as a JSON Schema document (pretty-printed).
pub fn emit(schema: &Schema) -> String {
    let enum_names: Vec<&str> = schema.enums.iter().map(|e| e.name.as_str()).collect();

    let mut defs = Map::new();
    for e in &schema.enums {
        defs.insert(e.name.clone(), emit_enum(e));
    }
    for t in &schema.tables {
        defs.insert(t.name.clone(), emit_table(t, &enum_names));
    }

    let title = if schema.name.is_empty() {
        "schema".to_string()
    } else {
        schema.name.clone()
    };

    let doc = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": title,
        "$defs": Value::Object(defs),
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

fn emit_enum(e: &EnumType) -> Value {
    json!({ "enum": e.values })
}

fn emit_table(t: &Table, enum_names: &[&str]) -> Value {
    let mut props = Map::new();
    let mut required: Vec<String> = Vec::new();
    for col in &t.columns {
        props.insert(col.name.clone(), column_schema(col, enum_names));
        if !col.nullable {
            required.push(col.name.clone());
        }
    }
    let mut obj = Map::new();
    obj.insert("type".into(), json!("object"));
    if let Some(comment) = &t.comment {
        obj.insert("description".into(), json!(comment));
    }
    obj.insert("properties".into(), Value::Object(props));
    if !required.is_empty() {
        obj.insert("required".into(), json!(required));
    }
    obj.insert("additionalProperties".into(), json!(false));
    Value::Object(obj)
}

fn column_schema(col: &Column, enum_names: &[&str]) -> Value {
    let mut v = type_schema(&col.canonical_type, enum_names);
    if col.nullable {
        v = make_nullable(v);
    }
    if let (Value::Object(map), Some(comment)) = (&mut v, &col.comment) {
        map.entry("description").or_insert_with(|| json!(comment));
    }
    v
}

/// Wrap a schema fragment so it also accepts `null`.
fn make_nullable(v: Value) -> Value {
    match v {
        // `{ "type": "x" }` → `{ "type": ["x", "null"] }`
        Value::Object(mut map) => {
            if let Some(Value::String(t)) = map.get("type").cloned() {
                map.insert("type".into(), json!([t, "null"]));
                Value::Object(map)
            } else if map.contains_key("$ref") || map.contains_key("enum") {
                // `$ref` / inline enum: use anyOf with null.
                json!({ "anyOf": [Value::Object(map), { "type": "null" }] })
            } else {
                Value::Object(map)
            }
        }
        other => other,
    }
}

fn type_schema(ct: &CanonicalType, enum_names: &[&str]) -> Value {
    match ct {
        CanonicalType::Int { size, .. } => {
            let format = match size {
                IntSize::Small => "int16",
                IntSize::Regular => "int32",
                IntSize::Big => "int64",
            };
            json!({ "type": "integer", "format": format })
        }
        CanonicalType::Float { precision } => {
            let format = match precision {
                FloatPrecision::Single => "float",
                FloatPrecision::Double => "double",
            };
            json!({ "type": "number", "format": format })
        }
        // Decimals are strings to preserve precision across languages.
        CanonicalType::Decimal { .. } => json!({ "type": "string", "format": "decimal" }),
        CanonicalType::Text { max: None } => json!({ "type": "string" }),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                json!({ "type": "string" })
            } else {
                json!({ "type": "string", "maxLength": m })
            }
        }
        CanonicalType::Bool => json!({ "type": "boolean" }),
        CanonicalType::DateTime { .. } => json!({ "type": "string", "format": "date-time" }),
        CanonicalType::Date => json!({ "type": "string", "format": "date" }),
        CanonicalType::Time { .. } => json!({ "type": "string", "format": "time" }),
        CanonicalType::Json => json!({}),
        CanonicalType::Uuid => json!({ "type": "string", "format": "uuid" }),
        CanonicalType::Binary { .. } => {
            json!({ "type": "string", "contentEncoding": "base64" })
        }
        CanonicalType::Enum { name } => {
            let resolved = enum_names
                .iter()
                .find(|e| e.eq_ignore_ascii_case(name))
                .copied()
                .unwrap_or(name.as_str());
            json!({ "$ref": format!("#/$defs/{resolved}") })
        }
        CanonicalType::Array { element } => {
            json!({ "type": "array", "items": type_schema(element, enum_names) })
        }
        CanonicalType::Custom { raw } => json!({ "description": format!("SQL type: {raw}") }),
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_object_with_required_and_formats() {
        let sql = "CREATE TABLE users (id BIGSERIAL PRIMARY KEY, email VARCHAR(255) NOT NULL, bio TEXT, created_at TIMESTAMPTZ NOT NULL);";
        let schema = sql_pg::parse(sql).expect("parse");
        let out = emit(&schema);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        let users = &v["$defs"]["users"];
        assert_eq!(users["type"], "object");
        assert_eq!(users["properties"]["id"]["format"], "int64");
        assert_eq!(users["properties"]["created_at"]["format"], "date-time");
        // bio is nullable → type is ["string","null"]
        assert_eq!(users["properties"]["bio"]["type"][1], "null");
        let required = users["required"].as_array().unwrap();
        assert!(required.iter().any(|r| r == "email"));
        assert!(!required.iter().any(|r| r == "bio"));
    }

    #[test]
    fn emits_enum_ref() {
        let sql = "CREATE TYPE role AS ENUM ('admin','member');\nCREATE TABLE u (id INT PRIMARY KEY, r role NOT NULL);";
        let schema = sql_pg::parse(sql).expect("parse");
        let out = emit(&schema);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert!(v["$defs"]["role"]["enum"].is_array());
        assert_eq!(v["$defs"]["u"]["properties"]["r"]["$ref"], "#/$defs/role");
    }
}
