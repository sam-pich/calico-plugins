#!/usr/bin/env python3
"""Zero-dependency monochrome E-Ink PNG asset generator for calico.spotify.

Uses Python stdlib only (math, struct, zlib) — no PIL or numpy required.
Emits 8-bit GrayscaleAlpha (color type 4) PNGs snapped to Calico E-Ink levels.
"""
import math
import struct
import zlib
from pathlib import Path

OUT_DIR = Path(__file__).resolve().parent.parent / "assets"

EINK_LEVELS = (0, 34, 68, 102, 119, 136, 170, 204, 221, 238, 255)

INK = 0
DARK = 34
MID_DARK = 68
MID = 102
MUTED = 119
SLATE = 136
RULE = 170
LIGHT = 204
SOFT = 221
PARCHMENT = 238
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
        raw.append(0)  # filter type 0 (None)
        row_start = y * stride
        raw.extend(pixels[row_start : row_start + stride])

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 4, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


class Surface:
    def __init__(self, w: int, h: int) -> None:
        self.w = w
        self.h = h
        self.buf = bytearray(w * h * 2)  # (gray, alpha), initialized transparent

    def set(self, x: int, y: int, gray: int, alpha: int = 255) -> None:
        if 0 <= x < self.w and 0 <= y < self.h:
            idx = (y * self.w + x) * 2
            if alpha >= 255 or self.buf[idx + 1] == 0:
                self.buf[idx] = gray
                self.buf[idx + 1] = alpha
            else:
                a = alpha / 255.0
                da = self.buf[idx + 1] / 255.0
                out_a = a + da * (1.0 - a)
                if out_a > 0.0:
                    g = (gray * a + self.buf[idx] * da * (1.0 - a)) / out_a
                    self.buf[idx] = quantize(g)
                    self.buf[idx + 1] = int(round(out_a * 255.0))

    def blend(self, x: int, y: int, gray: int, cov: float) -> None:
        if cov <= 0.01:
            return
        if cov >= 0.99:
            self.set(x, y, gray, 255)
        else:
            # Binary-clean E-Ink alpha thresholding preserves razor-sharp edges
            if cov >= 0.48:
                self.set(x, y, gray, 255)

    def fill_circle(self, cx: float, cy: float, r: float, gray: int) -> None:
        x0 = max(0, int(math.floor(cx - r - 1)))
        x1 = min(self.w - 1, int(math.ceil(cx + r + 1)))
        y0 = max(0, int(math.floor(cy - r - 1)))
        y1 = min(self.h - 1, int(math.ceil(cy + r + 1)))
        for y in range(y0, y1 + 1):
            dy = y + 0.5 - cy
            for x in range(x0, x1 + 1):
                dx = x + 0.5 - cx
                d = math.hypot(dx, dy)
                if d <= r:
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
                dx = x + 0.5 - cx
                d = math.hypot(dx, dy)
                if abs(d - r) <= half:
                    self.set(x, y, gray, 255)

    def fill_rect(self, x: float, y: float, w: float, h: float, gray: int) -> None:
        x0 = max(0, int(round(x)))
        x1 = min(self.w, int(round(x + w)))
        y0 = max(0, int(round(y)))
        y1 = min(self.h, int(round(y + h)))
        for py in range(y0, y1):
            for px in range(x0, x1):
                self.set(px, py, gray, 255)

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
                q_x = abs(cx - (x + w * 0.5)) - (w * 0.5 - rad)
                q_y = abs(cy - (y + h * 0.5)) - (h * 0.5 - rad)
                outside = math.hypot(max(q_x, 0.0), max(q_y, 0.0))
                inside = min(max(q_x, q_y), 0.0)
                sdf = outside + inside - rad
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


def angle_diff(a: float, b: float) -> float:
    d = (a - b + math.pi) % (2.0 * math.pi) - math.pi
    return abs(d)


