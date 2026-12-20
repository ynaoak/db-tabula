//! Turning a column into a plausible value.
//!
//! Two inputs decide what a cell looks like: the column's canonical type, and
//! its **name**. The type alone gets you `text_1`, `text_2`, `text_3` — data
//! that fills a table without helping anyone read a screen built on top of it.
//! A column called `email` should hold something shaped like an email, because
//! the first thing seed data is used for is looking at a UI.
//!
//! Everything here is deterministic: the same schema and seed produce the same
//! bytes, so a fixture can be committed, diffed, and reasoned about.

use crate::ir::{CanonicalType, IntSize};

/// A generated cell, kept dialect-neutral until [`super::emit`] renders it.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Float(f64),
    /// Rendered as a quoted string literal.
    Text(String),
    Bool(bool),
    /// Already-formed SQL that must not be quoted (`CURRENT_TIMESTAMP`, an
    /// array constructor). Nothing generates this today; it exists so a future
    /// type can bypass quoting without widening `Text`'s meaning.
    Raw(String),
}

/// A small deterministic PRNG (xorshift64*).
///
/// Written out rather than pulled in: this crate compiles to WASM shipped to a
/// browser, `rand` brings a dependency tree and a size cost for what is twelve
/// lines, and the exact sequence being ours means a committed fixture cannot
/// change under a dependency bump.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // A zero state is a fixed point for xorshift, so it is steered away.
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in `0..n` (`0` for `n == 0`).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// True with probability `percent`/100.
    pub fn chance(&mut self, percent: u8) -> bool {
        self.below(100) < percent as usize
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            let i = self.below(items.len());
            items.get(i)
        }
    }
}

const FIRST_NAMES: [&str; 12] = [
    "Ada",
    "Alan",
    "Grace",
    "Linus",
    "Barbara",
    "Ken",
    "Margaret",
    "Dennis",
    "Radia",
    "Edsger",
    "Katherine",
    "Tim",
];
const LAST_NAMES: [&str; 10] = [
    "Lovelace", "Turing", "Hopper", "Torvalds", "Liskov", "Thompson", "Hamilton", "Ritchie",
    "Perlman", "Dijkstra",
];
const WORDS: [&str; 16] = [
    "alpha", "beacon", "cascade", "delta", "ember", "fathom", "gradient", "harbor", "isotope",
    "jitter", "kernel", "lattice", "meridian", "nimbus", "onyx", "pivot",
];
const CITIES: [&str; 8] = [
    "Kyoto", "Lisbon", "Toronto", "Nairobi", "Helsinki", "Osaka", "Bogota", "Dublin",
];
const STATUSES: [&str; 5] = ["active", "pending", "archived", "draft", "disabled"];

/// What a column's name suggests it holds.
///
/// Matched on the whole name and on suffixes, so `billing_email` and `email`
/// both read as an address while `emails_sent` does not.
fn hint(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let ends = |s: &str| n == s || n.ends_with(&format!("_{s}"));

    if ends("email") || ends("email_address") {
        return Some("email");
    }
    if ends("first_name") || ends("given_name") {
        return Some("first_name");
    }
    if ends("last_name") || ends("surname") || ends("family_name") {
        return Some("last_name");
    }
    if ends("name") || ends("full_name") || ends("username") || ends("login") {
        return Some("name");
    }
    if ends("phone") || ends("phone_number") || ends("tel") {
        return Some("phone");
    }
    if ends("url") || ends("uri") || ends("link") || ends("website") {
        return Some("url");
    }
    if ends("slug") {
        return Some("slug");
    }
    if ends("city") {
        return Some("city");
    }
    if ends("country") {
        return Some("country");
    }
    if ends("title") || ends("subject") || ends("headline") {
        return Some("title");
    }
    if ends("description") || ends("body") || ends("content") || ends("notes") || ends("comment") {
        return Some("prose");
    }
    if ends("status") || ends("state") {
        return Some("status");
    }
    if ends("price") || ends("amount") || ends("cost") || ends("total") || ends("balance") {
        return Some("money");
    }
    if ends("age") {
        return Some("age");
    }
    if ends("count") || ends("qty") || ends("quantity") {
        return Some("count");
    }
    if n.starts_with("is_") || n.starts_with("has_") || n.starts_with("can_") {
        return Some("flag");
    }
    None
}

