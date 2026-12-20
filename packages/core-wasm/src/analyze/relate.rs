//! Relationships a schema implies but never declares.
//!
//! Plenty of real schemas carry `orders.customer_id` with no foreign key on
//! it — the constraint was dropped for a bulk load and never restored, the ORM
//! manages it in code, or nobody wrote it. The ER diagram then shows two
//! unrelated boxes, and every tool built on the schema (diff, docs, seed data,
//! code generation) inherits the gap.
//!
//! This finds those gaps from the schema alone and reports each as a
//! **candidate**, never as a fact: a confidence, and the evidence for it.
//! Accepting one is the caller's decision (see `parsers::hints` for the
//! `-- @ref` annotation that records it).
//!
//! ## Signals
//!
//! - **Naming.** The column's stem — `customer` in `customer_id`,
//!   `customerId`, `customer_uuid` — names a table (`customers`, `customer`).
//!   A role prefix (`billing_customer_id`, `parent_category_id`) still
//!   counts, more weakly. So does a column named exactly like another table's
//!   single-column primary key (`orders.order_no` → `orders.order_no`).
//! - `parent_id` points at its own table, and failing every other match a
//!   stem that *starts* a table's name (`sku_id` → `sku_definitions`) is
//!   offered too — both weaker than a name match.
//! - **The schema's own convention.** Existing foreign keys show how *this*
//!   schema names references. A match in the same style is stronger evidence
//!   than one in a style the schema never uses.
//! - **Types.** A reference must be type-compatible with its target; an exact
//!   type match strengthens it, an incompatible one rules it out.
//! - **The target.** It must be a primary key or unique; a primary key is the
//!   usual target.
//! - **An index** on the column — references are usually indexed.
//! - **Ambiguity.** A stem that matches several tables equally weakens each.
//!
//! The data can say far more than the schema (do the values actually exist in
//! the target?), but needs a live database; the CLI's `relations --verify`
//! does that on top of these candidates.

use serde::{Deserialize, Serialize};

use crate::ir::{CanonicalType, Schema, Table};

/// How strongly the evidence supports a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    /// The band a 0–1 score falls in — shared so that candidates scored from
    /// names here and from data elsewhere mean the same thing by "high".
    pub fn from_score(score: f32) -> Self {
        if score >= HIGH {
            Confidence::High
        } else if score >= MEDIUM {
            Confidence::Medium
        } else {
            Confidence::Low
        }
    }
}

/// One reason a candidate was (or was not quite) believed. Structured rather
/// than prose so each front end can word it in its own language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Evidence {
    /// The column's stem names the target table (`customer_id` → `customers`).
    NamesTable { stem: String },
    /// The stem names the target after a role prefix
    /// (`billing_customer_id` → `customers`).
    NamesTableWithRole { role: String, stem: String },
    /// The column has the same name as the target's primary key.
    SameNameAsKey,
    /// `parent_id`: the near-universal name for a row's parent in the same
    /// table.
    ParentOfSameTable,
    /// The stem is the start of the target's name (`sku_id` →
    /// `sku_definitions`). The weakest naming match, tried only when nothing
    /// names the stem outright.
    NamesTablePrefix { stem: String },
    /// Existing foreign keys in this schema use the same naming style.
    #[serde(rename_all = "camelCase")]
    MatchesConvention { examples: usize },
    /// Existing foreign keys use a different style, and none this one.
    #[serde(rename_all = "camelCase")]
    BreaksConvention { examples: usize },
    /// The column's type is exactly the target's.
    SameType,
    /// The types differ but can hold the same values (e.g. `INT` and `BIGINT`).
    CompatibleType,
    /// The target column is its table's primary key.
    TargetIsPrimaryKey,
    /// The target column is unique but not the primary key.
    TargetIsUnique,
    /// The column is indexed, as references usually are.
    Indexed,
    /// The stem matches this many tables equally well.
    #[serde(rename_all = "camelCase")]
    Ambiguous { tables: usize },
    /// Every distinct non-null value in the column exists in the target —
    /// read from the data, not the schema.
    #[serde(rename_all = "camelCase")]
    ValuesContained { distinct: u64 },
    /// The name ends the way references do (`_id`, `_by`, `_to`, …) even
    /// though it names no table — the shape of a role name like `manager_id`.
    ReferenceLikeName,
    /// So few distinct values that containment proves little: a handful of
    /// small integers fit inside almost any key.
    #[serde(rename_all = "camelCase")]
    FewValues { distinct: u64 },
}