def build_vinyl_sheet() -> None:
    size = 384
    frames = 4
    sheet = Surface(size * frames, size)
    cx = size * 0.5
    cy = size * 0.5
    r_outer = 184.0
    r_lip = 176.0
    r_runout = 84.0
    r_label = 72.0
    r_spindle = 10.0

    for f in range(frames):
        rot = f * (math.pi * 0.5) * 0.5  # subtle 45-deg step rotation
        glint_a1 = -0.68 + f * 0.08
        glint_a2 = glint_a1 + math.pi
        frame_surf = Surface(size, size)
        ox = f * size

        for y in range(size):
            dy = y + 0.5 - cy
            for x in range(size):
                dx = x + 0.5 - cx
                r = math.hypot(dx, dy)
                if r > r_outer:
                    continue
                ang = math.atan2(dy, dx)

                if r <= r_spindle:
                    # Transparent spindle hole
                    continue
                elif r <= r_spindle + 4.0:
                    frame_surf.set(x, y, INK)
                elif r <= r_label:
                    # Crisp Swiss record label
                    if r >= r_label - 2.5:
                        frame_surf.set(x, y, INK)
                    elif 56.0 <= r <= 58.0:
                        frame_surf.set(x, y, DARK)
                    elif 28.0 <= r <= 30.0:
                        frame_surf.set(x, y, MID)
                    else:
                        # Subtle label typography bands rotated slightly across frames
                        rx = dx * math.cos(-rot) - dy * math.sin(-rot)
                        ry = dx * math.sin(-rot) + dy * math.cos(-rot)
                        if ry < -16.0 and r < 54.0:
                            frame_surf.set(x, y, INK)
                        elif 18.0 <= ry <= 22.0 and abs(rx) < 38.0:
                            frame_surf.set(x, y, DARK)
                        elif 28.0 <= ry <= 31.0 and abs(rx) < 28.0:
                            frame_surf.set(x, y, MID)
                        elif 36.0 <= ry <= 46.0 and abs(rx) < 12.0:
                            frame_surf.set(x, y, INK)
                        else:
                            # Tiny index dot near outer label edge to show rotation cleanly
                            idx_ang = -math.pi * 0.25 + rot
                            ix = math.cos(idx_ang) * 44.0
                            iy = math.sin(idx_ang) * 44.0
                            if math.hypot(dx - ix, dy - iy) <= 5.5:
                                frame_surf.set(x, y, INK)
                            else:
                                frame_surf.set(x, y, PARCHMENT if (int(abs(ry)) % 2 == 0 or r > 42.0) else PAPER)
                elif r <= r_runout:
                    # Run-out smooth wax band
                    d1 = angle_diff(ang, glint_a1)
                    d2 = angle_diff(ang, glint_a2)
                    if min(d1, d2) < 0.28:
                        frame_surf.set(x, y, MID_DARK)
                    elif abs(r - 78.0) < 1.0:
                        frame_surf.set(x, y, MID)
                    else:
                        frame_surf.set(x, y, INK)
                elif r <= r_lip:
                    # Micro-groove vinyl body with crisp E-Ink glint wedges & subtle track breaks
                    groove_phase = (r - r_runout)
                    is_track_gap = (
                        abs(r - 114.0) < 1.8
                        or abs(r - 142.0) < 1.8
                        or abs(r - 164.0) < 1.6
                    )
                    ring = int(groove_phase) % 4
                    d1 = angle_diff(ang, glint_a1)
                    d2 = angle_diff(ang, glint_a2)
                    glint = min(d1, d2)
                    if is_track_gap:
                        frame_surf.set(x, y, INK if glint > 0.35 else MID)
                    elif glint < 0.16:
                        frame_surf.set(x, y, RULE if ring == 0 else LIGHT)
                    elif glint < 0.34:
                        frame_surf.set(x, y, MID if ring in (0, 2) else DARK)
                    elif glint < 0.48:
                        frame_surf.set(x, y, MID_DARK if ring == 0 else INK)
                    else:
                        # Alternating tactile grooves (dark + ink + occasional subtle sheen)
                        if ring == 0 and (int(r) % 8 == 0):
                            frame_surf.set(x, y, MID_DARK)
                        elif ring == 0:
                            frame_surf.set(x, y, DARK)
                        else:
                            frame_surf.set(x, y, INK)
                else:
                    # Outer rim bevel
                    if r >= r_outer - 2.0:
                        frame_surf.set(x, y, INK)
                    elif r >= r_outer - 5.0:
                        frame_surf.set(x, y, DARK)
                    else:
                        frame_surf.set(x, y, INK)

        # Subtle crisp white micro-highlight on spindle inner edge
        frame_surf.stroke_circle(cx, cy, r_spindle + 1.5, 1.5, PAPER)
        sheet.blit_from(frame_surf, ox, 0)

    sheet.save(OUT_DIR / "vinyl.png")


