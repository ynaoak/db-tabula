//! IR → OpenAPI 3.1 emitter (`components.schemas`).
//!
//! Emits a minimal OpenAPI 3.1 document whose `components.schemas` describe each
//! table (object with typed `properties` + `required`) and enum, suitable for
//! API codegen. Relations are not embedded (kept as flat data shapes).

use crate::emitters::casing::{declared_enum_name, pascal_case};
use crate::ir::{CanonicalType, Column, EnumType, FloatPrecision, IntSize, Schema, Table};
use serde_json::{json, Map, Value};

/// Render a [`Schema`] as an OpenAPI 3.1 document (pretty-printed JSON).
pub fn emit(schema: &Schema) -> String {
    let mut schemas = Map::new();
    for e in &schema.enums {
        schemas.insert(pascal_case(&e.name), enum_schema(e));
    }
    for t in &schema.tables {
        schemas.insert(pascal_case(&t.name), table_schema(t, schema));
    }

    let title = if schema.name.is_empty() {
        "db-tabula schema".to_string()
    } else {
        schema.name.clone()
    };
    let doc = json!({
        "openapi": "3.1.0",
        "info": { "title": title, "version": "1.0.0" },
        "paths": {},
        "components": { "schemas": Value::Object(schemas) },
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

fn enum_schema(e: &EnumType) -> Value {
    json!({ "type": "string", "enum": e.values })
}

fn table_schema(t: &Table, schema: &Schema) -> Value {
    let mut props = Map::new();
    let mut required: Vec<String> = Vec::new();
    for col in &t.columns {
        props.insert(col.name.clone(), column_schema(col, schema));
        if !col.nullable {
            required.push(col.name.clone());
        }
    }
    let mut obj = Map::new();
    obj.insert("type".into(), json!("object"));
    obj.insert("properties".into(), Value::Object(props));
    if !required.is_empty() {
        obj.insert("required".into(), json!(required));
    }
    Value::Object(obj)
}

fn column_schema(col: &Column, schema: &Schema) -> Value {
    let mut v = type_schema(&col.canonical_type, schema);
    if col.nullable {
        if let Value::Object(map) = &mut v {
            if let Some(Value::String(t)) = map.get("type").cloned() {
                map.insert("type".into(), json!([t, "null"]));
            } else if map.contains_key("$ref") {
                let inner = Value::Object(map.clone());
                v = json!({ "anyOf": [inner, { "type": "null" }] });
            }
        }
    }
    v
}

fn type_schema(ct: &CanonicalType, schema: &Schema) -> Value {
    match ct {
        CanonicalType::Int { size, .. } => {
            let format = match size {
                IntSize::Big => "int64",
                _ => "int32",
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
        CanonicalType::Decimal { .. } => json!({ "type": "string", "format": "decimal" }),
        CanonicalType::Text { max: Some(m) } if *m != u32::MAX => {
            json!({ "type": "string", "maxLength": m })
        }
        CanonicalType::Text { .. } => json!({ "type": "string" }),
        CanonicalType::Bool => json!({ "type": "boolean" }),
        CanonicalType::DateTime { .. } => json!({ "type": "string", "format": "date-time" }),
        CanonicalType::Date => json!({ "type": "string", "format": "date" }),
        CanonicalType::Time { .. } => json!({ "type": "string" }),
        CanonicalType::Json => json!({}),
        CanonicalType::Uuid => json!({ "type": "string", "format": "uuid" }),
        CanonicalType::Binary { .. } => json!({ "type": "string", "contentEncoding": "base64" }),
        CanonicalType::Enum { name } => {
            let resolved = pascal_case(&declared_enum_name(name, schema));
            json!({ "$ref": format!("#/components/schemas/{resolved}") })
        }
        CanonicalType::Array { element } => {
            json!({ "type": "array", "items": type_schema(element, schema) })
        }
        CanonicalType::Custom { raw } => json!({ "description": format!("SQL type: {raw}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_openapi_components() {
        let sql = "CREATE TYPE role AS ENUM ('admin','member');
            CREATE TABLE users (id BIGSERIAL PRIMARY KEY, role role NOT NULL, bio TEXT);";
        let schema = sql_pg::parse(sql).expect("parse");
        let out = emit(&schema);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["openapi"], "3.1.0");
        let users = &v["components"]["schemas"]["Users"];
        assert_eq!(users["type"], "object");
        assert_eq!(users["properties"]["id"]["format"], "int64");
        assert_eq!(
            users["properties"]["role"]["$ref"],
            "#/components/schemas/Role"
        );
        assert_eq!(users["properties"]["bio"]["type"][1], "null");
        assert!(v["components"]["schemas"]["Role"]["enum"].is_array());
    }
}
