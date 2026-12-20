//! Splitting a schema into prompt-sized chunks.

use super::digest::{build_digest, estimate_tokens, render};
use super::prompt::{system_prompt, Locale};
use crate::ir::Schema;
use crate::lint::Finding;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Default digest budget per chunk, in estimated tokens.
pub const DEFAULT_MAX_TOKENS: u32 = 2500;

/// Options for [`review_chunks`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReviewOptions {
    /// Budget for each chunk's digest text (the system prompt is extra).
    pub max_tokens: u32,
    /// `"en"` or `"ja"`: the language the model writes `msg` / `fix` in.
    pub locale: String,
}

impl Default for ReviewOptions {
    fn default() -> Self {
        ReviewOptions {
            max_tokens: DEFAULT_MAX_TOKENS,
            locale: "en".into(),
        }
    }
}

/// One independent model call: the prompts plus what it covers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewChunk {
    pub index: usize,
    /// System prompt (same for every chunk).
    pub system: String,
    /// User text: the digest of this chunk.
    pub prompt: String,
    /// Tables reviewed in this chunk (context-only tables excluded).
    pub tables: Vec<String>,
    /// Estimated tokens of `prompt`.
    pub est_tokens: u32,
}

/// Table indices grouped into review units: one per subject area (a table
/// belongs to its first area), then one per FK-connected component of the
/// tables no area claims. Every group is in declaration order.
fn units(schema: &Schema) -> Vec<Vec<usize>> {
    let n = schema.tables.len();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (i, t) in schema.tables.iter().enumerate() {
        by_name.entry(t.name.as_str()).or_insert(i);
    }
    let mut claimed = vec![false; n];
    let mut out = Vec::new();
    for area in &schema.subject_areas {
        let mut idx: Vec<usize> = area
            .tables
            .iter()
            .filter_map(|t| by_name.get(t.as_str()).copied())
            .filter(|&i| !claimed[i])
            .collect();
        idx.sort_unstable();
        idx.dedup();
        idx.iter().for_each(|&i| claimed[i] = true);
        if !idx.is_empty() {
            out.push(idx);
        }
    }
    out.extend(components(schema, &by_name, &claimed));
    out
}

fn find(parent: &mut [usize], x: usize) -> usize {
    let mut root = x;
    while parent[root] != root {
        root = parent[root];
    }
    let mut cur = x;
    while parent[cur] != root {
        let next = parent[cur];
        parent[cur] = root;
        cur = next;
    }
    root
}

/// FK-connected components among the unclaimed tables.
fn components(
    schema: &Schema,
    by_name: &HashMap<&str, usize>,
    claimed: &[bool],
) -> Vec<Vec<usize>> {
    let n = schema.tables.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut edges: Vec<(&str, &str)> = Vec::new();
    for t in &schema.tables {
        edges.extend(
            t.foreign_keys
                .iter()
                .map(|fk| (t.name.as_str(), fk.ref_table.as_str())),
        );
    }
    edges.extend(
        schema
            .references
            .iter()
            .map(|r| (r.from_table.as_str(), r.to_table.as_str())),
    );
    for (a, b) in edges {
        let (Some(&a), Some(&b)) = (by_name.get(a), by_name.get(b)) else {
            continue;
        };
        if !claimed[a] && !claimed[b] {
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for i in (0..n).filter(|&i| !claimed[i]) {
        let root = find(&mut parent, i);
        let g = *slot.entry(root).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    groups
}

/// Whether the digest of `set` fits in `max` estimated tokens.
fn fits(schema: &Schema, findings: &[Finding], set: &[usize], max: u32) -> bool {
    let text = render(&build_digest(schema, findings, Some(set)));
    estimate_tokens(&text) <= max
}

/// Group table indices into chunks: first-fit over the units in order; a unit
/// too big for a chunk by itself is cut in declaration order into chunks of
/// its own.
fn pack(schema: &Schema, findings: &[Finding], max: u32) -> Vec<Vec<usize>> {
    let mut chunks: Vec<Vec<usize>> = Vec::new();
    let mut sealed: Vec<bool> = Vec::new();
    for unit in units(schema) {
        if !fits(schema, findings, &unit, max) {
            let mut cur: Vec<usize> = Vec::new();
            for t in unit {
                let mut cand = cur.clone();
                cand.push(t);
                if !cur.is_empty() && !fits(schema, findings, &cand, max) {
                    chunks.push(std::mem::replace(&mut cur, vec![t]));
                    sealed.push(true);
                } else {
                    cur = cand;
                }
            }
            chunks.push(cur);
            sealed.push(true);
            continue;
        }
        let slot = (0..chunks.len()).find(|&c| {
            !sealed[c] && {
                let mut cand = chunks[c].clone();
                cand.extend(&unit);
                fits(schema, findings, &cand, max)
            }
        });
        match slot {
            Some(c) => chunks[c].extend(unit),
            None => {
                chunks.push(unit);
                sealed.push(false);
            }
        }
    }
    chunks
}

/// Split `schema` into [`ReviewChunk`]s, each carrying ready-to-send prompts.
///
/// A schema whose whole digest fits in `max_tokens` is one chunk. Otherwise
/// tables are grouped by subject area (or FK component) and packed first-fit;
/// referenced tables outside a chunk are listed by name (`~T`). A schema with
/// no tables yields no chunks.
pub fn review_chunks(
    schema: &Schema,
    findings: &[Finding],
    opts: &ReviewOptions,
) -> Vec<ReviewChunk> {
    if schema.tables.is_empty() {
        return Vec::new();
    }
    let system = system_prompt(Locale::from_tag(&opts.locale));
    let whole = render(&build_digest(schema, findings, None));
    let groups: Vec<Option<Vec<usize>>> = if estimate_tokens(&whole) <= opts.max_tokens {
        vec![None]
    } else {
        pack(schema, findings, opts.max_tokens)
            .into_iter()
            .map(Some)
            .collect()
    };
    groups
        .into_iter()
        .enumerate()
        .map(|(index, scope)| {
            let digest = build_digest(schema, findings, scope.as_deref());
            let prompt = render(&digest);
            let tables = digest
                .tables
                .iter()
                .filter(|t| !t.context_only)
                .map(|t| t.name.clone());
            ReviewChunk {
                index,
                system: system.clone(),
                est_tokens: estimate_tokens(&prompt),
                tables: tables.collect(),
                prompt,
            }
        })
        .collect()
}
