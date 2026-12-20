//! Identifier casing helpers shared by the language code emitters.

use crate::ir::Schema;

/// Resolve an enum reference to a declared enum's exact name (case-insensitive),
/// falling back to the given name. Centralises the lookup the code emitters use
/// so a column's enum type matches the emitted enum declaration.
pub fn declared_enum_name(name: &str, schema: &Schema) -> String {
    schema
        .enums
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| e.name.clone())
        .unwrap_or_else(|| name.to_string())
}

/// Convert a snake/kebab/space-separated identifier to `PascalCase`.
/// Used for type / class names and (in Go) exported field names.
pub fn pascal_case(s: &str) -> String {
    let mut out = String::new();
    let mut upper_next = true;
    for c in s.chars() {
        if c == '_' || c == '-' || c == ' ' {
            upper_next = true;
        } else if upper_next {
            out.extend(c.to_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    // A leading digit is invalid as a type name in every target language.
    if out
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
    {
        out.insert(0, '_');
    }
    out
}

/// Convert an identifier to `SCREAMING_SNAKE_CASE` (used for Ruby/C# constants
/// and enum member names).
pub fn screaming_snake_case(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push('_');
    }
    if out
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
    {
        out.insert(0, '_');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pascal_cases_identifiers() {
        assert_eq!(pascal_case("users"), "Users");
        assert_eq!(pascal_case("order_items"), "OrderItems");
        assert_eq!(pascal_case("user-roles"), "UserRoles");
        assert_eq!(pascal_case("2fa"), "_2fa");
    }

    #[test]
    fn screaming_snake_cases_identifiers() {
        assert_eq!(screaming_snake_case("admin"), "ADMIN");
        assert_eq!(screaming_snake_case("in progress"), "IN_PROGRESS");
        assert_eq!(screaming_snake_case("set-null"), "SET_NULL");
        assert_eq!(screaming_snake_case("2x"), "_2X");
    }
}
