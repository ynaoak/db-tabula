//! Which parts of a saved connection are secret, and what happens to them on
//! the way to and from `connections.toml`. The encryption itself is
//! [`crate::secret_box`]'s.
//!
//! Only the secret part of a value is replaced by its token, so host, user and
//! database stay readable in the file. Where a string cannot be taken apart
//! with certainty, all of it is sealed: an unreadable host name is a nuisance,
//! a password left behind is a leak.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::{Connection, SavedConnection, Store};
use crate::error::{Error, Result};
use crate::secret_box::{is_sealed, SealError, Sealer};
use crate::ssh_tunnel::SshAuth;

// -- Where the secrets are ---------------------------------------------------

/// How to find the secrets in a field.
#[derive(Clone, Copy)]
enum Syntax {
    /// `scheme://user:password@host/db?key=value`
    Url,
    /// `Server=…;Password=…`
    Ado,
    /// All of it is one.
    Opaque,
}

/// A field that holds, or may hold, a secret.
struct Field<'a> {
    /// Where it is within the connection's TOML table.
    path: String,
    syntax: Syntax,
    text: &'a mut String,
}

/// The one list of what is sealed. BigQuery and Spanner entries hold only
/// identifiers, and an SSH key file is a path.
fn fields(saved: &mut SavedConnection) -> Vec<Field<'_>> {
    let field = |path: &str, syntax, text| Field {
        path: path.into(),
        syntax,
        text,
    };
    let mut found: Vec<_> = profile_field(&mut saved.profile)
        .map(|(path, syntax, text)| field(path, syntax, text))
        .into_iter()
        .collect();
    let hops = saved.ssh.iter_mut().flat_map(|ssh| &mut ssh.hops);
    for (i, hop) in hops.enumerate() {
        let (key, text) = match &mut hop.auth {
            SshAuth::Password { password } => ("password", password),
            SshAuth::KeyFile {
                passphrase: Some(passphrase),
                ..
            } => ("passphrase", passphrase),
            SshAuth::KeyFile { .. } => continue,
        };
        found.push(field(
            &format!("ssh.hops.{i}.auth.{key}"),
            Syntax::Opaque,
            text,
        ));
    }
    found
}

fn profile_field(profile: &mut Connection) -> Option<(&'static str, Syntax, &mut String)> {
    match profile {
        Connection::Postgres { url } | Connection::Mysql { url } => Some(("url", Syntax::Url, url)),
        Connection::Sqlserver { url } => Some(("url", Syntax::Ado, url)),
        Connection::D1 { api_token, .. } => {
            let token = api_token.as_mut()?;
            Some(("api_token", Syntax::Opaque, token))
        }
        Connection::Bigquery { .. } | Connection::Spanner { .. } | Connection::Sqlite { .. } => {
            None
        }
    }
}

/// The secret parts of `text`, in order and never empty.
fn secret_parts(syntax: Syntax, text: &str) -> Vec<Range<usize>> {
    let parts = match syntax {
        Syntax::Url => url_secrets(text),
        Syntax::Ado => ado_secrets(text),
        Syntax::Opaque => None,
    };
    let mut parts = parts.unwrap_or_else(|| std::iter::once(0..text.len()).collect());
    parts.retain(|part| !part.is_empty());
    parts
}

/// Parameter names that announce a secret, whichever driver reads them.
fn names_a_secret(text: &str) -> bool {
    let text = text.to_lowercase();
    ["password", "passwd", "pwd", "passphrase", "secret", "token"]
        .iter()
        .any(|word| text.contains(word))
}