def build_tonearm_sheet() -> None:
    """2-frame tonearm sprite sheet (144x384 per frame): frame 0 parked, frame 1 playing."""
    fw, fh = 144, 384
    sheet = Surface(fw * 2, fh)

    for f in range(2):
        s = Surface(fw, fh)
        px, py = 100.0, 56.0  # Gimbal pivot center

        # Gimbal base mounting ring & plinth plate
        s.fill_circle(px, py, 32.0, DARK)
        s.stroke_circle(px, py, 32.0, 3.0, INK)
        s.fill_circle(px, py, 24.0, PARCHMENT)
        s.stroke_circle(px, py, 24.0, 2.5, INK)

        # Angle: frame 0 parked straight-ish down right, frame 1 swung left onto groove
        ang = math.radians(96.0) if f == 0 else math.radians(111.0)
        ux, uy = math.cos(ang), math.sin(ang)
        nx, ny = -uy, ux

        # Counterweight behind pivot
        cw0x, cw0y = px - ux * 20.0, py - uy * 20.0
        cw1x, cw1y = px - ux * 42.0, py - uy * 42.0
        s.draw_capsule(cw0x, cw0y, cw1x, cw1y, 26.0, INK)
        s.draw_capsule(
            px - ux * 25.0,
            py - uy * 25.0,
            px - ux * 37.0,
            py - uy * 37.0,
            20.0,
            RULE,
        )
        # Dial knurling line on counterweight
        s.draw_capsule(
            px - ux * 31.0 - nx * 10.0,
            py - uy * 31.0 - ny * 10.0,
            px - ux * 31.0 + nx * 10.0,
            py - uy * 31.0 + ny * 10.0,
            2.5,
            INK,
        )

        # Arm tube (thick outer dark stroke, crisp light brushed core)
        end_x = px + ux * 238.0
        end_y = py + uy * 238.0
        s.draw_capsule(px, py, end_x, end_y, 13.0, INK)
        s.draw_capsule(px, py, end_x, end_y, 7.0, PARCHMENT)
        s.draw_capsule(px + nx * 1.5, py + ny * 1.5, end_x + nx * 1.5, end_y + ny * 1.5, 2.0, PAPER)

        # Angled Braun headshell + stylus tip
        hs_ang = ang + math.radians(18.0)
        hx, hy = math.cos(hs_ang), math.sin(hs_ang)
        hnx, hny = -hy, hx
        hs_tip_x = end_x + hx * 48.0
        hs_tip_y = end_y + hy * 48.0

        head_pts = [
            (end_x - hnx * 10.0, end_y - hny * 10.0),
            (end_x + hnx * 10.0, end_y + hny * 10.0),
            (hs_tip_x + hnx * 13.0, hs_tip_y + hny * 13.0),
            (hs_tip_x - hnx * 13.0, hs_tip_y - hny * 13.0),
        ]
        s.fill_poly(head_pts, INK)
        # Inner cutout bar on headshell
        s.draw_capsule(
            end_x + hx * 14.0,
            end_y + hy * 14.0,
            end_x + hx * 34.0,
            end_y + hy * 34.0,
            4.5,
            PAPER,
        )
        # Finger lift tab
        s.draw_capsule(
            end_x + hx * 30.0 + hnx * 11.0,
            end_y + hy * 30.0 + hny * 11.0,
            end_x + hx * 34.0 + hnx * 24.0,
            end_y + hy * 34.0 + hny * 24.0,
            4.5,
            INK,
        )
        # Tiny stylus needle diamond tip on playing frame
        if f == 1:
            s.fill_circle(hs_tip_x + hx * 4.0, hs_tip_y + hy * 4.0, 4.0, INK)
            s.fill_circle(hs_tip_x + hx * 4.0, hs_tip_y + hy * 4.0, 1.5, PAPER)

        # Gimbal bridge cap on top
        s.fill_circle(px, py, 16.0, INK)
        s.fill_circle(px, py, 10.0, RULE)
        s.fill_circle(px, py, 4.5, INK)

        sheet.blit_from(s, f * fw, 0)

    sheet.save(OUT_DIR / "tonearm.png")


