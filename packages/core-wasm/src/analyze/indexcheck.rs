//! Heuristic query-vs-index matching.
//!
//! [`check_indexes`] parses the representative SQL of each
//! [`super::digest::DigestGroup`] with `sqlparser` and checks, per table, how
//! its `WHERE`/`JOIN ON`/`ORDER BY` columns relate to the indexes declared on
//! that table in the [`crate::ir::Schema`]. It reports two things:
//!
//! - **Missing indexes**: query shapes whose leading predicate column isn't
//!   the leading column of any existing index (candidate suggestions).
//! - **Unused indexes**: non-unique, non-primary-key indexes that no
//!   analysed query shape ever leads with.
//!
//! This is a **heuristic advisor**, deliberately modelled after
//! `pt-query-digest --report`, not a query planner: there's no cardinality
//! estimation, no cost model, and no `EXPLAIN`. It only looks at *shape*
//! (which columns appear in equality/range/join/order-by position) and
//! reports candidates for a human — or a smarter tool — to evaluate.
//!
//! ## Leftmost-prefix coverage rule (exact)
//!
//! For each table referenced by a query, we compute an **anchor column**:
//! the first equality-predicate column encountered (`col = ?`, `col IN
//! (?)`, or a `JOIN ON` equality on that column), in source order; if there
//! is no equality predicate, the first `ORDER BY` column on that table
//! instead. Range predicates (`col > ?`, `BETWEEN`) never serve as the
//! anchor on their own — they only ever contribute a *second* suggested
//! column, after the equality columns (see below) — because for the
//! leftmost-prefix rule what matters is what an index would need to *lead*
//! with to be useful for narrowing the equality/lookup, not the range scan.
//!
//! A table+query pair is **covered** if some index on that table (the
//! table's declared `indexes`, plus its `primary_key` treated as an
//! implicit unique index) has the anchor column as its first
//! (leftmost) column — a case-insensitive string match, ignoring how many
//! columns the index has after that. This is the standard "leftmost prefix"
//! rule: an index on `(a, b, c)` satisfies an anchor of `a`, but not an
//! anchor of `b` or `c` alone.
//!
//! If no index covers the anchor, the query contributes a **missing index**
//! suggestion for that table: `columns` = the deduplicated equality columns
//! in source order, followed by the first range column (if any and not
//! already present) — the classic "equality columns, then one range column"
//! index shape. Suggestions are deduplicated by `(table, columns)`,
//! summing `calls` and keeping up to 3 contributing fingerprints.
//!
//! Any index actually used as an anchor match (by any query) is recorded;
//! after processing all groups, every table index that is **not** unique
//! and was **never** used this way is reported as unused. Unique indexes
//! (and the primary key, which isn't in `Table::indexes` at all) are
//! excluded from "unused" reporting on purpose — they exist to enforce a
//! constraint, not just to accelerate reads, so an index scan never touching
//! them doesn't mean they're dead weight.
//!
//! ## Scope / known limitations (by design, not bugs)
//!
//! - Only `SELECT` / `UPDATE` / `DELETE` are analysed; anything else
//!   (`INSERT`, DDL, ...) or anything that fails to parse counts toward
//!   `skipped`.
//! - Only plain `FROM table [AS alias]` and plain `JOIN table [AS alias]`
//!   relations are resolved. Derived tables/subqueries, table-valued
//!   functions, and CTEs are not walked into — a query whose *only* `FROM`
//!   items are such things contributes nothing and counts toward `skipped`.
//! - A bare (unqualified) column reference is only resolved when the query
//!   touches exactly one table; in a multi-table query, unqualified columns
//!   are ambiguous and ignored.
//! - `OR` branches are not walked (there's no single leftmost-prefix
//!   candidate for an `OR`), nor are subquery/`EXISTS` expressions.
//! - A table referenced by a query but absent from the schema contributes
//!   nothing for that table; if a query has *no* table that resolves against
//!   the schema at all, the whole group counts toward `skipped`.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sqlparser::ast::{
    BinaryOperator, Delete, Expr, FromTable, Join, JoinConstraint, JoinOperator, OrderByExpr,
    OrderByKind, Query, Select, Statement, TableFactor, TableWithJoins,
};
use sqlparser::dialect::{
    Dialect, GenericDialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect, SQLiteDialect,
};
use sqlparser::parser::Parser;

use super::digest::digest;
use super::log::LogEntry;
use crate::ir::{Schema, Table};
use crate::parsers::shared::last_ident;

