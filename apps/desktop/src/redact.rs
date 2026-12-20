//! Secret redaction for user-visible strings. Database errors often echo the
//! connection string that failed — URL userinfo passwords and ADO-style
//! `Password=…;` tokens — and those strings land in the status bar and the
//! copyable output pane. Every error is passed through [`redact_secrets`]
//! before display so a screenshot or a copied error can't leak credentials.

/// Scrub credentials from `s`:
///
/// - URL userinfo passwords: `scheme://user:password@` → `scheme://user:***@`
/// - ADO/DSN-style tokens, case-insensitively: `Password=…;` / `pwd=…;`
///   (value replaced with `***`, terminator kept)
pub fn redact_secrets(s: &str) -> String {
    let redacted = redact_url_passwords(s);
    let redacted = redact_kv_password(&redacted, "password");
    redact_kv_password(&redacted, "pwd")
}

/// Replace the password segment of every `scheme://user:password@host` URL.
fn redact_url_passwords(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(scheme_end) = rest.find("://") {
        let authority_start = scheme_end + 3;
        out.push_str(&rest[..authority_start]);
        let tail = &rest[authority_start..];
        // The userinfo (if any) ends at the first `@` before the authority
        // ends (at a path, whitespace, or quote).
        let authority_len = tail
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        match tail[..authority_len].find('@') {
            Some(at) => {
                let userinfo = &tail[..at];
                match userinfo.find(':') {
                    Some(colon) => {
                        // `user:password@` — keep the user, mask the password.
                        out.push_str(&userinfo[..colon + 1]);
                        out.push_str("***");
                    }
                    None => out.push_str(userinfo),
                }
                rest = &tail[at..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// Replace the value of every `key=value` token (case-insensitive key at a
/// word boundary) with `***`. The value ends at `;`, a newline, or the end.
fn redact_kv_password(s: &str, key: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(found) = lower[pos..].find(key) {
        let start = pos + found;
        let before_ok = s[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let after_key = start + key.len();
        // Accept optional spaces around the `=`.
        let eq = s[after_key..]
            .char_indices()
            .find(|&(_, c)| c != ' ')
            .filter(|&(_, c)| c == '=')
            .map(|(i, _)| after_key + i);
        match eq {
            Some(eq) if before_ok => {
                out.push_str(&s[pos..eq + 1]);
                let value_end = s[eq + 1..]
                    .find([';', '\n'])
                    .map(|i| eq + 1 + i)
                    .unwrap_or(s.len());
                out.push_str("***");
                pos = value_end;
            }
            _ => {
                out.push_str(&s[pos..after_key]);
                pos = after_key;
            }
        }
    }
    out.push_str(&s[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_postgres_url_password() {
        let e = "connection failed: postgres://alice:s3cr3t@db.example.com:5432/app timed out";
        assert_eq!(
            redact_secrets(e),
            "connection failed: postgres://alice:***@db.example.com:5432/app timed out"
        );
    }

    #[test]
    fn redacts_ado_connection_string() {
        let e = "cannot open: Server=tcp:host,1433;User ID=sa;Password=Hunter2!;Encrypt=true";
        assert_eq!(
            redact_secrets(e),
            "cannot open: Server=tcp:host,1433;User ID=sa;Password=***;Encrypt=true"
        );
    }

    #[test]
    fn redacts_pwd_token_case_insensitively() {
        assert_eq!(
            redact_secrets("DSN=x;PWD=abc123;UID=y"),
            "DSN=x;PWD=***;UID=y"
        );
        // Terminal token without a trailing semicolon.
        assert_eq!(redact_secrets("UID=y;pwd=abc123"), "UID=y;pwd=***");
    }

    #[test]
    fn leaves_strings_without_secrets_alone() {
        let e = "table `users` does not exist in the sink";
        assert_eq!(redact_secrets(e), e);
        // A URL with no userinfo must survive untouched (host:port is not a
        // password), as must words merely containing the key.
        let url = "could not reach http://example.com:8080/health";
        assert_eq!(redact_secrets(url), url);
        let word = "the crypt password_hash column is fine";
        assert_eq!(redact_secrets(word), word);
    }

    #[test]
    fn redacts_url_without_username_colon_rule() {
        assert_eq!(
            redact_secrets("mysql://root:root@localhost/db"),
            "mysql://root:***@localhost/db"
        );
        // No password → unchanged.
        assert_eq!(
            redact_secrets("mysql://root@localhost/db"),
            "mysql://root@localhost/db"
        );
    }
}