/// A relationship the schema implies but does not declare.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationCandidate {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub confidence: Confidence,
    /// The score behind the confidence, 0–1. Useful for sorting and for
    /// thresholds finer than the three bands.
    pub score: f32,
    pub evidence: Vec<Evidence>,
}

/// How a reference column is named relative to its target — the "style" a
/// schema's existing foreign keys teach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Style {
    /// `customer_id` → `customers`.
    Stem,
    /// `billing_customer_id` → `customers`.
    Role,
    /// `order_no` → `orders.order_no`.
    SameName,
    /// `parent_id` → the same table.
    Parent,
    /// `sku_id` → `sku_definitions`.
    Prefix,
}

const HIGH: f32 = 0.75;
const MEDIUM: f32 = 0.5;
/// Below this a candidate is noise and is not reported at all.
const FLOOR: f32 = 0.3;

/// Find undeclared relationships in `schema`, most confident first.
pub fn infer_relations(schema: &Schema) -> Vec<RelationCandidate> {
    let convention = learn_convention(schema);
    let declared = declared_pairs(schema);
    let mut out = Vec::new();

    for (ti, table) in schema.tables.iter().enumerate() {
        for column in &table.columns {
            if column.name.eq_ignore_ascii_case("id")
                || declared.contains(&(ti, lower(&column.name)))
            {
                continue;
            }
            let matches = targets_for(schema, ti, &column.name);
            let ambiguous = matches.len();
            for m in matches {
                if let Some(c) = score(schema, ti, &column.name, &m, ambiguous, &convention) {
                    out.push(c);
                }
            }
        }
    }

    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.from_table.cmp(&b.from_table))
            .then_with(|| a.from_column.cmp(&b.from_column))
            .then_with(|| a.to_table.cmp(&b.to_table))
    });
    out
}

/// A table a column might point at, and how the name led there.
struct Target {
    table: usize,
    column: String,
    style: Style,
    stem: String,
    role: Option<String>,
}

/// Every table the column's name could refer to.
fn targets_for(schema: &Schema, from: usize, column: &str) -> Vec<Target> {
    let snake = to_snake(column);
    let mut found: Vec<Target> = Vec::new();

    if let Some(stem) = strip_reference_suffix(&snake) {
        // Whole stem first; only if nothing matches, try it as role + table.
        let direct: Vec<usize> = tables_named(schema, &stem);
        if !direct.is_empty() {
            for t in direct {
                if let Some(key) = key_column(&schema.tables[t]) {
                    found.push(Target {
                        table: t,
                        column: key,
                        style: Style::Stem,
                        stem: stem.clone(),
                        role: None,
                    });
                }
            }
        } else {
            // Longest table name wins: `order_item_id` should reach
            // `order_items` before `items`.
            let parts: Vec<&str> = stem.split('_').collect();
            for cut in 1..parts.len() {
                let (role, rest) = (parts[..cut].join("_"), parts[cut..].join("_"));
                let hits = tables_named(schema, &rest);
                if hits.is_empty() {
                    continue;
                }
                for t in hits {
                    if let Some(key) = key_column(&schema.tables[t]) {
                        found.push(Target {
                            table: t,
                            column: key,
                            style: Style::Role,
                            stem: rest.clone(),
                            role: Some(role.clone()),
                        });
                    }
                }
                break;
            }
            if found.is_empty() && stem == "parent" {
                if let Some(key) = key_column(&schema.tables[from]) {
                    found.push(Target {
                        table: from,
                        column: key,
                        style: Style::Parent,
                        stem: stem.clone(),
                        role: None,
                    });
                }
            }
            if found.is_empty() {
                let prefix = format!("{stem}_");
                for (t, table) in schema.tables.iter().enumerate() {
                    if to_snake(&table.name).starts_with(&prefix) {
                        if let Some(key) = key_column(table) {
                            found.push(Target {
                                table: t,
                                column: key,
                                style: Style::Prefix,
                                stem: stem.clone(),
                                role: None,
                            });
                        }
                    }
                }
            }
        }
    }

    // `order_no` in `shipments` → `orders.order_no`: a column named exactly
    // like another table's single-column primary key.
    for (t, table) in schema.tables.iter().enumerate() {
        if t == from || found.iter().any(|f| f.table == t) {
            continue;
        }
        if let Some(pk) = single_pk(table) {
            if pk.eq_ignore_ascii_case(column) && !pk.eq_ignore_ascii_case("id") {
                found.push(Target {
                    table: t,
                    column: pk.to_string(),
                    style: Style::SameName,
                    stem: snake.clone(),
                    role: None,
                });
            }
        }
    }

    // A table's own primary key pointing at itself is not a reference.
    found.retain(|f| !(f.table == from && f.column.eq_ignore_ascii_case(column)));
    found
}

