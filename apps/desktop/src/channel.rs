//! How this copy of the app was distributed — and therefore who is
//! responsible for updating it.
//!
//! This is not cosmetic bookkeeping. Both app stores **forbid** an app from
//! updating itself:
//!
//! - Microsoft Store policy 10.8.4 — a Store product must not download or
//!   install code outside the Store's own update mechanism.
//! - App Review Guideline 2.4.5(iv) — a Mac App Store app must use the App
//!   Store's update mechanism, and a sandboxed app cannot replace its own
//!   signed bundle anyway.
//!
//! So the same source has to behave differently depending on where the binary
//! came from, and it has to know *before* it makes its first network call.
//!
//! # How the channel is decided
//!
//! The channel is baked in at **compile time** from `DB_TABULA_CHANNEL`
//! (see the packaging scripts), because it is a property of the artifact, not
//! of the machine it runs on. A build with nothing set is [`Channel::Source`]
//! — someone's `cargo build`, which should not nag about releases it may well
//! be ahead of.
//!
//! At startup that value is then **tightened, never loosened**, by asking the
//! OS whether we are in fact running from a store package ([`detect`]). The
//! asymmetry is the whole point:
//!
//! - Guessing "store" when we are not costs a convenience — the user checks
//!   for updates manually instead.
//! - Guessing "direct" when we *are* in a store ships a self-updating app into
//!   a store that forbids it.
//!
//! Only one of those is recoverable, so detection can promote a build to a
//! store channel but never demote one out of it. There is deliberately **no
//! runtime override** (no env var, no preference): a switch that turns
//! self-updating back on inside a store package would defeat the guarantee
//! this module exists to make.

use std::sync::OnceLock;

/// Where this build came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Built from source (`cargo build`), or any build that did not declare a
    /// channel. Treated as self-managed but never nags: a developer's working
    /// tree is usually *ahead* of the latest release, not behind it.
    Source,
    /// Downloaded from GitHub Releases or the project site. The app is
    /// responsible for telling the user a newer release exists.
    Direct,
    /// Installed from the Microsoft Store (MSIX). The Store updates it.
    MicrosoftStore,
    /// Installed from the Mac App Store. The App Store updates it.
    MacAppStore,
}

impl Channel {
    /// The channel of the running binary, resolved once and cached.
    pub fn current() -> Channel {
        static CURRENT: OnceLock<Channel> = OnceLock::new();
        *CURRENT.get_or_init(|| Channel::declared().promoted_by(detect()))
    }

    /// The channel baked in at compile time, before runtime detection.
    fn declared() -> Channel {
        match option_env!("DB_TABULA_CHANNEL") {
            Some(v) => Channel::parse(v),
            None => Channel::Source,
        }
    }

    /// Parse a `DB_TABULA_CHANNEL` value. An unrecognized value falls back to
    /// [`Channel::Source`] rather than failing the build: a typo should not
    /// produce an artifact that claims a store identity it does not have.
    fn parse(value: &str) -> Channel {
        match value.trim().to_ascii_lowercase().as_str() {
            "direct" => Channel::Direct,
            "msstore" | "microsoft-store" => Channel::MicrosoftStore,
            "appstore" | "mac-app-store" => Channel::MacAppStore,
            _ => Channel::Source,
        }
    }

    /// Apply a detection result, which may only *add* store management.
    fn promoted_by(self, detected: Option<Channel>) -> Channel {
        match detected {
            // Detection found a store package: trust it over the declared
            // value, which is what catches a mispackaged build.
            Some(store) if store.store_managed() => store,
            _ => self,
        }
    }

    /// Whether a store owns updating this build — the single question the
    /// rest of the app asks. When true, the app must not check for, offer, or
    /// perform an update of its own.
    pub fn store_managed(self) -> bool {
        matches!(self, Channel::MicrosoftStore | Channel::MacAppStore)
    }

    /// Whether the app should *proactively* look for a newer release on its
    /// own schedule. False for stores (forbidden) and for source builds
    /// (which are typically ahead of the latest release, so a "you are behind"
    /// banner would be noise).
    pub fn auto_check_available(self) -> bool {
        matches!(self, Channel::Direct)
    }

    /// A stable identifier for logs and the Settings screen.
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Source => "source",
            Channel::Direct => "direct",
            Channel::MicrosoftStore => "msstore",
            Channel::MacAppStore => "appstore",
        }
    }
}

/// Ask the OS whether this process is running from a store package.
///
/// Returns `None` when there is no evidence either way — which is the answer
/// on Linux, and on a plain macOS/Windows build.
fn detect() -> Option<Channel> {
    #[cfg(target_os = "macos")]
    {
        detect_mac_app_store()
    }
    #[cfg(windows)]
    {
        detect_msix()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
    }
}

