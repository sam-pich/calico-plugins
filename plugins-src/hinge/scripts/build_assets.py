#!/usr/bin/env python3
"""Minimal crisp E-Ink UI asset generator for calico.hinge v0.1.0.

Zero PIL/Pillow dependency (Python 3 stdlib + numpy).
Generates ONLY minimal brand/UI assets — ZERO fake profiles or synthetic faces
(all real user photos are fetched live and dithered on-device by Calico OS):

  - assets/hinge_mark.png        : 160x160 8-bit LA PNG (editorial "H" bookplate crest)
  - assets/photo_placeholder.png : 520x520 8-bit L PNG (calm parchment viewfinder fallback)

All pixel values are quantized onto Calico's exact 16-level E-Ink palette
(multiples of 17, skipping 51 which calico-render maps to 34 in sanitize_eink_gray).
"""
from __future__ import annotations

import struct
import zlib
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "assets"

MARK_SIZE = 160
PLACEHOLDER_SIZE = 520

EINK_PALETTE = np.array(
    [0, 17, 34, 68, 85, 102, 119, 136, 153, 170, 187, 204, 221, 238, 255],
    dtype=np.uint8,
)
QUANT_LUT = np.array(
    [EINK_PALETTE[int(np.argmin(np.abs(EINK_PALETTE.astype(np.int16) - v)))] for v in range(256)],
    dtype=np.uint8,
)


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def _compress_png_rows(pixels: np.ndarray, bpp: int) -> bytes:
    h, row_bytes = pixels.shape
    raw0 = np.empty((h, row_bytes + 1), dtype=np.uint8)
    raw0[:, 0] = 0
    raw0[:, 1:] = pixels
    c0 = zlib.compress(raw0.tobytes(), 9)

    raw1 = np.empty((h, row_bytes + 1), dtype=np.uint8)
    raw1[:, 0] = 1
    raw1[:, 1 : 1 + bpp] = pixels[:, :bpp]
    raw1[:, 1 + bpp :] = (
        pixels[:, bpp:].astype(np.int16) - pixels[:, :-bpp].astype(np.int16)
    ) & 0xFF
    c1 = zlib.compress(raw1.tobytes(), 9)

    raw2 = np.empty((h, row_bytes + 1), dtype=np.uint8)
    raw2[:, 0] = 2
    raw2[0, 1:] = pixels[0]
    raw2[1:, 1:] = (
        pixels[1:].astype(np.int16) - pixels[:-1].astype(np.int16)
    ) & 0xFF
    c2 = zlib.compress(raw2.tobytes(), 9)

    return min((c0, c1, c2), key=len)


def encode_png_l(gray: np.ndarray) -> bytes:
    assert gray.ndim == 2 and gray.dtype == np.uint8
    h, w = gray.shape
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0)
    idat = _compress_png_rows(gray, bpp=1)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def encode_png_la(gray: np.ndarray, alpha: np.ndarray) -> bytes:
    assert gray.shape == alpha.shape and gray.ndim == 2
    assert gray.dtype == np.uint8 and alpha.dtype == np.uint8
    h, w = gray.shape
    interleaved = np.empty((h, w * 2), dtype=np.uint8)
    interleaved[:, 0::2] = gray
    interleaved[:, 1::2] = alpha
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 4, 0, 0, 0)
    idat = _compress_png_rows(interleaved, bpp=2)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def _fill_rect_aa(
    canvas: np.ndarray, x0: float, y0: float, x1: float, y1: float, gray: float
) -> None:
    h, w = canvas.shape
    bx0 = max(0, int(np.floor(x0)) - 1)
    bx1 = min(w, int(np.ceil(x1)) + 1)
    by0 = max(0, int(np.floor(y0)) - 1)
    by1 = min(h, int(np.ceil(y1)) + 1)
    if bx1 <= bx0 or by1 <= by0:
        return
    yy, xx = np.mgrid[by0:by1, bx0:bx1].astype(np.float32)
    cov_x = np.clip(np.minimum(xx + 0.5 - x0, x1 - (xx - 0.5)), 0.0, 1.0)
    cov_y = np.clip(np.minimum(yy + 0.5 - y0, y1 - (yy - 0.5)), 0.0, 1.0)
    cov = cov_x * cov_y
    reg = canvas[by0:by1, bx0:bx1]
    canvas[by0:by1, bx0:bx1] = reg * (1.0 - cov) + gray * cov


