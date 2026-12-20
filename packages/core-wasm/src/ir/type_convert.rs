/// Cross-dialect canonical type → native type string mappings.
/// Each function returns the native type string for the target dialect
/// and appends Warnings for lossy conversions.
use crate::ir::{CanonicalType, FloatPrecision, IntSize, Warning};
use crate::parsers::shared::{warn_lossy, warn_unsupported};

// ─── PostgreSQL ────────────────────────────────────────────────────────────

pub fn to_pg(ct: &CanonicalType) -> String {
    match ct {
        CanonicalType::Int { size, .. } => match size {
            IntSize::Small => "SMALLINT",
            IntSize::Regular => "INTEGER",
            IntSize::Big => "BIGINT",
        }
        .into(),
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "REAL",
            FloatPrecision::Double => "DOUBLE PRECISION",
        }
        .into(),
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("NUMERIC({precision}, {scale})")
            } else {
                "NUMERIC".into()
            }
        }
        CanonicalType::Text { max: None } => "TEXT".into(),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                "VARCHAR".into()
            } else {
                format!("VARCHAR({m})")
            }
        }
        CanonicalType::Bool => "BOOLEAN".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: 6,
        } => "TIMESTAMPTZ".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: p,
        } => format!("TIMESTAMPTZ({p})"),
        CanonicalType::DateTime {
            with_tz: false,
            precision: 6,
        } => "TIMESTAMP".into(),
        CanonicalType::DateTime {
            with_tz: false,
            precision: p,
        } => format!("TIMESTAMP({p})"),
        CanonicalType::Date => "DATE".into(),
        CanonicalType::Time { with_tz: true, .. } => "TIMETZ".into(),
        CanonicalType::Time { .. } => "TIME".into(),
        CanonicalType::Json => "JSONB".into(),
        CanonicalType::Uuid => "UUID".into(),
        CanonicalType::Binary { .. } => "BYTEA".into(),
        CanonicalType::Enum { name } => name.clone(),
        CanonicalType::Array { element } => format!("{}[]", to_pg(element)),
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

// ─── MySQL ────────────────────────────────────────────────────────────────

pub fn to_mysql(ct: &CanonicalType, warnings: &mut Vec<Warning>, location: &str) -> String {
    match ct {
        CanonicalType::Int { size, signed } => {
            let s = if *signed { "" } else { " UNSIGNED" };
            match size {
                IntSize::Small => format!("SMALLINT{s}"),
                IntSize::Regular => format!("INT{s}"),
                IntSize::Big => format!("BIGINT{s}"),
            }
        }
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "FLOAT".into(),
            FloatPrecision::Double => "DOUBLE".into(),
        },
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("DECIMAL({precision}, {scale})")
            } else {
                "DECIMAL".into()
            }
        }
        CanonicalType::Text { max: None } => "LONGTEXT".into(),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                "TEXT".into()
            } else {
                format!("VARCHAR({m})")
            }
        }
        CanonicalType::Bool => "TINYINT(1)".into(),
        CanonicalType::DateTime { with_tz: true, .. } => {
            warnings.push(warn_lossy(
                "TIMESTAMPTZ has no MySQL equivalent — using DATETIME (TZ info lost)",
                location,
            ));
            "DATETIME".into()
        }
        CanonicalType::DateTime { precision: 0, .. } => "DATETIME".into(),
        CanonicalType::DateTime { precision: p, .. } => format!("DATETIME({p})"),
        CanonicalType::Date => "DATE".into(),
        CanonicalType::Time { precision: 0, .. } => "TIME".into(),
        CanonicalType::Time { precision: p, .. } => format!("TIME({p})"),
        CanonicalType::Json => "JSON".into(),
        CanonicalType::Uuid => {
            warnings.push(warn_lossy(
                "UUID has no MySQL native type — using CHAR(36)",
                location,
            ));
            "CHAR(36)".into()
        }
        CanonicalType::Binary { max: None } => "LONGBLOB".into(),
        CanonicalType::Binary { max: Some(m) } => {
            if *m <= 65535 {
                "BLOB".into()
            } else {
                "LONGBLOB".into()
            }
        }
        CanonicalType::Enum { name } => {
            warnings.push(warn_unsupported(
                format!("Enum type '{name}' converted to VARCHAR(255) in MySQL (use inline ENUM for values)"),
                location,
            ));
            "VARCHAR(255)".into()
        }
        CanonicalType::Array { .. } => {
            warnings.push(warn_unsupported(
                "Array types are not supported in MySQL — using JSON",
                location,
            ));
            "JSON".into()
        }
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

