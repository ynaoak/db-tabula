//! AI design-review support: the pure, I/O-free half of the "ask a small model
//! to review the schema" feature (see `docs/ai-review-schema.md`).
//!
//! ```text
//! Schema IR + lint findings
//!    │  digest + chunk   (this module)
//!    ▼
//! ReviewChunk[]  ──▶  LLM (the app's job)  ──▶  raw text
//!                                                │  parse (this module)
//!                                                ▼
//!                                  AiFinding[]  (validated, de-duplicated)
//! ```
//!
//! Calling the model is the app's responsibility, so the same code serves the
//! browser (via WASM) and the desktop GUI (directly).

pub mod chunk;
pub mod digest;
pub mod parse;
pub mod prompt;

#[cfg(test)]
mod chunk_tests;
#[cfg(test)]
mod digest_tests;
#[cfg(test)]
mod parse_tests;
#[cfg(test)]
mod testkit;

pub use chunk::{review_chunks, ReviewChunk, ReviewOptions};
pub use digest::{build_digest, estimate_tokens, render, SchemaDigest};
pub use parse::{merge_results, parse_response, AiCategory, AiFinding, ParseResult};
pub use prompt::{system_prompt, Locale};
