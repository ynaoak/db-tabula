//! Seals the secrets the user chose to save, so that a config file holds
//! `sealed.v1.<scheme>.<payload>` where it used to hold a password.
//!
//! The key never sits next to the data. On Windows there is no key of ours at
//! all: DPAPI ties the value to the signed-in user. On macOS and Linux a random
//! AES-256 key lives in the Keychain / Secret Service, and only values sealed
//! with it go to disk.
//!
//! Three rules shape everything here.
//!
//! **There is no fallback.** If a value cannot be sealed, `seal` fails and says
//! why. It never hands the plaintext back, so a caller cannot save it by
//! accident while believing it was protected.
//!
//! **A key is only ever created while sealing, and only when the store says
//! there is none.** A store that errors, or that holds something we cannot
//! parse, is a failure: replacing the key then would turn every value already
//! sealed into garbage. Opening never creates one, since a brand-new key cannot
//! open anything.
//!
//! **Errors carry no secret, token or key**, so they are safe to log and show.
//!
//! The format version is part of what makes a string a token. A future change
//! must add a scheme, not bump `v1`: this version would take `sealed.v2.…` for
//! an ordinary password.
//!
//! On macOS and Linux every token names the key it was sealed with, and a key
//! once stored is never overwritten. Some stores claim to have no entry when
//! they are merely locked, and two copies of the app may start for the first
//! time at once; either way a second key appears, and the first still opens
//! what it sealed.
//!
//! Calls block, possibly for as long as the OS shows an unlock prompt. From
//! async code, use `spawn_blocking`.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

// -- App-specific ------------------------------------------------------------

/// Service name the key is filed under. Visible to the user in Keychain Access
/// / Seahorse, so it is the product name rather than a bundle id. Changing it
/// (or `KEY_ACCOUNT`) orphans every value already sealed.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const KEY_SERVICE: &str = "db-tabula";

/// Account name of the key in use. Each key is also kept under this name plus
/// its own id, which is where the ones it replaced are found.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const KEY_ACCOUNT: &str = "secret-sealing-key";

/// Mixed into DPAPI so a blob from another program of the same user does not
/// open here by mistake. Domain separation, not a secret. Changing it makes
/// every value already sealed unreadable.
#[cfg(windows)]
const DPAPI_ENTROPY: &[u8] = b"db-tabula/secret-box/v1";

/// Environment variable holding the sealing key where no credential store
/// exists: base64 of exactly 32 bytes, e.g. from `openssl rand -base64 32`.
const ENV_KEY: &str = "DB_TABULA_SECRET_KEY";

// -- Interface ---------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum SealError {
    /// The key cannot be had: the store is unreachable or locked, or holds no
    /// (usable) key. Carries the platform's own message, which is usually the
    /// only thing that tells "no Secret Service running" from "keyring locked".
    /// Trying again later may work.
    #[error("the credential store is not available: {0}")]
    Unavailable(String),
    /// The value was sealed by another user, machine or key, or is damaged.
    /// Which one is not knowable, and trying again will not help.
    #[error("the saved secret cannot be opened by this user on this machine")]
    CannotOpen,
    /// A well-formed token this build has no way to open: another OS wrote it,
    /// or a newer version. Names the scheme only if it is one we know, because
    /// the text comes from the file.
    #[error("the saved secret was sealed with {0}, which cannot be opened here")]
    UnknownScheme(&'static str),
    /// The key in the environment is set but unusable. An error rather than
    /// "not set", or a typo would silently switch to a different key.
    #[error("{} must be base64 of exactly 32 bytes", ENV_KEY)]
    BadKey,
}

pub type Result<T> = std::result::Result<T, SealError>;

/// Turns a secret into a token fit for a config file, and back. A trait so the
/// store logic built on it can be tested without an OS credential store.
pub trait Sealer: Send + Sync {
    /// Seals any string, including one that already looks like a token: what
    /// the user typed is a secret, whatever it looks like.
    fn seal(&self, secret: &str) -> Result<String>;
    /// Opens a token. Anything else is an error, never returned as it is.
    fn open(&self, token: &str) -> Result<String>;
}

/// Whether `s` is a token rather than a plaintext secret from before sealing.
/// Strict about the shape, so that an ordinary password is not mistaken for
/// one, but true for schemes this build does not know: such a value must be
/// preserved, not sealed a second time.
pub fn is_sealed(s: &str) -> bool {
    parse(s).is_some()
}

// -- Token format ------------------------------------------------------------

const PREFIX: &str = "sealed.v1.";

struct Token<'a> {
    scheme: &'a str,
    payload: Vec<u8>,
}

fn parse(s: &str) -> Option<Token<'_>> {
    let (scheme, payload) = s.strip_prefix(PREFIX)?.split_once('.')?;
    let known_shape = !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !known_shape || payload.is_empty() {
        return None;
    }
    let payload = URL_SAFE_NO_PAD.decode(payload).ok()?;
    Some(Token { scheme, payload })
}

/// `[A-Za-z0-9._-]` only, so a token needs no escaping in a URL, an ADO
/// connection string, TOML or JSON.
fn format_token(scheme: &str, payload: &[u8]) -> String {
    format!("{PREFIX}{scheme}.{}", URL_SAFE_NO_PAD.encode(payload))
}

/// Never echoes a scheme we do not know: it is whatever the file says, which
/// may be a password that happens to have the shape of a token.
fn unknown_scheme(scheme: &str) -> SealError {
    let known = ["dpapi", "keychain", "envkey"];
    let name = known.into_iter().find(|k| *k == scheme);
    SealError::UnknownScheme(name.unwrap_or("an unrecognised scheme"))
}

// -- The real thing ----------------------------------------------------------

/// Seals with whatever this OS offers. All instances share one cached key, so
/// making a new one is free and never asks the user to unlock anything again.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsSealer;

impl Sealer for OsSealer {
    fn seal(&self, secret: &str) -> Result<String> {
        if let Some(key) = envkey::key()? {
            return key.seal(envkey::SCHEME, secret);
        }
        native::seal(secret)
    }

    fn open(&self, token: &str) -> Result<String> {
        let Token { scheme, payload } = parse(token).ok_or(SealError::CannotOpen)?;
        match scheme {
            envkey::SCHEME => envkey::key()?
                .ok_or_else(|| SealError::Unavailable(format!("{ENV_KEY} is not set")))?
                .open(scheme, payload),
            native::SCHEME => native::open(payload),
            other => Err(unknown_scheme(other)),
        }
    }
}