def build_podcast_icon() -> None:
    """Architectural condenser microphone emblem (240x240) for podcast playback."""
    sz = 240
    s = Surface(sz, sz)
    cx, cy = 120.0, 96.0

    # Subtle outer broadcast arcs
    for r in (96.0, 110.0):
        for deg in range(-40, 41, 2):
            for side in (0.0, math.pi):
                a = math.radians(deg) + side
                s.fill_circle(cx + math.cos(a) * r, cy + math.sin(a) * r, 2.0, RULE if r > 100 else MID)

    # Stand base & stem
    s.fill_round_rect(76.0, 204.0, 88.0, 14.0, 7.0, INK)
    s.fill_round_rect(112.0, 158.0, 16.0, 48.0, 4.0, INK)

    # U-shaped shock mount yoke
    s.stroke_circle(cx, cy + 12.0, 56.0, 9.0, INK)
    # Erase upper half of circle to form U-yoke
    for y in range(0, int(cy + 12.0)):
        for x in range(sz):
            idx = (y * sz + x) * 2
            if s.buf[idx + 1] > 0 and math.hypot(x + 0.5 - cx, y + 0.5 - (cy + 12.0)) > 44.0:
                # Preserve outer broadcast arcs beyond r=80
                if math.hypot(x + 0.5 - cx, y + 0.5 - cy) < 82.0:
                    s.buf[idx + 1] = 0

    # Side thumbscrew knobs
    s.fill_round_rect(54.0, cy + 2.0, 18.0, 16.0, 4.0, INK)
    s.fill_round_rect(168.0, cy + 2.0, 18.0, 16.0, 4.0, INK)

    # Microphone capsule body
    s.fill_round_rect(82.0, 32.0, 76.0, 118.0, 38.0, INK)
    s.fill_round_rect(88.0, 38.0, 64.0, 106.0, 32.0, PARCHMENT)
    # Lower brushed body band
    for y in range(96, 144):
        for x in range(88, 152):
            cxp, cyp = x + 0.5, y + 0.5
            # Check inside capsule
            if cyp <= 112.0 or math.hypot(cxp - 120.0, cyp - 112.0) <= 32.0:
                s.set(x, y, DARK if y < 100 else (MID if x < 106 else INK))

    # Crisp horizontal grille slots
    for gy in (50, 60, 70, 80, 90):
        half_w = 24.0 if gy >= 60 else 18.0
        s.draw_capsule(cx - half_w, gy, cx + half_w, gy, 3.8, INK)

    s.save(OUT_DIR / "podcast.png")


def build_eq_bars() -> None:
    """4-frame equalizer bars sprite sheet (80x44 per frame = 320x44)."""
    fw, fh = 80, 44
    frames = 4
    sheet = Surface(fw * frames, fh)
    patterns = [
        [2, 5, 3, 6, 2],
        [4, 3, 6, 4, 5],
        [6, 4, 2, 5, 3],
        [3, 6, 5, 2, 4],
    ]
    for f, pat in enumerate(patterns):
        s = Surface(fw, fh)
        for i, level in enumerate(pat):
            bx = 4 + i * 15
            for seg in range(6):
                sy = fh - 6 - seg * 6
                if seg < level:
                    s.fill_rect(bx, sy, 10, 4, INK)
                else:
                    s.fill_rect(bx, sy, 10, 4, SOFT)
        sheet.blit_from(s, f * fw, 0)
    sheet.save(OUT_DIR / "eq_bars.png")