def _fill_diamond_aa(
    canvas: np.ndarray, cx: float, cy: float, rx: float, ry: float, gray: float
) -> None:
    h, w = canvas.shape
    bx0 = max(0, int(np.floor(cx - rx)) - 2)
    bx1 = min(w, int(np.ceil(cx + rx)) + 3)
    by0 = max(0, int(np.floor(cy - ry)) - 2)
    by1 = min(h, int(np.ceil(cy + ry)) + 3)
    yy, xx = np.mgrid[by0:by1, bx0:bx1].astype(np.float32)
    dist = np.abs(xx - cx) / rx + np.abs(yy - cy) / ry
    cov = np.clip((1.0 - dist) * min(rx, ry) + 0.5, 0.0, 1.0)
    reg = canvas[by0:by1, bx0:bx1]
    canvas[by0:by1, bx0:bx1] = reg * (1.0 - cov) + gray * cov


def build_hinge_mark() -> tuple[np.ndarray, np.ndarray]:
    """Build 160x160 8-bit LA editorial monochrome 'H' bookplate crest (4x supersampled)."""
    ss = 4
    n = MARK_SIZE * ss  # 640
    c = (n - 1) * 0.5

    yy, xx = np.mgrid[0:n, 0:n].astype(np.float32)
    dist = np.hypot(xx - c, yy - c)

    # Crisp pure-paper circular field inside a refined double-ruled bookplate medallion
    hi = np.full((n, n), 255.0, dtype=np.float32)

    # Soft parchment inner medallion fill inside R = 70px
    r_inner_fill = 70.0 * ss
    inner_fill_cov = np.clip(r_inner_fill + 0.5 - dist, 0.0, 1.0)
    hi = hi * (1.0 - inner_fill_cov) + 238.0 * inner_fill_cov

    # Inner hairline ring at R = 68px
    r_hair = 68.0 * ss
    hair_cov = np.clip(2.2 - np.abs(dist - r_hair), 0.0, 1.0)
    hi = hi * (1.0 - hair_cov) + 153.0 * hair_cov

    # Subtle top & bottom colophon diamonds along the inner ring
    _fill_diamond_aa(hi, c, c - r_hair, 10.0, 10.0, 34.0)
    _fill_diamond_aa(hi, c, c + r_hair, 10.0, 10.0, 34.0)

    # Sculpted high-contrast editorial Serif "H" monogram
    # Left & right vertical stems
    stem_w = 46.0
    stem_h = 288.0
    left_x = c - 102.0
    right_x = c + 102.0
    top_y = c - stem_h * 0.5
    bot_y = c + stem_h * 0.5

    _fill_rect_aa(hi, left_x - stem_w * 0.5, top_y, left_x + stem_w * 0.5, bot_y, 0.0)
    _fill_rect_aa(hi, right_x - stem_w * 0.5, top_y, right_x + stem_w * 0.5, bot_y, 0.0)

    # Refined editorial arched/tapered crossbar connecting the stems (Hinge signature curve)
    bar_w = right_x - left_x
    for i in range(int(bar_w)):
        bx = left_x + i
        u = (i / max(bar_w - 1.0, 1.0)) * 2.0 - 1.0  # -1..1
        # Subtle upward optical lift + gentle calligraphic taper in center
        cy_bar = c - 6.0 - 10.0 * (1.0 - u * u)
        half_t = 11.5 + 3.5 * (u * u)
        _fill_rect_aa(hi, bx - 0.8, cy_bar - half_t, bx + 1.8, cy_bar + half_t, 0.0)

    # Crisp Didone horizontal serifs at all four stem terminals + delicate bracket fillets
    serif_w = 96.0
    serif_h = 15.0
    for sx in (left_x, right_x):
        _fill_rect_aa(hi, sx - serif_w * 0.5, top_y, sx + serif_w * 0.5, top_y + serif_h, 0.0)
        _fill_rect_aa(hi, sx - serif_w * 0.5, bot_y - serif_h, sx + serif_w * 0.5, bot_y, 0.0)

    # Outer 2.5px ink ring (R_out = 78.0px, R_in = 75.5px)
    r_out_hi = 78.0 * ss
    r_in_hi = 75.5 * ss
    ring_gray = 34.0

    inside_hi = (dist <= r_out_hi).astype(np.float32)
    inner_hi = (dist <= r_in_hi).astype(np.float32)
    hi_ringed = hi * inner_hi + ring_gray * (1.0 - inner_hi)

    cov_out = inside_hi.reshape(MARK_SIZE, ss, MARK_SIZE, ss).mean(axis=(1, 3))
    cov_in = inner_hi.reshape(MARK_SIZE, ss, MARK_SIZE, ss).mean(axis=(1, 3))
    down = hi_ringed.reshape(MARK_SIZE, ss, MARK_SIZE, ss).mean(axis=(1, 3))

    inside = cov_out >= 0.5
    outer_edge = inside & (cov_in == 0.0) & (cov_out < 0.90)
    final_f = np.where(outer_edge, ring_gray * cov_out + 246.0 * (1.0 - cov_out), down)
    final_f = np.where(inside, final_f, 255.0)

    gray_q = QUANT_LUT[np.clip(np.rint(final_f), 0, 255).astype(np.uint8)]
    alpha = np.where(inside, 255, 0).astype(np.uint8)
    return gray_q, alpha