fn score(
    schema: &Schema,
    from: usize,
    column: &str,
    target: &Target,
    ambiguous: usize,
    convention: &Convention,
) -> Option<RelationCandidate> {
    let child = &schema.tables[from];
    let parent = &schema.tables[target.table];
    let child_col = child.columns.iter().find(|c| c.name == column)?;
    let parent_col = parent
        .columns
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(&target.column))?;

    let mut evidence = Vec::new();
    let mut s: f32 = match target.style {
        Style::Stem => {
            evidence.push(Evidence::NamesTable {
                stem: target.stem.clone(),
            });
            0.55
        }
        Style::Role => {
            evidence.push(Evidence::NamesTableWithRole {
                role: target.role.clone().unwrap_or_default(),
                stem: target.stem.clone(),
            });
            0.4
        }
        Style::SameName => {
            evidence.push(Evidence::SameNameAsKey);
            0.5
        }
        Style::Parent => {
            evidence.push(Evidence::ParentOfSameTable);
            0.5
        }
        Style::Prefix => {
            evidence.push(Evidence::NamesTablePrefix {
                stem: target.stem.clone(),
            });
            0.35
        }
    };

    match convention.examples(target.style) {
        n if n > 0 => {
            evidence.push(Evidence::MatchesConvention { examples: n });
            s += 0.15;
        }
        _ if convention.total > 0 => {
            evidence.push(Evidence::BreaksConvention {
                examples: convention.total,
            });
            s -= 0.1;
        }
        _ => {}
    }

    match compatibility(&child_col.canonical_type, &parent_col.canonical_type) {
        Compat::Same => {
            evidence.push(Evidence::SameType);
            s += 0.15;
        }
        Compat::Compatible => evidence.push(Evidence::CompatibleType),
        // A foreign key cannot join these; whatever the name says, it is not
        // a missing constraint.
        Compat::Incompatible => return None,
    }

    if single_pk(parent).is_some_and(|pk| pk.eq_ignore_ascii_case(&target.column)) {
        evidence.push(Evidence::TargetIsPrimaryKey);
        s += 0.1;
    } else {
        evidence.push(Evidence::TargetIsUnique);
    }

    if is_indexed(child, column) {
        evidence.push(Evidence::Indexed);
        s += 0.05;
    }

    if ambiguous > 1 {
        evidence.push(Evidence::Ambiguous { tables: ambiguous });
        s -= 0.2;
    }

    let s = s.clamp(0.0, 1.0);
    if s < FLOOR {
        return None;
    }
    Some(RelationCandidate {
        from_table: child.name.clone(),
        from_column: child_col.name.clone(),
        to_table: parent.name.clone(),
        to_column: parent_col.name.clone(),
        confidence: Confidence::from_score(s),
        score: s,
        evidence,
    })
}

// ─── Convention ─────────────────────────────────────────────────────────────