# ---------------- Crisp 48x48 Vector Icons ----------------


def draw_icon_prev(s: Surface, fg: int) -> None:
    s.fill_round_rect(10, 12, 6, 24, 2, fg)
    s.fill_poly([(37, 12), (37, 36), (17, 24)], fg)


def draw_icon_next(s: Surface, fg: int) -> None:
    s.fill_poly([(11, 12), (11, 36), (31, 24)], fg)
    s.fill_round_rect(32, 12, 6, 24, 2, fg)


def draw_icon_rw15(s: Surface, fg: int) -> None:
    s.fill_poly([(24, 14), (24, 34), (9, 24)], fg)
    s.fill_poly([(39, 14), (39, 34), (24, 24)], fg)


def draw_icon_ff15(s: Surface, fg: int) -> None:
    s.fill_poly([(9, 14), (9, 34), (24, 24)], fg)
    s.fill_poly([(24, 14), (24, 34), (39, 24)], fg)


def draw_icon_play(s: Surface, fg: int) -> None:
    s.fill_poly([(14, 10), (14, 38), (39, 24)], fg)


def draw_icon_pause(s: Surface, fg: int) -> None:
    s.fill_round_rect(12, 10, 9, 28, 2.5, fg)
    s.fill_round_rect(27, 10, 9, 28, 2.5, fg)


def draw_icon_heart(s: Surface, fg: int, filled: bool) -> None:
    pts_mask = []
    for y in range(8, 42):
        cy = y + 0.5
        for x in range(6, 42):
            cx = x + 0.5
            # Classic parametric implicit heart
            nx = (cx - 24.0) / 14.0
            ny = (22.0 - cy) / 13.0 + 0.25
            val = (nx * nx + ny * ny - 1.0) ** 3 - nx * nx * (ny ** 3)
            if filled:
                if val <= 0.0:
                    s.set(x, y, fg, 255)
            else:
                if -0.52 <= val <= 0.04:
                    pts_mask.append((x, y))
    for x, y in pts_mask:
        s.set(x, y, fg, 255)


def draw_icon_shuffle(s: Surface, fg: int) -> None:
    s.draw_capsule(9, 15, 18, 15, 3.6, fg)
    s.draw_capsule(18, 15, 29, 33, 3.6, fg)
    s.draw_capsule(29, 33, 37, 33, 3.6, fg)
    s.draw_capsule(9, 33, 18, 33, 3.6, fg)
    s.draw_capsule(18, 33, 29, 15, 3.6, fg)
    s.draw_capsule(29, 15, 37, 15, 3.6, fg)
    s.fill_poly([(33, 9), (41, 15), (33, 21)], fg)
    s.fill_poly([(33, 27), (41, 33), (33, 39)], fg)


def draw_icon_repeat(s: Surface, fg: int, one: bool) -> None:
    s.draw_capsule(12, 16, 33, 16, 3.6, fg)
    s.draw_capsule(10, 18, 10, 24, 3.6, fg)
    s.fill_poly([(31, 10), (39, 16), (31, 22)], fg)

    s.draw_capsule(15, 32, 36, 32, 3.6, fg)
    s.draw_capsule(38, 24, 38, 30, 3.6, fg)
    s.fill_poly([(17, 26), (9, 32), (17, 38)], fg)

    if one:
        s.draw_capsule(24, 20, 24, 28, 3.2, fg)
        s.draw_capsule(21.5, 21.5, 24, 20, 2.6, fg)


def draw_icon_volume(s: Surface, fg: int, muted: bool) -> None:
    s.fill_round_rect(8, 19, 8, 10, 1.5, fg)
    s.fill_poly([(15, 19), (24, 11), (24, 37), (15, 29)], fg)
    if muted:
        s.draw_capsule(29, 18, 39, 30, 3.6, fg)
        s.draw_capsule(39, 18, 29, 30, 3.6, fg)
    else:
        for rad in (8.0, 14.0):
            for deg in range(-45, 46, 3):
                a = math.radians(deg)
                s.fill_circle(25.0 + math.cos(a) * rad, 24.0 + math.sin(a) * rad, 1.9, fg)


