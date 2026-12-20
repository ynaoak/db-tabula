//! Telling a downloaded build that a newer release exists.
//!
//! Deliberately a **notifier, not an installer**. It reads the latest release
//! from the GitHub API, compares versions, and — if there is a newer one —
//! offers to open the release page in the browser. It never downloads,
//! replaces, or executes anything.
//!
//! That boundary is a design decision, not a shortcut. A real self-installer
//! has to solve signature verification, atomic replacement, rollback on a
//! failed swap, and privilege elevation on Windows; getting any of them
//! subtly wrong turns an update into a broken install or a code-execution
//! path. Handing the user a signed artifact from the release page costs one
//! click and inherits the platform's own trust checks.
//!
//! Whether this module runs at all is [`crate::channel`]'s decision — inside a
//! store package it is never called, because both stores forbid it.

use std::time::{SystemTime, UNIX_EPOCH};

/// The repository whose releases are authoritative for this app.
const REPO: &str = "ynaoak/db-tabula";

/// Only release pages under this prefix are ever handed to the browser. The
/// URL arrives from a network response, and [`open_release_page`] spawns a
/// process with it — so it is checked against where it is allowed to point,
/// rather than trusted because of where it came from.
const RELEASE_URL_PREFIX: &str = "https://github.com/ynaoak/db-tabula/releases/";

/// How long a check stays fresh. The gate exists so launching the app ten
/// times in an afternoon makes one request, not ten.
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// The version this binary was built as.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A release, reduced to what the UI shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The release's version, tag prefix stripped (`v0.2.0` → `0.2.0`).
    pub version: String,
    /// The page to open in the browser. Always passes [`is_release_url`].
    pub url: String,
}

/// The subset of GitHub's release JSON we read.
#[derive(serde::Deserialize)]
struct ReleaseJson {
    tag_name: String,
    html_url: String,
    /// Pre-releases are published for testing and must not be offered as an
    /// upgrade to everyone.
    #[serde(default)]
    prerelease: bool,
    /// A draft is not public yet; the "latest" endpoint excludes drafts, but
    /// the field is read so a change in that behavior cannot surprise us.
    #[serde(default)]
    draft: bool,
}

/// What the check produced. `Outcome` is what the Settings card renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// This build is the newest release, or newer than it.
    UpToDate,
    /// A newer release exists.
    Available(Release),
    /// The check could not complete. Carries a short, already-user-facing
    /// reason — never a raw error chain.
    Failed(String),
}

/// Where the Settings card is in the check lifecycle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Status {
    /// No check has run yet this session.
    #[default]
    Idle,
    /// A check is in flight. The button is disabled while this is set, which
    /// is what keeps a impatient user from stacking requests.
    Checking,
    /// A check finished; this is what it found.
    Done(Outcome),
}

/// Ask GitHub for the latest release and compare it to this build.
///
/// Errors are values, not panics: a failed update check is a non-event, and
/// the app must keep working without a network.
pub async fn check() -> Outcome {
    match fetch_latest().await {
        Err(message) => Outcome::Failed(message),
        Ok(None) => Outcome::UpToDate,
        Ok(Some(release)) => {
            if is_newer(&release.version, current_version()) {
                Outcome::Available(release)
            } else {
                Outcome::UpToDate
            }
        }
    }
}