/// How this schema's existing single-column foreign keys are named.
struct Convention {
    stem: usize,
    role: usize,
    same_name: usize,
    parent: usize,
    prefix: usize,
    total: usize,
}

impl Convention {
    fn examples(&self, style: Style) -> usize {
        match style {
            Style::Stem => self.stem,
            Style::Role => self.role,
            Style::SameName => self.same_name,
            Style::Parent => self.parent,
            Style::Prefix => self.prefix,
        }
    }
}

fn learn_convention(schema: &Schema) -> Convention {
    let mut c = Convention {
        stem: 0,
        role: 0,
        same_name: 0,
        parent: 0,
        prefix: 0,
        total: 0,
    };
    for (ti, table) in schema.tables.iter().enumerate() {
        for fk in &table.foreign_keys {
            let ([column], [_]) = (fk.columns.as_slice(), fk.ref_columns.as_slice()) else {
                continue;
            };
            c.total += 1;
            let Some(parent) = schema
                .tables
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(&fk.ref_table))
            else {
                continue;
            };
            match targets_for(schema, ti, column)
                .into_iter()
                .find(|t| t.table == parent)
                .map(|t| t.style)
            {
                Some(Style::Stem) => c.stem += 1,
                Some(Style::Role) => c.role += 1,
                Some(Style::SameName) => c.same_name += 1,
                Some(Style::Parent) => c.parent += 1,
                Some(Style::Prefix) => c.prefix += 1,
                None => {}
            }
        }
    }
    c
}

// ─── Schema lookups ─────────────────────────────────────────────────────────

/// `(table index, lowercased column)` for every column that already takes
/// part in a declared reference, enforced or not.
fn declared_pairs(schema: &Schema) -> std::collections::HashSet<(usize, String)> {
    let mut out = std::collections::HashSet::new();
    for (ti, table) in schema.tables.iter().enumerate() {
        for fk in &table.foreign_keys {
            for c in &fk.columns {
                out.insert((ti, lower(c)));
            }
        }
    }
    for r in &schema.references {
        if let Some(ti) = schema
            .tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&r.from_table))
        {
            for c in &r.from_columns {
                out.insert((ti, lower(c)));
            }
        }
    }
    out
}

/// Tables whose name, in snake case, is `stem` or a plural of it.
fn tables_named(schema: &Schema, stem: &str) -> Vec<usize> {
    schema
        .tables
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let name = to_snake(&t.name);
            name == stem || singular(&name) == stem
        })
        .map(|(i, _)| i)
        .collect()
}

/// The column a reference to `table` would point at: its single-column
/// primary key, else a unique column called `id`.
fn key_column(table: &Table) -> Option<String> {
    if let Some(pk) = single_pk(table) {
        return Some(pk.to_string());
    }
    table
        .indexes
        .iter()
        .find(|i| i.unique && i.columns.len() == 1 && i.columns[0].eq_ignore_ascii_case("id"))
        .map(|i| i.columns[0].clone())
}

fn single_pk(table: &Table) -> Option<&str> {
    match table.primary_key.as_ref().map(|pk| pk.columns.as_slice()) {
        Some([only]) => Some(only.as_str()),
        _ => None,
    }
}

fn is_indexed(table: &Table, column: &str) -> bool {
    table.indexes.iter().any(|i| {
        i.columns
            .first()
            .is_some_and(|c| c.eq_ignore_ascii_case(column))
    })
}

// ─── Names ──────────────────────────────────────────────────────────────────

/// `customer_id` / `customerId` / `customer_uuid` → `customer`. `None` when
/// the column has no reference-like suffix.
fn strip_reference_suffix(snake: &str) -> Option<String> {
    for suffix in ["_id", "_uuid", "_fk", "_ref"] {
        if let Some(stem) = snake.strip_suffix(suffix) {
            if !stem.is_empty() {
                return Some(stem.to_string());
            }
        }
    }
    None
}

