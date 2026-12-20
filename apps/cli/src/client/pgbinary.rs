//! Last-resort decoders for PostgreSQL values `sqlx` has no typed decoder for.
//!
//! `decode_pg` maps the types we model onto [`Value`] with `sqlx`'s own
//! decoders. Everything else used to end at `try_get::<String>()`, which only
//! accepts the text-ish type OIDs — so a single `uuid`, `inet`, `interval`,
//! `time`, enum or array column made the **whole query** fail rather than that
//! one cell render oddly. A `uuid` primary key is an ordinary design choice,
//! so in practice that meant some tables simply could not be opened.
//!
//! This module removes that failure mode. Its entry point cannot fail: every
//! path ends in a [`Value`], falling back through
//! *known wire format* → *UTF-8 text* → *raw bytes*.
//!
//! The decoders read PostgreSQL's binary wire format directly rather than
//! pulling in `uuid`, `ipnetwork` and `mac_address` as `sqlx` features. That
//! is a deliberate trade: the formats below are part of the stable frontend
//! protocol, and hand-decoding them also covers the types no feature flag
//! offers — enums, domains, ranges, `citext`, `tsvector`, and arrays of any of
//! them. Three dependencies would have bought strictly less coverage.
//!
//! Values arrive in binary because `sqlx` requests that format for every
//! column; the text branch is here because a value that already arrived as
//! text needs no decoding at all.

use sqlx::postgres::{PgValueFormat, PgValueRef};

use crate::model::Value;

/// Decode a value of a type we have no model mapping for.
///
/// Never fails: an unrecognised type, a truncated buffer, or a decoder that
/// does not fit degrades to text or to raw bytes rather than propagating an
/// error into the result set.
pub fn decode(raw: PgValueRef<'_>, type_name: &str) -> Value {
    let format = raw.format();
    match raw.as_bytes() {
        Ok(bytes) => decode_bytes(format, type_name, bytes),
        // `as_bytes` only errors for NULL, which the caller already handled.
        Err(_) => Value::Null,
    }
}

fn decode_bytes(format: PgValueFormat, type_name: &str, bytes: &[u8]) -> Value {
    // Text format is the server's own rendering — nothing left to decode.
    if format == PgValueFormat::Text {
        return utf8_or_bytes(bytes);
    }

    let name = type_name.to_ascii_uppercase();
    if let Some(element) = array_element(&name) {
        if let Some(items) = decode_array(&element, bytes) {
            return Value::Array(items);
        }
    }
    scalar(&name, bytes).unwrap_or_else(|| utf8_or_bytes(bytes))
}

/// Binary decoders for the scalar types worth spelling out. `None` means "not
/// one of these, or the buffer did not fit" — the caller falls back.
fn scalar(name: &str, b: &[u8]) -> Option<Value> {
    match name {
        "UUID" => uuid(b),
        "TIME" => time_of_day(be_i64(b, 0)?).map(Value::String),
        "TIMETZ" => timetz(b),
        "INTERVAL" => interval(b),
        "INET" | "CIDR" => inet(b),
        "MACADDR" => macaddr(b, 6),
        "MACADDR8" => macaddr(b, 8),
        // Element types that appear inside arrays. Scalars of these kinds
        // never reach this module on their own — `decode_pg` handles them —
        // but an array of them does.
        "BOOL" => b.first().map(|v| Value::Bool(*v != 0)),
        "INT2" => be_i16(b, 0).map(|v| Value::Int64(v as i64)),
        "INT4" => be_i32(b, 0).map(|v| Value::Int64(v as i64)),
        "INT8" => be_i64(b, 0).map(Value::Int64),
        "FLOAT4" => be_i32(b, 0).map(|v| Value::Float64(f32::from_bits(v as u32) as f64)),
        "FLOAT8" => be_i64(b, 0).map(|v| Value::Float64(f64::from_bits(v as u64))),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CITEXT" => Some(utf8_or_bytes(b)),
        _ => None,
    }
}

// ── primitives ─────────────────────────────────────────────────────────────

