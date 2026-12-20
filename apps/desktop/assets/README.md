# Desktop icon assets

Every file here except `fonts/` is **generated**. The one source of truth is
`brand/app-icon.png` at the repo root; regenerate after changing it with:

```bash
python3 scripts/gen-icons.py
```

CI runs `python3 scripts/gen-icons.py --check`, which fails if these files
have drifted from the master.

| File | Consumed by | Shape |
|---|---|---|
| `icon-1024.png` | `scripts/macos-bundle.sh` → `db-tabula.icns` | Plate filling a 1024 canvas |
| `icon.ico` | `build.rs` → the Windows `.exe` resource | Plate, 16–256px |
| `icon-64.rgba` | `app_icon()` in `src/main.rs` | Plate, raw straight RGBA |
| `icon-mark-1024.png` | Master for the MSIX tiles in `../windows/assets/` | Mark only, transparent |

## Why the shapes differ

The three platforms disagree about who draws the background, and shipping one
file to all of them gets two of the three wrong:

- **macOS** applies no mask, so the squircle has to be part of the artwork —
  which is what `icon-1024.png` carries.
- **MSIX** paints `BackgroundColor="#0B0F19"` behind the *tile* itself (see
  `../windows/AppxManifest.xml.in`). A tile asset carrying its own plate would
  render as a square inside a square, so the tiles are mark-only on
  transparency.

  The taskbar is not a tile. It draws `Square44x44Logo` **unplated** — nothing
  is painted behind it — so a mark-only asset appears there as a bare mark,
  disagreeing with the plated icon the running window shows. Windows picks
  between two spellings of that asset, and both are generated:

  | file | drawn on | artwork |
  |---|---|---|
  | `Square44x44Logo.targetsize-N` | the manifest's `BackgroundColor` | mark only |
  | `Square44x44Logo.altform-unplated_targetsize-N` | whatever is behind it | the plated icon |

  at N = 16, 24, 32, 48, 256. Without the unplated form Windows falls back to
  the plated-context asset and draws it with no background, which is the
  mismatch these exist to prevent.
- **`.ico` and the runtime window icon** are drawn over whatever the shell puts
  behind them, so they keep the plate.

## How big the artwork sits on the canvas

Two ratios decide this, and both are set in the generator:

- `PLATE_INSET` (**0.98**) — how much of the canvas the plate covers. Every
  plated asset fills the canvas bar a hairline, which only exists so the
  squircle's anti-aliased edge is not clipped by the canvas.
- `MARK_ON_PLATE` (**0.83**) — how much of the plate's width the mark spans,
  rather than whatever ratio the master happens to draw (its own 0.73 left too
  much dead plate).

macOS is why `PLATE_INSET` is called out. Apple's template reserves a margin —
an 824px body in a 1024px canvas — because macOS masks nothing and that gutter
is where a Dock icon's shadow goes. We do not draw a shadow, so honouring the
grid only bought 100px of empty pixels a side; combined with the master's own
slack it put a fifth of the canvas between the edge and the first ink, and the
Dock icon read as floating inside a frame too big for it.

So the plate fills the canvas on macOS too. The trade is that the icon sits
fractionally larger than a strictly conformant neighbour in the Dock. If a
shadow is wanted later it has to be painted into the artwork — not bought back
by shrinking the plate and reintroducing the margin.

`icon-64.rgba` is a raw pixel buffer rather than a PNG because
`iced::window::icon::from_rgba` takes straight RGBA directly — decoding a PNG
would mean adding an image codec to the dependency graph for a single 64px
asset.