// ─── Public result types ───────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexReport {
    pub missing: Vec<MissingIndex>,
    pub unused: Vec<UnusedIndex>,
    /// Number of digest groups that contributed nothing (parse failure,
    /// unsupported statement kind, or no table resolvable against the
    /// schema).
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingIndex {
    pub table: String,
    /// Suggested columns: equality columns (source order, deduped), then the
    /// first range column if any.
    pub columns: Vec<String>,
    /// Sum of `calls` across every digest group that motivated this
    /// suggestion.
    pub calls: usize,
    /// Up to 3 representative fingerprints that motivated this suggestion.
    pub fingerprints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnusedIndex {
    pub table: String,
    pub index_name: Option<String>,
    pub columns: Vec<String>,
}

// ─── Entry point ────────────────────────────────────────────────────────────

/// Digest `entries`, parse each group's representative statement under
/// `dialect`, and match the extracted predicate/order-by columns against
/// `schema`'s indexes. See the module docs for the exact rules.
pub fn check_indexes(schema: &Schema, entries: &[LogEntry], dialect: &str) -> IndexReport {
    let groups = digest(entries);
    let dialect_obj = dialect_for(dialect);

    let mut missing_map: HashMap<(String, Vec<String>), MissingAcc> = HashMap::new();
    let mut used_indexes: HashSet<(String, String)> = HashSet::new();
    let mut skipped = 0usize;

    for group in &groups {
        let statements = match Parser::parse_sql(&*dialect_obj, &group.sample) {
            Ok(s) => s,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let Some(stmt) = statements.first() else {
            skipped += 1;
            continue;
        };

        let query_tables = match stmt {
            Statement::Query(q) => extract_from_query(q),
            Statement::Update {
                table, selection, ..
            } => extract_from_update(table, selection.as_ref()),
            Statement::Delete(d) => extract_from_delete(d),
            _ => {
                skipped += 1;
                continue;
            }
        };

        let Some(qt) = query_tables else {
            skipped += 1;
            continue;
        };

        let mut any_resolved = false;
        for name in &qt.table_names {
            let Some(schema_table) = find_table(schema, name) else {
                continue;
            };
            any_resolved = true;

            let Some(tc) = qt.per_table.get(&name.to_lowercase()) else {
                continue;
            };
            let Some(anchor) = tc.anchor() else {
                continue;
            };

            let mut covered = false;
            for view in schema_table_indexes(schema_table) {
                if let Some(first_col) = view.columns.first() {
                    if first_col.eq_ignore_ascii_case(anchor) {
                        covered = true;
                        used_indexes
                            .insert((schema_table.name.to_lowercase(), index_identity(&view)));
                    }
                }
            }

            if !covered {
                let suggested = tc.suggestion_columns();
                if suggested.is_empty() {
                    continue;
                }
                let key = (
                    schema_table.name.to_lowercase(),
                    suggested
                        .iter()
                        .map(|c| c.to_lowercase())
                        .collect::<Vec<_>>(),
                );
                let acc = missing_map.entry(key).or_insert_with(|| MissingAcc {
                    table: schema_table.name.clone(),
                    columns: suggested.clone(),
                    calls: 0,
                    fingerprints: Vec::new(),
                });
                acc.calls += group.calls;
                if acc.fingerprints.len() < 3 && !acc.fingerprints.contains(&group.fingerprint) {
                    acc.fingerprints.push(group.fingerprint.clone());
                }
            }
        }

        if !any_resolved {
            skipped += 1;
        }
    }

    let mut unused = Vec::new();
    for table in &schema.tables {
        for idx in &table.indexes {
            if idx.unique {
                continue;
            }
            let view = IdxView {
                name: idx.name.as_deref(),
                columns: &idx.columns,
            };
            let ident = index_identity(&view);
            if !used_indexes.contains(&(table.name.to_lowercase(), ident)) {
                unused.push(UnusedIndex {
                    table: table.name.clone(),
                    index_name: idx.name.clone(),
                    columns: idx.columns.clone(),
                });
            }
        }
    }
    unused.sort_by(|a, b| {
        a.table
            .cmp(&b.table)
            .then(a.columns.join(",").cmp(&b.columns.join(",")))
    });

    let mut missing: Vec<MissingIndex> = missing_map
        .into_values()
        .map(|a| MissingIndex {
            table: a.table,
            columns: a.columns,
            calls: a.calls,
            fingerprints: a.fingerprints,
        })
        .collect();
    missing.sort_by(|a, b| b.calls.cmp(&a.calls).then(a.table.cmp(&b.table)));

    IndexReport {
        missing,
        unused,
        skipped,
    }
}

struct MissingAcc {
    table: String,
    columns: Vec<String>,
    calls: usize,
    fingerprints: Vec<String>,
}

fn dialect_for(name: &str) -> Box<dyn Dialect> {
    match name {
        "postgres" | "postgresql" | "pg" => Box::new(PostgreSqlDialect {}),
        "mysql" => Box::new(MySqlDialect {}),
        "sqlite" => Box::new(SQLiteDialect {}),
        "mssql" | "sqlserver" => Box::new(MsSqlDialect {}),
        _ => Box::new(GenericDialect {}),
    }
}

fn find_table<'a>(schema: &'a Schema, name: &str) -> Option<&'a Table> {
    schema
        .tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
}