/// `None` if there is any doubt about where the password starts or ends.
fn url_secrets(text: &str) -> Option<Vec<Range<usize>>> {
    // The parser drops or trims these, so its idea of the parts is not ours.
    if text.trim() != text || text.contains(|c: char| c.is_control() || c == '#') {
        return None;
    }
    let parsed = url::Url::parse(text).ok()?;
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(parsed.scheme()) {
        return None;
    }
    let (authority, tail) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    // A password with an unescaped `/` or `?` moves its `@` out here.
    if tail.contains('@') {
        return None;
    }
    let decoded = |s: &str| percent_encoding::percent_decode_str(s).collect::<Vec<u8>>();
    let mut parts = Vec::new();
    if let Some((userinfo, _)) = authority.rsplit_once('@') {
        let start = scheme.len() + "://".len();
        match userinfo.split_once(':') {
            Some((user, password)) => {
                if decoded(password) != decoded(parsed.password().unwrap_or_default()) {
                    return None;
                }
                let start = start + user.len() + 1;
                parts.push(start..start + password.len());
            }
            None if userinfo.to_ascii_lowercase().contains("%3a") => return None,
            None => {}
        }
    }
    let mut start = text.len() - tail.split_once('?').map_or(0, |(_, query)| query.len());
    for pair in text[start..].split('&') {
        if !pair.is_empty() {
            let (key, value) = pair.split_once('=')?;
            let range = start + key.len() + 1..start + pair.len();
            // Drivers also take a client key's PEM text in place of its path.
            let value = String::from_utf8_lossy(&decoded(value)).into_owned();
            if names_a_secret(&String::from_utf8_lossy(&decoded(key)))
                || value.contains("PRIVATE KEY")
            {
                parts.push(range);
            } else if value.contains('=') && names_a_secret(&value) {
                // Such as `options=…`, with settings of its own inside.
                return None;
            }
        }
        start += pair.len() + 1;
    }
    Some(parts)
}

/// `None` if there is any doubt, as for [`url_secrets`]. Quotes and braces
/// allow a `;` inside a value, which is not worth a second parser.
fn ado_secrets(text: &str) -> Option<Vec<Range<usize>>> {
    if text.contains(|c: char| c.is_control() || "'\"{}".contains(c)) {
        return None;
    }
    let mut parts = Vec::new();
    let mut start = 0;
    for pair in text.split(';') {
        if !pair.trim().is_empty() {
            let (key, value) = pair.split_once('=')?;
            if names_a_secret(key) {
                parts.push(start + key.len() + 1..start + pair.len());
            } else if value.contains('=') {
                // A `;` was forgotten, and what follows may be the password.
                return None;
            }
        }
        start += pair.len() + 1;
    }
    Some(parts)
}

/// `text` with each secret part replaced by what `f` makes of it.
fn replace_parts<E>(
    syntax: Syntax,
    text: &str,
    mut f: impl FnMut(&str) -> std::result::Result<String, E>,
) -> std::result::Result<String, E> {
    let mut out = String::new();
    let mut done = 0;
    for part in secret_parts(syntax, text) {
        out.push_str(&text[done..part.start]);
        out.push_str(&f(&text[part.clone()])?);
        done = part.end;
    }
    out.push_str(&text[done..]);
    Ok(out)
}

/// As [`replace_parts`], for the way to the file: what comes out is certain to
/// be taken apart in the same places again. A token fits anywhere a password
/// does, so that holds anyway; if it ever does not, the string is sealed whole.
fn seal_parts<E>(
    syntax: Syntax,
    text: &str,
    mut seal: impl FnMut(&str) -> std::result::Result<String, E>,
) -> std::result::Result<String, E> {
    let mut tokens = Vec::new();
    let sealed = replace_parts(syntax, text, |part| {
        let token = seal(part)?;
        tokens.push(token.clone());
        Ok(token)
    })?;
    let found = secret_parts(syntax, &sealed);
    if found.into_iter().map(|part| &sealed[part]).eq(&tokens) {
        Ok(sealed)
    } else {
        seal(text)
    }
}

/// The tokens somewhere in `text`. If it is not one itself, the file was edited
/// by hand until its parts no longer line up, and must not pass for a password.
fn tokens_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
        .filter(|run| is_sealed(run))
}

// -- Secrets that could not be opened ----------------------------------------

/// Why a saved secret is not readable.
#[derive(Clone)]
enum Unreadable {
    /// The key could not be had, so it may work later. Says why.
    NotNow(String),
    /// Sealed elsewhere, or damaged.
    NotHere,
}

/// What was read from the file and could not be opened, exactly as it is there.
///
/// Such a value stays in the [`Store`] in place of the secret, to be written
/// back unchanged. This is how it is told from a password that merely looks
/// like a token: the user may type anything, but only `load` adds to this.
/// Entries stay for the life of the process, as copies of a store may.
static UNREADABLE: Mutex<BTreeMap<String, Unreadable>> = Mutex::new(BTreeMap::new());

