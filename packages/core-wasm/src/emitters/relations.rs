//! Foreign-key–derived relations shared by the model code emitters.
//!
//! Turns the IR's foreign keys into navigation relations so generated models
//! can expose object references in addition to scalar columns:
//!   * **belongs-to** (to-one): from a table's own foreign keys.
//!   * **has-many** (to-many): from foreign keys in *other* tables that point
//!     back at this table.

use crate::ir::Schema;

/// A navigation relation rendered as an object/collection field on a model.
pub struct Relation {
    /// Suggested field/property base name (snake_case-ish; emitters re-case it).
    pub field: String,
    /// Related table name (original casing).
    pub target_table: String,
    /// `true` for a to-many relation (has-many), `false` for to-one (belongs-to).
    pub to_many: bool,
    /// `true` if a to-one relation is optional (its FK column is nullable).
    pub optional: bool,
}

/// Compute the relations for a single table.
pub fn relations_for(table_name: &str, schema: &Schema) -> Vec<Relation> {
    let mut out: Vec<Relation> = Vec::new();
    // Seed the used-names set with the table's own column names so a relation
    // field never collides with a scalar column (e.g. column `author` + FK
    // `author_id`).
    let mut used: Vec<String> = schema
        .tables
        .iter()
        .find(|t| t.name == table_name)
        .map(|t| t.columns.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();

    // belongs-to: this table's own foreign keys.
    if let Some(t) = schema.tables.iter().find(|t| t.name == table_name) {
        for fk in &t.foreign_keys {
            let optional = fk.columns.iter().any(|c| {
                t.columns
                    .iter()
                    .find(|col| &col.name == c)
                    .map(|col| col.nullable)
                    .unwrap_or(false)
            });
            let base = belongs_to_name(fk.columns.first().map(String::as_str), &fk.ref_table);
            out.push(Relation {
                field: dedup(base, &mut used),
                target_table: fk.ref_table.clone(),
                to_many: false,
                optional,
            });
        }
    }

    // has-many: foreign keys in other tables that reference this table.
    for other in &schema.tables {
        if other.name == table_name {
            continue;
        }
        for fk in &other.foreign_keys {
            if fk.ref_table == table_name {
                let base = other.name.clone();
                out.push(Relation {
                    field: dedup(base, &mut used),
                    target_table: other.name.clone(),
                    to_many: true,
                    optional: false,
                });
            }
        }
    }

    out
}

/// Derive a to-one relation name: a single `*_id` column drops the suffix
/// (`author_id` → `author`); otherwise fall back to the target table name.
fn belongs_to_name(first_col: Option<&str>, ref_table: &str) -> String {
    match first_col {
        Some(c) if c.len() > 3 && c.to_lowercase().ends_with("_id") => c[..c.len() - 3].to_string(),
        _ => ref_table.to_string(),
    }
}

/// Ensure a field name is unique within the table (suffix `_2`, `_3`, …).
fn dedup(base: String, used: &mut Vec<String>) -> String {
    if !used.contains(&base) {
        used.push(base.clone());
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}_{n}");
        if !used.contains(&candidate) {
            used.push(candidate.clone());
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn computes_belongs_to_and_has_many() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (author_id) REFERENCES users(id));
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let posts = relations_for("posts", &schema);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].field, "author");
        assert_eq!(posts[0].target_table, "users");
        assert!(!posts[0].to_many);

        let users = relations_for("users", &schema);
        assert_eq!(users.len(), 1);
        assert!(users[0].to_many);
        assert_eq!(users[0].target_table, "posts");
    }
}
