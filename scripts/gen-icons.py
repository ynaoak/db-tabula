#!/usr/bin/env python3
"""Regenerate every derived icon asset from the single brand master.

    python3 scripts/gen-icons.py [--check]

The master is `brand/app-icon.png`: a 1254px square, fully opaque, carrying
the Signal Blue mark on a near-black rounded plate whose corners are painted
pure black rather than left transparent. Nothing downstream can use that file
as-is, so this script does not merely resize it — it *rebuilds* the artwork:

  * The plate and the mark are separated into two independent coverage masks
    (the mark keys cleanly off the green channel, the plate off luminance),
    which recovers real anti-aliased alpha and drops the black surround.
  * Both are recoloured to the exact brand tokens. The master's mark is
    #0997E9 and its plate #080C17 — a hair off the #0EA5E9 / #0B0F19 the rest
    of the product uses. Keying and refilling snaps them onto the tokens.
  * Each platform then gets the composition *it* requires, which is the part
    a plain resize cannot do: macOS wants the plate alone on a 1024 canvas,
    MSIX wants the mark with no plate at all, and the SVG wants outlines
    rather than pixels.

Resampling is an exact box filter via a summed-area table, so the 16px
favicon is as clean as the 1024px master. Pure stdlib — no ImageMagick, no
Pillow — so it runs on a bare checkout and in CI.

`--check` regenerates into a temp dir and diffs against the committed assets,
failing if they differ. That is what CI runs to catch an edited master that
was never re-exported.
"""

from __future__ import annotations

import argparse
import filecmp
import math
import struct
import sys
import tempfile
import zlib
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
MASTER = REPO / "brand" / "app-icon.png"

# Brand tokens. The single accent and the plate it sits on; see DESIGN.md.
BRAND = (0x0E, 0xA5, 0xE9)
NAVY = (0x0B, 0x0F, 0x19)

# Keying thresholds, in master units. The master is strongly bimodal — the
# mark's green channel sits at ~151 and the plate's at ~12 — so these ramps
# only ever straddle genuinely anti-aliased edge pixels.
MARK_LO, MARK_HI = 40.0, 120.0  # green channel
PLATE_LO, PLATE_HI = 3.0, 20.0  # r+g+b, separating the plate from the black corners


# ── PNG ────────────────────────────────────────────────────────────────────


