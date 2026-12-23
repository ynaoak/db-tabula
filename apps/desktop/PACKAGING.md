# Packaging the desktop GUI

Three ways to ship this app, and they are **not** interchangeable builds of
the same thing:

| Channel | `DB_TABULA_CHANNEL` | Who updates it | Sandboxed |
|---|---|---|---|
| Downloaded (GitHub Releases, DMG, `.exe`) | `direct` | the app tells you a release exists; you install it | no |
| Microsoft Store (MSIX) | `msstore` | the Store | no (full-trust package) |
| Mac App Store | `appstore` | the App Store | yes |
| Built from source | *(unset)* | nobody | no |

The channel is compiled in, and everything below follows from it.

## Update management is split by channel

Both stores forbid an app from updating itself — Microsoft Store policy
**10.8.4**, App Review guideline **2.4.5(iv)** — so the same source has to
behave differently depending on where the binary came from.

`src/channel.rs` decides this once at startup:

1. **Compile time.** `DB_TABULA_CHANNEL` is read with `option_env!`. It is a
   property of the artifact, so it is fixed when the artifact is built.
   `build.rs` declares `rerun-if-env-changed` for it — without that, switching
   channels would reuse a cached build and bake in the *previous* channel.
2. **Runtime, tightening only.** The app then asks the OS whether it is in
   fact running from a store package (a `Contents/_MASReceipt/receipt` on
   macOS; MSIX package identity via `GetCurrentPackageFamilyName` on Windows).
   Detection can promote a build **into** a store channel but never out of
   one, because the two mistakes are not symmetric: guessing "store" wrongly
   costs a convenience, while guessing "direct" wrongly ships a self-updating
   app into a store that forbids it.

There is deliberately **no runtime override** — no environment variable, no
preference. A switch that re-enabled self-updating inside a store package
would defeat the guarantee.

What each channel does:

- `direct` — checks GitHub Releases at most once a day, and on demand from
  Settings. Finding a newer release shows a link to the release page. It
  **never downloads or installs anything**; the user gets a signed artifact
  through the normal platform trust path.
- `msstore` / `appstore` — the Updates card is informational. No check button,
  no automatic check, no network request.
- unset (source build) — can check on demand, never automatically. A working
  tree is usually *ahead* of the latest release, so an "update available"
  banner would be noise.

### Config is not shared between the Store build and the downloaded build

Saved connections, query history, and GUI preferences live in one directory
(`db_tabula::paths`): `%APPDATA%\db-tabula\` on Windows, `~/.config/db-tabula/`
elsewhere.

An MSIX package's writes to `%APPDATA%` are **virtualized** into the package's
private store, so a user who switches from the downloaded build to the Store
build will not see their saved connections. The same is true of a sandboxed
Mac App Store build, whose `HOME` is redirected into the app container.

That is how the platforms work, not something to route around. Point both at
one directory with `DB_TABULA_CONFIG_DIR` if you want them to share.

Saved passwords are encrypted with a key in the Keychain on macOS and in the
Secret Service on Linux, and for the Windows user, with no key of the app's, on
Windows. macOS grants a Keychain entry to the program that made it, by its
signature. So it asks the user once when the CLI reads the entry of the desktop
app or the other way round, and an unsigned build asks again after each rebuild.

## macOS

### Building the bundle

```sh
scripts/macos-bundle.sh --channel direct --arch universal
# → target/macos/db-tabula.app
```

Produces a universal (arm64 + x86_64) `.app` with `Info.plist` and an `.icns`
carrying the full 16–1024px ladder, downscaled from
`apps/desktop/assets/icon-1024.png` — the same brand master the Windows icon
and the MSIX tiles come from, in the shape macOS wants (see
[`assets/README.md`](assets/README.md)). CI builds this and checks the
bundle's shape — both architectures present, plist parses — so packaging
cannot silently rot.

That check runs on pushes to `main`, on manual dispatch, and on PRs labelled
**`packaging`** — not on every PR. macOS minutes bill at 10× the Linux rate on
a private repo, so the full matrix is reserved for the pushes where it earns
its cost. Label a PR `packaging` while working on platform-specific code.

`--channel appstore` is what you pass for a Mac App Store build. It is a
separate build, not a re-signing of the direct one.

### Developer ID (notarized, not sandboxed)

The hardened runtime, no sandbox, no entitlements file:

```sh
scripts/macos-bundle.sh --channel direct --sign "Developer ID Application: Your Name (TEAMID)"

# then notarize
ditto -c -k --keepParent target/macos/db-tabula.app db-tabula.zip
xcrun notarytool submit db-tabula.zip --keychain-profile "AC_PASSWORD" --wait
xcrun stapler staple target/macos/db-tabula.app
```

### Mac App Store (sandboxed)

```sh
scripts/macos-bundle.sh --channel appstore \
  --sign "3rd Party Mac Developer Application: Your Name (TEAMID)"
