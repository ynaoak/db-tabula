# Vendored fonts: Noto Sans / Noto Sans JP / Noto Sans Mono / Material Icons

These TrueType files are unmodified copies of Google-published fonts, embedded
into the `db-tabula-gui` binary (`include_bytes!` in `src/main.rs`) so the app
renders consistently across platforms without depending on whatever fonts
happen to be installed system-wide, and — via Noto Sans JP — can always render
the Japanese UI strings from `src/i18n/ja.rs`.

Embedding is not merely cosmetic. iced's generic families (`Font::DEFAULT` →
sans-serif, `Font::MONOSPACE` → monospace) are resolved by cosmic-text against
the *host* font database, so the app looked different per machine and, in the
monospace case, rendered differently enough to be a bug: on a host whose
monospace match lacked a hyphen glyph, the `--` opening a SQL comment vanished
from the Studio editor. Every family below is therefore requested **by name**
(`theme::mono_font`, `theme::bold_font`, `theme::icon_font`), never by generic
family.

| File | Family | Weight | Used for | Source |
|---|---|---|---|---|
| `NotoSans-Regular.ttf` | Noto Sans | 400 | Latin text asking for the family by name | [Google Fonts](https://fonts.google.com/noto/specimen/Noto+Sans) |
| `NotoSans-Bold.ttf` | Noto Sans | 700 | ditto, bold | [Google Fonts](https://fonts.google.com/noto/specimen/Noto+Sans) |
| `NotoSansJP-Regular.ttf` | Noto Sans JP | 400 | the app default font | [Google Fonts](https://fonts.google.com/noto/specimen/Noto+Sans+JP) |
| `NotoSansJP-Bold.ttf` | Noto Sans JP | 700 | `theme::bold_font` — titles, card headers | [Google Fonts](https://fonts.google.com/noto/specimen/Noto+Sans+JP) |
| `NotoSansMono-Regular.ttf` | Noto Sans Mono | 400 | `theme::mono_font` — SQL/DDL editors, result grids, diagram labels | [Google Fonts](https://fonts.google.com/noto/specimen/Noto+Sans+Mono) |
| `MaterialIcons-Regular.ttf` | Material Icons | 400 | `theme::icon_font` — the header nav glyphs in `theme::icon` | [google/material-design-icons](https://github.com/google/material-design-icons) |

Fetched from the Google Fonts CSS2 API (`fonts.gstatic.com`), which serves the
same immutable TTFs published in the [Noto fonts repo](https://github.com/notofonts)
and the material-design-icons repo.

## License

**The four Noto families** (Sans, Sans JP, Sans Mono) are licensed under the
**SIL Open Font License, Version 1.1**. The full license text is in
[`OFL.txt`](./OFL.txt) in this directory (same license body Google ships
alongside each family; the copyright header lists both the Noto Project Authors
and Adobe, the CJK glyph contributor for the Noto Sans JP family). The OFL
permits embedding and redistribution — including inside a compiled application —
without royalty, provided this license file travels with the fonts; it does not
require attribution in the app UI itself.

**Material Icons** is licensed under the **Apache License, Version 2.0** — a
different license from the Noto files, which is why its text is kept separately
in [`LICENSE-Apache-2.0.txt`](./LICENSE-Apache-2.0.txt). Apache-2.0 permits
redistribution in object form provided the license accompanies the work; the
NOTICE clause imposes nothing further here, as the upstream repo ships no
NOTICE file.

No modifications were made to any font file. See
[`../../vendor/iced_tiny_skia/README.md`](../../vendor/iced_tiny_skia/README.md)
for this repo's other precedent of documenting vendored third-party assets
next to where they live.

## Size

The six files total ~12 MB, added directly to the `db-tabula-gui` binary via
`include_bytes!`. This is a desktop app, not the WASM bundle CLAUDE.md's
size budget targets — see [`../../PACKAGING.md`](../../PACKAGING.md) for the
resulting binary-size note.