def png_read(path: Path) -> tuple[int, int, bytearray]:
    """Decode a non-interlaced 8-bit PNG to straight RGBA."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path}: not a PNG")
    pos, idat, pal, trns = 8, bytearray(), None, None
    width = height = colour = None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or interlace:
                raise ValueError(f"{path}: need a non-interlaced 8-bit PNG")
        elif kind == b"IDAT":
            idat += body
        elif kind == b"PLTE":
            pal = body
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IEND":
            break
        pos += 12 + length

    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[colour]
    raw = zlib.decompress(bytes(idat))
    stride = width * channels
    rows = bytearray(height * stride)
    prev = bytearray(stride)
    p = 0
    for y in range(height):
        f = raw[p]
        p += 1
        line = bytearray(raw[p : p + stride])
        p += stride
        bpp = channels
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 0xFF
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif f == 3:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                c = prev[i - bpp] if i >= bpp else 0
                b = prev[i]
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xFF
        rows[y * stride : (y + 1) * stride] = line
        prev = line

    px = bytearray(width * height * 4)
    for i in range(width * height):
        s = rows[i * channels : (i + 1) * channels]
        o = i * 4
        if colour == 6:
            px[o : o + 4] = s
        elif colour == 2:
            px[o : o + 3] = s
            px[o + 3] = 255
        elif colour == 0:
            px[o : o + 3] = bytes(s * 3)
            px[o + 3] = 255
        elif colour == 4:
            px[o : o + 3] = bytes([s[0]] * 3)
            px[o + 3] = s[1]
        else:
            j = s[0]
            px[o : o + 3] = pal[j * 3 : j * 3 + 3]
            px[o + 3] = trns[j] if trns and j < len(trns) else 255
    return width, height, px


def png_bytes(width: int, height: int, px: bytearray) -> bytes:
    """Encode straight RGBA as a PNG, filtering each row for a smaller file."""
    stride = width * 4
    raw = bytearray()
    prev = bytearray(stride)
    for y in range(height):
        line = px[y * stride : (y + 1) * stride]
        # Try each filter and keep whichever has the lowest absolute sum, the
        # heuristic the PNG spec itself recommends.
        best, best_cost = None, None
        for f in range(5):
            cand = bytearray(stride)
            for i in range(stride):
                a = line[i - 4] if i >= 4 else 0
                b = prev[i]
                c = prev[i - 4] if i >= 4 else 0
                if f == 0:
                    v = line[i]
                elif f == 1:
                    v = line[i] - a
                elif f == 2:
                    v = line[i] - b
                elif f == 3:
                    v = line[i] - ((a + b) >> 1)
                else:
                    pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                    pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                    v = line[i] - pr
                cand[i] = v & 0xFF
            cost = sum(v if v < 128 else 256 - v for v in cand)
            if best_cost is None or cost < best_cost:
                best, best_cost, best_f = cand, cost, f
        raw.append(best_f)
        raw += best
        prev = line

    def chunk(kind: bytes, body: bytes) -> bytes:
        c = kind + body
        return struct.pack(">I", len(body)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


# ── coverage masks + exact box resampling ──────────────────────────────────


class Mask:
    """A greyscale coverage map with O(1) exact box-average sampling.

    The summed-area table makes every downscale a true area average
    regardless of ratio, which is what keeps the 16px favicon legible: a
    naive nearest/bilinear sample of a 1254px master at that ratio throws
    away almost every source pixel and the mark disintegrates.
    """

    def __init__(self, width: int, height: int, values: list[float]):
        self.w, self.h, self.v = width, height, values
        # sat[(y+1)*(w+1) + (x+1)] = sum of values over [0,x] x [0,y]
        sat = [0.0] * ((width + 1) * (height + 1))
        for y in range(height):
            run = 0.0
            base, above, cur = y * width, y * (width + 1), (y + 1) * (width + 1)
            for x in range(width):
                run += values[base + x]
                sat[cur + x + 1] = sat[above + x + 1] + run
        self.sat = sat

    def _box(self, x0: float, y0: float, x1: float, y1: float) -> float:
        """Average coverage over the source rectangle [x0,x1) x [y0,y1)."""
        x0, y0 = max(0.0, x0), max(0.0, y0)
        x1, y1 = min(float(self.w), x1), min(float(self.h), y1)
        if x1 <= x0 or y1 <= y0:
            return 0.0
        # Whole-pixel core via the SAT, then bilinear-weighted edges. Rounding
        # to pixel bounds is enough here because every target is a downscale
        # of at least ~1.2x, so each box spans more than one source pixel.
        ix0, iy0 = int(math.floor(x0)), int(math.floor(y0))
        ix1, iy1 = int(math.ceil(x1)), int(math.ceil(y1))
        w1 = self.w + 1
        total = (
            self.sat[iy1 * w1 + ix1]
            - self.sat[iy0 * w1 + ix1]
            - self.sat[iy1 * w1 + ix0]
            + self.sat[iy0 * w1 + ix0]
        )
        area = (ix1 - ix0) * (iy1 - iy0)
        return total / area if area else 0.0

    def sample(self, size: int, scale: float, cx: float, cy: float) -> list[float]:
        """Render into a `size` square: source scaled by `scale`, centred so
        that source point (cx, cy) lands at the canvas centre."""
        step = 1.0 / scale
        # Source coordinate of the target canvas's top-left corner.
        ox = cx - (size / 2.0) * step
        oy = cy - (size / 2.0) * step
        out = [0.0] * (size * size)
        for j in range(size):
            sy0 = oy + j * step
            sy1 = sy0 + step
            row = j * size
            for i in range(size):
                sx0 = ox + i * step
                out[row + i] = self._box(sx0, sy0, sx0 + step, sy1)
        return out


def load_masks() -> tuple[Mask, Mask, dict]:
    """Separate the master into plate and mark coverage, and measure both."""
    w, h, px = png_read(MASTER)
    mark, plate = [0.0] * (w * h), [0.0] * (w * h)
    for i in range(w * h):
        o = i * 4
        r, g, b = px[o], px[o + 1], px[o + 2]
        m = (g - MARK_LO) / (MARK_HI - MARK_LO)
        m = 0.0 if m < 0 else (1.0 if m > 1 else m)
        mark[i] = m
        p = (r + g + b - PLATE_LO) / (PLATE_HI - PLATE_LO)
        p = 0.0 if p < 0 else (1.0 if p > 1 else p)
        # The mark is inside the plate, so anywhere the mark is opaque the
        # plate must be too — otherwise keying the plate off luminance would
        # punch the (bright) mark straight out of it.
        plate[i] = max(p, m)

    xs = [x for x in range(w) if any(mark[y * w + x] > 0.5 for y in range(h))]
    ys = [y for y in range(h) if any(mark[y * w + x] > 0.5 for x in range(w))]
    geom = {
        "size": w,
        "mark_x0": xs[0], "mark_x1": xs[-1],
        "mark_y0": ys[0], "mark_y1": ys[-1],
    }
    geom["mark_cx"] = (xs[0] + xs[-1] + 1) / 2.0
    geom["mark_cy"] = (ys[0] + ys[-1] + 1) / 2.0
    geom["mark_span"] = max(xs[-1] - xs[0] + 1, ys[-1] - ys[0] + 1)
    return Mask(w, h, mark), Mask(w, h, plate), geom


def compose(size: int, plate_a: list[float] | None, mark_a: list[float]) -> bytearray:
    """Mark over plate, straight alpha, recoloured to the brand tokens."""
    out = bytearray(size * size * 4)
    for i in range(size * size):
        ma = mark_a[i]
        pa = plate_a[i] if plate_a else 0.0
        a = ma + pa * (1.0 - ma)
        o = i * 4
        if a <= 0.0:
            continue
        for c in range(3):
            v = (BRAND[c] * ma + NAVY[c] * pa * (1.0 - ma)) / a
            out[o + c] = max(0, min(255, int(round(v))))
        out[o + 3] = max(0, min(255, int(round(a * 255.0))))
    return out


# ── platform compositions ──────────────────────────────────────────────────


def render_plated(size: int, marks: Mask, plates: Mask, geom: dict, inset: float) -> bytearray:
    """The full icon: mark on its plate. `inset` is the fraction of the
    canvas the plate occupies (1.0 = full bleed).

    The mark is scaled to [`MARK_ON_PLATE`] of the plate rather than to
    whatever ratio the master happens to draw, and about the same centre, so
    growing it changes the size without moving the artwork."""
    c = geom["size"] / 2.0
    plate_scale = size * inset / geom["size"]
    mark_scale = size * inset * MARK_ON_PLATE / geom["mark_span"]
    return compose(
        size,
        plates.sample(size, plate_scale, c, c),
        marks.sample(size, mark_scale, c, c),
    )


def render_mark(size: int, marks: Mask, geom: dict, coverage: float) -> bytearray:
    """The bare mark on transparency, spanning `coverage` of the canvas."""
    scale = size * coverage / geom["mark_span"]
    return compose(size, None, marks.sample(size, scale, geom["mark_cx"], geom["mark_cy"]))


# ── ICO ────────────────────────────────────────────────────────────────────


def ico_bytes(images: list[tuple[int, bytearray]]) -> bytes:
    """Pack RGBA images into a .ico.

    Sizes up to 64 go in as classic BGRA DIBs and 128/256 as PNG. That split
    is what Windows itself expects: PNG entries are only understood from
    Vista onwards, while a 256px DIB would add a quarter-megabyte to the
    executable for no gain.
    """
    entries, blobs = [], []
    for size, px in images:
        if size <= 64:
            header = struct.pack(
                "<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, size * size * 4, 0, 0, 0, 0
            )
            body = bytearray()
            for y in range(size - 1, -1, -1):  # DIBs are bottom-up
                for x in range(size):
                    o = (y * size + x) * 4
                    body += bytes((px[o + 2], px[o + 1], px[o], px[o + 3]))
            # 1bpp AND mask: unused for 32-bit icons but structurally required.
            mask_stride = ((size + 31) // 32) * 4
            body += bytes(mask_stride * size)
            blob = header + bytes(body)
        else:
            blob = png_bytes(size, size, px)
        entries.append((size, len(blob)))
        blobs.append(blob)

    out = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    for size, length in entries:
        dim = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, length, offset)
        offset += length
    return out + b"".join(blobs)


# ── SVG outlines ───────────────────────────────────────────────────────────


def trace(values: list[float], w: int, h: int) -> list[list[tuple[int, int]]]:
    """Outline every blob in a coverage map (Moore boundary following)."""
    solid = [v >= 0.5 for v in values]
    seen = bytearray(w * h)
    blobs = []
    for y0 in range(h):
        for x0 in range(w):
            if not solid[y0 * w + x0] or seen[y0 * w + x0]:
                continue
            stack, cells = [(x0, y0)], []
            seen[y0 * w + x0] = 1
            while stack:
                x, y = stack.pop()
                cells.append((x, y))
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < w and 0 <= ny < h and solid[ny * w + nx] and not seen[ny * w + nx]:
                        seen[ny * w + nx] = 1
                        stack.append((nx, ny))
            if len(cells) > w * h // 500:
                blobs.append(cells)
    blobs.sort(key=len, reverse=True)

    nbr = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)]
    contours = []
    for cells in blobs:
        members = set(cells)
        start = min(cells, key=lambda p: (p[1], p[0]))
        contour, cur, back = [start], start, 4
        while True:
            for k in range(8):
                d = (back + 1 + k) % 8
                nxt = (cur[0] + nbr[d][0], cur[1] + nbr[d][1])
                if nxt in members:
                    back, cur = (d + 5) % 8, nxt
                    break
            else:
                break
            if cur == start:
                break
            contour.append(cur)
        contours.append(contour)
    return contours


def simplify(points: list[tuple[int, int]], eps: float) -> list[tuple[int, int]]:
    """Douglas-Peucker, iterative so deep contours cannot blow the stack."""
    keep = [False] * len(points)
    keep[0] = keep[-1] = True
    todo = [(0, len(points) - 1)]
    while todo:
        lo, hi = todo.pop()
        if hi <= lo + 1:
            continue
        ax, ay = points[lo]
        bx, by = points[hi]
        dx, dy = bx - ax, by - ay
        norm = math.hypot(dx, dy)
        worst, wi = -1.0, lo
        for i in range(lo + 1, hi):
            cx, cy = points[i]
            d = (
                abs(dx * (ay - cy) - (ax - cx) * dy) / norm
                if norm > 0
                else math.hypot(cx - ax, cy - ay)
            )
            if d > worst:
                worst, wi = d, i
        if worst > eps:
            keep[wi] = True
            todo.append((lo, wi))
            todo.append((wi, hi))
    return [p for p, k in zip(points, keep) if k]


def outline_paths(mask: Mask, geom: dict, span: float, cx: float, cy: float, eps: float) -> list[str]:
    """Trace `mask` into SVG path data on a 0..1024 viewBox, where `span`
    source units map to the full 1024 and (cx, cy) is the centre."""
    contours = trace(mask.v, mask.w, mask.h)
    paths = []
    for contour in contours:
        pts = simplify(contour, eps)
        if len(pts) > 2 and pts[0] == pts[-1]:
            pts = pts[:-1]
        coords = []
        for x, y in pts:
            u = (x + 0.5 - cx) / span * 1024 + 512
            v = (y + 0.5 - cy) / span * 1024 + 512
            coords.append(f"{u:.1f} {v:.1f}")
        paths.append("M" + "L".join(coords) + "Z")
    return paths


# ── outputs ────────────────────────────────────────────────────────────────

# How much of the plate's width the mark spans.
#
# This exists because the master draws the mark at only 0.73 of the plate,
# leaving 113px of dead plate on a 1024 canvas before any ink. Pinning the
# mark to a fraction of the plate fixes it at the source, for every plated
# asset rather than only one platform, so the Windows `.exe` icon and the
# favicon do not drift into looking different from the Dock icon.
MARK_ON_PLATE = 0.83

# MSIX paints BackgroundColor="#0B0F19" behind the tile itself, so the tile
# assets carry the mark alone. 0.70 leaves the 15%-a-side safe area Microsoft
# asks for.
TILE_COVERAGE = 0.70

# How much of the canvas the plate occupies, for every plated asset. A
# hairline short of full bleed keeps the squircle's antialiased edge from
# being clipped by the canvas.
#
# macOS is why this is one number rather than two. Apple's template reserves
# a margin — an 824px body in a 1024px canvas — because macOS applies no mask
# and the gutter is where a Dock icon's shadow would go. We do not draw that
# shadow, so honouring the grid only bought 100px of empty pixels a side, and
# the Dock icon read as floating inside a frame that was too big for it. The
# plate fills the canvas instead; the icon sits fractionally larger than a
# strictly conformant neighbour, which is the trade. If a Dock shadow is
# wanted later it has to be painted into the artwork, not reclaimed by
# shrinking the plate again.
PLATE_INSET = 0.98


def outputs(marks: Mask, plates: Mask, geom: dict) -> dict[str, bytes]:
    files: dict[str, bytes] = {}

    def plated(size, inset=PLATE_INSET):
        return render_plated(size, marks, plates, geom, inset)

    # ── desktop ───────────────────────────────────────────────────────────
    # The macOS master. scripts/macos-bundle.sh downscales the .iconset from
    # this, so it is the file that decides Retina and App Store quality.
    files["apps/desktop/assets/icon-1024.png"] = png_bytes(
        1024, 1024, plated(1024)
    )
    # The Windows/MSIX master: mark only, no plate.
    files["apps/desktop/assets/icon-mark-1024.png"] = png_bytes(
        1024, 1024, render_mark(1024, marks, geom, TILE_COVERAGE)
    )
    files["apps/desktop/assets/icon.ico"] = ico_bytes(
        [(s, plated(s)) for s in (16, 24, 32, 48, 64, 128, 256)]
    )
    # Raw RGBA for the runtime window icon: iced's `window::icon::from_rgba`
    # takes exactly this, which spares the GUI an image-decoding dependency
    # for one 64px asset. 64px covers HiDPI title bars and Linux docks.
    files["apps/desktop/assets/icon-64.rgba"] = bytes(plated(64))

    for name, size in (
        ("Square150x150Logo", 150),
        ("Square44x44Logo", 44),
        ("StoreLogo", 50),
    ):
        files[f"apps/desktop/windows/assets/{name}.png"] = png_bytes(
            size, size, render_mark(size, marks, geom, TILE_COVERAGE)
        )

    # Taskbar, Start list, Alt-Tab and the pinned entry all resolve
    # `Square44x44Logo` through the `targetsize-*` naming convention rather
    # than scaling the 44px asset, and Windows picks between two forms:
    #
    #   targetsize-N                  drawn on the manifest's BackgroundColor
    #   altform-unplated_targetsize-N drawn on whatever is behind it
    #
    # The taskbar uses the *unplated* form. With none supplied it falls back to
    # the plated-context asset and draws it with no background — so a mark-only
    # file, which is right for a tile, renders in the taskbar as a bare mark
    # floating on the taskbar itself. That is the icon that used to disagree
    # with the running window's, which comes from the plated `icon-64.rgba`.
    #
    # So: the plated form for unplated surfaces, the mark for surfaces that
    # paint the plate themselves. Both spellings, at every size Windows asks
    # for, because the fallback between them is what caused the mismatch.
    for size in (16, 24, 32, 48, 256):
        base = f"apps/desktop/windows/assets/Square44x44Logo"
        files[f"{base}.targetsize-{size}.png"] = png_bytes(
            size, size, render_mark(size, marks, geom, TILE_COVERAGE)
        )
        files[f"{base}.altform-unplated_targetsize-{size}.png"] = png_bytes(
            size, size, plated(size)
        )

    # ── web ───────────────────────────────────────────────────────────────
    # index.html asks for an SVG favicon; tracing the outlines keeps it sharp
    # at any tab or PWA size instead of pinning it to one raster resolution.
    half = geom["size"] / 2.0
    plate_paths = outline_paths(
        plates, geom, geom["size"] / PLATE_INSET, half, half, eps=1.0
    )
    # Same MARK_ON_PLATE ratio the raster path uses, expressed as the span
    # that maps onto the viewBox, and about the same centre — otherwise the
    # SVG favicon would carry the old proportions and disagree with the PNGs
    # sitting next to it in `public/`.
    mark_paths = outline_paths(
        marks,
        geom,
        geom["mark_span"] / (PLATE_INSET * MARK_ON_PLATE),
        half,
        half,
        eps=1.2,
    )
    svg = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" role="img" aria-label="db-tabula">',
        f'<path fill="#{NAVY[0]:02X}{NAVY[1]:02X}{NAVY[2]:02X}" d="{plate_paths[0]}"/>',
    ]
    for d in mark_paths:
        svg.append(f'<path fill="#{BRAND[0]:02X}{BRAND[1]:02X}{BRAND[2]:02X}" d="{d}"/>')
    svg.append("</svg>")
    files["apps/web/public/favicon.svg"] = ("\n".join(svg) + "\n").encode()

    # Safari's pinned/home-screen icon ignores SVG and composites onto white,
    # so it needs its own opaque raster.
    files["apps/web/public/apple-touch-icon.png"] = png_bytes(180, 180, plated(180, 1.0))
    # Fallback for browsers that skip the SVG, and the PWA/social size.
    files["apps/web/public/favicon-32.png"] = png_bytes(32, 32, plated(32))
    files["apps/web/public/icon-512.png"] = png_bytes(512, 512, plated(512))

    # The in-app <Logo> mark, on transparency and centred on its own bbox so
    # it can sit inline next to the wordmark.
    logo_paths = outline_paths(
        marks, geom, geom["mark_span"], geom["mark_cx"], geom["mark_cy"], eps=1.2
    )
    files["apps/web/src/components/logo-mark.ts"] = (
        "// Generated by scripts/gen-icons.py from brand/app-icon.png — do not edit by hand.\n"
        "/** Outlines of the db-tabula mark, on a 0 0 1024 1024 viewBox. */\n"
        "export const LOGO_MARK_PATHS = [\n"
        + "".join(f'  "{d}",\n' for d in logo_paths)
        + "] as const;\n"
    ).encode()

    return files


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--check",
        action="store_true",
        help="verify the committed assets match the master instead of rewriting them",
    )
    args = ap.parse_args()

    if not MASTER.exists():
        print(f"master artwork missing: {MASTER}", file=sys.stderr)
        return 1

    print(f"==> Reading {MASTER.relative_to(REPO)}")
    marks, plates, geom = load_masks()
    print(
        f"    master {geom['size']}px, mark {geom['mark_span']}px "
        f"at ({geom['mark_cx']:.1f}, {geom['mark_cy']:.1f})"
    )

    files = outputs(marks, plates, geom)

    if args.check:
        stale = []
        with tempfile.TemporaryDirectory() as tmp:
            for rel, blob in files.items():
                target = REPO / rel
                if not target.exists():
                    stale.append(f"{rel} (missing)")
                    continue
                probe = Path(tmp) / "probe"
                probe.write_bytes(blob)
                if not filecmp.cmp(probe, target, shallow=False):
                    stale.append(rel)
        if stale:
            print("\nThese assets do not match brand/app-icon.png:", file=sys.stderr)
            for s in stale:
                print(f"  {s}", file=sys.stderr)
            print("\nRun: python3 scripts/gen-icons.py", file=sys.stderr)
            return 1
        print(f"==> {len(files)} assets match the master")
        return 0

    for rel, blob in files.items():
        target = REPO / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(blob)
        print(f"    {rel}  ({len(blob):,} bytes)")
    print(f"==> Wrote {len(files)} assets")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