/// Fetch the latest published release, or `None` when there is nothing usable
/// to compare against (no releases yet, or a draft/pre-release).
async fn fetch_latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let client = reqwest::Client::builder()
        // A hung request must not leave the Settings card spinning forever.
        .timeout(std::time::Duration::from_secs(10))
        // GitHub rejects API requests without one.
        .user_agent(concat!("db-tabula-gui/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("could not start the check: {e}"))?;

    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| {
            // The common case by far is "no network", and the transport error
            // text is noise to a user; say the useful part.
            if e.is_timeout() {
                "the update server did not respond".to_string()
            } else {
                "could not reach the update server".to_string()
            }
        })?;

    // 404 means the repo has published no releases yet — a legitimate state
    // for a project that has not cut one, not an error to show the user.
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!(
            "the update server answered {}",
            response.status().as_u16()
        ));
    }

    let json: ReleaseJson = response
        .json()
        .await
        .map_err(|_| "the update server sent an unreadable answer".to_string())?;

    if json.draft || json.prerelease {
        return Ok(None);
    }
    // A release page from a *response* is still an untrusted string. If it
    // does not point where releases live, drop it rather than carry a URL the
    // UI would later offer to open.
    if !is_release_url(&json.html_url) {
        return Ok(None);
    }
    Ok(Some(Release {
        version: strip_tag_prefix(&json.tag_name).to_string(),
        url: json.html_url,
    }))
}

/// `v1.2.3` → `1.2.3`. Tags are conventionally prefixed; versions are not.
fn strip_tag_prefix(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// Whether `url` is a release page of this project.
///
/// Checked as an exact prefix on the canonical `https://github.com/…` form,
/// which is what makes it safe to hand to the browser: no scheme other than
/// https can match, and no host other than github.com.
fn is_release_url(url: &str) -> bool {
    url.starts_with(RELEASE_URL_PREFIX)
}

/// Whether `latest` is a newer version than `current`.
///
/// Compares the numeric `major.minor.patch` head and ignores any pre-release
/// or build suffix, which is all the ordering this needs: pre-releases are
/// filtered out before they get here, so the only suffix that reaches this is
/// on the *current* build (e.g. a local `0.2.0-dev`), and treating that as
/// equal to `0.2.0` is the conservative answer — it declines to nag.
fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        // An unparseable version on either side is not evidence of anything.
        _ => false,
    }
}

/// Parse `major.minor.patch` into a comparable triple, tolerating a missing
/// patch (`1.2` → `1.2.0`) and ignoring a `-pre`/`+build` suffix.
fn parse_version(version: &str) -> Option<[u64; 3]> {
    let head = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = head.split('.');
    let mut out = [0u64; 3];
    for slot in out.iter_mut() {
        match parts.next() {
            Some(part) => *slot = part.parse().ok()?,
            None => break,
        }
    }
    // A fourth component means this is not the scheme we think it is.
    if parts.next().is_some() {
        return None;
    }
    // `parse_version("")` must not succeed as 0.0.0.
    head.split('.').next().filter(|p| !p.is_empty())?;
    Some(out)
}

/// Seconds since the Unix epoch, or 0 if the clock is before it.
pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether enough time has passed since `last` (an epoch second) to check
/// again. A `last` in the future — a clock that was wound back, or a config
/// copied from another machine — counts as due, so a bad timestamp cannot
/// suppress checks forever.
pub fn is_due(last: Option<u64>, now: u64) -> bool {
    match last {
        None => true,
        Some(last) => last > now || now - last >= CHECK_INTERVAL_SECS,
    }
}

/// Render an epoch second as a local `YYYY-MM-DD HH:MM` for the Settings card.
pub fn format_checked_at(epoch: u64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(epoch as i64, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => String::new(),
    }
}

