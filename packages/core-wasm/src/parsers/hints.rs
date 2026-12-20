//! Relationship cardinality written as a comment in the source SQL.
//!
//! A foreign key carries three of the four crow's-foot marks: unique tells you
//! one from many, nullable tells you optional from mandatory at the parent end.
//! The fourth — whether a parent must have at least one child — is a business
//! rule that no DDL can state, so `0..N` and `1..N` look identical to a parser.
//!
//! This reads that missing half out of an annotation:
//!
//! ```sql
//! -- @rel posts.author_id 1..N
//! CREATE TABLE posts (
//!   author_id BIGINT NOT NULL REFERENCES users(id)  -- @rel posts.author_id 1..N
//! );
//! ```
//!
//! The reference is written out in full (`table.column`) rather than inferred
//! from where the comment sits. Position-based association would depend on
//! formatting — a reformat or a moved column would silently retarget or drop
//! the hint — while a qualified name means the annotation can live anywhere in
//! the file and still says exactly what it applies to.
//!
//! Scanning text is the only option here: `sqlparser` discards comments during
//! tokenization, so by the time there is an AST the annotation is gone. The
//! scanner is deliberately literal — it walks the input tracking string
//! literals and block comments so an `@rel` inside a quoted value or a `/* */`
//! run is not mistaken for one.

use crate::ir::{ForeignKey, RelationHint, Schema};

/// The marker that introduces an annotation inside a `--` comment.
const MARKER: &str = "@rel";
/// The marker for a reference the DDL does not declare.
const REF_MARKER: &str = "@ref";

/// A reference written as `-- @ref <table>.<column> -> <table>.<column>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefHint {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

/// Collect every `-- @ref child.col -> parent.col` in `sql`.
///
/// This is how a relationship the database does not enforce gets recorded in
/// plain SQL — typically one `relations` inferred and someone accepted. It
/// becomes an *unenforced* foreign key: drawn in the diagram, used by code
/// generation and docs, but never emitted as a `FOREIGN KEY` constraint, which
/// is exactly the status of a reference nobody declared. As with `@rel`, a
/// malformed annotation is skipped rather than failing the parse.
pub fn scan_refs(sql: &str) -> Vec<RefHint> {
    line_comments(sql)
        .into_iter()
        .filter_map(parse_ref_annotation)
        .collect()
}

/// Attach each `@ref` in `sql` to `schema` as an unenforced foreign key on its
/// table. A hint naming a table that is not in the schema, or one the table
/// already declares, changes nothing.
pub fn apply_refs(schema: &mut Schema, sql: &str) {
    for hint in scan_refs(sql) {
        let Some(table) = schema
            .tables
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&hint.from_table))
        else {
            continue;
        };
        let duplicate = table.foreign_keys.iter().any(|fk| {
            fk.columns.len() == 1
                && fk.columns[0].eq_ignore_ascii_case(&hint.from_column)
                && fk.ref_table.eq_ignore_ascii_case(&hint.to_table)
        });
        if duplicate {
            continue;
        }
        table.foreign_keys.push(ForeignKey {
            name: None,
            columns: vec![hint.from_column],
            ref_table: hint.to_table,
            ref_schema: None,
            ref_columns: vec![hint.to_column],
            on_delete: None,
            on_update: None,
            enforced: false,
        });
    }
}

/// `@ref <table>.<column> -> <table>.<column>` out of one comment's text.
fn parse_ref_annotation(comment: &str) -> Option<RefHint> {
    let at = comment.find(REF_MARKER)?;
    let rest = &comment[at + REF_MARKER.len()..];
    let (from, after) = take_target(rest)?;
    let after = after.trim_start().strip_prefix("->")?;
    let (to, _) = take_target(after)?;
    let (from_table, from_column) = rsplit_unquoted_dot(&from)?;
    let (to_table, to_column) = rsplit_unquoted_dot(&to)?;
    let hint = RefHint {
        from_table: unquote(&from_table).to_string(),
        from_column: unquote(&from_column).to_string(),
        to_table: unquote(&to_table).to_string(),
        to_column: unquote(&to_column).to_string(),
    };
    let parts = [
        &hint.from_table,
        &hint.from_column,
        &hint.to_table,
        &hint.to_column,
    ];
    if parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    Some(hint)
}

/// Collect every `-- @rel <table>.<column> <min>..<max>` in `sql`.
///
/// Unparseable annotations are skipped rather than reported: a hint is an
/// optional embellishment on a schema that parses fine without it, and failing
/// the whole parse over a typo in a comment would be a poor trade.
pub fn scan(sql: &str) -> Vec<RelationHint> {
    let mut hints = Vec::new();
    for comment in line_comments(sql) {
        if let Some(hint) = parse_annotation(comment) {
            hints.push(hint);
        }
    }
    hints
}