fn be_i16(b: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be_i32(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be_i64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Text when the bytes are valid UTF-8, raw bytes otherwise. The final
/// fallback for everything: an enum label, a `citext` value or a domain over
/// text all land here and render exactly as the server sent them.
fn utf8_or_bytes(b: &[u8]) -> Value {
    match std::str::from_utf8(b) {
        Ok(s) => Value::String(s.to_string()),
        Err(_) => Value::Bytes(b.to_vec()),
    }
}

// ── types ──────────────────────────────────────────────────────────────────

/// 16 raw bytes, rendered in the canonical 8-4-4-4-12 hyphenated form.
fn uuid(b: &[u8]) -> Option<Value> {
    if b.len() != 16 {
        return None;
    }
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(Value::String(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )))
}

/// Microseconds since midnight, rendered `HH:MM:SS[.ffffff]` with trailing
/// zeros trimmed the way PostgreSQL prints them.
fn time_of_day(micros: i64) -> Option<String> {
    let (h, rest) = (micros / 3_600_000_000, micros % 3_600_000_000);
    let (m, rest) = (rest / 60_000_000, rest % 60_000_000);
    let (s, frac) = (rest / 1_000_000, rest % 1_000_000);
    let mut out = format!("{h:02}:{m:02}:{s:02}");
    if frac != 0 {
        out.push_str(format!(".{frac:06}").trim_end_matches('0'));
    }
    Some(out)
}

/// `time` plus a zone, which PostgreSQL stores as seconds **west** of UTC —
/// so the sign is flipped to render the usual `+09:00`.
fn timetz(b: &[u8]) -> Option<Value> {
    let time = time_of_day(be_i64(b, 0)?)?;
    let offset = -be_i32(b, 8)?;
    let sign = if offset < 0 { '-' } else { '+' };
    let abs = offset.abs();
    Some(Value::String(format!(
        "{time}{sign}{:02}:{:02}",
        abs / 3600,
        (abs % 3600) / 60
    )))
}

/// Months, days and microseconds are stored separately because none of them
/// converts into another without a calendar. Rendered in PostgreSQL's default
/// style, which keeps the three parts visible.
fn interval(b: &[u8]) -> Option<Value> {
    let micros = be_i64(b, 0)?;
    let days = be_i32(b, 8)?;
    let months = be_i32(b, 12)?;

    let mut parts: Vec<String> = Vec::new();
    let (years, mons) = (months / 12, months % 12);
    if years != 0 {
        parts.push(format!("{years} year{}", plural(years)));
    }
    if mons != 0 {
        parts.push(format!("{mons} mon{}", plural(mons)));
    }
    if days != 0 {
        parts.push(format!("{days} day{}", plural(days)));
    }
    if micros != 0 || parts.is_empty() {
        let sign = if micros < 0 { "-" } else { "" };
        parts.push(format!("{sign}{}", time_of_day(micros.abs())?));
    }
    Some(Value::String(parts.join(" ")))
}

fn plural(n: i32) -> &'static str {
    if n.abs() == 1 {
        ""
    } else {
        "s"
    }
}

/// `[family, bits, is_cidr, addr_len, addr…]`. The mask is printed only when
/// it is not the full width, matching how PostgreSQL renders `inet`.
fn inet(b: &[u8]) -> Option<Value> {
    let bits = *b.get(1)?;
    let len = *b.get(3)? as usize;
    let addr = b.get(4..4 + len)?;
    let rendered = match len {
        4 => addr
            .iter()
            .map(|o| o.to_string())
            .collect::<Vec<_>>()
            .join("."),
        16 => addr
            .chunks(2)
            .map(|c| format!("{:x}", u16::from_be_bytes([c[0], c[1]])))
            .collect::<Vec<_>>()
            .join(":"),
        _ => return None,
    };
    let full = (len * 8) as u8;
    Some(Value::String(if bits == full {
        rendered
    } else {
        format!("{rendered}/{bits}")
    }))
}

fn macaddr(b: &[u8], len: usize) -> Option<Value> {
    if b.len() != len {
        return None;
    }
    Some(Value::String(
        b.iter()
            .map(|o| format!("{o:02x}"))
            .collect::<Vec<_>>()
            .join(":"),
    ))
}

// ── arrays ─────────────────────────────────────────────────────────────────

/// The element type name for an array type, or `None` if this is not one.
/// `sqlx` spells these `TEXT[]`; the catalog spells them `_TEXT`.
fn array_element(name: &str) -> Option<String> {
    name.strip_suffix("[]")
        .or_else(|| name.strip_prefix('_'))
        .map(str::to_string)
}