/// Open a release page in the user's browser.
///
/// Refuses any URL that is not a release page of this project — the argument
/// reaches a spawned process, so its shape is verified rather than assumed.
///
/// Note that this is unreachable from a sandboxed store build by
/// construction: the button that calls it only exists on self-managed
/// channels, which are never sandboxed. That matters because the macOS
/// sandbox denies `exec` of `/usr/bin/open`, so a store build could not use
/// this path even if it wanted to.
pub fn open_release_page(url: &str) -> Result<(), String> {
    if !is_release_url(url) {
        return Err("refusing to open a link outside the project's releases".to_string());
    }
    let spawned = if cfg!(target_os = "macos") {
        std::process::Command::new("/usr/bin/open").arg(url).spawn()
    } else if cfg!(windows) {
        // Not `cmd /c start`: `start` treats a leading quoted argument as a
        // window title and mangles `&` in URLs. Explorer takes the URL as a
        // single argv entry and hands it to the default handler.
        std::process::Command::new("explorer.exe").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    spawned
        .map(|_| ())
        .map_err(|_| "could not open a browser".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_and_tolerates_a_missing_patch() {
        assert_eq!(parse_version("1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_version("v1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_version("1.2"), Some([1, 2, 0]));
        assert_eq!(parse_version("1"), Some([1, 0, 0]));
        assert_eq!(parse_version(" 0.1.0 "), Some([0, 1, 0]));
        // Suffixes are dropped, not rejected.
        assert_eq!(parse_version("1.2.3-rc.1"), Some([1, 2, 3]));
        assert_eq!(parse_version("1.2.3+build7"), Some([1, 2, 3]));
    }

    #[test]
    fn rejects_things_that_are_not_versions() {
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("1.2.x"), None);
        // Four components is a different scheme; refuse rather than guess.
        assert_eq!(parse_version("1.2.3.4"), None);
    }

    #[test]
    fn orders_versions_numerically_not_lexically() {
        assert!(is_newer("0.10.0", "0.9.0"), "10 > 9, though \"10\" < \"9\"");
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"), "never offer a downgrade");
    }

    /// A version we cannot read is not evidence that an update exists — the
    /// answer must be "do not nag", never "assume newer".
    #[test]
    fn an_unreadable_version_never_claims_an_update() {
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(!is_newer("0.9.0", "garbage"));
        assert!(!is_newer("", ""));
    }

    /// A local `0.2.0-dev` build is not "behind" the released `0.2.0`.
    #[test]
    fn a_prerelease_suffix_does_not_count_as_older() {
        assert!(!is_newer("0.2.0", "0.2.0-dev"));
        assert!(is_newer("0.2.1", "0.2.0-dev"));
    }

    #[test]
    fn strips_the_conventional_tag_prefix() {
        assert_eq!(strip_tag_prefix("v1.2.3"), "1.2.3");
        assert_eq!(strip_tag_prefix("1.2.3"), "1.2.3");
    }

    /// The URL is attacker-influenced in the sense that it arrives over the
    /// network and ends up as a process argument, so only this project's
    /// release pages may pass.
    #[test]
    fn only_this_projects_release_pages_are_openable() {
        assert!(is_release_url(
            "https://github.com/ynaoak/db-tabula/releases/tag/v0.2.0"
        ));
        // Wrong scheme, wrong host, wrong repo, wrong path.
        assert!(!is_release_url(
            "http://github.com/ynaoak/db-tabula/releases/tag/v0.2.0"
        ));
        assert!(!is_release_url(
            "https://evil.example/ynaoak/db-tabula/releases/"
        ));
        assert!(!is_release_url(
            "https://github.com/someone/else/releases/tag/v1"
        ));
        assert!(!is_release_url(
            "https://github.com/ynaoak/db-tabula/issues"
        ));
        // A host that merely *starts* with the real one.
        assert!(!is_release_url(
            "https://github.com.evil.example/ynaoak/db-tabula/releases/"
        ));
        assert!(!is_release_url("file:///etc/passwd"));
        assert!(!is_release_url(""));
    }

    #[test]
    fn open_release_page_refuses_a_url_it_does_not_recognize() {
        assert!(open_release_page("https://evil.example/").is_err());
    }

    #[test]
    fn a_check_is_due_when_never_run_or_a_day_stale() {
        let now = 1_000_000_000;
        assert!(is_due(None, now), "never checked");
        assert!(is_due(Some(now - CHECK_INTERVAL_SECS), now));
        assert!(!is_due(Some(now), now));
        assert!(!is_due(Some(now - 60), now));
    }

    /// A timestamp from the future (clock wound back, or a config file copied
    /// between machines) must not disable checking until that time arrives.
    #[test]
    fn a_future_timestamp_does_not_suppress_checks() {
        let now = 1_000_000_000;
        assert!(is_due(Some(now + 60), now));
    }
}
