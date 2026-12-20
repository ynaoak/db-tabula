//! `pt-query-digest`-style query log analysis.
//!
//! This module is deliberately **native-only** for now: it exposes plain Rust
//! functions (no `wasm-bindgen` exports) because its first consumer is the
//! db-tabula CLI, which links `core-wasm` as a regular Rust crate (see the
//! `[lib] crate-type = ["cdylib", "rlib"]` in `Cargo.toml`). Every public
//! result type still derives `Serialize`/`Deserialize` so that:
//!
//! - the CLI's `--format json` output is a one-line `serde_json::to_string`
//!   away, and
//! - a future `wasm_bindgen` wrapper (mirroring `parse_sql` / `lint_schema` in
//!   `lib.rs`) can JSON-round-trip these types across the FFI boundary with
//!   no further modelling work.
//!
//! Three pieces, used together or independently:
//!
//! 1. [`log`] — parse a raw MySQL slow-query log, PostgreSQL log, or plain SQL
//!    script into a flat list of [`log::LogEntry`] (`sql` + optional
//!    `duration_ms`).
//! 2. [`digest`] — fingerprint statements (normalise literals away) and group
//!    them into [`digest::DigestGroup`]s, the way `pt-query-digest` reports
//!    "query classes" ranked by total time.
//! 3. [`indexcheck`] — heuristically match the fingerprint groups against a
//!    db-tabula [`crate::ir::Schema`] to flag candidate missing indexes and
//!    indexes that no analysed query ever touches.
//!
//! And one that needs no log at all: [`relate`] finds relationships a schema
//! implies by its column names and types but never declares as a foreign key,
//! and [`declare`] writes the migration that makes such references real
//! constraints.

pub mod declare;
pub mod digest;
pub mod indexcheck;
pub mod log;
pub mod relate;

pub use digest::{digest, fingerprint, DigestGroup};
pub use indexcheck::{check_indexes, IndexReport, MissingIndex, UnusedIndex};
pub use log::{parse_log, LogEntry};
pub use relate::{
    infer_relations, reference_like, type_match, Confidence, Evidence, RelationCandidate, TypeMatch,
};
