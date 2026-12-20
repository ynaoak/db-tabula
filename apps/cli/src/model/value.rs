//! The neutral cell value type and row container.

/// A single cell value, independent of any particular database.
///
/// Integers are kept as `i64`, decimals as their textual form (`Numeric`) so
/// no precision is lost crossing BigQuery `NUMERIC`/`BIGNUMERIC` and Spanner
/// `NUMERIC`. Temporal values are kept as their canonical string forms
/// (`DATE` = `YYYY-MM-DD`, `TIMESTAMP` = RFC 3339) which both APIs accept.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int64(i64),
    Float64(f64),
    /// Arbitrary-precision decimal, kept as text to avoid precision loss.
    Numeric(String),
    String(String),
    Bytes(Vec<u8>),
    /// Calendar date, `YYYY-MM-DD`.
    Date(String),
    /// Instant, RFC 3339 (e.g. `2024-01-02T03:04:05.678Z`).
    Timestamp(String),
    Json(serde_json::Value),
    Array(Vec<Value>),
}

impl Value {
    /// True for the SQL `NULL` value.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Short type name, used in conversion error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Bool(_) => "BOOL",
            Value::Int64(_) => "INT64",
            Value::Float64(_) => "FLOAT64",
            Value::Numeric(_) => "NUMERIC",
            Value::String(_) => "STRING",
            Value::Bytes(_) => "BYTES",
            Value::Date(_) => "DATE",
            Value::Timestamp(_) => "TIMESTAMP",
            Value::Json(_) => "JSON",
            Value::Array(_) => "ARRAY",
        }
    }
}

/// One row of data, addressed by column name.
///
/// Cells are kept in **insertion order** (so a result set preserves its column
/// order). Column names are stored verbatim; lookups are case-insensitive to
/// bridge BigQuery (case-sensitive) and Spanner (case-preserving,
/// case-insensitive) identifier rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    cells: Vec<(String, Value)>,
}

impl Row {
    pub fn new() -> Self {
        Row::default()
    }

    /// Insert (or, if the column already exists, replace) a cell.
    pub fn insert(&mut self, column: impl Into<String>, value: Value) {
        let column = column.into();
        if let Some(slot) = self.cells.iter_mut().find(|(k, _)| *k == column) {
            slot.1 = value;
        } else {
            self.cells.push((column, value));
        }
    }

    /// Case-insensitive column lookup.
    pub fn get(&self, column: &str) -> Option<&Value> {
        // Exact match first, then case-insensitive.
        if let Some((_, v)) = self.cells.iter().find(|(k, _)| k == column) {
            return Some(v);
        }
        self.cells
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(column))
            .map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Column names, in insertion order.
    pub fn columns(&self) -> impl Iterator<Item = &str> {
        self.cells.iter().map(|(k, _)| k.as_str())
    }
}

impl FromIterator<(String, Value)> for Row {
    fn from_iter<T: IntoIterator<Item = (String, Value)>>(iter: T) -> Self {
        let mut row = Row::new();
        for (k, v) in iter {
            row.insert(k, v);
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_insertion_order() {
        let mut r = Row::new();
        r.insert("zebra", Value::Int64(1));
        r.insert("apple", Value::Int64(2));
        r.insert("mango", Value::Int64(3));
        let cols: Vec<&str> = r.columns().collect();
        assert_eq!(cols, ["zebra", "apple", "mango"]);
    }

    #[test]
    fn insert_replaces_existing_column_in_place() {
        let mut r = Row::new();
        r.insert("a", Value::Int64(1));
        r.insert("b", Value::Int64(2));
        r.insert("a", Value::Int64(9));
        assert_eq!(r.len(), 2);
        assert_eq!(r.get("a"), Some(&Value::Int64(9)));
        let cols: Vec<&str> = r.columns().collect();
        assert_eq!(cols, ["a", "b"]); // order unchanged
    }

    #[test]
    fn get_is_case_insensitive() {
        let mut r = Row::new();
        r.insert("Name", Value::String("x".into()));
        assert_eq!(r.get("name"), Some(&Value::String("x".into())));
        assert_eq!(r.get("NAME"), Some(&Value::String("x".into())));
    }
}