/// Build one cell.
///
/// `row` is the row's index in the table, and it is what makes uniqueness
/// achievable: a column that must be distinct derives its value from `row`
/// rather than from the RNG, so no retry loop or collision set is needed.
pub fn generate(
    column: &str,
    ty: &CanonicalType,
    row: usize,
    unique: bool,
    enums: &[crate::ir::EnumType],
    rng: &mut Rng,
) -> Value {
    // A name hint only applies to text-shaped columns; an `id` column called
    // `name` in an integer type is still an integer.
    //
    // And a hint's value still has to fit: `price SMALLINT` and
    // `title VARCHAR(8)` are as binding as any other column's limits, so a
    // hint that overflows them is dropped in favour of the type's own
    // generator rather than emitting a row the database will reject.
    if let Some(kind) = hint(column) {
        if let Some(v) = from_hint(kind, ty, row, unique, rng) {
            if let Some(v) = fit(v, ty, row, unique) {
                return v;
            }
        }
    }
    from_type(ty, row, unique, enums, rng)
}

/// The inclusive range an integer of this size can hold.
fn int_range(size: &IntSize, signed: bool) -> (i64, i64) {
    match (size, signed) {
        (IntSize::Small, true) => (-32_768, 32_767),
        (IntSize::Small, false) => (0, 65_535),
        (IntSize::Regular, true) => (-2_147_483_648, 2_147_483_647),
        (IntSize::Regular, false) => (0, 4_294_967_295),
        (IntSize::Big, true) => (i64::MIN, i64::MAX),
        (IntSize::Big, false) => (0, i64::MAX),
    }
}

/// Make `value` fit `ty`, or reject it so the caller falls back to the type's
/// own generator.
///
/// Truncation preserves a uniqueness suffix rather than cutting it off: a
/// `VARCHAR(4)` primary key truncated naively yields `jitt` for every row,
/// which is a duplicate-key error rather than the shorter string it looks like.
fn fit(value: Value, ty: &CanonicalType, row: usize, unique: bool) -> Option<Value> {
    match (&value, ty) {
        (Value::Int(n), CanonicalType::Int { size, signed }) => {
            let (lo, hi) = int_range(size, *signed);
            Some(Value::Int((*n).clamp(lo, hi)))
        }
        (Value::Text(s), CanonicalType::Text { max: Some(max) }) => {
            Some(Value::Text(shorten(s, *max as usize, row, unique)))
        }
        // A decimal's precision and scale are easier to satisfy from scratch
        // than to repair, so a hint never supplies one.
        (_, CanonicalType::Decimal { .. }) => None,
        _ => Some(value),
    }
}

/// Cut `s` down to `max` characters, keeping a distinct tail when the column
/// has to be unique.
///
/// The row index is rendered in base 36 so it costs as few characters as
/// possible: a `VARCHAR(4)` can then stay distinct for 36 rows on one suffix
/// character rather than 10.
fn shorten(s: &str, max: usize, row: usize, unique: bool) -> String {
    if max == 0 {
        return String::new();
    }
    if !unique {
        let mut out = s.to_string();
        if out.chars().count() > max {
            out = out.chars().take(max).collect();
        }
        return out;
    }
    let suffix = base36(row);
    if suffix.len() >= max {
        // No room for a stem: the suffix alone is the value, truncated from the
        // left so the fastest-changing digits survive.
        return suffix
            .chars()
            .rev()
            .take(max)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
    }
    let keep = max - suffix.len();
    let stem: String = s.chars().take(keep).collect();
    format!("{stem}{suffix}")
}

/// `row` in base 36, lowercase.
fn base36(mut n: usize) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[n % 36] as char);
        n /= 36;
    }
    out.reverse();
    out.into_iter().collect()
}