// -- AES-256-GCM under a key we hold -----------------------------------------

/// Compiled everywhere so that it is tested everywhere, although Windows seals
/// with DPAPI and may have no use for it outside tests.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
mod keyed {
    use super::{format_token, Result, SealError, PREFIX, URL_SAFE_NO_PAD};
    use base64::Engine as _;
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
    use ring::rand::{SecureRandom, SystemRandom};
    use std::sync::{Mutex, PoisonError};

    /// No `Debug`, so it cannot end up in a log.
    #[derive(Clone)]
    pub(super) struct Key([u8; 32]);

    impl Key {
        pub(super) const fn from_bytes(bytes: [u8; 32]) -> Self {
            Key(bytes)
        }

        fn cipher(&self) -> LessSafeKey {
            let key = UnboundKey::new(&AES_256_GCM, &self.0).expect("the key is 32 bytes");
            LessSafeKey::new(key)
        }

        /// This and `open` are for the schemes that hold a single key.
        #[allow(dead_code)] // Outside tests, only if `envkey` is compiled in.
        pub(super) fn seal(&self, scheme: &str, secret: &str) -> Result<String> {
            Ok(format_token(scheme, &self.encrypt(scheme, secret)?))
        }

        /// Gives nonce || ciphertext || tag. A random nonce is safe here:
        /// collisions only matter after billions of seals.
        fn encrypt(&self, scheme: &str, secret: &str) -> Result<Vec<u8>> {
            let mut nonce = [0; NONCE_LEN];
            random(&mut nonce)?;
            let mut body = secret.as_bytes().to_vec();
            self.cipher()
                .seal_in_place_append_tag(
                    Nonce::assume_unique_for_key(nonce),
                    aad(scheme),
                    &mut body,
                )
                .map_err(|_| SealError::Unavailable("encryption failed".into()))?;
            Ok([&nonce[..], &body].concat())
        }

        #[allow(dead_code)] // As `seal`.
        pub(super) fn open(&self, scheme: &str, mut payload: Vec<u8>) -> Result<String> {
            self.decrypt(scheme, &mut payload)
        }

        fn decrypt(&self, scheme: &str, payload: &mut [u8]) -> Result<String> {
            let (nonce, body) = payload
                .split_first_chunk_mut::<NONCE_LEN>()
                .ok_or(SealError::CannotOpen)?;
            let secret = self
                .cipher()
                .open_in_place(Nonce::assume_unique_for_key(*nonce), aad(scheme), body)
                .map_err(|_| SealError::CannotOpen)?;
            String::from_utf8(secret.to_vec()).map_err(|_| SealError::CannotOpen)
        }
    }

    /// Ties the ciphertext to its label, so one scheme's payload cannot be
    /// passed off as another's.
    fn aad(scheme: &str) -> Aad<String> {
        Aad::from(format!("{PREFIX}{scheme}"))
    }

    fn random(buf: &mut [u8]) -> Result<()> {
        SystemRandom::new()
            .fill(buf)
            .map_err(|_| SealError::Unavailable("no randomness from the OS".into()))
    }

    const ID_LEN: usize = 8;

    /// Says which key sealed a value. Random, and not derived from the key, so
    /// it gives nothing away.
    type KeyId = [u8; ID_LEN];

    /// A key as the credential store has it.
    #[derive(Clone)]
    pub(super) struct StoredKey {
        id: KeyId,
        key: Key,
    }

    impl StoredKey {
        #[cfg(test)]
        pub(super) const fn new(id: KeyId, key: [u8; 32]) -> Self {
            let key = Key::from_bytes(key);
            StoredKey { id, key }
        }

        fn generate() -> Result<Self> {
            let (mut id, mut key) = ([0; ID_LEN], [0; 32]);
            random(&mut id)?;
            random(&mut key)?;
            let key = Key::from_bytes(key);
            Ok(StoredKey { id, key })
        }

        /// Text rather than raw bytes, as credential stores and the tools that
        /// show, export and restore their entries expect a password.
        pub(super) fn encode(&self) -> String {
            URL_SAFE_NO_PAD.encode([&self.id[..], &self.key.0].concat())
        }

        fn decode(text: &str) -> Option<Self> {
            let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
            let (id, key) = bytes.split_first_chunk::<ID_LEN>()?;
            let key = Key::from_bytes(key.try_into().ok()?);
            Some(StoredKey { id: *id, key })
        }

        /// The payload is id || nonce || ciphertext || tag.
        pub(super) fn seal(&self, secret: &str) -> Result<String> {
            let body = self.key.encrypt(KEYCHAIN, secret)?;
            Ok(format_token(KEYCHAIN, &[&self.id[..], &body].concat()))
        }
    }

