//! Coerce neutral [`Value`]s to the target table's [`DataType`]s.
//!
//! This is the "convert to the schema" step. Sources hand us values typed
//! however they read them; before upserting we project each row onto the
//! target schema (column order + type) so the sink can write it without
//! guessing.

use crate::error::{Error, Result};
use crate::model::{DataType, Row, TableSchema, Value};

/// Convert a batch of rows to the target schema.
///
/// Each output row has exactly the target columns, in target order. A source
/// value is matched to a target column by (case-insensitive) name; a column
/// with no matching source value becomes `NULL`.
pub fn convert_rows(rows: &[Row], schema: &TableSchema) -> Result<Vec<Vec<Value>>> {
    rows.iter().map(|row| convert_row(row, schema)).collect()
}

/// Convert a single row to the target column order.
pub fn convert_row(row: &Row, schema: &TableSchema) -> Result<Vec<Value>> {
    schema
        .columns
        .iter()
        .map(|col| {
            let raw = row.get(&col.name).cloned().unwrap_or(Value::Null);
            if raw.is_null() {
                if !col.nullable {
                    return Err(Error::convert(
                        &col.name,
                        "source value is NULL but target column is NOT NULL",
                    ));
                }
                return Ok(Value::Null);
            }
            coerce(&col.name, raw, &col.data_type)
        })
        .collect()
}

/// Coerce one (non-null) value to a target type.
pub fn coerce(column: &str, value: Value, target: &DataType) -> Result<Value> {
    if value.is_null() {
        return Ok(Value::Null);
    }

    let err = |v: &Value| {
        Error::convert(
            column,
            format!("cannot convert {} to {target:?}", v.type_name()),
        )
    };

    let out = match target {
        DataType::Bool => match value {
            Value::Bool(b) => Value::Bool(b),
            Value::Int64(i) => Value::Bool(i != 0),
            Value::String(ref s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "t" | "1" => Value::Bool(true),
                "false" | "f" | "0" => Value::Bool(false),
                _ => return Err(err(&value)),
            },
            _ => return Err(err(&value)),
        },

        DataType::Int64 => match value {
            Value::Int64(i) => Value::Int64(i),
            Value::Bool(b) => Value::Int64(b as i64),
            Value::Float64(f) if f.fract() == 0.0 => Value::Int64(f as i64),
            Value::Numeric(ref s) | Value::String(ref s) => s
                .trim()
                .parse::<i64>()
                .map(Value::Int64)
                .map_err(|_| err(&value))?,
            _ => return Err(err(&value)),
        },

        DataType::Float64 => match value {
            Value::Float64(f) => Value::Float64(f),
            Value::Int64(i) => Value::Float64(i as f64),
            Value::Numeric(ref s) | Value::String(ref s) => s
                .trim()
                .parse::<f64>()
                .map(Value::Float64)
                .map_err(|_| err(&value))?,
            _ => return Err(err(&value)),
        },

        DataType::Numeric => match value {
            Value::Numeric(s) => Value::Numeric(s),
            Value::Int64(i) => Value::Numeric(i.to_string()),
            Value::Float64(f) => Value::Numeric(f.to_string()),
            Value::String(s) => Value::Numeric(s),
            _ => return Err(err(&value)),
        },

        DataType::String => match value {
            Value::String(s) => Value::String(s),
            Value::Bool(b) => Value::String(b.to_string()),
            Value::Int64(i) => Value::String(i.to_string()),
            Value::Float64(f) => Value::String(f.to_string()),
            Value::Numeric(s) | Value::Date(s) | Value::Timestamp(s) => Value::String(s),
            Value::Json(j) => Value::String(j.to_string()),
            _ => return Err(err(&value)),
        },

        DataType::Bytes => match value {
            Value::Bytes(b) => Value::Bytes(b),
            // A string source is assumed to be base64 (how BigQuery returns BYTES).
            Value::String(ref s) => {
                use base64::prelude::*;
                BASE64_STANDARD
                    .decode(s.trim())
                    .map(Value::Bytes)
                    .map_err(|_| err(&value))?
            }
            _ => return Err(err(&value)),
        },

        DataType::Date => match value {
            Value::Date(s) | Value::String(s) => Value::Date(s),
            _ => return Err(err(&value)),
        },

        DataType::Timestamp => match value {
            Value::Timestamp(s) | Value::String(s) => Value::Timestamp(s),
            _ => return Err(err(&value)),
        },

        DataType::Json => match value {
            Value::Json(j) => Value::Json(j),
            Value::String(ref s) => serde_json::from_str(s)
                .map(Value::Json)
                .map_err(|_| err(&value))?,
            _ => return Err(err(&value)),
        },

        DataType::Array(inner) => match value {
            Value::Array(items) => {
                let converted = items
                    .into_iter()
                    .map(|v| coerce(column, v, inner))
                    .collect::<Result<Vec<_>>>()?;
                Value::Array(converted)
            }
            _ => return Err(err(&value)),
        },
    };

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, dt: DataType, nullable: bool) -> Column {
        Column {
            name: name.to_string(),
            data_type: dt,
            nullable,
        }
    }

    use crate::model::Column;

    #[test]
    fn widens_int_to_numeric_and_float() {
        assert_eq!(
            coerce("c", Value::Int64(5), &DataType::Numeric).unwrap(),
            Value::Numeric("5".into())
        );
        assert_eq!(
            coerce("c", Value::Int64(5), &DataType::Float64).unwrap(),
            Value::Float64(5.0)
        );
    }

    #[test]
    fn parses_strings_into_scalars() {
        assert_eq!(
            coerce("c", Value::String("42".into()), &DataType::Int64).unwrap(),
            Value::Int64(42)
        );
        assert_eq!(
            coerce("c", Value::String("true".into()), &DataType::Bool).unwrap(),
            Value::Bool(true)
        );
    }

    #[test]
    fn rejects_lossy_float_to_int() {
        assert!(coerce("c", Value::Float64(1.5), &DataType::Int64).is_err());
    }

    #[test]
    fn coerces_array_elements() {
        let v = Value::Array(vec![Value::Int64(1), Value::String("2".into())]);
        let out = coerce("c", v, &DataType::Array(Box::new(DataType::Numeric))).unwrap();
        assert_eq!(
            out,
            Value::Array(vec![Value::Numeric("1".into()), Value::Numeric("2".into())])
        );
    }

    #[test]
    fn convert_row_projects_onto_schema_order() {
        let schema = TableSchema {
            table: "T".into(),
            columns: vec![
                col("Id", DataType::Int64, false),
                col("Name", DataType::String, true),
                col("Score", DataType::Float64, true),
            ],
            primary_key: vec!["Id".into()],
        };

        // Note: out-of-order, case-different, and a missing column (Score).
        let mut row = Row::new();
        row.insert("name", Value::String("alice".into()));
        row.insert("ID", Value::Int64(7));

        let out = convert_row(&row, &schema).unwrap();
        assert_eq!(
            out,
            vec![
                Value::Int64(7),
                Value::String("alice".into()),
                Value::Null, // missing -> NULL (column is nullable)
            ]
        );
    }

    #[test]
    fn null_into_not_null_column_is_error() {
        let schema = TableSchema {
            table: "T".into(),
            columns: vec![col("Id", DataType::Int64, false)],
            primary_key: vec!["Id".into()],
        };
        let row = Row::new(); // Id missing -> NULL
        assert!(convert_row(&row, &schema).is_err());
    }
}