fn from_hint(
    kind: &str,
    ty: &CanonicalType,
    row: usize,
    unique: bool,
    rng: &mut Rng,
) -> Option<Value> {
    let textual = matches!(ty, CanonicalType::Text { .. });
    let numeric = matches!(
        ty,
        CanonicalType::Int { .. } | CanonicalType::Decimal { .. } | CanonicalType::Float { .. }
    );

    let text = |s: String| Some(Value::Text(s));
    // A hint that yields the same string every time cannot serve a column that
    // has to be distinct — `country TEXT PRIMARY KEY` would be `JP` on every
    // row. Those hints step aside and let the type's generator, which folds in
    // the row index, take over.
    if unique
        && matches!(
            kind,
            "first_name" | "last_name" | "city" | "country" | "status"
        )
    {
        return None;
    }
    match kind {
        "email" if textual => {
            let first = rng.pick(&FIRST_NAMES).copied().unwrap_or("user");
            // The row index keeps it unique whether or not the column says so;
            // an email column that collides is useless even when it is legal.
            text(format!("{}{row}@example.com", first.to_ascii_lowercase()))
        }
        "first_name" if textual => text(rng.pick(&FIRST_NAMES).copied().unwrap_or("Ada").into()),
        "last_name" if textual => text(rng.pick(&LAST_NAMES).copied().unwrap_or("Hopper").into()),
        "name" if textual => {
            let f = rng.pick(&FIRST_NAMES).copied().unwrap_or("Ada");
            let l = rng.pick(&LAST_NAMES).copied().unwrap_or("Hopper");
            if unique {
                text(format!("{f} {l} {row}"))
            } else {
                text(format!("{f} {l}"))
            }
        }
        "phone" if textual => text(format!("+1-555-{:04}", row % 10_000)),
        "url" if textual => text(format!(
            "https://example.com/{}/{row}",
            rng.pick(&WORDS).copied().unwrap_or("page")
        )),
        "slug" if textual => text(format!(
            "{}-{row}",
            rng.pick(&WORDS).copied().unwrap_or("item")
        )),
        "city" if textual => text(rng.pick(&CITIES).copied().unwrap_or("Kyoto").into()),
        "country" if textual => text("JP".into()),
        "title" if textual => {
            let a = rng.pick(&WORDS).copied().unwrap_or("alpha");
            let b = rng.pick(&WORDS).copied().unwrap_or("beacon");
            text(format!("The {a} {b}"))
        }
        "prose" if textual => {
            let a = rng.pick(&WORDS).copied().unwrap_or("alpha");
            let b = rng.pick(&WORDS).copied().unwrap_or("beacon");
            let c = rng.pick(&WORDS).copied().unwrap_or("cascade");
            text(format!("A short note about {a}, {b} and {c}."))
        }
        "status" if textual => text(rng.pick(&STATUSES).copied().unwrap_or("active").into()),
        "money" if numeric => match ty {
            CanonicalType::Int { .. } => Some(Value::Int(rng.below(100_000) as i64)),
            _ => Some(Value::Float((rng.below(100_000) as f64) / 100.0)),
        },
        "age" if numeric => Some(Value::Int(18 + rng.below(60) as i64)),
        "count" if numeric => Some(Value::Int(rng.below(1000) as i64)),
        "flag" if matches!(ty, CanonicalType::Bool) => Some(Value::Bool(rng.chance(50))),
        _ => None,
    }
}

/// A calendar date from a counter, as `(year, month, day)`.
///
/// Months are treated as 28 days so every combination is a real date in every
/// month — no February 30th, no leap-year special case. That makes it a
/// *bijection*: 336 distinct dates per year, and the year advances past that,
/// so a unique DATE column can hold as many rows as you like. Deriving the
/// month and day independently, which is what this replaced, mapped 365 inputs
/// onto 336 outputs and collided.
fn date_parts(index: usize) -> (usize, usize, usize) {
    const PER_YEAR: usize = 12 * 28;
    let year = 2025 + index / PER_YEAR;
    let within = index % PER_YEAR;
    (year, within / 28 + 1, within % 28 + 1)
}