    /// Which entry of the store.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub(super) enum Slot {
        /// The key new values are sealed with.
        Current,
        /// The key of this id, whether or not it is still the current one.
        Id(KeyId),
    }

    impl Slot {
        pub(super) fn account(self, base: &str) -> String {
            match self {
                Slot::Current => base.to_string(),
                Slot::Id(id) => {
                    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
                    format!("{base}-{hex}")
                }
            }
        }
    }

    /// Where the keys are kept. `Ok(None)` strictly means the store answered
    /// that it has no such entry; anything short of that is an `Err`, because
    /// `None` is what allows a new key to be made.
    pub(super) trait KeyStore: Send + Sync {
        fn load(&self, slot: Slot) -> Result<Option<String>>;
        fn save(&self, slot: Slot, key: &str) -> Result<()>;
    }

    pub(super) const KEYCHAIN: &str = "keychain";

    /// The `keychain` scheme over some store.
    pub(super) struct Keychain<S> {
        store: S,
        cached: Mutex<Cache>,
    }

    /// Only ever holds keys read back from the store, never a failure: the user
    /// may unlock the keyring and try again.
    struct Cache {
        current: Option<StoredKey>,
        /// Keys no longer current that some value still needed.
        older: Vec<StoredKey>,
    }

    impl<S: KeyStore> Keychain<S> {
        pub(super) const fn new(store: S) -> Self {
            Keychain {
                store,
                cached: Mutex::new(Cache {
                    current: None,
                    older: Vec::new(),
                }),
            }
        }

        pub(super) fn seal(&self, secret: &str) -> Result<String> {
            self.current()?.seal(secret)
        }

        pub(super) fn open(&self, mut payload: Vec<u8>) -> Result<String> {
            let (id, body) = payload
                .split_first_chunk_mut::<ID_LEN>()
                .ok_or(SealError::CannotOpen)?;
            self.by_id(*id)?.decrypt(KEYCHAIN, body)
        }

        // Both lookups hold the lock across the store calls, so that two
        // threads cannot both find no key and create one each, and so that the
        // user sees one unlock prompt rather than one per saved password.

        /// The key to seal with, made if the store has none.
        fn current(&self) -> Result<StoredKey> {
            let mut cache = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(key) = &cache.current {
                return Ok(key.clone());
            }
            let key = match self.load(Slot::Current)? {
                Some(key) => key,
                None => {
                    let new = StoredKey::generate()?;
                    // Under its id first: a value must never be sealed with a
                    // key that another process can then push out for good.
                    self.store.save(Slot::Id(new.id), &new.encode())?;
                    self.store.save(Slot::Current, &new.encode())?;
                    // Use what was kept, not what was sent: another process may
                    // have stored its own key in the meantime.
                    self.load(Slot::Current)?.ok_or_else(|| {
                        SealError::Unavailable("it did not keep the new sealing key".into())
                    })?
                }
            };
            Ok(cache.current.insert(key).clone())
        }

        /// The key a value was sealed with. Never makes one, since a brand-new
        /// key cannot open anything.
        fn by_id(&self, id: KeyId) -> Result<Key> {
            let mut cache = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
            let known = cache.current.iter().chain(&cache.older);
            if let Some(found) = known.into_iter().find(|k| k.id == id) {
                return Ok(found.key.clone());
            }
            let found = self
                .load(Slot::Id(id))?
                .filter(|k| k.id == id)
                .ok_or(SealError::CannotOpen)?;
            let key = found.key.clone();
            cache.older.push(found);
            Ok(key)
        }

        fn load(&self, slot: Slot) -> Result<Option<StoredKey>> {
            let Some(text) = self.store.load(slot)? else {
                return Ok(None);
            };
            let key = StoredKey::decode(&text).ok_or_else(|| {
                SealError::Unavailable("the sealing key stored there is malformed".into())
            })?;
            Ok(Some(key))
        }
    }

    /// Runs a store call on a thread of its own. Callers may be inside a tokio
    /// runtime, where zbus's blocking API panics if anything in the build turns
    /// on its `tokio` feature. Should a backend panic regardless, that is an
    /// error here and not the end of the app.
    pub(super) fn on_own_thread<T: Send + 'static>(
        f: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        std::thread::Builder::new()
            .name("secret-store".into())
            .spawn(f)
            .map_err(|e| SealError::Unavailable(e.to_string()))?
            .join()
            .unwrap_or_else(|_| Err(SealError::Unavailable("it stopped unexpectedly".into())))
    }
}

// -- macOS / Linux: the key lives in the OS credential store -----------------

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod native {
    use super::keyed::{on_own_thread, KeyStore, Keychain, Slot};
    use super::{Result, SealError, KEY_ACCOUNT, KEY_SERVICE};
    use keyring::{Entry, Error};

    pub(super) const SCHEME: &str = super::keyed::KEYCHAIN;

    /// One per process, so the key is read once and created at most once.
    static SEALER: Keychain<OsKeyStore> = Keychain::new(OsKeyStore {
        service: KEY_SERVICE,
        account: KEY_ACCOUNT,
    });

    pub(super) fn seal(secret: &str) -> Result<String> {
        SEALER.seal(secret)
    }

    pub(super) fn open(payload: Vec<u8>) -> Result<String> {
        SEALER.open(payload)
    }

    /// The names are fields only so that tests stay away from the real entries.
    #[derive(Clone, Copy)]
    pub(super) struct OsKeyStore {
        pub(super) service: &'static str,
        pub(super) account: &'static str,
    }

    impl OsKeyStore {
        fn with_entry<T: Send + 'static>(
            self,
            slot: Slot,
            f: impl FnOnce(Entry) -> keyring::Result<T> + Send + 'static,
        ) -> Result<Option<T>> {
            on_own_thread(move || {
                match Entry::new(self.service, &slot.account(self.account)).and_then(f) {
                    Ok(v) => Ok(Some(v)),
                    Err(Error::NoEntry) => Ok(None),
                    Err(e) => Err(SealError::Unavailable(describe(&e))),
                }
            })
        }

        #[cfg(test)]
        pub(super) fn delete(self, slot: Slot) -> Result<()> {
            self.with_entry(slot, |e| e.delete_credential()).map(|_| ())
        }
    }

    impl KeyStore for OsKeyStore {
        fn load(&self, slot: Slot) -> Result<Option<String>> {
            self.with_entry(slot, |e| e.get_password())
        }

        fn save(&self, slot: Slot, key: &str) -> Result<()> {
            let key = key.to_string();
            self.with_entry(slot, move |e| e.set_password(&key))?
                .ok_or_else(|| SealError::Unavailable("it refused the sealing key".into()))
        }
    }

    fn describe(e: &Error) -> String {
        match e {
            // These carry the stored bytes. Their text leaves them out today;
            // do not depend on it.
            Error::BadEncoding(_) | Error::BadDataFormat(..) => {
                "the sealing key stored there is malformed".into()
            }
            // Only says that connecting failed at some point; the reason is
            // kept separately.
            Error::NoDefaultStore => match Entry::store_status() {
                Err(why) => why.to_string(),
                Ok(()) => e.to_string(),
            },
            _ => e.to_string(),
        }
    }
}

// -- Windows: DPAPI, no key of ours ------------------------------------------

#[cfg(windows)]
mod native {
    use super::{format_token, Result, SealError, DPAPI_ENTROPY};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{compiler_fence, Ordering};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub(super) const SCHEME: &str = "dpapi";

    /// Current-user scope: `CRYPTPROTECT_LOCAL_MACHINE` is deliberately absent,
    /// as it would let every account on the machine open the value.
    const FLAGS: u32 = CRYPTPROTECT_UI_FORBIDDEN;

    pub(super) fn seal(secret: &str) -> Result<String> {
        let input = blob(secret.as_bytes())
            .ok_or_else(|| SealError::Unavailable("the secret is too long".into()))?;
        let entropy = blob(DPAPI_ENTROPY).expect("a short constant");
        let mut out = Output::empty();
        // SAFETY: both input blobs point at live slices of the stated length,
        // which the call only reads; `out` is ours to fill and to free.
        let ok = unsafe {
            CryptProtectData(&input, null(), &entropy, null(), null(), FLAGS, &mut out.0)
        };
        if ok == 0 {
            let why = std::io::Error::last_os_error();
            return Err(SealError::Unavailable(format!("DPAPI: {why}")));
        }
        Ok(format_token(SCHEME, out.bytes()))
    }

