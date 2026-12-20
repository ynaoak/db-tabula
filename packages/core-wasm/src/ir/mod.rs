pub mod default_convert;
pub mod type_convert;

use serde::{Deserialize, Serialize};

// ─── Top-level Schema ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema {
    pub name: String,
    pub tables: Vec<Table>,
    pub enums: Vec<EnumType>,
    pub references: Vec<Reference>,
    #[serde(default)]
    pub functions: Vec<Function>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    #[serde(default)]
    pub subject_areas: Vec<SubjectArea>,
    /// Cardinality stated in the source, overriding what the schema implies.
    #[serde(default)]
    pub relation_hints: Vec<RelationHint>,
    pub warnings: Vec<Warning>,
}

/// A relationship cardinality the author wrote down, because the DDL cannot
/// express it.
///
/// A foreign key tells you whether the child side is unique and whether it is
/// nullable, and those give you three of the four crow's-foot marks. What no
/// schema can say is whether a parent *must* have at least one child — that is
/// a business rule, so `0..N` and `1..N` are indistinguishable to a parser.
/// An annotation in the SQL is where that missing half comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationHint {
    /// The child table — the one holding the foreign key.
    pub table: String,
    /// The foreign-key column the hint applies to.
    pub column: String,
    /// `true` for `..N` / `..*`; `false` for `..1`.
    pub many: bool,
    /// `true` for `0..`; `false` for `1..`.
    pub optional: bool,
}

// ─── Subject Areas ─────────────────────────────────────────────────────────

/// A named, visual grouping of tables (DrawDB "subject area" / DBML
/// `TableGroup`). Purely organisational — it has no effect on emitted SQL, but
/// drives colour-coding in the ER diagram and round-trips through DBML.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubjectArea {
    pub name: String,
    /// Optional display colour (e.g. `#1d4ed8`). When absent, the layout
    /// engine assigns one from a palette by index.
    pub color: Option<String>,
    /// Names of the tables that belong to this area.
    pub tables: Vec<String>,
}

// ─── Functions ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Function {
    pub name: String,
    /// Raw parameter list without parentheses, e.g. `a integer, b text`.
    pub params: Option<String>,
    /// Return type, e.g. `trigger`, `integer`.
    pub returns: Option<String>,
    /// Procedural language, e.g. `plpgsql`, `sql`.
    pub language: Option<String>,
    /// Raw function body, emitted verbatim (dialect-specific).
    pub body: String,
}

// ─── Triggers ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub name: String,
    /// The table the trigger is attached to.
    pub table: String,
    pub timing: TriggerTiming,
    pub events: Vec<TriggerEvent>,
    pub for_each: TriggerForEach,
    /// Optional `WHEN (...)` condition.
    pub when: Option<String>,
    /// Raw action clause (dialect-specific: `EXECUTE FUNCTION f()`, a
    /// `BEGIN … END` body, T-SQL, …). Stored opaquely and emitted verbatim.
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerEvent {
    Insert,
    Delete,
    Truncate,
    /// `UPDATE` — optionally restricted to specific columns (`UPDATE OF a, b`).
    Update {
        columns: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerForEach {
    Row,
    Statement,
}

// ─── Table ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub name: String,
    pub schema: Option<String>,
    pub columns: Vec<Column>,
    pub primary_key: Option<PrimaryKey>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    pub checks: Vec<CheckConstraint>,
    pub comment: Option<String>,
}

// ─── Column ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    pub canonical_type: CanonicalType,
    pub native_type: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub is_auto_increment: bool,
    pub generated: Option<GeneratedColumn>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedColumn {
    pub expression: String,
    pub stored: bool,
}

// ─── Canonical Types ───────────────────────────────────────────────────────

// `rename_all` alone only camelCases the *variant* names; `rename_all_fields`
// is what camelCases the fields inside them, which the hand-written
// `@db-tabula/shared-types` declarations assume (`withTz`, not `with_tz`).
// The `alias` keeps schemas persisted before that fix loadable.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CanonicalType {
    Int {
        size: IntSize,
        signed: bool,
    },
    Float {
        precision: FloatPrecision,
    },
    Decimal {
        precision: u8,
        scale: u8,
    },
    Text {
        max: Option<u32>,
    },
    Bool,
    DateTime {
        #[serde(alias = "with_tz")]
        with_tz: bool,
        precision: u8,
    },
    Date,
    Time {
        #[serde(alias = "with_tz")]
        with_tz: bool,
        precision: u8,
    },
    Json,
    Uuid,
    Binary {
        max: Option<u32>,
    },
    Enum {
        name: String,
    },
    Array {
        element: Box<CanonicalType>,
    },
    Custom {
        raw: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IntSize {
    Small,
    Regular,
    Big,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FloatPrecision {
    Single,
    Double,
}

// ─── Constraints ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrimaryKey {
    pub columns: Vec<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub unique: bool,
    pub partial_predicate: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignKey {
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub ref_table: String,
    pub ref_schema: Option<String>,
    pub ref_columns: Vec<String>,
    pub on_delete: Option<ReferentialAction>,
    pub on_update: Option<ReferentialAction>,
    /// `true` for an enforced DB foreign-key constraint (emitted as DDL);
    /// `false` for a soft/logical reference (shown in the ER diagram and code
    /// relations, but not emitted as a `FOREIGN KEY` constraint).
    #[serde(default = "default_true")]
    pub enforced: bool,
}

/// serde default for [`ForeignKey::enforced`] (back-compat: missing → enforced).
pub fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReferentialAction {
    Cascade,
    SetNull,
    SetDefault,
    Restrict,
    NoAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckConstraint {
    pub name: Option<String>,
    pub expression: String,
}

// ─── Enum ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnumType {
    pub name: String,
    pub schema: Option<String>,
    pub values: Vec<String>,
}

// ─── Cross-table References ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub from_table: String,
    pub from_schema: Option<String>,
    pub from_columns: Vec<String>,
    pub to_table: String,
    pub to_schema: Option<String>,
    pub to_columns: Vec<String>,
    pub on_delete: Option<ReferentialAction>,
    pub on_update: Option<ReferentialAction>,
}

// ─── Warnings ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub severity: Severity,
    pub category: WarningCategory,
    pub message: String,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WarningCategory {
    LossyConversion,
    UnsupportedFeature,
    AmbiguousType,
    ParseError,
}