fn unreadable() -> MutexGuard<'static, BTreeMap<String, Unreadable>> {
    UNREADABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn why_unreadable(text: &str) -> Option<Unreadable> {
    let known = unreadable();
    let mut hits = known.iter().filter(|(token, _)| text.contains(*token));
    hits.next().map(|(_, why)| why.clone())
}

/// Whether `text` holds a saved secret that could not be read, and so must not
/// be shown or used as a password.
pub fn is_unreadable(text: &str) -> bool {
    why_unreadable(text).is_some()
}

/// For editing a SQL Server connection string, which is shown as it is: `url`
/// with `mask` in place of the secret that could not be read, and that secret,
/// to be put back unless the user replaced the mask. `None` if all of it can
/// be read.
pub fn mask_unreadable_ado(url: &str, mask: &str) -> Option<(String, String)> {
    let parts = secret_parts(Syntax::Ado, url);
    let mut unreadable = parts
        .into_iter()
        .filter(|part| is_unreadable(&url[part.clone()]));
    let part = unreadable.next()?;
    if unreadable.next().is_some() {
        return Some((mask.to_string(), url.to_string()));
    }
    let token = url[part.clone()].to_string();
    let mut shown = url.to_string();
    shown.replace_range(part, mask);
    Some((shown, token))
}

/// Refuse to connect with a token in place of a password.
pub(super) fn check_readable(saved: &SavedConnection) -> Result<()> {
    check(fields(&mut saved.clone()).iter().map(|f| &*f.text))
}

/// [`check_readable`] for a profile on its own.
pub(super) fn check_profile_readable(profile: &Connection) -> Result<()> {
    check(profile_field(&mut profile.clone()).map(|(_, _, text)| &*text))
}

fn check<'a>(texts: impl IntoIterator<Item = &'a String>) -> Result<()> {
    match texts.into_iter().find_map(|text| why_unreadable(text)) {
        None => Ok(()),
        Some(Unreadable::NotHere) => Err(Error::config(
            "the saved password can't be read on this computer; enter it again",
        )),
        Some(Unreadable::NotNow(why)) => Err(Error::config(format!(
            "the saved password can't be read right now: {why}"
        ))),
    }
}

// -- From the file -----------------------------------------------------------

/// Opens every sealed secret of a store as read from the file. What cannot be
/// opened stays as it is and is remembered. Returns whether any secret was in
/// plaintext.
pub(super) fn open_all(store: &mut Store, sealer: &dyn Sealer) -> bool {
    let mut plaintext = false;
    for field in store.values_mut().flat_map(fields) {
        let open = |part: &str| {
            let why = if is_sealed(part) {
                match sealer.open(part) {
                    Ok(secret) => return Ok::<_, std::convert::Infallible>(secret),
                    Err(e @ (SealError::Unavailable(_) | SealError::BadKey)) => {
                        Unreadable::NotNow(e.to_string())
                    }
                    Err(SealError::CannotOpen | SealError::UnknownScheme(_)) => Unreadable::NotHere,
                }
            } else if tokens_in(part).next().is_some() {
                Unreadable::NotHere
            } else {
                plaintext = true;
                return Ok(part.to_string());
            };
            // The tokens inside as well, as a form may show the rest decoded.
            let mut known = unreadable();
            for text in tokens_in(part).chain([part]) {
                known.insert(text.to_string(), why.clone());
            }
            Ok(part.to_string())
        };
        let Ok(opened) = replace_parts(field.syntax, field.text, open);
        *field.text = opened;
    }
    plaintext
}

/// The text of the file with its plaintext secrets sealed and nothing else
/// changed: comments, layout and keys we do not know stay. An error says why
/// that is not possible.
pub(super) fn seal_file(
    text: &str,
    on_disk: &Store,
    sealer: &dyn Sealer,
) -> std::result::Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|_| unexpected_file())?;
    let mut sealed = on_disk.clone();
    for (name, saved) in &mut sealed {
        for field in fields(saved) {
            let new = seal_parts(field.syntax, field.text, |part| {
                if tokens_in(part).next().is_some() {
                    return Ok(part.to_string());
                }
                sealer.seal(part)
            })
            .map_err(explain)?;
            if new == *field.text {
                continue;
            }
            let value = field
                .path
                .split('.')
                .try_fold(doc.get_mut(name), |item, key| {
                    let item = item?;
                    Some(match key.parse::<usize>() {
                        Ok(i) => item.get_mut(i),
                        Err(_) => item.get_mut(key),
                    })
                })
                .flatten()
                .and_then(|item| item.as_value_mut())
                .ok_or_else(unexpected_file)?;
            let decor = value.decor().clone();
            *value = new.as_str().into();
            *value.decor_mut() = decor;
            *field.text = new;
        }
    }
    let text = doc.to_string();
    match toml::from_str::<Store>(&text) {
        Ok(back) if back == sealed => Ok(text),
        _ => Err(unexpected_file()),
    }
}