```

The script applies [`entitlements/db-tabula.entitlements`](entitlements/db-tabula.entitlements)
when the channel is `appstore`. Those entitlements are least-privilege, and
each one is load-bearing:

- `com.apple.security.app-sandbox` — required for any sandboxed app.
- `com.apple.security.network.client` — **required for the app to work at
  all.** Every database connection, every SSH tunnel hop, and the update check
  is an outbound socket, and the sandbox denies all of them by default. There
  is no `network.server` counterpart: the app never listens off-machine (an
  SSH tunnel's local forwarding port is a loopback listener, which the sandbox
  permits without it).
- `com.apple.security.files.user-selected.read-only` — files the user opens
  through the dialog: Studio DDL, the config `.toml`, Analyze logs/schemas,
  SSH private keys.
- `com.apple.security.files.user-selected.read-write` — files the user saves:
  Studio "Save…", grid export, analysis export.

Because `NSOpenPanel`/`NSSavePanel` (which `rfd` uses) run in a separate
system process, the sandbox extends access to exactly the file the user chose
— no home-folder or arbitrary-path entitlement is needed.

Then package and upload:

```sh
productbuild --component target/macos/db-tabula.app /Applications \
  --sign "3rd Party Mac Developer Installer: Your Name (TEAMID)" db-tabula.pkg
xcrun altool --upload-app -f db-tabula.pkg -t macos ...
```

Set the bundle identifier to one you actually own —
`DB_TABULA_BUNDLE_ID=com.example.db-tabula scripts/macos-bundle.sh …`. The
default (`io.github.ynaoak.db-tabula`) is a placeholder.

`ITSAppUsesNonExemptEncryption` is declared `false` in `Info.plist`. **Decide
this again before the next App Store upload.** The answer dates from when the
app used encryption only as TLS to database servers and HTTPS for release
metadata, which is the standard-protocol exemption. It now also encrypts saved
passwords itself: AES-256-GCM from the bundled `ring`, with a key in the
Keychain.

## Windows

### Microsoft Store (MSIX)

```pwsh
pwsh scripts/windows-msix.ps1 -Publisher "CN=YourPublisherId" `
                              -CertPath cert.pfx -CertPassword ...
# → target\msix\db-tabula.msix
```

The app is packaged as a **full-trust** MSIX (`runFullTrust`), not rewritten
for the sandboxed app model: native file dialogs and outbound database sockets
work exactly as they do for the plain `.exe`.

Three things must agree or the package will not install:

- `Identity/@Name` and `Identity/@Publisher` in
  [`windows/AppxManifest.xml.in`](windows/AppxManifest.xml.in) must match what
  you reserved in Partner Center.
- `Publisher` must equal the subject of the signing certificate.
- `Version` is four parts and its **revision field must be 0** for Store
  submissions; the Store assigns that field. The script derives
  `<cargo version>.0`.

CI packs an unsigned MSIX (on the same `main`/dispatch/`packaging`-label
trigger as the macOS bundle), which is what validates the manifest against the
package schema — otherwise a manifest error first appears at submission time.

### Direct download

A plain `cargo build --release -p db-tabula-gui` with
`DB_TABULA_CHANNEL=direct`. `build.rs` embeds the icon and version metadata
into the `.exe` resource section. Sign with `signtool` if you have a
code-signing certificate; without one, SmartScreen will warn on first run.

## Linux

No special permission for the file-dialog flow. The GTK file chooser (or the
XDG Desktop Portal, when present) returns a path the process reads and writes
directly.

Under **Flatpak** this works with no `--filesystem=host`: `rfd` uses the
portal, which grants the sandbox access to exactly the file the user picked.
Granting broad filesystem access would defeat the portal model and is
unnecessary. Build such a package with `DB_TABULA_CHANNEL` unset or `direct` —
Flatpak's own updater handles updates, so a future `flatpak` channel would
belong in `channel.rs` alongside the store ones.

Saving a password needs the Secret Service: such a package must declare
`--talk-name=org.freedesktop.secrets`. Without it, passwords cannot be saved.

## Storage-access model

The GUI reads and writes files **only** through the OS-native file dialog (the
[`rfd`](https://crates.io/crates/rfd) crate): Studio open/save, the Database
config `.toml` path, the Analyze log & schema files, and the grid / analysis
CSV/JSON exports. It never opens a hard-coded or arbitrary path on the user's
behalf. That "user-selected files only" model is what keeps packaging simple
across platforms — the dialog itself is the permission grant.

## Binary size

The embedded font files ([`assets/fonts/`](assets/fonts/)) add roughly 12 MB
to the compiled binary via `include_bytes!` — accepted so the app always
renders its English and Japanese UI text, its icons, and its monospaced SQL
correctly without depending on whatever fonts happen to be installed on the
target system. This isn't tunable per-target (all platforms embed every file);
if binary size becomes a concern, the next lever would be trimming the CJK
glyph set with a subsetting tool rather than dropping the JP font outright,
since that would break the Japanese UI.