// ─── Index view (schema indexes + PK-as-index) ─────────────────────────────

struct IdxView<'a> {
    name: Option<&'a str>,
    columns: &'a [String],
}

/// The primary key (if any) followed by the table's declared indexes, all
/// viewed uniformly for the leftmost-prefix coverage check.
fn schema_table_indexes(table: &Table) -> Vec<IdxView<'_>> {
    let mut views = Vec::new();
    if let Some(pk) = &table.primary_key {
        views.push(IdxView {
            name: pk.name.as_deref().or(Some("PRIMARY")),
            columns: &pk.columns,
        });
    }
    for idx in &table.indexes {
        views.push(IdxView {
            name: idx.name.as_deref(),
            columns: &idx.columns,
        });
    }
    views
}

/// A stable identity for an index within a table, used to dedupe "used"
/// index tracking: its name if it has one, else its column list.
fn index_identity(view: &IdxView) -> String {
    match view.name {
        Some(n) => n.to_lowercase(),
        None => view.columns.join(",").to_lowercase(),
    }
}

// ─── Column-reference extraction from the AST ──────────────────────────────

#[derive(Clone)]
struct ColRef {
    prefix: Option<String>,
    column: String,
}

fn as_colref(expr: &Expr) -> Option<ColRef> {
    match expr {
        Expr::Identifier(ident) => Some(ColRef {
            prefix: None,
            column: ident.value.clone(),
        }),
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => Some(ColRef {
            prefix: Some(parts[parts.len() - 2].value.clone()),
            column: parts[parts.len() - 1].value.clone(),
        }),
        _ => None,
    }
}

enum PredKind {
    Eq,
    Range,
}

/// Walk `expr`, collecting `(column, kind)` pairs for the simple predicate
/// shapes we understand: `col = x` / `x = col` (also covers join equality,
/// where both sides may be columns), `col IN (...)`, `col BETWEEN a AND b`,
/// and range comparisons `col > x` / `x < col` / etc. `AND` recurses into
/// both sides; `OR` and anything else (function calls, `IS NULL`,
/// subqueries, ...) is intentionally not walked — see module docs.
fn collect_predicates(expr: &Expr, out: &mut Vec<(ColRef, PredKind)>) {
    match expr {
        Expr::BinaryOp { left, op, right } => match op {
            BinaryOperator::And => {
                collect_predicates(left, out);
                collect_predicates(right, out);
            }
            BinaryOperator::Eq => {
                if let Some(cr) = as_colref(left) {
                    out.push((cr, PredKind::Eq));
                }
                if let Some(cr) = as_colref(right) {
                    out.push((cr, PredKind::Eq));
                }
            }
            BinaryOperator::Gt
            | BinaryOperator::Lt
            | BinaryOperator::GtEq
            | BinaryOperator::LtEq => {
                if let Some(cr) = as_colref(left) {
                    out.push((cr, PredKind::Range));
                }
                if let Some(cr) = as_colref(right) {
                    out.push((cr, PredKind::Range));
                }
            }
            _ => {}
        },
        Expr::InList {
            expr,
            list: _,
            negated: false,
        } => {
            if let Some(cr) = as_colref(expr) {
                out.push((cr, PredKind::Eq));
            }
        }
        Expr::Between {
            expr,
            negated: false,
            ..
        } => {
            if let Some(cr) = as_colref(expr) {
                out.push((cr, PredKind::Range));
            }
        }
        Expr::Nested(inner) => collect_predicates(inner, out),
        _ => {}
    }
}