fn unexpected_file() -> String {
    "the file is laid out in a way that can't be updated in place".into()
}

// -- To the file -------------------------------------------------------------

/// A secret as the file has it now, and what it stands for.
struct OnDisk {
    connection: String,
    text: String,
    secret: String,
}

/// Seals every secret of `store` for the file, given what is there now, so
/// that a secret that did not change keeps its token.
///
/// If one cannot be sealed, that is an error, unless the file already has the
/// very same secret in plaintext: then it may stay, or an old file could not
/// even have a connection deleted. In that case, also returns why.
pub(super) fn seal_all(
    store: &Store,
    on_disk: &Store,
    sealer: &dyn Sealer,
) -> Result<(Store, Option<String>)> {
    let mut before = Vec::new();
    for (name, saved) in &mut on_disk.clone() {
        for field in fields(saved) {
            for part in secret_parts(field.syntax, field.text) {
                let text = &field.text[part];
                let secret = match is_sealed(text) {
                    true => sealer.open(text).ok(),
                    false => Some(text.to_string()),
                };
                before.extend(secret.map(|secret| OnDisk {
                    connection: name.clone(),
                    text: text.to_string(),
                    secret,
                }));
            }
        }
    }

    let mut left_plain = None;
    let mut sealed = store.clone();
    for (name, saved) in &mut sealed {
        for field in fields(saved) {
            let new = seal_parts(field.syntax, field.text, |secret| {
                if unreadable().contains_key(secret) {
                    return Ok(secret.to_string());
                }
                if is_unreadable(secret) {
                    return Err(Error::config(format!(
                        "connection `{name}`: the saved password can't be read on this \
                         computer; enter it again. Nothing was saved."
                    )));
                }
                // A name that is gone may have been changed into this one.
                let same = before.iter().position(|b| {
                    b.secret == secret
                        && (b.connection == *name || !store.contains_key(&b.connection))
                });
                // Used up, so that two connections never share a token, which
                // would show that their passwords are the same.
                let same = same.map(|i| before.swap_remove(i));
                if let Some(token) = same.as_ref().filter(|b| is_sealed(&b.text)) {
                    return Ok(token.text.clone());
                }
                match sealer.seal(secret) {
                    Ok(token) => Ok(token),
                    Err(e) if same.is_some() => {
                        left_plain = Some(explain(e));
                        Ok(secret.to_string())
                    }
                    Err(e) => Err(Error::config(format!(
                        "connection `{name}`: the password can't be encrypted, so nothing \
                         was saved: {}",
                        explain(e)
                    ))),
                }
            })?;
            *field.text = new;
        }
    }
    Ok((sealed, left_plain))
}

/// The error, and what to do about it where that is not obvious.
fn explain(e: SealError) -> String {
    match e {
        SealError::Unavailable(_) if cfg!(target_os = "linux") => format!(
            "{e} (on a server or in a container, set DB_TABULA_SECRET_KEY to the output of \
             `openssl rand -base64 32`, and keep that key)"
        ),
        _ => e.to_string(),
    }
}

// -- For display -------------------------------------------------------------

/// A connection string without its secrets.
pub(super) fn redact(profile: &Connection) -> String {
    let mut profile = profile.clone();
    let Some((_, syntax, text)) = profile_field(&mut profile) else {
        return String::new();
    };
    let parts = secret_parts(syntax, text);
    if parts.first() == Some(&(0..text.len())) {
        return "(hidden)".into();
    }
    let mut out = text.clone();
    for part in parts.into_iter().rev() {
        match out[..part.start].strip_suffix(':') {
            // `user:password@` becomes `user@`.
            Some(user) if matches!(syntax, Syntax::Url) => {
                let user = user.len();
                out.replace_range(user..part.end, "");
            }
            _ => out.replace_range(part, "***"),
        }
    }
    out
}

#[cfg(test)]
mod tests;