    pub(super) fn open(payload: Vec<u8>) -> Result<String> {
        let input = blob(&payload).ok_or(SealError::CannotOpen)?;
        let entropy = blob(DPAPI_ENTROPY).expect("a short constant");
        let mut out = Output::empty();
        // SAFETY: as in `seal`.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                FLAGS,
                &mut out.0,
            )
        };
        if ok == 0 {
            return Err(SealError::CannotOpen);
        }
        String::from_utf8(out.bytes().to_vec()).map_err(|_| SealError::CannotOpen)
    }

    /// `None` if the length does not fit DPAPI's 32 bits. The pointer is `*mut`
    /// only because the C struct serves for output too.
    fn blob(bytes: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
        // An empty slice may point nowhere, which DPAPI need not accept even
        // with a length of zero.
        let start = if bytes.is_empty() { &[0] } else { bytes };
        Some(CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().ok()?,
            pbData: start.as_ptr().cast_mut(),
        })
    }

    /// A buffer DPAPI allocated for us. Wiped before it is freed, on every
    /// path, since after `open` it holds the secret in the clear.
    struct Output(CRYPT_INTEGER_BLOB);

    impl Output {
        fn empty() -> Self {
            Output(CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: null_mut(),
            })
        }

        fn bytes(&self) -> &[u8] {
            if self.0.pbData.is_null() {
                return &[];
            }
            // SAFETY: non-null means DPAPI succeeded and allocated `cbData`
            // bytes, which live until `drop`.
            unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
        }
    }

    impl Drop for Output {
        fn drop(&mut self) {
            if self.0.pbData.is_null() {
                return;
            }
            // SAFETY: the buffer is ours, `cbData` long, and not used again.
            // Volatile writes, or the compiler may drop them as dead stores.
            unsafe {
                for i in 0..self.0.cbData as usize {
                    self.0.pbData.add(i).write_volatile(0);
                }
                compiler_fence(Ordering::SeqCst);
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

// -- Anything else: no store we know how to use ------------------------------

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod native {
    use super::{Result, SealError};

    /// Not a scheme a token can have, so `open` below is never reached.
    pub(super) const SCHEME: &str = "";

    pub(super) fn seal(_: &str) -> Result<String> {
        Err(SealError::Unavailable("not supported on this OS".into()))
    }

    pub(super) fn open(_: Vec<u8>) -> Result<String> {
        Err(SealError::CannotOpen)
    }
}

// -- The key in the environment ----------------------------------------------

/// For servers and containers, where nobody is signed in to unlock a store.
/// Takes precedence for sealing, because whoever sets the variable means it.
mod envkey {
    use super::keyed::Key;
    use super::{Result, SealError, ENV_KEY};
    use base64::engine::{
        general_purpose::GeneralPurposeConfig, DecodePaddingMode, GeneralPurpose,
    };
    use base64::{alphabet, Engine as _};
    use std::ffi::OsStr;

    pub(super) const SCHEME: &str = "envkey";

    pub(super) fn key() -> Result<Option<Key>> {
        parse_key(std::env::var_os(ENV_KEY).as_deref())
    }

    /// `Ok(None)` if unset. Empty counts as unset, which is what `VAR=` in a
    /// compose file or unit means.
    pub(super) fn parse_key(value: Option<&OsStr>) -> Result<Option<Key>> {
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        let config =
            GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
        // Tools disagree on the alphabet and on padding, and none of the
        // spellings is ambiguous. A key read from a file ends in a newline.
        let text = value.to_str().ok_or(SealError::BadKey)?.trim();
        [&alphabet::STANDARD, &alphabet::URL_SAFE]
            .into_iter()
            .find_map(|a| GeneralPurpose::new(a, config).decode(text).ok())
            .and_then(|bytes| bytes.try_into().ok())
            .map(|bytes| Some(Key::from_bytes(bytes)))
            .ok_or(SealError::BadKey)
    }
}

// -- Test doubles ------------------------------------------------------------

/// For the tests of whatever is built on `Sealer`. Tests in another crate do
/// not see `cfg(test)` items; if any need this, put it behind a feature rather
/// than shipping a sealer whose key is in the source.
#[cfg(test)]
pub mod testing {
    use super::keyed::Key;
    use super::{parse, unknown_scheme, Result, SealError, Sealer, Token};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Its own scheme, so a test's token never passes for a real one.
    const SCHEME: &str = "test";

    /// Seals for real, with a fixed in-memory key. Either direction can be made
    /// to fail at any point, e.g. after a store has been set up.
    pub struct FakeSealer {
        key: Key,
        seal_fails: AtomicBool,
        open_fails: AtomicBool,
    }

    impl FakeSealer {
        /// Every sealer made this way opens the others' tokens.
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            Self::with_key([7; 32])
        }

        /// Another machine or user: its tokens are `CannotOpen` for `new()`,
        /// and the other way round.
        pub fn with_key(key: [u8; 32]) -> Self {
            FakeSealer {
                key: Key::from_bytes(key),
                seal_fails: AtomicBool::new(false),
                open_fails: AtomicBool::new(false),
            }
        }

        /// A machine with no credential store: both directions fail.
        pub fn unavailable() -> Self {
            let fake = Self::new();
            fake.fail_seal(true);
            fake.fail_open(true);
            fake
        }

        /// From now on, `seal` fails as `Unavailable` (or works again).
        pub fn fail_seal(&self, fails: bool) {
            self.seal_fails.store(fails, Ordering::SeqCst);
        }

        /// From now on, `open` fails as `Unavailable` (or works again). For
        /// `CannotOpen`, use a token from a sealer with another key.
        pub fn fail_open(&self, fails: bool) {
            self.open_fails.store(fails, Ordering::SeqCst);
        }
    }

    fn check(fails: &AtomicBool) -> Result<()> {
        match fails.load(Ordering::SeqCst) {
            true => Err(SealError::Unavailable("made to fail by a test".into())),
            false => Ok(()),
        }
    }

    impl Sealer for FakeSealer {
        fn seal(&self, secret: &str) -> Result<String> {
            check(&self.seal_fails)?;
            self.key.seal(SCHEME, secret)
        }

        fn open(&self, token: &str) -> Result<String> {
            check(&self.open_fails)?;
            match parse(token).ok_or(SealError::CannotOpen)? {
                Token { scheme, payload } if scheme == SCHEME => self.key.open(scheme, payload),
                Token { scheme, .. } => Err(unknown_scheme(scheme)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keyed::*;
    use super::testing::FakeSealer;
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    const KEY_A: [u8; 32] = [0xA5; 32];
    const KEY_B: [u8; 32] = [0x5A; 32];
    const STORED_A: StoredKey = StoredKey::new([0xA1; 8], KEY_A);
    const STORED_B: StoredKey = StoredKey::new([0xB2; 8], KEY_B);

    /// Stands in for the OS store: remembers what was written, can be made to
    /// fail, and counts, so a test can prove what was *not* done.
    #[derive(Default)]
    struct FakeStore {
        entries: Mutex<HashMap<Slot, String>>,
        broken: Mutex<bool>,
        /// Says it has no entries although it does, as some locked stores do.
        denies: Mutex<bool>,
        loads: Mutex<u32>,
        saves: Mutex<u32>,
        /// Ends up as the current key instead of what is saved: another process
        /// got there at the same moment.
        raced_by: Option<StoredKey>,
    }

    impl FakeStore {
        /// `current` as the key in use, whatever it is.
        fn holding(current: &str) -> Self {
            FakeStore {
                entries: Mutex::new([(Slot::Current, current.to_string())].into()),
                ..Default::default()
            }
        }
        fn current(&self) -> Option<String> {
            self.entries.lock().unwrap().get(&Slot::Current).cloned()
        }
        fn is_empty(&self) -> bool {
            self.entries.lock().unwrap().is_empty()
        }
        fn put(&self, slot: Slot, value: &str) {
            self.entries.lock().unwrap().insert(slot, value.into());
        }
        fn set_broken(&self, broken: bool) {
            *self.broken.lock().unwrap() = broken;
        }
        fn set_denies(&self, denies: bool) {
            *self.denies.lock().unwrap() = denies;
        }
        fn saves(&self) -> u32 {
            *self.saves.lock().unwrap()
        }
        fn loads(&self) -> u32 {
            *self.loads.lock().unwrap()
        }
        fn check(&self) -> Result<()> {
            match *self.broken.lock().unwrap() {
                true => Err(SealError::Unavailable("locked".into())),
                false => Ok(()),
            }
        }
    }

    impl KeyStore for Arc<FakeStore> {
        fn load(&self, slot: Slot) -> Result<Option<String>> {
            *self.loads.lock().unwrap() += 1;
            self.check()?;
            if *self.denies.lock().unwrap() {
                return Ok(None);
            }
            Ok(self.entries.lock().unwrap().get(&slot).cloned())
        }
        fn save(&self, slot: Slot, key: &str) -> Result<()> {
            *self.saves.lock().unwrap() += 1;
            self.check()?;
            self.put(slot, key);
            // It answers again from here on: writing had it unlocked.
            self.set_denies(false);
            if let (Slot::Current, Some(other)) = (slot, &self.raced_by) {
                self.put(slot, &other.encode());
            }
            Ok(())
        }
    }

    fn keychain(store: FakeStore) -> (Arc<FakeStore>, Keychain<Arc<FakeStore>>) {
        let store = Arc::new(store);
        (store.clone(), Keychain::new(store))
    }

    fn payload(token: &str) -> Vec<u8> {
        parse(token).expect("a token").payload
    }

    fn assert_token_charset(token: &str) {
        assert!(
            token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "{token}"
        );
    }

    /// Everything a user might have saved, plus the awkward edges.
    fn samples() -> Vec<String> {
        vec![
            String::new(),
            " ".into(),
            "hunter2".into(),
            "パスワード🔑é\0\n\"\\".into(),
            "sealed.v1.keychain.AAAA".into(),
            "x".repeat(100_000),
        ]
    }

    // -- Token shape --

    #[test]
    fn tokens_are_recognised_whatever_their_scheme() {
        assert!(is_sealed("sealed.v1.dpapi.AQID"));
        assert!(is_sealed("sealed.v1.keychain.AQID"));
        assert!(is_sealed("sealed.v1.scheme9.-_-_"));
    }

    #[test]
    fn ordinary_passwords_are_not_tokens() {
        for s in [
            "",
            "hunter2",
            "sealed.",
            "sealed.v1",
            "sealed.v1.",
            "sealed.v1.keychain",
            "sealed.v1.keychain.",
            "sealed.v1..AQID",
            "sealed.v1.key chain.AQID",
            "sealed.v1.Keychain.AQID",
            "sealed.v1.keychain.AQID.AQID",
            "sealed.v1.keychain.not base64!",
            "sealed.v1.keychain.AQI=",
            "sealed.v1.keychain.A",
            "sealed.v1.keychain.A+/B",
            "sealed.v2.keychain.AQID",
            "sealed.with.a.kiss",
            "Sealed.v1.keychain.AQID",
            " sealed.v1.keychain.AQID",
            "sealed.v1.keychain.AQID\n",
        ] {
            assert!(!is_sealed(s), "{s:?}");
        }
    }

    #[test]
    fn opening_something_that_is_not_a_token_fails() {
        // Above all it must not come back as if it had been opened.
        for s in ["", "hunter2", "sealed.v1.keychain."] {
            assert!(matches!(OsSealer.open(s), Err(SealError::CannotOpen)));
            assert!(matches!(
                FakeSealer::new().open(s),
                Err(SealError::CannotOpen)
            ));
        }
    }

    #[test]
    fn an_unknown_scheme_is_sealed_but_cannot_be_opened() {
        let token = "sealed.v1.hunter2.AQID";
        assert!(is_sealed(token));
        let err = OsSealer.open(token).unwrap_err();
        assert!(matches!(err, SealError::UnknownScheme(_)));
        // The scheme is text from the file, so it is not echoed.
        assert!(!format!("{err} {err:?}").contains("hunter2"));
    }

    #[test]
    fn the_other_platforms_scheme_is_named() {
        let (token, name) = if cfg!(windows) {
            ("sealed.v1.keychain.AQID", "keychain")
        } else {
            ("sealed.v1.dpapi.AQID", "dpapi")
        };
        let err = OsSealer.open(token).unwrap_err();
        assert!(matches!(err, SealError::UnknownScheme(_)));
        assert!(err.to_string().contains(name), "{err}");
    }

    // -- AES-256-GCM --

    #[test]
    fn aes_round_trips() {
        let key = Key::from_bytes(KEY_A);
        for secret in samples() {
            let token = key.seal("keychain", &secret).unwrap();
            assert!(token.starts_with("sealed.v1.keychain."));
            assert!(is_sealed(&token));
            assert_token_charset(&token);
            assert_eq!(key.open("keychain", payload(&token)).unwrap(), secret);
        }
    }

    #[test]
    fn sealing_twice_gives_different_tokens() {
        // Equal passwords must not be visible as equal in the file.
        let key = Key::from_bytes(KEY_A);
        let a = key.seal("keychain", "same").unwrap();
        let b = key.seal("keychain", "same").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn a_tampered_payload_does_not_open() {
        let key = Key::from_bytes(KEY_A);
        let good = payload(&key.seal("keychain", "hunter2").unwrap());
        // Every byte matters: nonce, ciphertext and tag.
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert!(matches!(
                key.open("keychain", bad),
                Err(SealError::CannotOpen)
            ));
        }
        for len in 0..good.len() {
            assert!(matches!(
                key.open("keychain", good[..len].to_vec()),
                Err(SealError::CannotOpen)
            ));
        }
    }

    #[test]
    fn another_key_or_scheme_does_not_open() {
        let sealed = payload(&Key::from_bytes(KEY_A).seal("keychain", "x").unwrap());
        assert!(matches!(
            Key::from_bytes(KEY_B).open("keychain", sealed.clone()),
            Err(SealError::CannotOpen)
        ));
        // The scheme is authenticated, so relabelling a token is tampering.
        assert!(matches!(
            Key::from_bytes(KEY_A).open("other", sealed),
            Err(SealError::CannotOpen)
        ));
    }

    /// Fixed bytes produced by an independent implementation (Python's
    /// `cryptography`), so the on-disk format cannot drift unnoticed while
    /// still round-tripping with itself.
    #[test]
    fn a_known_token_still_opens() {
        let token =
            "sealed.v1.keychain.oaGhoaGhoaEAAQIDBAUGBwgJCgvusIPx7ZZpAI40VXmTcoNBeXS3bm6Bmr-DAg";
        let stored = "oaGhoaGhoaGlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpQ";
        assert_eq!(STORED_A.encode(), stored);
        let (store, sealer) = keychain(FakeStore::default());
        store.put(Slot::Id([0xA1; 8]), stored);
        assert_eq!(sealer.open(payload(token)).unwrap(), "hunter2-é");
    }

    #[test]
    fn the_names_of_the_entries_are_fixed() {
        assert_eq!(Slot::Current.account("key"), "key");
        let id = [0, 1, 0x0a, 0x7f, 0x80, 0xff, 0x10, 2];
        assert_eq!(Slot::Id(id).account("key"), "key-00010a7f80ff1002");
    }

    // -- The keys in the credential store --

    #[test]
    fn the_first_seal_creates_the_key_and_a_restart_finds_it() {
        let (store, first) = keychain(FakeStore::default());
        let token = first.seal("hunter2").unwrap();
        // Once as the current key and once under its id.
        assert_eq!(store.saves(), 2);

        let restarted = Keychain::new(store.clone());
        assert_eq!(restarted.open(payload(&token)).unwrap(), "hunter2");
        restarted.seal("another").unwrap();
        assert_eq!(store.saves(), 2, "the existing key must be reused");
    }

    #[test]
    fn opening_never_creates_a_key() {
        let (store, sealer) = keychain(FakeStore::default());
        let token = STORED_A.seal("x").unwrap();
        assert!(matches!(
            sealer.open(payload(&token)),
            Err(SealError::CannotOpen)
        ));
        assert_eq!(store.saves(), 0);
        assert!(store.is_empty());
    }

    #[test]
    fn a_value_from_another_machine_does_not_open() {
        let (_, sealer) = keychain(FakeStore::default());
        sealer.seal("x").unwrap();
        let foreign = STORED_A.seal("x").unwrap();
        assert!(matches!(
            sealer.open(payload(&foreign)),
            Err(SealError::CannotOpen)
        ));
    }

    #[test]
    fn a_payload_too_short_for_its_key_id_does_not_open() {
        let (store, sealer) = keychain(FakeStore::default());
        store.put(Slot::Id([0xA1; 8]), &STORED_A.encode());
        for len in 0..20 {
            assert!(matches!(
                sealer.open(vec![0xA1; len]),
                Err(SealError::CannotOpen)
            ));
        }
    }

    #[test]
    fn a_store_error_is_not_a_missing_key() {
        let (store, sealer) = keychain(FakeStore::default());
        store.set_broken(true);
        assert!(matches!(sealer.seal("x"), Err(SealError::Unavailable(_))));
        let token = STORED_A.seal("x").unwrap();
        // Told apart from "not sealed here": unlocking may help.
        assert!(matches!(
            sealer.open(payload(&token)),
            Err(SealError::Unavailable(_))
        ));
        assert_eq!(store.saves(), 0, "must not try to create a key");

        // Nor is the failure remembered: once unlocked, it works.
        store.set_broken(false);
        sealer.seal("x").unwrap();
    }

    #[test]
    fn a_store_that_denies_having_the_key_does_not_cost_us_the_old_values() {
        let (store, before) = keychain(FakeStore::default());
        let old = before.seal("old").unwrap();

        let after = Keychain::new(store.clone());
        store.set_denies(true);
        assert!(after.open(payload(&old)).is_err());
        // Taken at its word, so a second key is made and becomes the current.
        let new = after.seal("new").unwrap();
        assert_eq!(store.saves(), 4);

        for sealer in [&after, &Keychain::new(store.clone())] {
            assert_eq!(sealer.open(payload(&old)).unwrap(), "old");
            assert_eq!(sealer.open(payload(&new)).unwrap(), "new");
        }
    }

    #[test]
    fn a_malformed_stored_key_is_left_alone() {
        for junk in ["", "junk", "AQID", "not base64!"] {
            let (store, sealer) = keychain(FakeStore::holding(junk));
            store.put(Slot::Id([0xA1; 8]), junk);
            let token = STORED_A.seal("x").unwrap();
            for result in [sealer.seal("x"), sealer.open(payload(&token))] {
                assert!(matches!(result, Err(SealError::Unavailable(_))));
            }
            assert_eq!(store.saves(), 0);
            assert_eq!(store.current().as_deref(), Some(junk));
        }
    }

    #[test]
    fn each_key_is_read_once() {
        let (store, sealer) = keychain(FakeStore::default());
        store.put(Slot::Id([0xA1; 8]), &STORED_A.encode());
        let older = STORED_A.seal("older").unwrap();
        let token = sealer.seal("x").unwrap();
        sealer.open(payload(&older)).unwrap();
        let loads = store.loads();
        // Not even a store that has gone away since matters now.
        store.set_broken(true);
        sealer.seal("y").unwrap();
        assert_eq!(sealer.open(payload(&token)).unwrap(), "x");
        assert_eq!(sealer.open(payload(&older)).unwrap(), "older");
        assert_eq!(store.loads(), loads);
    }

    #[test]
    fn what_the_store_kept_wins_over_what_was_generated() {
        let (store, sealer) = keychain(FakeStore {
            raced_by: Some(STORED_B),
            ..Default::default()
        });
        store.put(Slot::Id([0xB2; 8]), &STORED_B.encode());
        let token = sealer.seal("x").unwrap();
        let other_process = Keychain::new(store);
        assert_eq!(payload(&token)[..8], [0xB2; 8]);
        assert_eq!(other_process.open(payload(&token)).unwrap(), "x");
    }

    #[test]
    fn a_store_that_forgets_the_new_key_fails_the_seal() {
        /// Accepts writes and keeps nothing.
        struct Amnesiac;
        impl KeyStore for Amnesiac {
            fn load(&self, _: Slot) -> Result<Option<String>> {
                Ok(None)
            }
            fn save(&self, _: Slot, _: &str) -> Result<()> {
                Ok(())
            }
        }
        assert!(matches!(
            Keychain::new(Amnesiac).seal("x"),
            Err(SealError::Unavailable(_))
        ));
    }

    #[test]
    fn concurrent_first_seals_agree_on_one_key() {
        let (store, sealer) = keychain(FakeStore::default());
        let tokens: Vec<String> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8).map(|_| s.spawn(|| sealer.seal("x"))).collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap().unwrap())
                .collect()
        });
        assert_eq!(store.saves(), 2);
        let restarted = Keychain::new(store);
        for t in tokens {
            assert_eq!(restarted.open(payload(&t)).unwrap(), "x");
        }
    }

    // -- Threads and runtimes --

    /// What zbus's blocking API does when its `tokio` feature is on. Directly
    /// inside a runtime, `block_on` panics.
    fn blocking_like_zbus() -> Result<u8> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        Ok(rt.block_on(async { 7 }))
    }

    #[tokio::test]
    async fn store_calls_may_block_inside_a_runtime() {
        assert_eq!(on_own_thread(blocking_like_zbus).unwrap(), 7);
    }

    #[test]
    fn a_panicking_store_is_an_error() {
        let r: Result<()> = on_own_thread(|| panic!("from the store backend (expected)"));
        assert!(matches!(r, Err(SealError::Unavailable(_))));
    }

    /// The real store, on a machine that may or may not have one. `open` only:
    /// it creates nothing, so this is safe on a developer's own desktop.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_real_store_does_not_panic_inside_a_runtime() {
        let sealer = Keychain::new(native::OsKeyStore {
            service: "secret-box unit test",
            account: "never-created-4f1c8a",
        });
        let token = STORED_A.seal("x").unwrap();
        // Which of the two depends on whether a store answers at all.
        assert!(matches!(
            sealer.open(payload(&token)),
            Err(SealError::Unavailable(_) | SealError::CannotOpen)
        ));
    }

    /// Needs an unlocked credential store and leaves nothing behind. On Linux:
    /// `dbus-run-session -- sh -c 'printf pw | gnome-keyring-daemon --unlock
    /// --components=secrets && cargo test -- --ignored'`
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs an unlocked OS credential store"]
    async fn the_real_store_keeps_the_key() {
        let os = native::OsKeyStore {
            service: "secret-box integration test",
            account: "throwaway",
        };
        // A leftover of an earlier, aborted run.
        let _ = os.delete(Slot::Current);

        let token = Keychain::new(os).seal("hunter2").unwrap();
        let id = Slot::Id(payload(&token)[..8].try_into().unwrap());
        let restarted = Keychain::new(os).open(payload(&token));

        // Junk in the entry is reported and survives.
        os.save(Slot::Current, "junk").unwrap();
        let confused = Keychain::new(os).seal("x");
        let kept = os.load(Slot::Current).unwrap();

        // Without a current key, a new one is made and the old still opens.
        os.delete(Slot::Current).unwrap();
        let gone = os.load(Slot::Current).unwrap();
        let replaced = Keychain::new(os);
        let second = replaced.seal("second").unwrap();
        let second_id = Slot::Id(payload(&second)[..8].try_into().unwrap());
        let older = replaced.open(payload(&token));

        for slot in [Slot::Current, id, second_id] {
            os.delete(slot).unwrap();
        }
        let orphaned = Keychain::new(os).open(payload(&token));

        assert_eq!(restarted.unwrap(), "hunter2");
        assert!(matches!(confused, Err(SealError::Unavailable(_))));
        assert_eq!(kept.as_deref(), Some("junk"));
        assert_eq!(gone, None);
        assert!(id != second_id);
        assert_eq!(older.unwrap(), "hunter2");
        assert!(matches!(orphaned, Err(SealError::CannotOpen)));
    }

    // -- Windows --

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trips() {
        for secret in samples() {
            let token = native::seal(&secret).unwrap();
            assert!(token.starts_with("sealed.v1.dpapi."));
            assert!(is_sealed(&token));
            assert_token_charset(&token);
            assert_eq!(native::open(payload(&token)).unwrap(), secret);
        }
        assert_ne!(native::seal("same").unwrap(), native::seal("same").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn a_tampered_dpapi_blob_never_opens_as_something_else() {
        let good = payload(&native::seal("hunter2").unwrap());
        // The blob's layout is DPAPI's own business, and it may ignore a flag
        // or a description, so not every byte has to make it fail (under Wine
        // some do not). What no change may do is alter the secret.
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 1;
            match native::open(bad) {
                Ok(secret) => assert_eq!(secret, "hunter2", "byte {i}"),
                Err(e) => assert!(matches!(e, SealError::CannotOpen)),
            }
        }
        // The blob ends in its MAC, which does have to match.
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(matches!(native::open(bad), Err(SealError::CannotOpen)));
        let cut = good[..good.len() - 1].to_vec();
        assert!(matches!(native::open(cut), Err(SealError::CannotOpen)));
        assert!(matches!(native::open(vec![1]), Err(SealError::CannotOpen)));
    }

    // -- Nothing leaks --

    #[test]
    fn errors_say_nothing_secret() {
        let secret = "hunter2-very-secret";
        let stored = STORED_B.encode();
        let token = STORED_A.seal(secret).unwrap();
        let body = token.rsplit('.').next().unwrap();

        let (_, wrong_key) = keychain(FakeStore::holding(&stored));
        let (store, malformed) = keychain(FakeStore::holding(&format!("{stored}!")));
        store.put(Slot::Id([0xA1; 8]), &format!("{stored}!"));
        let errors = [
            wrong_key.open(payload(&token)).unwrap_err(),
            malformed.open(payload(&token)).unwrap_err(),
            malformed.seal(secret).unwrap_err(),
            OsSealer.open(secret).unwrap_err(),
            OsSealer.open(&format!("sealed.v1.x.{body}")).unwrap_err(),
            FakeSealer::unavailable().seal(secret).unwrap_err(),
        ];
        for e in errors {
            let text = format!("{e} {e:?} {e:#?}");
            for hidden in [secret, body, &stored] {
                assert!(!text.contains(hidden), "{text}");
            }
        }
    }

    // -- Test doubles --

    #[test]
    fn the_fake_round_trips_but_not_across_keys() {
        let here = FakeSealer::new();
        for secret in samples() {
            let token = here.seal(&secret).unwrap();
            assert!(is_sealed(&token));
            assert_eq!(FakeSealer::new().open(&token).unwrap(), secret);
        }
        let elsewhere = FakeSealer::with_key(KEY_B);
        let token = elsewhere.seal("x").unwrap();
        assert!(matches!(here.open(&token), Err(SealError::CannotOpen)));
        // Nor can a real sealer be fooled by a token from a test.
        assert!(matches!(
            OsSealer.open(&token),
            Err(SealError::UnknownScheme(_))
        ));
    }

    #[test]
    fn the_fake_can_be_made_to_fail() {
        let fake = FakeSealer::new();
        let token = fake.seal("x").unwrap();
        fake.fail_seal(true);
        assert!(matches!(fake.seal("x"), Err(SealError::Unavailable(_))));
        assert_eq!(fake.open(&token).unwrap(), "x");
        fake.fail_seal(false);
        fake.fail_open(true);
        fake.seal("x").unwrap();
        assert!(matches!(fake.open(&token), Err(SealError::Unavailable(_))));

        let none = FakeSealer::unavailable();
        assert!(matches!(none.seal("x"), Err(SealError::Unavailable(_))));
        assert!(matches!(none.open(&token), Err(SealError::Unavailable(_))));
    }

    #[test]
    fn sealers_can_be_shared_as_trait_objects() {
        let sealers: [Arc<dyn Sealer>; 2] = [Arc::new(OsSealer), Arc::new(FakeSealer::new())];
        assert_eq!(sealers.len(), 2);
    }

    // -- The key in the environment --

    fn env_key(value: &str) -> Result<Option<Key>> {
        envkey::parse_key(Some(value.as_ref()))
    }

    #[test]
    fn every_spelling_of_base64_is_accepted() {
        // 0xFB.. encodes to `+` and `/`, or `-` and `_`.
        let bytes = [0xFB; 32];
        let token = Key::from_bytes(bytes).seal("envkey", "x").unwrap();
        let standard = "+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/v7+/s=";
        let url_safe = standard.replace('+', "-").replace('/', "_");
        for text in [
            standard,
            standard.trim_end_matches('='),
            &url_safe,
            url_safe.trim_end_matches('='),
            // A secret mounted from a file usually ends in a newline.
            &format!("{standard}\n"),
        ] {
            let key = env_key(text).unwrap().expect("set");
            assert_eq!(key.open("envkey", payload(&token)).unwrap(), "x");
        }
    }

    #[test]
    fn an_empty_env_key_is_unset() {
        assert!(matches!(envkey::parse_key(None), Ok(None)));
        assert!(matches!(env_key(""), Ok(None)));
    }

    #[test]
    fn a_malformed_env_key_is_an_error() {
        let long = URL_SAFE_NO_PAD.encode([7; 33]);
        let short = URL_SAFE_NO_PAD.encode([7; 31]);
        for text in ["hunter2-very-secret", " ", "%%%", &short, &long] {
            let Err(err) = env_key(text) else {
                panic!("accepted {text:?}")
            };
            assert!(matches!(err, SealError::BadKey));
            let shown = format!("{err} {err:?}");
            assert!(shown.contains(ENV_KEY));
            assert!(text.trim().is_empty() || !shown.contains(text));
        }
    }

    /// Runs this same test again in a child process with the variable set, as
    /// changing our own environment would race with the other tests.
    fn in_child_with_env_key(test: &str, value: &str, body: impl FnOnce()) {
        const IN_CHILD: &str = "SECRET_BOX_TEST_CHILD";
        if std::env::var_os(IN_CHILD).is_some() {
            return body();
        }
        let module = module_path!().split_once("::").unwrap().1;
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&format!("{module}::{test}"), "--exact"])
            .env(IN_CHILD, "1")
            .env(ENV_KEY, value)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        assert!(text.contains("1 passed"), "the child ran nothing: {text}");
    }

    #[test]
    fn a_set_env_key_is_used_for_sealing() {
        let value = URL_SAFE_NO_PAD.encode(KEY_A);
        in_child_with_env_key("a_set_env_key_is_used_for_sealing", &value, || {
            let token = OsSealer.seal("hunter2").unwrap();
            assert!(token.starts_with("sealed.v1.envkey."));
            assert_token_charset(&token);
            assert_eq!(OsSealer.open(&token).unwrap(), "hunter2");
            // Opening goes by the token's scheme, not by what is set.
            let native = Key::from_bytes(KEY_A).seal("keychain", "x").unwrap();
            assert!(OsSealer.open(&native).is_err());
        });
    }

    #[test]
    fn a_malformed_env_key_does_not_fall_back() {
        in_child_with_env_key("a_malformed_env_key_does_not_fall_back", "junk", || {
            assert!(matches!(OsSealer.seal("x"), Err(SealError::BadKey)));
            let token = Key::from_bytes(KEY_A).seal("envkey", "x").unwrap();
            assert!(matches!(OsSealer.open(&token), Err(SealError::BadKey)));
        });
    }

    #[test]
    fn an_env_token_without_the_variable_says_which_one_is_missing() {
        let token = Key::from_bytes(KEY_A).seal("envkey", "x").unwrap();
        in_child_with_env_key(
            "an_env_token_without_the_variable_says_which_one_is_missing",
            "",
            || {
                let err = OsSealer.open(&token).unwrap_err();
                assert!(matches!(err, SealError::Unavailable(_)));
                assert!(err.to_string().contains(ENV_KEY));
            },
        );
    }
}
