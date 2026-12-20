# Brand artwork

`app-icon.png` is the **master** for every icon in the repo — the desktop app
on all three platforms, the Windows `.exe` resource, the MSIX store tiles, the
web favicon, and the in-app `<Logo>` mark. Nothing else here is a source.

Change the icon by replacing this file and re-exporting:

```bash
python3 scripts/gen-icons.py
```

That rewrites all 12 derived assets. CI (`.github/workflows/design.yml`) runs
`--check`, so a master edited without re-exporting fails the build rather than
shipping a half-updated icon.

## What the generator does, and why it is not a resize

The master is a 1254px square with the mark on a plate, fully opaque, its
corners painted pure black rather than left transparent. Handing that file to
macOS would ship a black square, and handing it to MSIX would ship a plate
inside a plate. So the generator separates the plate and the mark back into
independent alpha masks, snaps both onto the brand tokens (`#0EA5E9` /
`#0B0F19` — the master is a shade off each), and recomposes per platform.
See [`apps/desktop/assets/README.md`](../apps/desktop/assets/README.md) for
the per-platform shapes.

## Superseded delivery files

The original hand-off also contained `lp-icon.png` (byte-identical to
`app-icon.png`), `db-tabula.iconset/`, and `db-tabula-iconset.zip`. All three
are now generated — and the delivered `.iconset` was unusable as shipped, being
fully opaque with square corners where macOS needs a transparent squircle. They
are git-ignored and safe to delete from your working copy.
