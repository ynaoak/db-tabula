//! The neutral, cross-database data model — db-tabula's "DB design" layer.
//!
//! Schemas ([`TableSchema`] / [`Column`] / [`DataType`]) describe table
//! designs independently of any backend, and [`SchemaDiff`] compares two of
//! them. Runtime data uses [`Row`] / [`Value`]. Clients ([`crate::client`])
//! translate to and from this model, so conversion lives in one place
//! ([`crate::convert`]) instead of being smeared across every client pair.

mod ddl;
mod details;
mod diff;
mod schema;
mod value;

pub use ddl::MigrationPlan;
pub use details::{ForeignKeyInfo, IndexInfo, TableDetails};
pub use diff::{ColumnChange, SchemaDiff};
pub use schema::{Column, DataType, Dialect, TableSchema};
pub use value::{Row, Value};