def build_photo_placeholder() -> np.ndarray:
    """Build 520x520 8-bit L calm editorial parchment viewfinder placeholder."""
    n = PLACEHOLDER_SIZE
    img = np.full((n, n), 238.0, dtype=np.float32)
    c = (n - 1) * 0.5

    # Subtle architectural inner hairline border inset 24px
    m = 24
    img[m : m + 2, m : n - m] = 204.0
    img[n - m - 2 : n - m, m : n - m] = 204.0
    img[m : n - m, m : m + 2] = 204.0
    img[m : n - m, n - m - 2 : n - m] = 204.0

    # Minimalist viewfinder corner ticks in calm graphite (136)
    arm = 28
    t = 3
    for (x0, y0, dx, dy) in (
        (m, m, 1, 1),
        (n - m - 1, m, -1, 1),
        (m, n - m - 1, 1, -1),
        (n - m - 1, n - m - 1, -1, -1),
    ):
        hx0, hx1 = min(x0, x0 + dx * arm), max(x0, x0 + dx * arm) + 1
        hy0, hy1 = min(y0, y0 + dy * (t - 1)), max(y0, y0 + dy * (t - 1)) + 1
        img[hy0:hy1, hx0:hx1] = 136.0
        vx0, vx1 = min(x0, x0 + dx * (t - 1)), max(x0, x0 + dx * (t - 1)) + 1
        vy0, vy1 = min(y0, y0 + dy * arm), max(y0, y0 + dy * arm) + 1
        img[vy0:vy1, vx0:vx1] = 136.0

    # Centered minimalist camera/lens aperture medallion (ZERO fake faces!)
    yy, xx = np.mgrid[0:n, 0:n].astype(np.float32)
    r = np.hypot(xx - c, yy - c)

    # Outer lens ring R = 58, thickness 3px in muted slate (153)
    ring1 = np.abs(r - 58.0) <= 1.5
    img[ring1] = 153.0
    # Inner aperture ring R = 24, thickness 2px in muted slate (170)
    ring2 = np.abs(r - 24.0) <= 1.0
    img[ring2] = 170.0
    # Subtle optical crosshair ticks outside outer ring
    for (x0, y0, x1, y1) in (
        (c - 1.0, c - 76.0, c + 1.0, c - 64.0),
        (c - 1.0, c + 64.0, c + 1.0, c + 76.0),
        (c - 76.0, c - 1.0, c - 64.0, c + 1.0),
        (c + 64.0, c - 1.0, c + 76.0, c + 1.0),
    ):
        _fill_rect_aa(img, x0, y0, x1, y1, 153.0)

    return QUANT_LUT[np.clip(np.rint(img), 0, 255).astype(np.uint8)]


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    # Ensure zero stale fake portraits remain in assets/
    for old in sorted(OUT_DIR.glob("*.png")):
        if old.name not in ("hinge_mark.png", "photo_placeholder.png"):
            old.unlink()
            print(f"  removed stale {old.name}")

    print("Building minimal crisp E-Ink UI assets for calico.hinge v0.1.0:")

    mark_g, mark_a = build_hinge_mark()
    assert np.all(mark_g % 17 == 0) and not np.any(mark_g == 51)
    mark_bytes = encode_png_la(mark_g, mark_a)
    mark_path = OUT_DIR / "hinge_mark.png"
    mark_path.write_bytes(mark_bytes)
    print(f"  {mark_path.name:22s} {MARK_SIZE:4d}x{MARK_SIZE:<4d}  {len(mark_bytes):7,d} B")

    ph_g = build_photo_placeholder()
    assert np.all(ph_g % 17 == 0) and not np.any(ph_g == 51)
    ph_bytes = encode_png_l(ph_g)
    ph_path = OUT_DIR / "photo_placeholder.png"
    ph_path.write_bytes(ph_bytes)
    print(f"  {ph_path.name:22s} {PLACEHOLDER_SIZE:4d}x{PLACEHOLDER_SIZE:<4d}  {len(ph_bytes):7,d} B")

    total = len(mark_bytes) + len(ph_bytes)
    print(f"Total bundled UI PNG assets: {total:,d} B ({total/1024:.1f} KB)")


if __name__ == "__main__":
    main()