fn join_constraint_on(op: &JoinOperator) -> Option<&Expr> {
    let constraint = match op {
        JoinOperator::Join(c)
        | JoinOperator::Inner(c)
        | JoinOperator::Left(c)
        | JoinOperator::LeftOuter(c)
        | JoinOperator::Right(c)
        | JoinOperator::RightOuter(c)
        | JoinOperator::FullOuter(c) => c,
        _ => return None,
    };
    if let JoinConstraint::On(expr) = constraint {
        Some(expr)
    } else {
        None
    }
}

// ─── Per-query table/column accumulation ───────────────────────────────────

struct TableColumns {
    equality: Vec<String>,
    range: Vec<String>,
    order_by: Vec<String>,
}

impl TableColumns {
    fn new() -> Self {
        Self {
            equality: Vec::new(),
            range: Vec::new(),
            order_by: Vec::new(),
        }
    }

    fn push_eq(&mut self, col: String) {
        if !self.equality.iter().any(|c| c.eq_ignore_ascii_case(&col)) {
            self.equality.push(col);
        }
    }

    fn push_range(&mut self, col: String) {
        if !self.range.iter().any(|c| c.eq_ignore_ascii_case(&col)) {
            self.range.push(col);
        }
    }

    fn push_order(&mut self, col: String) {
        if !self.order_by.iter().any(|c| c.eq_ignore_ascii_case(&col)) {
            self.order_by.push(col);
        }
    }

    /// The leftmost-prefix anchor: first equality column, else first
    /// order-by column, else `None`.
    fn anchor(&self) -> Option<&str> {
        self.equality
            .first()
            .map(|s| s.as_str())
            .or_else(|| self.order_by.first().map(|s| s.as_str()))
    }

    /// Suggested index columns: equality columns (in order), then the first
    /// range column if it isn't already present.
    fn suggestion_columns(&self) -> Vec<String> {
        let mut cols = self.equality.clone();
        if let Some(r) = self.range.first() {
            if !cols.iter().any(|c| c.eq_ignore_ascii_case(r)) {
                cols.push(r.clone());
            }
        }
        cols
    }
}

struct QueryTables {
    alias_map: HashMap<String, String>,
    table_names: Vec<String>,
    per_table: HashMap<String, TableColumns>,
}

impl QueryTables {
    fn new() -> Self {
        Self {
            alias_map: HashMap::new(),
            table_names: Vec::new(),
            per_table: HashMap::new(),
        }
    }

    fn resolve(&self, cr: &ColRef) -> Option<String> {
        match &cr.prefix {
            Some(p) => self.alias_map.get(&p.to_lowercase()).cloned(),
            None => {
                if self.table_names.len() == 1 {
                    Some(self.table_names[0].clone())
                } else {
                    None
                }
            }
        }
    }

    fn record(&mut self, cr: ColRef, kind: PredKind) {
        if let Some(table) = self.resolve(&cr) {
            let entry = self
                .per_table
                .entry(table.to_lowercase())
                .or_insert_with(TableColumns::new);
            match kind {
                PredKind::Eq => entry.push_eq(cr.column),
                PredKind::Range => entry.push_range(cr.column),
            }
        }
    }

    fn record_order(&mut self, cr: ColRef) {
        if let Some(table) = self.resolve(&cr) {
            let entry = self
                .per_table
                .entry(table.to_lowercase())
                .or_insert_with(TableColumns::new);
            entry.push_order(cr.column);
        }
    }

    fn register_relation(&mut self, tf: &TableFactor) {
        if let TableFactor::Table { name, alias, .. } = tf {
            let raw = last_ident(name);
            if raw.is_empty() {
                return;
            }
            self.alias_map.insert(raw.to_lowercase(), raw.clone());
            if let Some(a) = alias {
                self.alias_map
                    .insert(a.name.value.to_lowercase(), raw.clone());
            }
            if !self
                .table_names
                .iter()
                .any(|t| t.eq_ignore_ascii_case(&raw))
            {
                self.table_names.push(raw);
            }
        }
        // Derived tables / subqueries / table-valued functions are not
        // resolved (see module docs).
    }
}

fn extract_from_query(query: &Query) -> Option<QueryTables> {
    let select = query.body.as_select()?;
    let mut qt = build_from_select(select)?;
    if let Some(order_by) = &query.order_by {
        if let OrderByKind::Expressions(exprs) = &order_by.kind {
            apply_order_by(&mut qt, exprs);
        }
    }
    Some(qt)
}