/// The text of every `--` comment, with quoted strings and `/* */` blocks
/// skipped so a `--` inside either is not mistaken for a comment.
fn line_comments(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                if let Some(text) = sql.get(start..end) {
                    out.push(text);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// `@rel <table>.<column> <min>..<max>` out of one comment's text.
fn parse_annotation(comment: &str) -> Option<RelationHint> {
    let at = comment.find(MARKER)?;
    let rest = &comment[at + MARKER.len()..];

    // The target is read with its quoting respected rather than split on
    // whitespace, so `"my posts"."author id"` stays one reference.
    let (target, after) = take_target(rest)?;
    let (table, column) = rsplit_unquoted_dot(&target)?;
    if table.is_empty() || column.is_empty() {
        return None;
    }

    let (min, max) = after.split_whitespace().next()?.split_once("..")?;
    let optional = match min.trim() {
        "0" => true,
        "1" => false,
        _ => return None,
    };
    let many = match max.trim() {
        "N" | "n" | "*" | "many" => true,
        "1" => false,
        _ => return None,
    };

    Some(RelationHint {
        table: unquote(&table).to_string(),
        column: unquote(&column).to_string(),
        many,
        optional,
    })
}

/// Take the `table.column` reference off the front of `rest`, honouring
/// quoting, and return it with whatever follows.
fn take_target(rest: &str) -> Option<(String, &str)> {
    let trimmed = rest.trim_start();
    let offset = rest.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q || (q == b'[' && b == b']') {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'`' || b == b'[' {
                    quote = Some(if b == b'[' { b'[' } else { b });
                } else if b.is_ascii_whitespace() {
                    break;
                }
            }
        }
        i += 1;
    }
    if i == 0 {
        return None;
    }
    Some((trimmed[..i].to_string(), &rest[offset + i..]))
}

/// Split on the last `.` that is not inside quotes.
fn rsplit_unquoted_dot(target: &str) -> Option<(String, String)> {
    let bytes = target.as_bytes();
    let mut quote: Option<u8> = None;
    let mut split = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q || (q == b'[' && b == b']') {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'`' || b == b'[' {
                    quote = Some(if b == b'[' { b'[' } else { b });
                } else if b == b'.' {
                    split = Some(i);
                }
            }
        }
    }
    let at = split?;
    Some((target[..at].to_string(), target[at + 1..].to_string()))
}