def draw_icon_moon(s: Surface, fg: int) -> None:
    for y in range(8, 40):
        for x in range(8, 40):
            cx, cy = x + 0.5, y + 0.5
            d_out = math.hypot(cx - 24.0, cy - 24.0)
            d_cut = math.hypot(cx - 30.0, cy - 20.0)
            if d_out <= 13.5 and d_cut >= 10.5:
                s.set(x, y, fg, 255)


def draw_icon_search(s: Surface, fg: int) -> None:
    s.stroke_circle(21.0, 21.0, 10.5, 3.8, fg)
    s.draw_capsule(29.0, 29.0, 39.0, 39.0, 4.4, fg)


def draw_icon_queue(s: Surface, fg: int) -> None:
    for y in (14, 24, 34):
        s.draw_capsule(10, y, 32 if y == 14 else 38, y, 3.8, fg)
    s.fill_poly([(33, 10), (41, 14), (33, 18)], fg)


def draw_icon_vinyl_mini(s: Surface, fg: int) -> None:
    s.stroke_circle(24.0, 24.0, 15.0, 3.6, fg)
    s.stroke_circle(24.0, 24.0, 10.0, 1.8, fg)
    s.stroke_circle(24.0, 24.0, 4.5, 2.8, fg)


def draw_icon_library(s: Surface, fg: int) -> None:
    s.fill_round_rect(10, 12, 6, 24, 1.5, fg)
    s.fill_round_rect(20, 10, 6, 26, 1.5, fg)
    s.draw_capsule(31, 14, 37, 35, 5.2, fg)
    s.draw_capsule(8, 39, 40, 39, 2.8, fg)


def draw_icon_lyrics(s: Surface, fg: int) -> None:
    s.fill_round_rect(9, 10, 30, 28, 4, fg)
    # Clear inside
    for y in range(14, 34):
        for x in range(13, 35):
            s.buf[(y * s.w + x) * 2 + 1] = 0
    s.draw_capsule(16, 18, 32, 18, 2.8, fg)
    s.draw_capsule(16, 24, 32, 24, 2.8, fg)
    s.draw_capsule(16, 30, 26, 30, 2.8, fg)


def draw_icon_devices(s: Surface, fg: int) -> None:
    s.stroke_round_rect(12, 9, 24, 30, 4, 3.4, fg)
    s.stroke_circle(24.0, 27.5, 6.8, 3.0, fg)
    s.fill_circle(24.0, 27.5, 2.2, fg)
    s.fill_circle(24.0, 16.0, 2.6, fg)


def draw_icon_setup(s: Surface, fg: int) -> None:
    for y, kx in ((14, 18), (24, 30), (34, 21)):
        s.draw_capsule(10, y, 38, y, 3.0, fg)
        s.fill_circle(kx, y, 5.2, fg)


def draw_icon_sync(s: Surface, fg: int) -> None:
    for deg in range(210, 355, 4):
        a = math.radians(deg)
        s.fill_circle(24.0 + math.cos(a) * 12.0, 24.0 + math.sin(a) * 12.0, 1.9, fg)
    s.fill_poly([(32, 12), (40, 21), (29, 21)], fg)
    for deg in range(30, 175, 4):
        a = math.radians(deg)
        s.fill_circle(24.0 + math.cos(a) * 12.0, 24.0 + math.sin(a) * 12.0, 1.9, fg)
    s.fill_poly([(16, 36), (8, 27), (19, 27)], fg)


def make_sheet(drawers: list, fg: int, name: str) -> None:
    sz = 48
    sheet = Surface(sz * len(drawers), sz)
    for i, fn in enumerate(drawers):
        icon = Surface(sz, sz)
        fn(icon, fg)
        sheet.blit_from(icon, i * sz, 0)
    sheet.save(OUT_DIR / name)


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    print("Generating monochrome E-Ink assets for calico.spotify:")
    build_vinyl_sheet()
    build_tonearm_sheet()
    build_podcast_icon()
    build_eq_bars()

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