fn build_from_select(select: &Select) -> Option<QueryTables> {
    let mut qt = QueryTables::new();
    let mut join_exprs: Vec<Expr> = Vec::new();

    for twj in &select.from {
        register_table_with_joins(twj, &mut qt, &mut join_exprs);
    }

    if qt.table_names.is_empty() {
        return None;
    }

    let mut preds = Vec::new();
    if let Some(selection) = &select.selection {
        collect_predicates(selection, &mut preds);
    }
    for e in &join_exprs {
        collect_predicates(e, &mut preds);
    }
    for (cr, kind) in preds {
        qt.record(cr, kind);
    }

    Some(qt)
}

fn register_table_with_joins(
    twj: &TableWithJoins,
    qt: &mut QueryTables,
    join_exprs: &mut Vec<Expr>,
) {
    qt.register_relation(&twj.relation);
    for join in &twj.joins {
        register_join(join, qt, join_exprs);
    }
}

fn register_join(join: &Join, qt: &mut QueryTables, join_exprs: &mut Vec<Expr>) {
    qt.register_relation(&join.relation);
    if let Some(on) = join_constraint_on(&join.join_operator) {
        join_exprs.push(on.clone());
    }
}

fn apply_order_by(qt: &mut QueryTables, exprs: &[OrderByExpr]) {
    for obe in exprs {
        if let Some(cr) = as_colref(&obe.expr) {
            qt.record_order(cr);
        }
    }
}

fn extract_from_update(table: &TableWithJoins, selection: Option<&Expr>) -> Option<QueryTables> {
    let mut qt = QueryTables::new();
    let mut join_exprs: Vec<Expr> = Vec::new();
    register_table_with_joins(table, &mut qt, &mut join_exprs);
    if qt.table_names.is_empty() {
        return None;
    }
    let mut preds = Vec::new();
    if let Some(sel) = selection {
        collect_predicates(sel, &mut preds);
    }
    for e in &join_exprs {
        collect_predicates(e, &mut preds);
    }
    for (cr, kind) in preds {
        qt.record(cr, kind);
    }
    Some(qt)
}