/// Strip one layer of `"`, `` ` `` or `[]` quoting from an identifier.
fn unquote(ident: &str) -> &str {
    let t = ident.trim();
    let bytes = t.as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(b'"'), Some(b'"')) | (Some(b'`'), Some(b'`')) | (Some(b'['), Some(b']'))
            if t.len() >= 2 =>
        {
            &t[1..t.len() - 1]
        }
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_qualified_annotation() {
        let hints = scan("-- @rel posts.author_id 1..N\nCREATE TABLE posts (id INT);");
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].table, "posts");
        assert_eq!(hints[0].column, "author_id");
        assert!(hints[0].many);
        assert!(!hints[0].optional);
    }

    #[test]
    fn reads_every_range_spelling() {
        let cases = [
            ("0..N", true, true),
            ("1..N", true, false),
            ("0..*", true, true),
            ("0..1", false, true),
            ("1..1", false, false),
        ];
        for (range, many, optional) in cases {
            let h = scan(&format!("-- @rel t.c {range}"));
            assert_eq!(h.len(), 1, "{range}");
            assert_eq!(h[0].many, many, "{range} many");
            assert_eq!(h[0].optional, optional, "{range} optional");
        }
    }

    #[test]
    fn finds_an_annotation_trailing_a_column() {
        let sql =
            "CREATE TABLE posts (\n  author_id INT NOT NULL  -- @rel posts.author_id 1..N\n);";
        assert_eq!(scan(sql).len(), 1);
    }

    #[test]
    fn collects_several() {
        let sql = "-- @rel a.b 1..N\n-- @rel c.d 0..1\n";
        let h = scan(sql);
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].column, "d");
    }

    #[test]
    fn unquotes_identifiers() {
        let h = scan(r#"-- @rel "my posts"."author id" 1..N"#);
        assert_eq!(h[0].table, "my posts");
        assert_eq!(h[0].column, "author id");
    }

    /// A schema parses fine without hints, so a malformed one is skipped
    /// rather than failing the parse.
    #[test]
    fn skips_malformed_annotations() {
        for bad in [
            "-- @rel",
            "-- @rel posts",           // no column
            "-- @rel posts.author_id", // no range
            "-- @rel posts.author_id 2..N",
            "-- @rel posts.author_id 1..7",
            "-- @rel .author_id 1..N",
            "-- @rel posts. 1..N",
        ] {
            assert!(scan(bad).is_empty(), "{bad}");
        }
    }

    /// An `@rel` that is data, not an annotation, must not be picked up.
    #[test]
    fn ignores_markers_inside_string_literals() {
        let sql = "INSERT INTO t VALUES ('-- @rel posts.author_id 1..N');";
        assert!(scan(sql).is_empty());
    }

    #[test]
    fn ignores_markers_inside_block_comments() {
        let sql = "/* -- @rel posts.author_id 1..N */ CREATE TABLE t (id INT);";
        assert!(scan(sql).is_empty());
    }

    #[test]
    fn handles_an_escaped_quote_inside_a_literal() {
        let sql = "INSERT INTO t VALUES ('it\\'s -- @rel a.b 1..N');\n-- @rel c.d 0..1";
        let h = scan(sql);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].table, "c");
    }

    #[test]
    fn an_unterminated_block_comment_does_not_hang() {
        assert!(scan("/* never closed").is_empty());
    }

    // ─── @ref ───────────────────────────────────────────────────────────────

    fn r(from: (&str, &str), to: (&str, &str)) -> RefHint {
        RefHint {
            from_table: from.0.into(),
            from_column: from.1.into(),
            to_table: to.0.into(),
            to_column: to.1.into(),
        }
    }

    #[test]
    fn a_ref_annotation_is_read() {
        assert_eq!(
            scan_refs("-- @ref orders.customer_id -> customers.id"),
            vec![r(("orders", "customer_id"), ("customers", "id"))]
        );
    }

    #[test]
    fn quoted_identifiers_survive_in_a_ref() {
        assert_eq!(
            scan_refs(r#"-- @ref "line items"."order id" -> [orders].`id`"#),
            vec![r(("line items", "order id"), ("orders", "id"))]
        );
    }

    #[test]
    fn a_malformed_ref_is_skipped_not_fatal() {
        assert!(scan_refs("-- @ref orders.customer_id customers.id").is_empty());
        assert!(scan_refs("-- @ref orders -> customers.id").is_empty());
        assert!(scan_refs("-- @ref orders.customer_id ->").is_empty());
    }

    #[test]
    fn a_ref_inside_a_string_or_block_comment_is_not_one() {
        assert!(scan_refs("SELECT '-- @ref a.b -> c.d'; /* -- @ref a.b -> c.d */").is_empty());
    }

    #[test]
    fn rel_and_ref_do_not_read_each_other() {
        assert!(scan("-- @ref orders.customer_id -> customers.id").is_empty());
        assert!(scan_refs("-- @rel orders.customer_id 1..N").is_empty());
    }

    const SHOP: &str = "
        CREATE TABLE customers (id INT PRIMARY KEY);
        CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
        -- @ref orders.customer_id -> customers.id
    ";

    #[test]
    fn every_sql_dialect_turns_a_ref_into_an_unenforced_foreign_key() {
        for dialect in ["postgres", "mysql", "sqlite", "mssql"] {
            let schema = crate::parsers::dispatch(SHOP, dialect).expect(dialect);
            let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
            assert_eq!(orders.foreign_keys.len(), 1, "{dialect}");
            let fk = &orders.foreign_keys[0];
            assert!(
                !fk.enforced,
                "{dialect}: a @ref is a reference, not a constraint"
            );
            assert_eq!(
                (
                    fk.columns.as_slice(),
                    fk.ref_table.as_str(),
                    fk.ref_columns.as_slice()
                ),
                (
                    &["customer_id".to_string()][..],
                    "customers",
                    &["id".to_string()][..]
                ),
                "{dialect}"
            );
        }
    }

    #[test]
    fn a_ref_is_never_emitted_as_a_constraint() {
        let schema = crate::parsers::sql_pg::parse(SHOP).unwrap();
        let ddl = crate::emitters::dispatch(&schema, "postgres").unwrap();
        assert!(!ddl.to_uppercase().contains("FOREIGN KEY"), "{ddl}");
    }

    #[test]
    fn an_accepted_reference_is_no_longer_a_candidate() {
        let without = crate::parsers::sql_pg::parse(&SHOP.replace("-- @ref", "--")).unwrap();
        assert_eq!(crate::analyze::infer_relations(&without).len(), 1);
        let with = crate::parsers::sql_pg::parse(SHOP).unwrap();
        assert!(crate::analyze::infer_relations(&with).is_empty());
    }

    #[test]
    fn a_ref_to_an_unknown_table_or_a_declared_one_changes_nothing() {
        let schema = crate::parsers::sql_pg::parse(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY,
                                  customer_id INT REFERENCES customers(id));
             -- @ref orders.customer_id -> customers.id
             -- @ref nowhere.x -> customers.id",
        )
        .unwrap();
        let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        assert!(orders.foreign_keys[0].enforced, "the declared one stays");
    }
}
