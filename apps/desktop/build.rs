//! Build script: embeds the application icon (and Cargo version metadata)
//! into the Windows executable resource section, so the built `.exe` shows
//! the db-tabula icon in Explorer, the taskbar, and Alt-Tab.
//!
//! On non-Windows targets this is a no-op — the icon asset only exists as a
//! resource concept on Windows; Linux/macOS get the icon at runtime via
//! `app_icon()` in `src/main.rs`, and macOS additionally gets a bundle icon
//! from `scripts/macos-bundle.sh`. All three come from the same master —
//! see `assets/README.md`.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    // `src/channel.rs` reads this with `option_env!`, which cargo does not
    // track on its own: without this line, changing the variable would reuse
    // the cached build and silently bake in the *previous* channel — a
    // packaging bug that produces a Store artifact claiming to be a direct
    // download, which is exactly the mistake `channel.rs` exists to prevent.
    println!("cargo:rerun-if-env-changed=DB_TABULA_CHANNEL");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        // Embedding failure (e.g. a cross-compile host without a resource
        // compiler) should not break the build — warn and continue.
        if let Err(e) = res.compile() {
            println!("cargo:warning=failed to embed Windows exe icon: {e}");
        }
    }
}
