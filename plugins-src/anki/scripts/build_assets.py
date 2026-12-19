#!/usr/bin/env python3
"""Zero-dependency PNG asset generator for the Calico Anki E-Ink plugin.

Outputs 8-bit GrayscaleAlpha (color type 4) PNGs quantized strictly to the
Calico 4-bit E-Ink grayscale palette. Requires only Python stdlib.
"""
import math
import struct
import zlib
from pathlib import Path

OUT_DIR = Path(__file__).resolve().parent.parent / "assets"

INK = 0
DARK = 34
MID = 102
MUTED = 119
RULE = 170
PARCHMENT = 238
PAPER = 255


def write_png_ga(path: Path, width: int, height: int, pixels: bytearray) -> None:
    """Write 8-bit GrayscaleAlpha PNG (2 bytes per pixel: gray, alpha)."""
    assert len(pixels) == width * height * 2

    def chunk(ctype: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(ctype + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + ctype + data + struct.pack(">I", crc)

    raw = bytearray()
    stride = width * 2
    for y in range(height):
        raw.append(0)  # filter type None
        raw.extend(pixels[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 4, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")
    path.write_bytes(png)


class CanvasGA:
    def __init__(self, w: int, h: int, bg_gray: int = PAPER, bg_alpha: int = 0) -> None:
        self.w = w
        self.h = h
        self.buf = bytearray(w * h * 2)
        for i in range(w * h):
            self.buf[i * 2] = bg_gray
            self.buf[i * 2 + 1] = bg_alpha

    def set_px(self, x: int, y: int, gray: int, alpha: int = 255) -> None:
        if 0 <= x < self.w and 0 <= y < self.h:
            idx = (y * self.w + x) * 2
            self.buf[idx] = gray
            self.buf[idx + 1] = alpha

    def fill_rect(self, x: int, y: int, w: int, h: int, gray: int, alpha: int = 255) -> None:
        for py in range(max(0, y), min(self.h, y + h)):
            for px in range(max(0, x), min(self.w, x + w)):
                idx = (py * self.w + px) * 2
                self.buf[idx] = gray
                self.buf[idx + 1] = alpha

    def stroke_rect(self, x: int, y: int, w: int, h: int, t: int, gray: int) -> None:
        self.fill_rect(x, y, w, t, gray)
        self.fill_rect(x, y + h - t, w, t, gray)
        self.fill_rect(x, y, t, h, gray)
        self.fill_rect(x + w - t, y, t, h, gray)

    def draw_circle(self, cx: float, cy: float, r: float, gray: int, fill: bool = False, t: float = 3.0) -> None:
        x0 = max(0, int(math.floor(cx - r - t)))
        x1 = min(self.w - 1, int(math.ceil(cx + r + t)))
        y0 = max(0, int(math.floor(cy - r - t)))
        y1 = min(self.h - 1, int(math.ceil(cy + r + t)))
        for py in range(y0, y1 + 1):
            for px in range(x0, x1 + 1):
                d = math.hypot(px + 0.5 - cx, py + 0.5 - cy)
                if fill:
                    if d <= r:
                        self.set_px(px, py, gray, 255)
                else:
                    if abs(d - r) <= t * 0.5:
                        self.set_px(px, py, gray, 255)

    def draw_line(self, x0: float, y0: float, x1: float, y1: float, t: float, gray: int) -> None:
        dx = x1 - x0
        dy = y1 - y0
        l2 = dx * dx + dy * dy
        if l2 < 1e-6:
            self.draw_circle(x0, y0, t * 0.5, gray, fill=True)
            return
        bx0 = max(0, int(math.floor(min(x0, x1) - t)))
        bx1 = min(self.w - 1, int(math.ceil(max(x0, x1) + t)))
        by0 = max(0, int(math.floor(min(y0, y1) - t)))
        by1 = min(self.h - 1, int(math.ceil(max(y0, y1) + t)))
        half = t * 0.5
        for py in range(by0, by1 + 1):
            for px in range(bx0, bx1 + 1):
                u = ((px + 0.5 - x0) * dx + (py + 0.5 - y0) * dy) / l2
                u = max(0.0, min(1.0, u))
                nx = x0 + u * dx
                ny = y0 + u * dy
                if math.hypot(px + 0.5 - nx, py + 0.5 - ny) <= half:
                    self.set_px(px, py, gray, 255)

    def draw_arc(self, cx: float, cy: float, r: float, a0_deg: float, a1_deg: float, t: float, gray: int) -> None:
        steps = max(24, int(abs(a1_deg - a0_deg) * 0.8))
        pts = []
        for i in range(steps + 1):
            ang = math.radians(a0_deg + (a1_deg - a0_deg) * (i / steps))
            pts.append((cx + math.cos(ang) * r, cy + math.sin(ang) * r))
        for i in range(len(pts) - 1):
            self.draw_line(pts[i][0], pts[i][1], pts[i + 1][0], pts[i + 1][1], t, gray)

    def fill_poly(self, pts: list[tuple[float, float]], gray: int, alpha: int = 255) -> None:
        ys = [p[1] for p in pts]
        y0 = max(0, int(math.floor(min(ys))))
        y1 = min(self.h - 1, int(math.ceil(max(ys))))
        n = len(pts)
        for py in range(y0, y1 + 1):
            cy = py + 0.5
            xs = []
            for i in range(n):
                x1, y1p = pts[i]
                x2, y2p = pts[(i + 1) % n]
                if (y1p <= cy < y2p) or (y2p <= cy < y1p):
                    t = (cy - y1p) / (y2p - y1p)
                    xs.append(x1 + t * (x2 - x1))
            xs.sort()
            for i in range(0, len(xs) - 1, 2):
                sx0 = max(0, int(math.ceil(xs[i] - 0.5)))
                sx1 = min(self.w - 1, int(math.floor(xs[i + 1] - 0.5)))
                for px in range(sx0, sx1 + 1):
                    self.set_px(px, py, gray, alpha)

    def blit(self, other: "CanvasGA", dx: int, dy: int) -> None:
        for y in range(other.h):
            for x in range(other.w):
                idx = (y * other.w + x) * 2
                a = other.buf[idx + 1]
                if a >= 128:
                    self.set_px(dx + x, dy + y, other.buf[idx], a)


def star_points(cx: float, cy: float, r_outer: float, r_inner: float, n: int = 5, phase_deg: float = -90.0) -> list[tuple[float, float]]:
    pts = []
    for i in range(n * 2):
        ang = math.radians(phase_deg + i * 180.0 / n)
        r = r_outer if i % 2 == 0 else r_inner
        pts.append((cx + math.cos(ang) * r, cy + math.sin(ang) * r))
    return pts


def build_anki_mark() -> CanvasGA:
    """96x96 Swiss stacked flashcard mark with bold 5-point star."""
    c = CanvasGA(96, 96)
    # Back stacked card tilted/offset slightly up-right
    c.fill_rect(22, 12, 60, 66, PARCHMENT, 255)
    c.stroke_rect(22, 12, 60, 66, 3, MID)
    # Middle card
    c.fill_rect(16, 18, 60, 66, PAPER, 255)
    c.stroke_rect(16, 18, 60, 66, 3, DARK)
    # Front card drop shadow
    c.fill_rect(14, 28, 60, 60, INK, 255)
    # Front card body
    c.fill_rect(10, 24, 60, 60, PAPER, 255)
    c.stroke_rect(10, 24, 60, 60, 4, INK)
    # Crisp 5-point star inside front card
    c.fill_poly(star_points(40.0, 54.0, 20.0, 8.5, 5, -90.0), INK)
    return c


def build_trophy_done() -> CanvasGA:
    """128x128 crisp minimalist completion badge with stacked cards & checkmark."""
    c = CanvasGA(128, 128)
    # Outer geometric ring
    c.draw_circle(64, 64, 56, INK, fill=False, t=4.0)
    c.draw_circle(64, 64, 48, RULE, fill=False, t=2.0)
    # Inner solid circle
    c.draw_circle(64, 64, 40, INK, fill=True)
    # Crisp white checkmark
    c.draw_line(45, 65, 58, 79, 8.0, PAPER)
    c.draw_line(58, 79, 85, 49, 8.0, PAPER)
    # Cardinal Swiss accent ticks
    c.fill_rect(62, 2, 4, 9, INK)
    c.fill_rect(62, 117, 4, 9, INK)
    c.fill_rect(2, 62, 9, 4, INK)
    c.fill_rect(117, 62, 9, 4, INK)
    return c


def build_deck_chevron() -> CanvasGA:
    """64x32 sprite sheet: 0=collapsed (>), 1=expanded (v)."""
    sheet = CanvasGA(64, 32)
    # Frame 0: right chevron
    sheet.draw_line(11, 7, 21, 16, 4.0, INK)
    sheet.draw_line(21, 16, 11, 25, 4.0, INK)
    # Frame 1: down chevron
    sheet.draw_line(39, 11, 48, 21, 4.0, INK)
    sheet.draw_line(48, 21, 57, 11, 4.0, INK)
    return sheet


def build_icons_nav() -> CanvasGA:
    """512x64 sprite sheet: 8 crisp 64x64 navigation icons."""
    sheet = CanvasGA(64 * 8, 64)

    # 0: Decks (stacked flashcards)
    ic = CanvasGA(64, 64)
    ic.fill_rect(18, 12, 34, 36, PARCHMENT)
    ic.stroke_rect(18, 12, 34, 36, 3, MID)
    ic.fill_rect(12, 18, 34, 36, PAPER)
    ic.stroke_rect(12, 18, 34, 36, 4, INK)
    ic.fill_rect(18, 28, 22, 4, INK)
    ic.fill_rect(18, 36, 16, 3, MID)
    sheet.blit(ic, 0, 0)

    # 1: Add (framed plus)
    ic = CanvasGA(64, 64)
    ic.stroke_rect(12, 12, 40, 40, 4, INK)
    ic.fill_rect(30, 21, 4, 22, INK)
    ic.fill_rect(21, 30, 22, 4, INK)
    sheet.blit(ic, 64, 0)

    # 2: Browse (magnifier over lines)
    ic = CanvasGA(64, 64)
    ic.draw_circle(28, 28, 14, INK, fill=False, t=4.0)
    ic.draw_line(38, 38, 51, 51, 5.0, INK)
    ic.fill_rect(21, 24, 14, 3, MID)
    ic.fill_rect(21, 30, 10, 3, MID)
    sheet.blit(ic, 128, 0)

    # 3: Stats (3-bar chart)
    ic = CanvasGA(64, 64)
    ic.fill_rect(11, 49, 42, 4, INK)
    ic.fill_rect(14, 33, 9, 16, MID)
    ic.fill_rect(27, 17, 10, 32, INK)
    ic.fill_rect(41, 26, 9, 23, DARK)
    sheet.blit(ic, 192, 0)

    # 4: Custom Study (sliders/funnel)
    ic = CanvasGA(64, 64)
    ic.fill_rect(11, 18, 42, 4, INK)
    ic.fill_rect(11, 31, 42, 4, INK)
    ic.fill_rect(11, 44, 42, 4, INK)
    ic.draw_circle(22, 20, 6, PAPER, fill=True)
    ic.draw_circle(22, 20, 6, INK, fill=False, t=3.5)
    ic.draw_circle(42, 33, 6, PAPER, fill=True)
    ic.draw_circle(42, 33, 6, INK, fill=False, t=3.5)
    ic.draw_circle(28, 46, 6, PAPER, fill=True)
    ic.draw_circle(28, 46, 6, INK, fill=False, t=3.5)
    sheet.blit(ic, 256, 0)

    # 5: Sync (dual arcs + arrowheads)
    ic = CanvasGA(64, 64)
    ic.draw_arc(32, 32, 18, 200, 340, 4.0, INK)
    ic.fill_poly([(52, 26), (43, 18), (42, 29)], INK)
    ic.draw_arc(32, 32, 18, 20, 160, 4.0, INK)
    ic.fill_poly([(12, 38), (21, 46), (22, 35)], INK)
    sheet.blit(ic, 320, 0)

    # 6: Setup (gear)
    ic = CanvasGA(64, 64)
    for k in range(8):
        ang = math.radians(k * 45.0)
        tx = 32 + math.cos(ang) * 19
        ty = 32 + math.sin(ang) * 19
        ic.draw_line(32 + math.cos(ang) * 13, 32 + math.sin(ang) * 13, tx, ty, 8.0, INK)
    ic.draw_circle(32, 32, 14, INK, fill=True)
    ic.draw_circle(32, 32, 7, PAPER, fill=True)
    sheet.blit(ic, 384, 0)

    # 7: Undo (curved left arrow)
    ic = CanvasGA(64, 64)
    ic.draw_arc(34, 34, 15, -135, 110, 4.0, INK)
    ic.fill_poly([(14, 24), (27, 17), (25, 31)], INK)
    sheet.blit(ic, 448, 0)

    return sheet


def build_paper_dot() -> CanvasGA:
    """32x32 subtle letterpress dot-grid tile (opaque PAPER with crispRULE dots)."""
    c = CanvasGA(32, 32, bg_gray=PAPER, bg_alpha=255)
    c.set_px(0, 0, RULE, 255)
    c.set_px(1, 0, PARCHMENT, 255)
    c.set_px(0, 1, PARCHMENT, 255)
    c.set_px(16, 16, PARCHMENT, 255)
    return c


def invert_to_paper(sheet: CanvasGA) -> CanvasGA:
    """Invert dark/stroke pixels to PAPER while leaving light fills transparent so active
    icons preserve crisp interior cutouts (Decks card lines, Custom hollow slider rings)."""
    out = CanvasGA(sheet.w, sheet.h, bg_gray=PAPER, bg_alpha=0)
    for i in range(sheet.w * sheet.h):
        g = sheet.buf[i * 2]
        a = sheet.buf[i * 2 + 1]
        if a >= 128 and g <= 150:
            out.buf[i * 2] = PAPER
            out.buf[i * 2 + 1] = 255
    return out


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    nav_dark = build_icons_nav()
    assets = {
        "anki_mark.png": build_anki_mark(),
        "trophy_done.png": build_trophy_done(),
        "deck_chevron.png": build_deck_chevron(),
        "icons_nav.png": nav_dark,
        "icons_nav_light.png": invert_to_paper(nav_dark),
        "paper_dot.png": build_paper_dot(),
    }
    for name, img in assets.items():
        path = OUT_DIR / name
        write_png_ga(path, img.w, img.h, img.buf)
        print(f"Wrote {path.name} ({img.w}x{img.h}, {path.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