/// A Mac App Store app carries a receipt the Store staples into the bundle at
/// `Contents/_MASReceipt/receipt`. Its *presence* is the signal here; this is
/// not receipt validation (that is a licensing question, and a
/// locally-forgeable file is no basis for one). For our purposes a forged
/// receipt would only make the app *more* conservative about updating itself,
/// so a filesystem check is the right weight.
#[cfg(target_os = "macos")]
fn detect_mac_app_store() -> Option<Channel> {
    // …/db-tabula.app/Contents/MacOS/db-tabula-gui → …/Contents
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    contents
        .join("_MASReceipt")
        .join("receipt")
        .is_file()
        .then_some(Channel::MacAppStore)
}

/// A Windows app installed from the Store runs with **package identity**;
/// a plain `.exe` does not. `GetCurrentPackageFamilyName` is the documented
/// way to ask: it returns `APPMODEL_ERROR_NO_PACKAGE` when the process has no
/// identity, and a buffer-size error (never success on the first call with a
/// zero-length buffer) when it does.
#[cfg(windows)]
fn detect_msix() -> Option<Channel> {
    use windows_sys::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;

    let mut len: u32 = 0;
    // SAFETY: the documented probe call — a null buffer with a zero length,
    // which only writes the required length through `len` and never
    // dereferences the buffer pointer.
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, std::ptr::null_mut()) };
    (rc != APPMODEL_ERROR_NO_PACKAGE).then_some(Channel::MicrosoftStore)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_channels_the_packaging_scripts_pass() {
        assert_eq!(Channel::parse("direct"), Channel::Direct);
        assert_eq!(Channel::parse("msstore"), Channel::MicrosoftStore);
        assert_eq!(Channel::parse("appstore"), Channel::MacAppStore);
        // Case and stray whitespace come free from shell interpolation.
        assert_eq!(Channel::parse("  MSStore \n"), Channel::MicrosoftStore);
        assert_eq!(Channel::parse("microsoft-store"), Channel::MicrosoftStore);
        assert_eq!(Channel::parse("mac-app-store"), Channel::MacAppStore);
    }

    /// A typo must not silently mint a store identity, and must not fail the
    /// build either — it degrades to the most conservative *self*-managed
    /// channel, which never nags.
    #[test]
    fn an_unknown_channel_degrades_to_source() {
        assert_eq!(Channel::parse("app-store"), Channel::Source);
        assert_eq!(Channel::parse("store"), Channel::Source);
        assert_eq!(Channel::parse(""), Channel::Source);
    }

    /// Store channels own their own updates; the two self-managed ones do not.
    #[test]
    fn only_store_channels_are_store_managed() {
        assert!(Channel::MicrosoftStore.store_managed());
        assert!(Channel::MacAppStore.store_managed());
        assert!(!Channel::Direct.store_managed());
        assert!(!Channel::Source.store_managed());
    }

    /// Only a downloaded build checks on its own: stores forbid it, and a
    /// source build is usually ahead of the latest release.
    #[test]
    fn only_direct_builds_check_automatically() {
        assert!(Channel::Direct.auto_check_available());
        assert!(!Channel::Source.auto_check_available());
        assert!(!Channel::MicrosoftStore.auto_check_available());
        assert!(!Channel::MacAppStore.auto_check_available());
    }

    /// The safety property this module exists for: detection may promote a
    /// build *into* a store channel, but nothing can take one out of it.
    #[test]
    fn detection_can_only_add_store_management() {
        // A build that forgot to declare itself, running inside a package.
        assert_eq!(
            Channel::Source.promoted_by(Some(Channel::MicrosoftStore)),
            Channel::MicrosoftStore
        );
        assert_eq!(
            Channel::Direct.promoted_by(Some(Channel::MacAppStore)),
            Channel::MacAppStore
        );
        // A store build whose package identity we failed to read stays a store
        // build — the declared value is not second-guessed downward.
        assert_eq!(
            Channel::MacAppStore.promoted_by(None),
            Channel::MacAppStore,
            "a store build must not fall back to self-updating"
        );
        assert_eq!(
            Channel::MicrosoftStore.promoted_by(Some(Channel::Direct)),
            Channel::MicrosoftStore,
            "a non-store detection must never demote a store build"
        );
        // No detection, no change.
        assert_eq!(Channel::Direct.promoted_by(None), Channel::Direct);
    }

    /// Whatever this build declared, it must never end up self-updating while
    /// running inside a store package.
    #[test]
    fn no_declared_channel_survives_store_detection() {
        for declared in [
            Channel::Source,
            Channel::Direct,
            Channel::MicrosoftStore,
            Channel::MacAppStore,
        ] {
            for store in [Channel::MicrosoftStore, Channel::MacAppStore] {
                let resolved = declared.promoted_by(Some(store));
                assert!(resolved.store_managed());
                assert!(!resolved.auto_check_available());
            }
        }
    }
}