/// `customerAccountId` → `customer_account_id`; `Order Items` → `order_items`.
fn to_snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            // A boundary before an upper-case letter that follows a lower-case
            // one or a digit, or that starts a word after an acronym
            // (`HTTPServer` → `http_server`).
            let prev = i.checked_sub(1).map(|p| chars[p]);
            let next = chars.get(i + 1);
            let boundary = matches!(prev, Some(p) if p.is_ascii_lowercase() || p.is_ascii_digit())
                || (matches!(prev, Some(p) if p.is_ascii_uppercase())
                    && next.is_some_and(|n| n.is_ascii_lowercase()));
            if boundary && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// English plural → singular, for table names. Deliberately small: the
/// common regular forms, and leaving anything it does not recognise alone.
fn singular(word: &str) -> String {
    // Only the last word of a compound pluralises: `order_items` → `order_item`.
    let (head, last) = match word.rsplit_once('_') {
        Some((h, l)) => (format!("{h}_"), l),
        None => (String::new(), word),
    };
    let one = if let Some(stem) = last.strip_suffix("ies") {
        format!("{stem}y")
    } else if ["sses", "shes", "ches", "xes", "zes"]
        .iter()
        .any(|s| last.ends_with(s))
    {
        last[..last.len() - 2].to_string()
    } else if last.ends_with("ss") || last.ends_with("us") || last.ends_with("is") {
        last.to_string()
    } else if let Some(stem) = last.strip_suffix('s') {
        stem.to_string()
    } else {
        last.to_string()
    };
    format!("{head}{one}")
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

// ─── Types ──────────────────────────────────────────────────────────────────

/// Whether a column of one type could reference a key of another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeMatch {
    Same,
    Compatible,
    Incompatible,
}

use TypeMatch as Compat;

/// Whether a column of type `a` could hold references to a key of type `b`.
pub fn type_match(a: &CanonicalType, b: &CanonicalType) -> TypeMatch {
    compatibility(a, b)
}

/// Whether a column name ends the way a reference does — `_id`, `Id`, `_by`,
/// `_to`, `_ref`, `_fk`, `_uuid`, `_key`, `_no` — whatever its stem.
pub fn reference_like(column: &str) -> bool {
    let snake = to_snake(column);
    ["_id", "_by", "_to", "_ref", "_fk", "_uuid", "_key", "_no"]
        .iter()
        .any(|suffix| snake.len() > suffix.len() && snake.ends_with(suffix))
}