fn extract_from_delete(delete: &Delete) -> Option<QueryTables> {
    let twjs: &[TableWithJoins] = match &delete.from {
        FromTable::WithFromKeyword(t) | FromTable::WithoutKeyword(t) => t,
    };
    let first = twjs.first()?;
    let mut qt = QueryTables::new();
    let mut join_exprs: Vec<Expr> = Vec::new();
    register_table_with_joins(first, &mut qt, &mut join_exprs);
    if qt.table_names.is_empty() {
        return None;
    }
    let mut preds = Vec::new();
    if let Some(sel) = &delete.selection {
        collect_predicates(sel, &mut preds);
    }
    for e in &join_exprs {
        collect_predicates(e, &mut preds);
    }
    for (cr, kind) in preds {
        qt.record(cr, kind);
    }
    if !delete.order_by.is_empty() {
        apply_order_by(&mut qt, &delete.order_by);
    }
    Some(qt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Index, PrimaryKey, Schema, Table};

    fn table(name: &str) -> Table {
        Table {
            name: name.to_string(),
            schema: None,
            columns: Vec::new(),
            primary_key: None,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            checks: Vec::new(),
            comment: None,
        }
    }

    fn entries(sqls: &[&str]) -> Vec<LogEntry> {
        sqls.iter()
            .map(|s| LogEntry {
                sql: s.to_string(),
                duration_ms: None,
            })
            .collect()
    }

    #[test]
    fn covered_by_primary_key() {
        let mut t = table("users");
        t.primary_key = Some(PrimaryKey {
            columns: vec!["id".to_string()],
            name: None,
        });
        let schema = Schema {
            tables: vec![t],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM users WHERE id = 1"]),
            "postgres",
        );
        assert!(report.missing.is_empty());
        assert_eq!(report.skipped, 0);
    }

    #[test]
    fn covered_by_leftmost_prefix_of_composite_index() {
        let mut t = table("orders");
        t.indexes.push(Index {
            name: Some("idx_customer_status".to_string()),
            columns: vec!["customer_id".to_string(), "status".to_string()],
            unique: false,
            partial_predicate: None,
        });
        let schema = Schema {
            tables: vec![t],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM orders WHERE customer_id = 5"]),
            "postgres",
        );
        assert!(report.missing.is_empty());

        // Anchoring on the second column of the composite index does NOT
        // count as covered (leftmost-prefix rule).
        let report2 = check_indexes(
            &schema,
            &entries(&["SELECT * FROM orders WHERE status = 'x'"]),
            "postgres",
        );
        assert_eq!(report2.missing.len(), 1);
        assert_eq!(report2.missing[0].columns, vec!["status".to_string()]);
    }

    #[test]
    fn missing_single_column_suggestion() {
        let schema = Schema {
            tables: vec![table("users")],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM users WHERE email = 'a@b.com'"]),
            "postgres",
        );
        assert_eq!(report.missing.len(), 1);
        assert_eq!(report.missing[0].table, "users");
        assert_eq!(report.missing[0].columns, vec!["email".to_string()]);
        assert_eq!(report.missing[0].calls, 1);
    }

    #[test]
    fn missing_composite_suggestion_with_range_and_dedup() {
        let schema = Schema {
            tables: vec![table("events")],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&[
                "SELECT * FROM events WHERE user_id = 1 AND created_at > '2024-01-01'",
                "SELECT * FROM events WHERE user_id = 2 AND created_at > '2023-01-01'",
            ]),
            "postgres",
        );
        assert_eq!(report.missing.len(), 1);
        let m = &report.missing[0];
        assert_eq!(m.table, "events");
        assert_eq!(
            m.columns,
            vec!["user_id".to_string(), "created_at".to_string()]
        );
        assert_eq!(m.calls, 2);
        assert_eq!(m.fingerprints.len(), 1);
    }

    #[test]
    fn unused_index_excludes_primary_key_and_unique() {
        let mut t = table("users");
        t.primary_key = Some(PrimaryKey {
            columns: vec!["id".to_string()],
            name: None,
        });
        t.indexes.push(Index {
            name: Some("uq_email".to_string()),
            columns: vec!["email".to_string()],
            unique: true,
            partial_predicate: None,
        });
        t.indexes.push(Index {
            name: Some("idx_created_at".to_string()),
            columns: vec!["created_at".to_string()],
            unique: false,
            partial_predicate: None,
        });
        let schema = Schema {
            tables: vec![t],
            ..Schema::default()
        };
        // No query ever touches created_at or id or email.
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM users WHERE name = 'x'"]),
            "postgres",
        );
        assert_eq!(report.unused.len(), 1);
        assert_eq!(
            report.unused[0].index_name,
            Some("idx_created_at".to_string())
        );
    }

    #[test]
    fn used_index_is_not_reported_unused() {
        let mut t = table("users");
        t.indexes.push(Index {
            name: Some("idx_status".to_string()),
            columns: vec!["status".to_string()],
            unique: false,
            partial_predicate: None,
        });
        let schema = Schema {
            tables: vec![t],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM users WHERE status = 'active'"]),
            "postgres",
        );
        assert!(report.unused.is_empty());
        assert!(report.missing.is_empty());
    }

    #[test]
    fn alias_resolution_in_join() {
        let mut users = table("users");
        users.primary_key = Some(PrimaryKey {
            columns: vec!["id".to_string()],
            name: None,
        });
        let mut orders = table("orders");
        orders.indexes.push(Index {
            name: Some("idx_user_id".to_string()),
            columns: vec!["user_id".to_string()],
            unique: false,
            partial_predicate: None,
        });
        let schema = Schema {
            tables: vec![users, orders],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM users u JOIN orders o ON o.user_id = u.id WHERE u.id = 1"]),
            "postgres",
        );
        // users.id is covered by PK, orders.user_id is covered by idx_user_id
        // via the join equality — both resolved through aliases.
        assert!(report.missing.is_empty());
        assert!(report.unused.is_empty());
    }

    #[test]
    fn skipped_counts_unparseable_and_unsupported() {
        let schema = Schema {
            tables: vec![table("users")],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&[
                "SELEC BROKEN GARBAGE ((",
                "INSERT INTO users (id) VALUES (1)",
            ]),
            "postgres",
        );
        assert_eq!(report.skipped, 2);
        assert!(report.missing.is_empty());
    }

    #[test]
    fn table_absent_from_schema_counts_as_skipped() {
        let schema = Schema {
            tables: vec![table("users")],
            ..Schema::default()
        };
        let report = check_indexes(
            &schema,
            &entries(&["SELECT * FROM ghost_table WHERE id = 1"]),
            "postgres",
        );
        assert_eq!(report.skipped, 1);
        assert!(report.missing.is_empty());
    }
}