// ─── SQLite ───────────────────────────────────────────────────────────────

pub fn to_sqlite(ct: &CanonicalType, warnings: &mut Vec<Warning>, location: &str) -> String {
    match ct {
        CanonicalType::Int { .. } => "INTEGER".into(),
        CanonicalType::Float { .. } => "REAL".into(),
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("NUMERIC({precision}, {scale})")
            } else {
                "NUMERIC".into()
            }
        }
        CanonicalType::Text { max: None } => "TEXT".into(),
        CanonicalType::Text { max: Some(_) } => "TEXT".into(),
        CanonicalType::Bool => {
            warnings.push(warn_lossy(
                "BOOLEAN stored as INTEGER in SQLite (0=false, 1=true)",
                location,
            ));
            "INTEGER".into()
        }
        CanonicalType::DateTime { .. } => {
            warnings.push(warn_lossy(
                "TIMESTAMP/DATETIME stored as TEXT in SQLite (ISO 8601)",
                location,
            ));
            "TEXT".into()
        }
        CanonicalType::Date => {
            warnings.push(warn_lossy("DATE stored as TEXT in SQLite", location));
            "TEXT".into()
        }
        CanonicalType::Time { .. } => {
            warnings.push(warn_lossy("TIME stored as TEXT in SQLite", location));
            "TEXT".into()
        }
        CanonicalType::Json => {
            warnings.push(warn_lossy("JSON stored as TEXT in SQLite", location));
            "TEXT".into()
        }
        CanonicalType::Uuid => {
            warnings.push(warn_lossy("UUID stored as TEXT in SQLite", location));
            "TEXT".into()
        }
        CanonicalType::Binary { .. } => "BLOB".into(),
        CanonicalType::Enum { name } => {
            warnings.push(warn_unsupported(
                format!("Enum type '{name}' stored as TEXT in SQLite"),
                location,
            ));
            "TEXT".into()
        }
        CanonicalType::Array { .. } => {
            warnings.push(warn_unsupported(
                "Array types not supported in SQLite — using TEXT",
                location,
            ));
            "TEXT".into()
        }
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

// ─── SQL Server ───────────────────────────────────────────────────────────

pub fn to_mssql(ct: &CanonicalType, warnings: &mut Vec<Warning>, location: &str) -> String {
    match ct {
        CanonicalType::Int { size, .. } => match size {
            IntSize::Small => "SMALLINT",
            IntSize::Regular => "INT",
            IntSize::Big => "BIGINT",
        }
        .into(),
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "REAL",
            FloatPrecision::Double => "FLOAT",
        }
        .into(),
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("DECIMAL({precision}, {scale})")
            } else {
                "DECIMAL".into()
            }
        }
        CanonicalType::Text { max: None } => "NVARCHAR(MAX)".into(),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                "NVARCHAR(MAX)".into()
            } else {
                format!("NVARCHAR({m})")
            }
        }
        CanonicalType::Bool => "BIT".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: 7,
        } => "DATETIMEOFFSET".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: p,
        } => format!("DATETIMEOFFSET({p})"),
        CanonicalType::DateTime {
            with_tz: false,
            precision: 7,
        } => "DATETIME2".into(),
        CanonicalType::DateTime {
            with_tz: false,
            precision: p,
        } => format!("DATETIME2({p})"),
        CanonicalType::Date => "DATE".into(),
        CanonicalType::Time { precision: 7, .. } => "TIME".into(),
        CanonicalType::Time { precision: p, .. } => format!("TIME({p})"),
        CanonicalType::Json => {
            warnings.push(warn_lossy(
                "JSON stored as NVARCHAR(MAX) in SQL Server",
                location,
            ));
            "NVARCHAR(MAX)".into()
        }
        CanonicalType::Uuid => "UNIQUEIDENTIFIER".into(),
        CanonicalType::Binary { max: None } => "VARBINARY(MAX)".into(),
        CanonicalType::Binary { max: Some(m) } => {
            if *m == u32::MAX {
                "VARBINARY(MAX)".into()
            } else {
                format!("VARBINARY({m})")
            }
        }
        CanonicalType::Enum { name } => {
            warnings.push(warn_unsupported(
                format!("Enum type '{name}' converted to NVARCHAR(100) in SQL Server"),
                location,
            ));
            "NVARCHAR(100)".into()
        }
        CanonicalType::Array { .. } => {
            warnings.push(warn_unsupported(
                "Array types not supported in SQL Server — using NVARCHAR(MAX)",
                location,
            ));
            "NVARCHAR(MAX)".into()
        }
        CanonicalType::Custom { raw } => raw.clone(),
    }
}