fn compatibility(a: &CanonicalType, b: &CanonicalType) -> Compat {
    use CanonicalType as T;
    // The IR types carry no `PartialEq` (they are compared structurally only
    // here); their `Debug` form is derived and lists every field, so it is an
    // exact equality test.
    if format!("{a:?}") == format!("{b:?}") {
        return Compat::Same;
    }
    match (a, b) {
        (T::Int { .. }, T::Int { .. }) => Compat::Compatible,
        (T::Decimal { scale: 0, .. }, T::Int { .. })
        | (T::Int { .. }, T::Decimal { scale: 0, .. }) => Compat::Compatible,
        (T::Text { .. }, T::Text { .. }) => Compat::Compatible,
        // A UUID kept as text — MySQL's CHAR(36), SQLite's TEXT.
        (T::Uuid, T::Text { .. }) | (T::Text { .. }, T::Uuid) => Compat::Compatible,
        (T::Binary { .. }, T::Binary { .. }) => Compat::Compatible,
        (T::Custom { .. }, _) | (_, T::Custom { .. }) => Compat::Compatible,
        _ => Compat::Incompatible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    fn infer(sql: &str) -> Vec<RelationCandidate> {
        infer_relations(&sql_pg::parse(sql).expect("parse"))
    }

    fn find<'a>(c: &'a [RelationCandidate], from: &str, to: &str) -> Option<&'a RelationCandidate> {
        c.iter()
            .find(|x| format!("{}.{}", x.from_table, x.from_column) == from && x.to_table == to)
    }

    const SHOP: &str = "
        CREATE TABLE customers (id INT PRIMARY KEY, name TEXT);
        CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT NOT NULL);
    ";

    #[test]
    fn an_undeclared_reference_is_found_with_high_confidence() {
        let c = infer(SHOP);
        let hit = find(&c, "orders.customer_id", "customers").expect("candidate");
        assert_eq!(hit.to_column, "id");
        assert_eq!(hit.confidence, Confidence::High, "{hit:?}");
        assert!(hit.evidence.contains(&Evidence::NamesTable {
            stem: "customer".into()
        }));
        assert!(hit.evidence.contains(&Evidence::SameType));
        assert!(hit.evidence.contains(&Evidence::TargetIsPrimaryKey));
    }

    #[test]
    fn a_declared_reference_is_not_reported_again() {
        let c = infer(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT REFERENCES customers(id));",
        );
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn a_soft_reference_counts_as_declared() {
        let mut schema = sql_pg::parse(SHOP).expect("parse");
        schema.tables[1].foreign_keys.push(crate::ir::ForeignKey {
            name: None,
            columns: vec!["customer_id".into()],
            ref_table: "customers".into(),
            ref_schema: None,
            ref_columns: vec!["id".into()],
            on_delete: None,
            on_update: None,
            enforced: false,
        });
        assert!(infer_relations(&schema).is_empty());
    }

    #[test]
    fn plural_forms_and_camel_case_are_understood() {
        let c = infer(
            "CREATE TABLE categories (id INT PRIMARY KEY);
             CREATE TABLE boxes (id INT PRIMARY KEY);
             CREATE TABLE \"orderItems\" (id INT PRIMARY KEY, \"categoryId\" INT, box_id INT);",
        );
        assert!(
            find(&c, "orderItems.categoryId", "categories").is_some(),
            "{c:?}"
        );
        assert!(find(&c, "orderItems.box_id", "boxes").is_some(), "{c:?}");
    }

    #[test]
    fn a_role_prefix_still_finds_the_table_including_itself() {
        let c = infer(
            "CREATE TABLE addresses (id INT PRIMARY KEY);
             CREATE TABLE categories (id INT PRIMARY KEY, parent_category_id INT);
             CREATE TABLE orders (id INT PRIMARY KEY, billing_address_id INT);",
        );
        let billing = find(&c, "orders.billing_address_id", "addresses").expect("billing");
        assert!(billing.evidence.contains(&Evidence::NamesTableWithRole {
            role: "billing".into(),
            stem: "address".into()
        }));
        assert!(
            find(&c, "categories.parent_category_id", "categories").is_some(),
            "a self-reference is a reference too: {c:?}"
        );
        // A role match is weaker than a direct one.
        let direct = find(&infer(SHOP), "orders.customer_id", "customers")
            .unwrap()
            .score;
        assert!(billing.score < direct);
    }

    #[test]
    fn the_longest_table_name_wins() {
        let c = infer(
            "CREATE TABLE items (id INT PRIMARY KEY);
             CREATE TABLE order_items (id INT PRIMARY KEY);
             CREATE TABLE returns (id INT PRIMARY KEY, order_item_id INT);",
        );
        assert!(
            find(&c, "returns.order_item_id", "order_items").is_some(),
            "{c:?}"
        );
        assert!(
            find(&c, "returns.order_item_id", "items").is_none(),
            "{c:?}"
        );
    }

    #[test]
    fn a_column_named_like_another_tables_key_is_a_candidate() {
        let c = infer(
            "CREATE TABLE orders (order_no INT PRIMARY KEY);
             CREATE TABLE shipments (id INT PRIMARY KEY, order_no INT);",
        );
        let hit = find(&c, "shipments.order_no", "orders").expect("candidate");
        assert!(hit.evidence.contains(&Evidence::SameNameAsKey));
    }

    #[test]
    fn parent_id_points_at_its_own_table() {
        let c = infer("CREATE TABLE categories (id INT PRIMARY KEY, parent_id INT);");
        let hit = find(&c, "categories.parent_id", "categories").expect("candidate");
        assert!(hit.evidence.contains(&Evidence::ParentOfSameTable));
    }

    #[test]
    fn a_stem_that_starts_a_table_name_is_a_weak_candidate() {
        let c = infer(
            "CREATE TABLE sku_definitions (id INT PRIMARY KEY);
             CREATE TABLE stock (id INT PRIMARY KEY, sku_id INT);",
        );
        let hit = find(&c, "stock.sku_id", "sku_definitions").expect("candidate");
        assert!(hit
            .evidence
            .contains(&Evidence::NamesTablePrefix { stem: "sku".into() }));
        assert!(hit.confidence < Confidence::High);
    }

    #[test]
    fn a_prefix_match_is_not_offered_when_a_table_is_named_outright() {
        let c = infer(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE user_settings (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, user_id INT);",
        );
        assert!(find(&c, "posts.user_id", "users").is_some());
        assert!(
            find(&c, "posts.user_id", "user_settings").is_none(),
            "{c:?}"
        );
    }

    #[test]
    fn incompatible_types_rule_a_candidate_out() {
        let c = infer(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id TEXT);",
        );
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn compatible_but_different_types_score_lower_than_identical_ones() {
        let c = infer(
            "CREATE TABLE customers (id BIGINT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);",
        );
        let hit = find(&c, "orders.customer_id", "customers").expect("candidate");
        assert!(hit.evidence.contains(&Evidence::CompatibleType));
        let same = find(&infer(SHOP), "orders.customer_id", "customers")
            .unwrap()
            .score;
        assert!(hit.score < same);
    }

    #[test]
    fn the_schemas_own_convention_strengthens_a_match() {
        let c = infer(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE teams (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, user_id INT REFERENCES users(id));
             CREATE TABLE members (id INT PRIMARY KEY, team_id INT REFERENCES teams(id),
                                   user_id INT);",
        );
        let hit = find(&c, "members.user_id", "users").expect("candidate");
        assert!(
            hit.evidence
                .contains(&Evidence::MatchesConvention { examples: 2 }),
            "{hit:?}"
        );
    }

    #[test]
    fn an_index_on_the_column_strengthens_it() {
        let indexed = infer(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
             CREATE INDEX ix ON orders (customer_id);",
        );
        let hit = find(&indexed, "orders.customer_id", "customers").unwrap();
        assert!(hit.evidence.contains(&Evidence::Indexed));
        let plain = find(&infer(SHOP), "orders.customer_id", "customers")
            .unwrap()
            .score;
        assert!(hit.score > plain);
    }

    #[test]
    fn a_stem_matching_two_tables_is_marked_ambiguous() {
        let c = infer(
            "CREATE TABLE person (id INT PRIMARY KEY);
             CREATE TABLE persons (id INT PRIMARY KEY);
             CREATE TABLE notes (id INT PRIMARY KEY, person_id INT);",
        );
        let hits: Vec<_> = c.iter().filter(|x| x.from_column == "person_id").collect();
        assert_eq!(hits.len(), 2);
        assert!(hits
            .iter()
            .all(|h| h.evidence.contains(&Evidence::Ambiguous { tables: 2 })));
        assert!(hits.iter().all(|h| h.confidence < Confidence::High));
    }

    #[test]
    fn plain_ids_and_a_tables_own_key_are_never_candidates() {
        let c = infer("CREATE TABLE users (user_id INT PRIMARY KEY, id INT);");
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn a_target_without_a_single_column_key_is_skipped() {
        let c = infer(
            "CREATE TABLE grants (a INT, b INT, PRIMARY KEY (a, b));
             CREATE TABLE logs (id INT PRIMARY KEY, grant_id INT);",
        );
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn candidates_come_most_confident_first() {
        let c = infer(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE addresses (id BIGINT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, billing_address_id INT, customer_id INT);",
        );
        assert!(c.len() >= 2);
        assert!(c.windows(2).all(|w| w[0].score >= w[1].score));
        assert_eq!(c[0].from_column, "customer_id");
    }

    #[test]
    fn evidence_serialises_as_tagged_camel_case() {
        let c = infer(SHOP);
        let json = serde_json::to_string(&c[0]).unwrap();
        assert!(json.contains(r#""fromTable":"orders""#), "{json}");
        assert!(
            json.contains(r#"{"kind":"namesTable","stem":"customer"}"#),
            "{json}"
        );
        assert!(json.contains(r#""confidence":"high""#), "{json}");
    }

    #[test]
    fn reference_like_names_are_recognised_whatever_their_stem() {
        for yes in [
            "manager_id",
            "managerId",
            "created_by",
            "reports_to",
            "order_no",
            "owner_uuid",
        ] {
            assert!(reference_like(yes), "{yes}");
        }
        for no in ["id", "status", "quantity", "video", "_id", "notes"] {
            assert!(!reference_like(no), "{no}");
        }
    }

    #[test]
    fn confidence_bands_are_shared() {
        assert_eq!(Confidence::from_score(0.8), Confidence::High);
        assert_eq!(Confidence::from_score(0.6), Confidence::Medium);
        assert_eq!(Confidence::from_score(0.31), Confidence::Low);
    }

    #[test]
    fn names_are_normalised() {
        assert_eq!(to_snake("customerAccountId"), "customer_account_id");
        assert_eq!(to_snake("HTTPServerId"), "http_server_id");
        assert_eq!(to_snake("Order Items"), "order_items");
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("boxes"), "box");
        assert_eq!(singular("addresses"), "address");
        assert_eq!(singular("order_items"), "order_item");
        assert_eq!(singular("status"), "status");
        assert_eq!(singular("user"), "user");
    }
}

/// Every fixture in the repository, with its declared single-column foreign
/// keys stripped: how many of them does inference recover, and how much does
/// it add? This is the closest thing to a real-world benchmark the repository
/// holds, so it is pinned as a test — a change that makes inference noisier
/// or blinder shows up here rather than in someone's schema.
#[cfg(test)]
mod fixture_recall {
    use super::*;

    #[test]
    fn stripped_fixture_references_are_mostly_recovered_and_little_is_invented() {
        let (mut want_total, mut found_total, mut extra) = (0usize, 0usize, Vec::new());
        for dialect in ["postgres", "mysql", "sqlite", "mssql"] {
            let dir = format!(
                "{}/../../tests/fixtures/{dialect}",
                env!("CARGO_MANIFEST_DIR")
            );
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .expect("fixture dir")
                .map(|e| e.expect("entry").path())
                .collect();
            files.sort();
            for file in files {
                let sql = std::fs::read_to_string(&file).expect("fixture");
                let Ok(mut schema) = crate::parsers::dispatch(&sql, dialect) else {
                    continue;
                };
                let names: Vec<String> = schema
                    .tables
                    .iter()
                    .map(|t| t.name.to_lowercase())
                    .collect();
                let mut want = Vec::new();
                for t in &mut schema.tables {
                    for fk in t.foreign_keys.drain(..) {
                        // A reference to a table the fixture never defines
                        // cannot be inferred from it.
                        if fk.columns.len() == 1 && names.contains(&fk.ref_table.to_lowercase()) {
                            want.push(format!("{}.{}->{}", t.name, fk.columns[0], fk.ref_table));
                        }
                    }
                }
                schema.references.clear();
                let got: Vec<String> = infer_relations(&schema)
                    .iter()
                    .map(|c| format!("{}.{}->{}", c.from_table, c.from_column, c.to_table))
                    .collect();
                want_total += want.len();
                found_total += want.iter().filter(|w| got.contains(w)).count();
                extra.extend(
                    got.iter()
                        .filter(|g| !want.contains(g))
                        .map(|g| format!("{}: {g}", file.display())),
                );
            }
        }
        println!("recovered {found_total}/{want_total}, extra {extra:?}");
        assert!(
            want_total >= 30,
            "the fixtures should exercise this: {want_total}"
        );
        // Role names like `manager_id` → `employees` cannot be read off a name;
        // everything nameable should be found.
        assert!(
            found_total * 100 >= want_total * 80,
            "recall {found_total}/{want_total}"
        );
        // Both of today's extras are real: `order_items.product_id` and
        // `organization_members.user_id` reference tables in their fixtures
        // without declaring it — exactly what this module exists to find. The
        // bound leaves room for one more such discovery, not for noise.
        assert!(extra.len() <= 3, "invented references: {extra:#?}");
    }
}
