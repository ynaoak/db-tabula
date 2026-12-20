# Vendored `iced_tiny_skia` 0.14.0 (patched)

This is an unmodified copy of the [`iced_tiny_skia`] 0.14.0 crate from
crates.io (MIT license, © Héctor Ramón Jiménez and iced contributors), with
one upstream bug fix backported:

- **iced-rs/iced commit `76b32d49`** — *"Fix transformation of `canvas`
  primitives in `tiny_skia`"* (`src/lib.rs`, `src/layer.rs`).

Without the fix, `canvas` geometry drawn by any canvas that is not at the
window origin is clipped against a rectangle offset by the canvas position a
second time, so fills and strokes silently disappear whenever iced falls back
to the software renderer (no GPU adapter — VMs, CI, remote desktops). Text is
unaffected, which makes the Studio ER diagram render as floating labels.

The patch is applied via `[patch.crates-io]` in the root `Cargo.toml` (workspace manifest) and
only replaces this one backend crate; `iced`, `iced_wgpu`, and the rest of the
stack still come from crates.io. The three patched hunks are marked with
`[db-tabula backport of iced-rs/iced 76b32d49]` comments.

**Remove this vendored copy** (and the `[patch.crates-io]` section) once an
`iced_tiny_skia` release containing the fix is published.

[`iced_tiny_skia`]: https://crates.io/crates/iced_tiny_skia