/// Binary array layout: `ndim`, a flags word, the element OID, then `ndim`
/// pairs of (length, lower bound), then each element prefixed by its byte
/// length (`-1` for NULL).
///
/// Dimensions are flattened: the grid shape is not representable in [`Value`],
/// and a flat list is a truer rendering than dropping the value entirely.
fn decode_array(element: &str, b: &[u8]) -> Option<Vec<Value>> {
    let ndim = be_i32(b, 0)?;
    if !(0..=6).contains(&ndim) {
        return None;
    }
    if ndim == 0 {
        return Some(Vec::new());
    }
    let mut count: i64 = 1;
    for d in 0..ndim as usize {
        count *= be_i32(b, 12 + d * 8)? as i64;
    }
    if count < 0 {
        return None;
    }

    let mut at = 12 + ndim as usize * 8;
    let mut items = Vec::new();
    for _ in 0..count {
        let len = be_i32(b, at)?;
        at += 4;
        if len < 0 {
            items.push(Value::Null);
            continue;
        }
        let end = at.checked_add(len as usize)?;
        let cell = b.get(at..end)?;
        items.push(scalar(element, cell).unwrap_or_else(|| utf8_or_bytes(cell)));
        at = end;
    }
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary(name: &str, b: &[u8]) -> Value {
        decode_bytes(PgValueFormat::Binary, name, b)
    }

    #[test]
    fn uuid_renders_hyphenated() {
        let bytes: Vec<u8> = (0u8..16).collect();
        assert_eq!(
            binary("UUID", &bytes),
            Value::String("00010203-0405-0607-0809-0a0b0c0d0e0f".into())
        );
    }

    #[test]
    fn time_trims_fractional_zeros() {
        // 12:34:56.5
        let micros = (12 * 3600 + 34 * 60 + 56) * 1_000_000i64 + 500_000;
        assert_eq!(
            binary("TIME", &micros.to_be_bytes()),
            Value::String("12:34:56.5".into())
        );
    }

    #[test]
    fn time_without_fraction_has_no_dot() {
        let micros = (3600 + 120 + 3) * 1_000_000i64;
        assert_eq!(
            binary("TIME", &micros.to_be_bytes()),
            Value::String("01:02:03".into())
        );
    }

    #[test]
    fn timetz_flips_the_stored_sign() {
        // PostgreSQL stores +09:00 as -32400 seconds.
        let mut b = 0i64.to_be_bytes().to_vec();
        b.extend_from_slice(&(-32400i32).to_be_bytes());
        assert_eq!(binary("TIMETZ", &b), Value::String("00:00:00+09:00".into()));
    }

    #[test]
    fn interval_keeps_its_three_parts_separate() {
        let mut b = (4 * 3_600_000_000i64).to_be_bytes().to_vec(); // 04:00:00
        b.extend_from_slice(&3i32.to_be_bytes()); // 3 days
        b.extend_from_slice(&14i32.to_be_bytes()); // 1 year 2 mons
        assert_eq!(
            binary("INTERVAL", &b),
            Value::String("1 year 2 mons 3 days 04:00:00".into())
        );
    }

    #[test]
    fn zero_interval_still_renders() {
        let b = [0u8; 16];
        assert_eq!(binary("INTERVAL", &b), Value::String("00:00:00".into()));
    }

    #[test]
    fn inet_hides_a_full_mask_and_shows_a_partial_one() {
        let host = [2u8, 32, 0, 4, 192, 168, 0, 1];
        assert_eq!(binary("INET", &host), Value::String("192.168.0.1".into()));
        let net = [2u8, 24, 1, 4, 192, 168, 0, 0];
        assert_eq!(binary("CIDR", &net), Value::String("192.168.0.0/24".into()));
    }

    #[test]
    fn macaddr_is_colon_separated() {
        let b = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];
        assert_eq!(
            binary("MACADDR", &b),
            Value::String("aa:bb:cc:dd:ee:ff".into())
        );
    }

    /// An enum label arrives as its text, so the generic path is enough.
    #[test]
    fn unknown_types_fall_back_to_utf8() {
        assert_eq!(binary("MOOD", b"excited"), Value::String("excited".into()));
    }

    #[test]
    fn undecodable_bytes_survive_as_bytes() {
        assert_eq!(
            binary("WEIRD", &[0xff, 0xfe]),
            Value::Bytes(vec![0xff, 0xfe])
        );
    }

    #[test]
    fn text_format_is_passed_straight_through() {
        assert_eq!(
            decode_bytes(PgValueFormat::Text, "UUID", b"not-really-a-uuid"),
            Value::String("not-really-a-uuid".into())
        );
    }

    fn array_bytes(elem_oid: i32, cells: &[Option<&[u8]>]) -> Vec<u8> {
        let mut b = 1i32.to_be_bytes().to_vec(); // ndim
        b.extend_from_slice(&0i32.to_be_bytes()); // flags
        b.extend_from_slice(&elem_oid.to_be_bytes());
        b.extend_from_slice(&(cells.len() as i32).to_be_bytes()); // dim length
        b.extend_from_slice(&1i32.to_be_bytes()); // lower bound
        for cell in cells {
            match cell {
                Some(v) => {
                    b.extend_from_slice(&(v.len() as i32).to_be_bytes());
                    b.extend_from_slice(v);
                }
                None => b.extend_from_slice(&(-1i32).to_be_bytes()),
            }
        }
        b
    }

    #[test]
    fn text_array_decodes_elementwise_with_nulls() {
        let b = array_bytes(25, &[Some(b"a"), None, Some(b"c")]);
        assert_eq!(
            binary("TEXT[]", &b),
            Value::Array(vec![
                Value::String("a".into()),
                Value::Null,
                Value::String("c".into()),
            ])
        );
    }

    #[test]
    fn int_array_uses_the_element_decoder() {
        let one = 1i32.to_be_bytes();
        let two = 2i32.to_be_bytes();
        let b = array_bytes(23, &[Some(&one), Some(&two)]);
        // `_INT4` is the catalog spelling of the same type.
        assert_eq!(
            binary("_INT4", &b),
            Value::Array(vec![Value::Int64(1), Value::Int64(2)])
        );
    }

    #[test]
    fn empty_array_is_empty_not_an_error() {
        let b = [0u8; 12];
        assert_eq!(binary("TEXT[]", &b), Value::Array(vec![]));
    }

    /// The property that matters most: no input reaches the caller as an
    /// error, however malformed.
    #[test]
    fn truncated_buffers_never_fail() {
        for name in ["UUID", "TIME", "TIMETZ", "INTERVAL", "INET", "TEXT[]"] {
            let _ = binary(name, &[]);
            let _ = binary(name, &[0x01]);
            let _ = binary(name, &[0xff; 3]);
        }
    }
}
