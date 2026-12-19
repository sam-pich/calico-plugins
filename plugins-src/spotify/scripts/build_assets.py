#!/usr/bin/env python3
"""Zero-dependency calm E-Ink PNG asset generator for calico.spotify v0.2.0.

Uses Python stdlib only (math, struct, zlib) — no PIL or numpy required.
Emits crisp, minimal, 2x-supersampled 8-bit GrayscaleAlpha PNGs snapped to
Calico E-Ink levels. Zero stipple noise, zero concentric groove moire.
"""
import math
import struct
import zlib
from pathlib import Path

OUT_DIR = Path(__file__).resolve().parent.parent / "assets"

EINK_LEVELS = (0, 34, 68, 102, 119, 136, 170, 204, 221, 238, 255)

INK = 0
DARK = 34
MID = 102
MUTED = 119
LIGHT = 204
SOFT = 221
PAPER = 255


def quantize(v: float) -> int:
    iv = int(round(max(0.0, min(255.0, v))))
    return min(EINK_LEVELS, key=lambda c: abs(c - iv))


def encode_png_ga(width: int, height: int, pixels: bytearray) -> bytes:
    """Encode packed [gray, alpha, ...] bytes as an 8-bit GrayscaleAlpha PNG."""
    stride = width * 2
    assert len(pixels) == stride * height
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        row_start = y * stride
        raw.extend(pixels[row_start : row_start + stride])

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 4, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