fn from_type(
    ty: &CanonicalType,
    row: usize,
    unique: bool,
    enums: &[crate::ir::EnumType],
    rng: &mut Rng,
) -> Value {
    match ty {
        // A unique integer is the row's own index, which cannot collide.
        CanonicalType::Int { size, signed } => {
            if unique {
                Value::Int(row as i64 + 1)
            } else {
                let bound = match size {
                    IntSize::Small => 30_000usize,
                    IntSize::Regular => 1_000_000,
                    IntSize::Big => 10_000_000,
                };
                let n = rng.below(bound) as i64;
                Value::Int(if *signed && rng.chance(20) { -n } else { n })
            }
        }
        // A unique float folds in the row so it cannot repeat.
        CanonicalType::Float { .. } => {
            if unique {
                Value::Float(row as f64 + (rng.below(999) as f64) / 1000.0)
            } else {
                Value::Float((rng.below(1_000_000) as f64) / 1000.0)
            }
        }
        CanonicalType::Decimal { precision, scale } => {
            // A bare `NUMERIC` carries no precision, which reaches the IR as
            // zero. Treated literally that leaves one integer digit and no
            // fraction, so every row got the literal `0`; unspecified means
            // "wide", not "empty".
            let precision = if *precision == 0 { 12 } else { *precision };
            // Stay inside the declared precision, or the insert is rejected by
            // the very constraint the schema advertises.
            let int_digits = precision.saturating_sub(*scale).min(12);
            let bound = 10u64.saturating_pow(int_digits as u32).max(1);
            // A unique decimal walks the integer part so two rows cannot land
            // on the same value.
            let whole = if unique {
                (row as u64 + 1) % bound
            } else {
                rng.next_u64() % bound
            };
            if *scale == 0 {
                Value::Text(whole.to_string())
            } else {
                let frac_bound = 10u64.saturating_pow((*scale).min(6) as u32).max(1);
                let frac = rng.next_u64() % frac_bound;
                Value::Text(format!(
                    "{whole}.{frac:0width$}",
                    width = (*scale).min(6) as usize
                ))
            }
        }
        CanonicalType::Text { max } => {
            let base = rng.pick(&WORDS).copied().unwrap_or("value");
            let full = if unique {
                format!("{base}_{row}")
            } else {
                base.to_string()
            };
            // A VARCHAR(3) that gets a 9-character word fails to insert, so the
            // declared bound wins over the nicer-looking value — but truncating
            // a unique value naively cuts off the very suffix that made it
            // distinct, turning a length error into a duplicate-key error.
            match max {
                Some(max) => Value::Text(shorten(&full, *max as usize, row, unique)),
                None => Value::Text(full),
            }
        }
        // Two rows exhaust a boolean's domain; beyond that a unique BOOLEAN
        // column cannot be satisfied at all, which `super::seed_table` warns
        // about. Alternating at least keeps the first two rows distinct.
        CanonicalType::Bool => {
            if unique {
                Value::Bool(row.is_multiple_of(2))
            } else {
                Value::Bool(rng.chance(50))
            }
        }
        CanonicalType::DateTime { .. } => {
            // A unique column counts seconds from a fixed start, so no two
            // rows can land on the same instant; otherwise it is spread over
            // roughly a year.
            let (day, sec) = if unique {
                (row / 86_400, row % 86_400)
            } else {
                (rng.below(365), rng.below(86_400))
            };
            let (y, m, d) = date_parts(day);
            Value::Text(format!(
                "{y}-{m:02}-{d:02} {:02}:{:02}:{:02}",
                sec / 3600,
                (sec / 60) % 60,
                sec % 60
            ))
        }
        CanonicalType::Date => {
            let (y, m, d) = date_parts(if unique { row } else { rng.below(365) });
            Value::Text(format!("{y}-{m:02}-{d:02}"))
        }
        CanonicalType::Time { .. } => {
            let sec = if unique {
                row % 86_400
            } else {
                rng.below(86_400)
            };
            Value::Text(format!(
                "{:02}:{:02}:{:02}",
                sec / 3600,
                (sec / 60) % 60,
                sec % 60
            ))
        }
        CanonicalType::Json => Value::Text(format!(
            "{{\"{}\": {}}}",
            rng.pick(&WORDS).copied().unwrap_or("key"),
            if unique { row } else { rng.below(100) }
        )),
        // Deterministic and well-formed, but not a real UUIDv4 — the version
        // and variant nibbles are set so anything validating the shape passes.
        CanonicalType::Uuid => {
            let a = rng.next_u64();
            let b = rng.next_u64();
            Value::Text(format!(
                "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
                a >> 32,
                (a >> 16) & 0xffff,
                a & 0x0fff,
                0x8000 | (b & 0x3fff),
                b >> 16 & 0xffff_ffff_ffff
            ))
        }
        CanonicalType::Binary { .. } => {
            if unique {
                Value::Text(format!("{row:016x}"))
            } else {
                Value::Text(format!("{:016x}", rng.next_u64()))
            }
        }
        // A unique enum column walks the declared values in order, which is
        // the most distinctness its domain allows; past that it repeats, and
        // `super::seed_table` warns.
        CanonicalType::Enum { name } => enums
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .and_then(|e| {
                if unique {
                    e.values.get(row % e.values.len().max(1)).cloned()
                } else {
                    rng.pick(&e.values).cloned()
                }
            })
            .map(Value::Text)
            // An enum whose type is not in the schema has no legal value to
            // pick, so NULL is the only honest answer.
            .unwrap_or(Value::Null),
        // A portable array literal does not exist, and guessing one produces
        // SQL that fails on insert. The warning in `super::generate` says so.
        CanonicalType::Array { .. } => Value::Null,
        CanonicalType::Custom { .. } => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn rng() -> Rng {
        Rng::new(42)
    }

    #[test]
    fn the_same_seed_gives_the_same_sequence() {
        let a: Vec<u64> = (0..8).map(|_| Rng::new(7).next_u64()).collect();
        let mut r = Rng::new(7);
        let b: Vec<u64> = (0..8).map(|_| r.next_u64()).collect();
        // Each fresh Rng(7) repeats its first value...
        assert!(a.iter().all(|v| *v == a[0]));
        // ...and a single stream does not.
        assert!(b.windows(2).any(|w| w[0] != w[1]));
    }

    #[test]
    fn a_zero_seed_still_produces_a_stream() {
        let mut r = Rng::new(0);
        let vals: Vec<u64> = (0..4).map(|_| r.next_u64()).collect();
        assert!(vals.iter().any(|v| *v != 0), "xorshift stuck at zero");
    }

    #[test]
    fn unique_integers_never_collide() {
        let ty = CanonicalType::Int {
            size: IntSize::Big,
            signed: true,
        };
        let mut r = rng();
        let vals: Vec<Value> = (0..100)
            .map(|i| generate("id", &ty, i, true, &[], &mut r))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for v in &vals {
            assert!(seen.insert(format!("{v:?}")), "duplicate {v:?}");
        }
    }

    #[test]
    fn unique_text_never_collides() {
        let ty = CanonicalType::Text { max: None };
        let mut r = rng();
        let mut seen = std::collections::HashSet::new();
        for i in 0..100 {
            let v = generate("code", &ty, i, true, &[], &mut r);
            assert!(seen.insert(format!("{v:?}")), "duplicate {v:?}");
        }
    }

    /// A value longer than the declared bound fails to insert, so the bound
    /// wins over the nicer-looking value.
    #[test]
    fn text_respects_its_declared_maximum() {
        let ty = CanonicalType::Text { max: Some(4) };
        let mut r = rng();
        for i in 0..50 {
            let Value::Text(s) = generate("label", &ty, i, true, &[], &mut r) else {
                panic!("expected text");
            };
            assert!(s.len() <= 4, "{s:?} exceeds VARCHAR(4)");
            assert!(!s.is_empty());
        }
    }

    /// Overflowing the declared precision is rejected by the very constraint
    /// the schema advertises.
    #[test]
    fn decimals_stay_within_precision_and_scale() {
        let ty = CanonicalType::Decimal {
            precision: 6,
            scale: 2,
        };
        let mut r = rng();
        for i in 0..50 {
            let Value::Text(s) = generate("ratio", &ty, i, false, &[], &mut r) else {
                panic!("expected a decimal literal");
            };
            let (whole, frac) = s.split_once('.').expect("scale 2 means a point");
            assert!(whole.len() <= 4, "{s} has too many integer digits");
            assert_eq!(frac.len(), 2, "{s} has the wrong scale");
        }
    }

    #[test]
    fn enum_columns_pick_a_declared_value() {
        let enums = vec![crate::ir::EnumType {
            name: "mood".into(),
            schema: None,
            values: vec!["happy".into(), "sad".into()],
        }];
        let ty = CanonicalType::Enum {
            name: "mood".into(),
        };
        let mut r = rng();
        for i in 0..20 {
            let v = generate("mood", &ty, i, false, &enums, &mut r);
            assert!(
                matches!(&v, Value::Text(s) if s == "happy" || s == "sad"),
                "{v:?}"
            );
        }
    }

    /// An enum with no matching type has no legal value; NULL is the only
    /// honest answer, and inventing one would produce SQL that fails.
    #[test]
    fn an_unknown_enum_yields_null() {
        let ty = CanonicalType::Enum {
            name: "nowhere".into(),
        };
        let mut r = rng();
        assert_eq!(generate("x", &ty, 0, false, &[], &mut r), Value::Null);
    }

    #[test]
    fn names_shape_the_value() {
        let text = CanonicalType::Text { max: None };
        let mut r = rng();
        let Value::Text(email) = generate("billing_email", &text, 3, false, &[], &mut r) else {
            panic!()
        };
        assert!(email.contains('@'), "{email}");
        assert!(email.ends_with("example.com"), "{email}");

        let Value::Text(url) = generate("website", &text, 1, false, &[], &mut r) else {
            panic!()
        };
        assert!(url.starts_with("https://"), "{url}");

        let Value::Text(status) = generate("status", &text, 1, false, &[], &mut r) else {
            panic!()
        };
        assert!(STATUSES.contains(&status.as_str()), "{status}");
    }

    /// `emails_sent` is a count, not an address — the suffix rule must not
    /// fire on a word that merely contains the hint.
    #[test]
    fn a_hint_matches_a_whole_word_not_a_substring() {
        // `emails_sent` is a count of emails, not an address — but it does not
        // end in a count word either, so no hint fires. The point is that the
        // `email` rule must not.
        assert_eq!(hint("emails_sent"), None);
        assert_eq!(hint("email"), Some("email"));
        assert_eq!(hint("billing_email"), Some("email"));
        assert_eq!(hint("nickname"), None);
        assert_eq!(hint("name"), Some("name"));
    }

    /// A hint only applies where the type agrees: an integer `status` column
    /// is an integer.
    #[test]
    fn a_hint_defers_to_the_type() {
        let int = CanonicalType::Int {
            size: IntSize::Regular,
            signed: false,
        };
        let mut r = rng();
        assert!(matches!(
            generate("status", &int, 0, false, &[], &mut r),
            Value::Int(_)
        ));
    }

    /// A hint must not smuggle a value past the column's declared limits.
    #[test]
    fn a_hint_cannot_overflow_the_declared_type() {
        let mut r = rng();
        let small = CanonicalType::Int {
            size: IntSize::Small,
            signed: true,
        };
        for i in 0..50 {
            let Value::Int(n) = generate("price", &small, i, false, &[], &mut r) else {
                panic!()
            };
            assert!((-32_768..=32_767).contains(&n), "{n} is outside SMALLINT");
        }

        let short = CanonicalType::Text { max: Some(8) };
        for i in 0..50 {
            let Value::Text(s) = generate("title", &short, i, false, &[], &mut r) else {
                panic!()
            };
            assert!(s.chars().count() <= 8, "{s:?} exceeds VARCHAR(8)");
        }

        let money = CanonicalType::Decimal {
            precision: 4,
            scale: 2,
        };
        for i in 0..50 {
            let Value::Text(s) = generate("total", &money, i, false, &[], &mut r) else {
                panic!("expected a decimal literal")
            };
            let (whole, _) = s.split_once('.').expect("scale 2");
            assert!(whole.len() <= 2, "{s} overflows NUMERIC(4,2)");
        }
    }

    /// Truncating a unique value naively cuts off the suffix that made it
    /// distinct, turning a length error into a duplicate-key error.
    #[test]
    fn unique_text_stays_distinct_under_a_tight_maximum() {
        let ty = CanonicalType::Text { max: Some(4) };
        let mut r = rng();
        let mut seen = HashSet::new();
        for i in 0..200 {
            let Value::Text(s) = generate("code", &ty, i, true, &[], &mut r) else {
                panic!()
            };
            assert!(s.chars().count() <= 4, "{s:?} exceeds VARCHAR(4)");
            assert!(seen.insert(s.clone()), "duplicate {s:?} at row {i}");
        }
    }

    /// A constant-valued hint cannot serve a column that must be distinct.
    #[test]
    fn a_constant_hint_steps_aside_for_a_unique_column() {
        let ty = CanonicalType::Text { max: None };
        let mut r = rng();
        let mut seen = HashSet::new();
        for i in 0..50 {
            let Value::Text(s) = generate("country", &ty, i, true, &[], &mut r) else {
                panic!()
            };
            assert!(seen.insert(s.clone()), "duplicate {s:?}");
        }
    }

    /// A bare NUMERIC reaches the IR with precision 0; read literally that
    /// leaves one integer digit and no fraction, so every row was `0`.
    #[test]
    fn an_unspecified_precision_does_not_collapse_to_one_value() {
        let ty = CanonicalType::Decimal {
            precision: 0,
            scale: 0,
        };
        let mut r = rng();
        let values: HashSet<String> = (0..30)
            .map(|i| format!("{:?}", generate("ratio", &ty, i, false, &[], &mut r)))
            .collect();
        assert!(values.len() > 1, "collapsed to {values:?}");
    }

    /// Every type has to honour `unique`, not just the two that used to.
    #[test]
    fn uniqueness_is_honored_for_every_type_with_room_for_it() {
        let types = [
            CanonicalType::Date,
            CanonicalType::DateTime {
                with_tz: false,
                precision: 0,
            },
            CanonicalType::Time {
                with_tz: false,
                precision: 0,
            },
            CanonicalType::Uuid,
            CanonicalType::Json,
            CanonicalType::Binary { max: None },
            CanonicalType::Float {
                precision: crate::ir::FloatPrecision::Double,
            },
            CanonicalType::Decimal {
                precision: 10,
                scale: 2,
            },
        ];
        for ty in types {
            let mut r = rng();
            let seen: HashSet<String> = (0..40)
                .map(|i| format!("{:?}", generate("v", &ty, i, true, &[], &mut r)))
                .collect();
            assert_eq!(seen.len(), 40, "{ty:?} repeated a unique value");
        }
    }

    #[test]
    fn uuids_have_the_right_shape() {
        let mut r = rng();
        let Value::Text(u) = generate("id", &CanonicalType::Uuid, 0, false, &[], &mut r) else {
            panic!()
        };
        let parts: Vec<&str> = u.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            vec![8, 4, 4, 4, 12],
            "{u}"
        );
        assert!(u.chars().all(|c| c.is_ascii_hexdigit() || c == '-'), "{u}");
        assert!(parts[2].starts_with('4'), "version nibble: {u}");
    }
}
