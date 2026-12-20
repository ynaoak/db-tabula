//! Unenforced references, written back as `-- @ref` comments.
//!
//! A soft reference — Tabula's `~>`, or a `-- @ref` accepted from
//! `relations` — is a foreign key the database does not enforce. The SQL
//! emitters rightly never write it as a `FOREIGN KEY` constraint, but they
//! used to drop it altogether, so converting a schema from one SQL dialect to
//! another, or from Tabula to SQL, silently lost every reference nobody had
//! declared. Writing each one as the comment the SQL parsers read
//! (`parsers::hints`) makes the round trip lossless.

use crate::ir::Schema;

/// One `-- @ref` line per unenforced single-column reference, after a header
/// line, or nothing at all when there are none.
///
/// `@ref` names one column on each side, so a composite soft reference cannot
/// be written as one. It gets a plain comment saying so instead of vanishing
/// without a trace.
pub fn comments(schema: &Schema) -> Option<String> {
    let mut lines = Vec::new();
    for table in &schema.tables {
        for fk in table.foreign_keys.iter().filter(|fk| !fk.enforced) {
            match (fk.columns.as_slice(), fk.ref_columns.as_slice()) {
                ([column], [key]) => lines.push(format!(
                    "-- @ref {}.{} -> {}.{}",
                    ident(&table.name),
                    ident(column),
                    ident(&fk.ref_table),
                    ident(key)
                )),
                _ => lines.push(format!(
                    "-- (unenforced reference {}({}) -> {}({}) spans several columns; \
                     a comment cannot carry it)",
                    table.name,
                    fk.columns.join(", "),
                    fk.ref_table,
                    fk.ref_columns.join(", ")
                )),
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    // The header must not itself contain the marker, or it would be read as
    // a malformed annotation.
    lines.insert(
        0,
        "-- Unenforced references (not constraints; read back by db-tabula):".to_string(),
    );
    Some(lines.join("\n"))
}

/// An identifier as the `@ref` reader wants it: bare when it can be, double
/// quoted when it holds anything that would split it.
fn ident(name: &str) -> String {
    if !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        name.to_string()
    } else {
        format!("\"{name}\"")
    }
}

#[cfg(test)]
mod tests {
    use crate::parsers::{dispatch, sql_pg};

    const SOFT: &str = "
        CREATE TABLE customers (id INT PRIMARY KEY);
        CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
        -- @ref orders.customer_id -> customers.id
    ";

    fn soft_fk(schema: &crate::ir::Schema) -> Option<&crate::ir::ForeignKey> {
        schema
            .tables
            .iter()
            .find(|t| t.name == "orders")?
            .foreign_keys
            .first()
    }

    #[test]
    fn a_soft_reference_survives_conversion_between_every_pair_of_sql_dialects() {
        for from in ["postgres", "mysql", "sqlite", "mssql"] {
            let schema = dispatch(SOFT, from).expect(from);
            for to in ["postgres", "mysql", "sqlite", "mssql"] {
                let sql = crate::emitters::dispatch(&schema, to).expect(to);
                assert!(
                    !sql.to_uppercase().contains("FOREIGN KEY"),
                    "{from} → {to}: still never a constraint\n{sql}"
                );
                let back =
                    dispatch(&sql, to).unwrap_or_else(|e| panic!("{from} → {to}: {e}\n{sql}"));
                let fk = soft_fk(&back).unwrap_or_else(|| panic!("{from} → {to} lost it\n{sql}"));
                assert!(!fk.enforced, "{from} → {to}");
                assert_eq!(fk.ref_table, "customers", "{from} → {to}");
            }
        }
    }

    #[test]
    fn a_tabula_soft_reference_reaches_sql() {
        let schema = dispatch(
            "table customers { id int @pk }
             table orders { id int @pk
                            customer_id int ~> customers.id }",
            "tabula",
        )
        .expect("tabula");
        let sql = crate::emitters::dispatch(&schema, "postgres").unwrap();
        assert!(
            sql.contains("-- @ref orders.customer_id -> customers.id"),
            "{sql}"
        );
        let back = sql_pg::parse(&sql).unwrap();
        assert!(soft_fk(&back).is_some_and(|fk| !fk.enforced));
    }

    #[test]
    fn enforced_keys_are_not_repeated_as_comments() {
        let schema = sql_pg::parse(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT REFERENCES customers(id));",
        )
        .unwrap();
        let sql = crate::emitters::dispatch(&schema, "postgres").unwrap();
        assert!(!sql.contains("@ref"), "{sql}");
        assert!(
            sql.contains("FOREIGN KEY") || sql.contains("REFERENCES"),
            "{sql}"
        );
    }

    #[test]
    fn names_that_need_quoting_are_quoted() {
        let mut schema = sql_pg::parse(SOFT).unwrap();
        schema.tables[1].name = "line items".into();
        let text = super::comments(&schema).unwrap();
        assert!(
            text.contains("-- @ref \"line items\".customer_id -> customers.id"),
            "{text}"
        );
        // And the reader takes it back.
        let refs = crate::parsers::hints::scan_refs(&text);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].from_table, "line items");
    }

    #[test]
    fn a_composite_soft_reference_is_noted_not_dropped() {
        let mut schema = sql_pg::parse(SOFT).unwrap();
        let fk = &mut schema.tables[1].foreign_keys[0];
        fk.columns.push("region".into());
        fk.ref_columns.push("region".into());
        let text = super::comments(&schema).unwrap();
        assert!(text.contains("spans several columns"), "{text}");
        assert!(crate::parsers::hints::scan_refs(&text).is_empty());
    }

    #[test]
    fn nothing_is_written_without_soft_references() {
        assert!(super::comments(&sql_pg::parse("CREATE TABLE t (id INT);").unwrap()).is_none());
    }
}