class Surface:
    """Simple binary-mask surface designed for 2x supersampled downsampling."""

    def __init__(self, w: int, h: int) -> None:
        self.w = w
        self.h = h
        self.buf = bytearray(w * h * 2)  # (gray, alpha)

    def set(self, x: int, y: int, gray: int, alpha: int = 255) -> None:
        if 0 <= x < self.w and 0 <= y < self.h:
            idx = (y * self.w + x) * 2
            self.buf[idx] = gray
            self.buf[idx + 1] = alpha

    def erase(self, x: int, y: int) -> None:
        if 0 <= x < self.w and 0 <= y < self.h:
            self.buf[(y * self.w + x) * 2 + 1] = 0

    def fill_circle(self, cx: float, cy: float, r: float, gray: int) -> None:
        x0 = max(0, int(math.floor(cx - r - 1)))
        x1 = min(self.w - 1, int(math.ceil(cx + r + 1)))
        y0 = max(0, int(math.floor(cy - r - 1)))
        y1 = min(self.h - 1, int(math.ceil(cy + r + 1)))
        for y in range(y0, y1 + 1):
            dy = y + 0.5 - cy
            for x in range(x0, x1 + 1):
                if math.hypot(x + 0.5 - cx, dy) <= r:
                    self.set(x, y, gray, 255)

    def stroke_circle(self, cx: float, cy: float, r: float, thick: float, gray: int) -> None:
        half = thick * 0.5
        x0 = max(0, int(math.floor(cx - r - half - 1)))
        x1 = min(self.w - 1, int(math.ceil(cx + r + half + 1)))
        y0 = max(0, int(math.floor(cy - r - half - 1)))
        y1 = min(self.h - 1, int(math.ceil(cy + r + half + 1)))
        for y in range(y0, y1 + 1):
            dy = y + 0.5 - cy
            for x in range(x0, x1 + 1):
                if abs(math.hypot(x + 0.5 - cx, dy) - r) <= half:
                    self.set(x, y, gray, 255)

    def stroke_arc(
        self, cx: float, cy: float, r: float, thick: float, deg0: float, deg1: float, gray: int
    ) -> None:
        half = thick * 0.5
        a0 = math.radians(deg0)
        a1 = math.radians(deg1)
        steps = max(24, int(abs(deg1 - deg0) * r * 0.08))
        px = cx + math.cos(a0) * r
        py = cy + math.sin(a0) * r
        for i in range(1, steps + 1):
            t = i / steps
            a = a0 + (a1 - a0) * t
            nx = cx + math.cos(a) * r
            ny = cy + math.sin(a) * r
            self.draw_capsule(px, py, nx, ny, thick, gray)
            px, py = nx, ny

    def fill_round_rect(self, x: float, y: float, w: float, h: float, rad: float, gray: int) -> None:
        rad = min(rad, w * 0.5, h * 0.5)
        x0 = max(0, int(math.floor(x)))
        x1 = min(self.w - 1, int(math.ceil(x + w)))
        y0 = max(0, int(math.floor(y)))
        y1 = min(self.h - 1, int(math.ceil(y + h)))
        for py in range(y0, y1 + 1):
            cy = py + 0.5
            ny = max(y + rad, min(y + h - rad, cy))
            for px in range(x0, x1 + 1):
                cx = px + 0.5
                nx = max(x + rad, min(x + w - rad, cx))
                if (cx - nx) ** 2 + (cy - ny) ** 2 <= rad * rad:
                    self.set(px, py, gray, 255)

    def stroke_round_rect(
        self, x: float, y: float, w: float, h: float, rad: float, thick: float, gray: int
    ) -> None:
        rad = min(rad, w * 0.5, h * 0.5)
        half = thick * 0.5
        x0 = max(0, int(math.floor(x - half)))
        x1 = min(self.w - 1, int(math.ceil(x + w + half)))
        y0 = max(0, int(math.floor(y - half)))
        y1 = min(self.h - 1, int(math.ceil(y + h + half)))
        for py in range(y0, y1 + 1):
            cy = py + 0.5
            for px in range(x0, x1 + 1):
                cx = px + 0.5
                qx = abs(cx - (x + w * 0.5)) - (w * 0.5 - rad)
                qy = abs(cy - (y + h * 0.5)) - (h * 0.5 - rad)
                sdf = math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - rad
                if abs(sdf) <= half:
                    self.set(px, py, gray, 255)

    def draw_capsule(
        self, x0: float, y0: float, x1: float, y1: float, thick: float, gray: int
    ) -> None:
        r = thick * 0.5
        dx = x1 - x0
        dy = y1 - y0
        l2 = dx * dx + dy * dy
        bx0 = max(0, int(math.floor(min(x0, x1) - r - 1)))
        bx1 = min(self.w - 1, int(math.ceil(max(x0, x1) + r + 1)))
        by0 = max(0, int(math.floor(min(y0, y1) - r - 1)))
        by1 = min(self.h - 1, int(math.ceil(max(y0, y1) + r + 1)))
        for py in range(by0, by1 + 1):
            cy = py + 0.5
            for px in range(bx0, bx1 + 1):
                cx = px + 0.5
                if l2 <= 1e-6:
                    d = math.hypot(cx - x0, cy - y0)
                else:
                    t = max(0.0, min(1.0, ((cx - x0) * dx + (cy - y0) * dy) / l2))
                    d = math.hypot(cx - (x0 + t * dx), cy - (y0 + t * dy))
                if d <= r:
                    self.set(px, py, gray, 255)

    def fill_poly(self, pts: list[tuple[float, float]], gray: int) -> None:
        xs = [p[0] for p in pts]
        ys = [p[1] for p in pts]
        x0 = max(0, int(math.floor(min(xs))))
        x1 = min(self.w - 1, int(math.ceil(max(xs))))
        y0 = max(0, int(math.floor(min(ys))))
        y1 = min(self.h - 1, int(math.ceil(max(ys))))
        n = len(pts)
        for py in range(y0, y1 + 1):
            cy = py + 0.5
            for px in range(x0, x1 + 1):
                cx = px + 0.5
                inside = False
                j = n - 1
                for i in range(n):
                    xi, yi = pts[i]
                    xj, yj = pts[j]
                    if ((yi > cy) != (yj > cy)) and (
                        cx < (xj - xi) * (cy - yi) / (yj - yi + 1e-12) + xi
                    ):
                        inside = not inside
                    j = i
                if inside:
                    self.set(px, py, gray, 255)

    def downsample_2x(self) -> "Surface":
        """Downsample 2x2 box-filter onto exact crisp E-Ink alpha coverage."""
        assert self.w % 2 == 0 and self.h % 2 == 0
        out = Surface(self.w // 2, self.h // 2)
        for y in range(out.h):
            for x in range(out.w):
                a_sum = 0.0
                g_sum = 0.0
                for sy in (2 * y, 2 * y + 1):
                    for sx in (2 * x, 2 * x + 1):
                        idx = (sy * self.w + sx) * 2
                        a = self.buf[idx + 1]
                        if a > 0:
                            a_sum += a
                            g_sum += self.buf[idx] * a
                if a_sum > 0.0:
                    cov = a_sum / 4.0
                    # Crisp binary cutoff avoids muddy fringe with Calico's 1-bit alpha blit.
                    if cov >= 128.0:
                        out.set(x, y, quantize(g_sum / a_sum), 255)
        return out

    def blit_from(self, src: "Surface", dx: int, dy: int) -> None:
        for y in range(src.h):
            ty = dy + y
            if not (0 <= ty < self.h):
                continue
            for x in range(src.w):
                tx = dx + x
                if not (0 <= tx < self.w):
                    continue
                si = (y * src.w + x) * 2
                if src.buf[si + 1] > 0:
                    self.set(tx, ty, src.buf[si], src.buf[si + 1])

    def save(self, path: Path) -> None:
        data = encode_png_ga(self.w, self.h, self.buf)
        path.write_bytes(data)
        print(f"  {path.name:18s} {self.w:4d}x{self.h:<4d} {len(data):7d} bytes")


# ---------------- Minimal Clean Podcast Emblem (2x supersampled -> 240x240) ----------------


def build_podcast_icon() -> None:
    """Clean minimalist Braun condenser mic emblem with zero stipple noise."""
    s = Surface(480, 480)
    cx, cy = 240.0, 200.0
    # Capsule body
    s.fill_round_rect(180, 76, 120, 204, 60, INK)
    # Clean horizontal white grille slots
    for gy in (122, 148, 174):
        s.draw_capsule(208, gy, 272, gy, 10, PAPER)
    # Minimal U-yoke
    s.stroke_arc(cx, cy + 28, 96, 16, 0, 180, INK)
    s.draw_capsule(cx - 96, cy - 10, cx - 96, cy + 28, 16, INK)
    s.draw_capsule(cx + 96, cy - 10, cx + 96, cy + 28, 16, INK)
    # Stem & base
    s.draw_capsule(cx, cy + 124, cx, cy + 204, 16, INK)
    s.draw_capsule(cx - 64, cy + 206, cx + 64, cy + 206, 18, INK)
    s.downsample_2x().save(OUT_DIR / "podcast.png")


# ---------------- Crisp 2x-Supersampled Bold Icons (96x96 -> 48x48) ----------------


def draw_icon_prev(s: Surface, fg: int) -> None:
    s.fill_round_rect(22, 24, 12, 48, 3, fg)
    s.fill_poly([(74, 24), (74, 72), (38, 48)], fg)


def draw_icon_next(s: Surface, fg: int) -> None:
    s.fill_poly([(22, 24), (22, 72), (58, 48)], fg)
    s.fill_round_rect(62, 24, 12, 48, 3, fg)


def draw_icon_rw15(s: Surface, fg: int) -> None:
    s.fill_poly([(48, 28), (48, 68), (18, 48)], fg)
    s.fill_poly([(78, 28), (78, 68), (48, 48)], fg)


def draw_icon_ff15(s: Surface, fg: int) -> None:
    s.fill_poly([(18, 28), (18, 68), (48, 48)], fg)
    s.fill_poly([(48, 28), (48, 68), (78, 48)], fg)


def draw_icon_play(s: Surface, fg: int) -> None:
    s.fill_poly([(28, 20), (28, 76), (78, 48)], fg)


def draw_icon_pause(s: Surface, fg: int) -> None:
    s.fill_round_rect(24, 20, 18, 56, 4, fg)
    s.fill_round_rect(54, 20, 18, 56, 4, fg)


def draw_icon_heart(s: Surface, fg: int, filled: bool) -> None:
    for y in range(16, 84):
        cy = y + 0.5
        for x in range(12, 84):
            cx = x + 0.5
            nx = (cx - 48.0) / 28.0
            ny = (44.0 - cy) / 26.0 + 0.25
            val = (nx * nx + ny * ny - 1.0) ** 3 - nx * nx * (ny ** 3)
            if filled:
                if val <= 0.0:
                    s.set(x, y, fg, 255)
            elif -0.58 <= val <= 0.06:
                s.set(x, y, fg, 255)


def draw_icon_shuffle(s: Surface, fg: int) -> None:
    s.draw_capsule(18, 30, 36, 30, 8, fg)
    s.draw_capsule(36, 30, 58, 66, 8, fg)
    s.draw_capsule(58, 66, 74, 66, 8, fg)
    s.draw_capsule(18, 66, 36, 66, 8, fg)
    s.draw_capsule(36, 66, 58, 30, 8, fg)
    s.draw_capsule(58, 30, 74, 30, 8, fg)
    s.fill_poly([(66, 18), (82, 30), (66, 42)], fg)
    s.fill_poly([(66, 54), (82, 66), (66, 78)], fg)


def draw_icon_repeat(s: Surface, fg: int, one: bool) -> None:
    s.draw_capsule(24, 32, 66, 32, 8, fg)
    s.draw_capsule(20, 36, 20, 48, 8, fg)
    s.fill_poly([(62, 20), (78, 32), (62, 44)], fg)
    s.draw_capsule(30, 64, 72, 64, 8, fg)
    s.draw_capsule(76, 48, 76, 60, 8, fg)
    s.fill_poly([(34, 52), (18, 64), (34, 76)], fg)
    if one:
        s.draw_capsule(48, 40, 48, 56, 7, fg)


def draw_icon_volume(s: Surface, fg: int, muted: bool) -> None:
    s.fill_round_rect(16, 38, 16, 20, 3, fg)
    s.fill_poly([(30, 38), (48, 22), (48, 74), (30, 58)], fg)
    if muted:
        s.draw_capsule(58, 36, 78, 60, 8, fg)
        s.draw_capsule(78, 36, 58, 60, 8, fg)
    else:
        s.stroke_arc(50, 48, 16, 7, -42, 42, fg)
        s.stroke_arc(50, 48, 28, 7, -44, 44, fg)


def draw_icon_moon(s: Surface, fg: int) -> None:
    for y in range(16, 80):
        for x in range(16, 80):
            cx, cy = x + 0.5, y + 0.5
            if math.hypot(cx - 48.0, cy - 48.0) <= 27.0 and math.hypot(cx - 60.0, cy - 40.0) >= 21.0:
                s.set(x, y, fg, 255)


def draw_icon_search(s: Surface, fg: int) -> None:
    s.stroke_circle(42, 42, 21, 8, fg)
    s.draw_capsule(58, 58, 78, 78, 9, fg)


def draw_icon_queue(s: Surface, fg: int) -> None:
    for y in (28, 48, 68):
        s.draw_capsule(20, y, 64 if y == 28 else 76, y, 8, fg)
    s.fill_poly([(66, 20), (82, 28), (66, 36)], fg)


def draw_icon_vinyl_mini(s: Surface, fg: int) -> None:
    s.stroke_circle(48, 48, 28, 8, fg)
    s.fill_circle(48, 48, 9, fg)


def draw_icon_library(s: Surface, fg: int) -> None:
    s.fill_round_rect(20, 24, 12, 48, 3, fg)
    s.fill_round_rect(40, 20, 12, 52, 3, fg)
    s.draw_capsule(62, 28, 74, 70, 10, fg)
    s.draw_capsule(16, 78, 80, 78, 7, fg)


def draw_icon_lyrics(s: Surface, fg: int) -> None:
    s.stroke_round_rect(18, 20, 60, 56, 8, 7, fg)
    s.draw_capsule(32, 36, 64, 36, 7, fg)
    s.draw_capsule(32, 48, 64, 48, 7, fg)
    s.draw_capsule(32, 60, 52, 60, 7, fg)


def draw_icon_devices(s: Surface, fg: int) -> None:
    s.stroke_round_rect(24, 18, 48, 60, 8, 7, fg)
    s.stroke_circle(48, 55, 13, 6.5, fg)
    s.fill_circle(48, 55, 4.5, fg)
    s.fill_circle(48, 32, 5.5, fg)


def draw_icon_setup(s: Surface, fg: int) -> None:
    for y, kx in ((28, 36), (48, 60), (68, 42)):
        s.draw_capsule(20, y, 76, y, 6.5, fg)
        s.fill_circle(kx, y, 10.5, fg)


def draw_icon_sync(s: Surface, fg: int) -> None:
    s.stroke_arc(48, 48, 24, 7.5, 205, 345, fg)
    s.fill_poly([(62, 24), (80, 42), (56, 42)], fg)
    s.stroke_arc(48, 48, 24, 7.5, 25, 165, fg)
    s.fill_poly([(34, 72), (16, 54), (40, 54)], fg)


def make_sheet(drawers: list, fg: int, name: str) -> None:
    sz = 48
    sheet = Surface(sz * len(drawers), sz)
    for i, fn in enumerate(drawers):
        hi = Surface(sz * 2, sz * 2)
        fn(hi, fg)
        sheet.blit_from(hi.downsample_2x(), i * sz, 0)
    sheet.save(OUT_DIR / name)


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    # Remove retired scratchy assets if present
    for old in ("vinyl.png", "tonearm.png", "eq_bars.png"):
        p = OUT_DIR / old
        if p.exists():
            p.unlink()
            print(f"  removed {old}")

    print("Generating calm 2x-supersampled E-Ink assets for calico.spotify v0.2.0:")
    build_podcast_icon()

    make_sheet(
        [
            draw_icon_prev,
            draw_icon_rw15,
            draw_icon_play,
            draw_icon_pause,
            draw_icon_ff15,
            draw_icon_next,
            lambda s, fg: draw_icon_heart(s, fg, False),
            lambda s, fg: draw_icon_heart(s, fg, True),
            draw_icon_shuffle,
            lambda s, fg: draw_icon_repeat(s, fg, False),
            lambda s, fg: draw_icon_repeat(s, fg, True),
            lambda s, fg: draw_icon_volume(s, fg, False),
            lambda s, fg: draw_icon_volume(s, fg, True),
            draw_icon_moon,
            draw_icon_search,
            draw_icon_queue,
        ],
        INK,
        "icons.png",
    )

    make_sheet(
        [
            draw_icon_vinyl_mini,
            draw_icon_library,
            draw_icon_search,
            draw_icon_lyrics,
            draw_icon_queue,
            draw_icon_devices,
            draw_icon_setup,
            draw_icon_sync,
        ],
        INK,
        "icons_nav.png",
    )

    make_sheet(
        [
            draw_icon_play,
            draw_icon_pause,
            draw_icon_vinyl_mini,
            draw_icon_library,
            draw_icon_search,
            draw_icon_lyrics,
            draw_icon_queue,
            draw_icon_devices,
        ],
        PAPER,
        "icons_light.png",
    )


if __name__ == "__main__":
    main()
