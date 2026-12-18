#!/usr/bin/env python3
from collections import deque
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import zlib
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
ARTIFACT_DIR = Path(os.environ.get("OREGON_ASSET_SRC_DIR", str(ROOT / "raw-assets")))
OUT_DIR = ROOT / "assets"
PROOF_DIR = Path(
    os.environ.get("OREGON_ASSET_PROOF_DIR", str(ROOT / "dist" / "asset-proofs"))
)

LEGAL_GRAYS = np.array(
    [0x00, 0x11, 0x22, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
    dtype=np.uint8,
)

BAYER8 = np.array(
    [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ],
    dtype=np.float32,
) / 64.0 - 0.5


def find_latest(prefix: str) -> Path:
    matches = sorted(ARTIFACT_DIR.glob(f"{prefix}_*.jpg"))
    if not matches:
        raise FileNotFoundError(f"No asset matching {prefix}_*.jpg in {ARTIFACT_DIR}")
    return matches[-1]


JPG2PGM = Path(os.environ.get("OREGON_JPG2PGM", str(ARTIFACT_DIR / "jpg2pgm")))


def decode_gray(path: Path) -> np.ndarray:
    raw = subprocess.check_output([str(JPG2PGM), str(path)])
    nl1 = raw.index(b"\n")
    nl2 = raw.index(b"\n", nl1 + 1)
    nl3 = raw.index(b"\n", nl2 + 1)
    w, h = map(int, raw[nl1 + 1 : nl2].split())
    return np.frombuffer(raw[nl3 + 1 :], dtype=np.uint8).reshape((h, w)).copy()


def resize_area_or_bilinear(arr: np.ndarray, dst_w: int, dst_h: int) -> np.ndarray:
    src_h, src_w = arr.shape
    if src_w == dst_w and src_h == dst_h:
        return arr.copy()
    arr_f = arr.astype(np.float32)
    y_coords = (np.arange(dst_h, dtype=np.float32) + 0.5) * (src_h / dst_h) - 0.5
    x_coords = (np.arange(dst_w, dtype=np.float32) + 0.5) * (src_w / dst_w) - 0.5
    y0 = np.clip(np.floor(y_coords).astype(np.int32), 0, src_h - 1)
    y1 = np.clip(y0 + 1, 0, src_h - 1)
    x0 = np.clip(np.floor(x_coords).astype(np.int32), 0, src_w - 1)
    x1 = np.clip(x0 + 1, 0, src_w - 1)
    wy = (y_coords - y0)[:, None]
    wx = (x_coords - x0)[None, :]
    top = arr_f[y0[:, None], x0[None, :]] * (1.0 - wx) + arr_f[y0[:, None], x1[None, :]] * wx
    bot = arr_f[y1[:, None], x0[None, :]] * (1.0 - wx) + arr_f[y1[:, None], x1[None, :]] * wx
    out = top * (1.0 - wy) + bot * wy
    return np.clip(np.rint(out), 0, 255).astype(np.uint8)


def resize_cover(arr: np.ndarray, dst_w: int, dst_h: int, anchor_y: float = 0.55) -> np.ndarray:
    src_h, src_w = arr.shape
    scale = max(dst_w / src_w, dst_h / src_h)
    nw = max(dst_w, int(round(src_w * scale)))
    nh = max(dst_h, int(round(src_h * scale)))
    scaled = resize_area_or_bilinear(arr, nw, nh)
    x0 = (nw - dst_w) // 2
    y0 = int(round((nh - dst_h) * anchor_y))
    y0 = max(0, min(nh - dst_h, y0))
    return scaled[y0 : y0 + dst_h, x0 : x0 + dst_w]


def flood_bg_mask(
    cell: np.ndarray,
    bg_thresh: int = 238,
    poke_lower_holes_frac: float = 0.0,
    poke_upper_holes_frac: float = 0.0,
) -> np.ndarray:
    h, w = cell.shape
    trans = np.zeros((h, w), dtype=bool)
    q = deque()

    def seed(y: int, x: int) -> None:
        if not trans[y, x] and cell[y, x] >= bg_thresh:
            trans[y, x] = True
            q.append((y, x))

    for x in range(w):
        seed(0, x)
        seed(h - 1, x)
    for y in range(h):
        seed(y, 0)
        seed(y, w - 1)

    while q:
        cy, cx = q.popleft()
        if cy > 0 and not trans[cy - 1, cx] and cell[cy - 1, cx] >= bg_thresh:
            trans[cy - 1, cx] = True
            q.append((cy - 1, cx))
        if cy + 1 < h and not trans[cy + 1, cx] and cell[cy + 1, cx] >= bg_thresh:
            trans[cy + 1, cx] = True
            q.append((cy + 1, cx))
        if cx > 0 and not trans[cy, cx - 1] and cell[cy, cx - 1] >= bg_thresh:
            trans[cy, cx - 1] = True
            q.append((cy, cx - 1))
        if cx + 1 < w and not trans[cy, cx + 1] and cell[cy, cx + 1] >= bg_thresh:
            trans[cy, cx + 1] = True
            q.append((cy, cx + 1))

    if poke_lower_holes_frac > 0.0:
        y_start = int(h * (1.0 - poke_lower_holes_frac))
        pure_white = (cell >= 246) & (~trans)
        visited = np.zeros((h, w), dtype=bool)
        for y in range(y_start, h):
            for x in range(w):
                if pure_white[y, x] and not visited[y, x]:
                    comp = []
                    cq = deque([(y, x)])
                    visited[y, x] = True
                    touches_upper = False
                    while cq:
                        py, px = cq.popleft()
                        comp.append((py, px))
                        if py < y_start:
                            touches_upper = True
                        for ny, nx in ((py - 1, px), (py + 1, px), (py, px - 1), (py, px + 1)):
                            if 0 <= ny < h and 0 <= nx < w and pure_white[ny, nx] and not visited[ny, nx]:
                                visited[ny, nx] = True
                                cq.append((ny, nx))
                    if not touches_upper and len(comp) < 4800:
                        for py, px in comp:
                            trans[py, px] = True

    if poke_upper_holes_frac > 0.0:
        y_end = int(h * poke_upper_holes_frac)
        pure_white = (cell >= 246) & (~trans)
        visited = np.zeros((h, w), dtype=bool)
        for y in range(0, y_end):
            for x in range(w):
                if pure_white[y, x] and not visited[y, x]:
                    comp = []
                    cq = deque([(y, x)])
                    visited[y, x] = True
                    touches_lower = False
                    while cq:
                        py, px = cq.popleft()
                        comp.append((py, px))
                        if py >= y_end:
                            touches_lower = True
                        for ny, nx in ((py - 1, px), (py + 1, px), (py, px - 1), (py, px + 1)):
                            if 0 <= ny < h and 0 <= nx < w and pure_white[ny, nx] and not visited[ny, nx]:
                                visited[ny, nx] = True
                                cq.append((ny, nx))
                    if not touches_lower and len(comp) < 4800:
                        for py, px in comp:
                            trans[py, px] = True

    opaque = ~trans
    t_pad = np.pad(trans, 1, mode="constant", constant_values=True)
    near_trans = t_pad[:-2, 1:-1] | t_pad[2:, 1:-1] | t_pad[1:-1, :-2] | t_pad[1:-1, 2:]
    fringe = opaque & near_trans & (cell >= 218)
    opaque = opaque & (~fringe)
    return opaque


def extract_sprite_into_box(
    cell: np.ndarray,
    dst_w: int,
    dst_h: int,
    bg_thresh: int = 238,
    poke_lower_holes_frac: float = 0.0,
    poke_upper_holes_frac: float = 0.0,
    align_bottom: bool = True,
    pad: int = 2,
    contrast_boost: bool = True,
) -> tuple[np.ndarray, np.ndarray]:
    opaque = flood_bg_mask(
        cell,
        bg_thresh=bg_thresh,
        poke_lower_holes_frac=poke_lower_holes_frac,
        poke_upper_holes_frac=poke_upper_holes_frac,
    )
    ys, xs = np.where(opaque)
    if len(ys) == 0:
        return np.full((dst_h, dst_w), 255, dtype=np.uint8), np.zeros((dst_h, dst_w), dtype=bool)
    y0, y1 = int(ys.min()), int(ys.max()) + 1
    x0, x1 = int(xs.min()), int(xs.max()) + 1
    crop_g = cell[y0:y1, x0:x1]
    crop_a = opaque[y0:y1, x0:x1].astype(np.uint8) * 255

    avail_w = max(1, dst_w - pad * 2)
    avail_h = max(1, dst_h - pad * 2)
    scale = min(avail_w / crop_g.shape[1], avail_h / crop_g.shape[0])
    tw = max(1, int(round(crop_g.shape[1] * scale)))
    th = max(1, int(round(crop_g.shape[0] * scale)))
    rg = resize_area_or_bilinear(crop_g, tw, th)
    ra = resize_area_or_bilinear(crop_a, tw, th) >= 128

    if contrast_boost:
        dark = rg < 68
        rg = np.where(dark, np.minimum(rg, 17), rg)

    out_g = np.full((dst_h, dst_w), 255, dtype=np.uint8)
    out_a = np.zeros((dst_h, dst_w), dtype=bool)
    ox = (dst_w - tw) // 2
    oy = (dst_h - pad - th) if align_bottom else (dst_h - th) // 2
    out_g[oy : oy + th, ox : ox + tw] = rg
    out_a[oy : oy + th, ox : ox + tw] = ra
    return out_g, out_a


def quantize_carta_indices(gray: np.ndarray, opaque: np.ndarray | None, dither_strength: float = 11.0) -> np.ndarray:
    h, w = gray.shape
    bayer = BAYER8[np.arange(h)[:, None] & 7, np.arange(w)[None, :] & 7]
    f = gray.astype(np.float32)
    ink_mask = gray <= 28
    white_mask = gray >= 244
    dithered = np.clip(f + bayer * dither_strength, 0.0, 255.0)
    dithered = np.where(ink_mask, 0.0, np.where(white_mask, 255.0, dithered))
    diffs = np.abs(dithered[:, :, None] - LEGAL_GRAYS[None, None, :].astype(np.float32))
    legal_idx = np.argmin(diffs, axis=2).astype(np.uint8)
    if opaque is None:
        return legal_idx
    idx = legal_idx + 1
    idx = np.where(opaque, idx, 0).astype(np.uint8)
    return idx


def write_png_indexed_4bit(path: Path, indices: np.ndarray, has_alpha: bool) -> int:
    h, w = indices.shape
    if w % 2 == 1:
        padded = np.zeros((h, w + 1), dtype=np.uint8)
        padded[:, :w] = indices
    else:
        padded = indices
    packed = ((padded[:, 0::2] & 0x0F) << 4) | (padded[:, 1::2] & 0x0F)
    rows = b"".join(b"\x00" + packed[y].tobytes() for y in range(h))

    if has_alpha:
        palette = [0] + [int(v) for v in LEGAL_GRAYS]
    else:
        palette = [int(v) for v in LEGAL_GRAYS] + [255]
    plte = b"".join(bytes([g, g, g]) for g in palette)

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 4, 3, 0, 0, 0)
    chunks = [chunk(b"IHDR", ihdr), chunk(b"PLTE", plte)]
    if has_alpha:
        chunks.append(chunk(b"tRNS", b"\x00"))
    chunks.append(chunk(b"IDAT", zlib.compress(rows, 9)))
    chunks.append(chunk(b"IEND", b""))
    data = b"\x89PNG\r\n\x1a\n" + b"".join(chunks)
    path.write_bytes(data)
    return len(data)


def write_png_gray8(path: Path, gray: np.ndarray) -> None:
    h, w = gray.shape
    rows = b"".join(b"\x00" + gray[y].tobytes() for y in range(h))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b"")
    path.write_bytes(data)


def blit_indexed(canvas: np.ndarray, sprite_idx: np.ndarray, x: int, y: int) -> None:
    sh, sw = sprite_idx.shape
    ch, cw = canvas.shape
    for sy in range(sh):
        dy = y + sy
        if dy < 0 or dy >= ch:
            continue
        row = sprite_idx[sy]
        for sx in range(sw):
            dx = x + sx
            if dx < 0 or dx >= cw:
                continue
            v = row[sx]
            if v != 0:
                canvas[dy, dx] = LEGAL_GRAYS[v - 1]


def build_all() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    PROOF_DIR.mkdir(parents=True, exist_ok=True)
    total_bytes = 0
    decoded_cache: dict[str, np.ndarray] = {}

    bg_names = ["prairie", "plains", "mountains", "canyon", "valley", "river", "fort", "camp", "grave"]
    for name in bg_names:
        src = decode_gray(find_latest(f"ot_bg_{name}"))
        anchor = 0.60 if name in ("prairie", "plains", "mountains", "canyon", "valley") else 0.50
        cropped = resize_cover(src, 1184, 520, anchor_y=anchor)
        idx = quantize_carta_indices(cropped, None, dither_strength=10.0)
        assert not np.any(LEGAL_GRAYS[idx] == 0x33)
        sz = write_png_indexed_4bit(OUT_DIR / f"bg_{name}.png", idx, has_alpha=False)
        decoded_cache[f"bg_{name}"] = LEGAL_GRAYS[idx]
        total_bytes += sz
        print(f"bg_{name}.png: 1184x520 -> {sz:,} B")

    birch = decode_gray(find_latest("ot_tex_birch_wood"))
    birch_small = resize_area_or_bilinear(birch, 256, 256)
    birch_hi = np.clip(birch_small.astype(np.float32) * 0.72 + 72.0, 68.0, 255.0).astype(np.uint8)
    birch_idx = quantize_carta_indices(birch_hi, None, dither_strength=6.0)
    sz = write_png_indexed_4bit(OUT_DIR / "tex_birch.png", birch_idx, has_alpha=False)
    decoded_cache["tex_birch"] = LEGAL_GRAYS[birch_idx]
    total_bytes += sz
    print(f"tex_birch.png: 256x256 -> {sz:,} B")

    for team in ("oxen", "horses"):
        src = decode_gray(find_latest(f"ot_sheet_{team}_4f"))
        sh, sw = src.shape
        cw, ch = sw // 2, sh // 2
        fw, fh = 336, 188
        strip_g = np.full((fh, fw * 4), 255, dtype=np.uint8)
        strip_a = np.zeros((fh, fw * 4), dtype=bool)
        for i in range(4):
            r, c = divmod(i, 2)
            cell = src[r * ch : (r + 1) * ch, c * cw : (c + 1) * cw]
            g, a = extract_sprite_into_box(cell, fw, fh, bg_thresh=236, poke_lower_holes_frac=0.42, align_bottom=True)
            strip_g[:, i * fw : (i + 1) * fw] = g
            strip_a[:, i * fw : (i + 1) * fw] = a
        idx = quantize_carta_indices(strip_g, strip_a, dither_strength=9.0)
        sz = write_png_indexed_4bit(OUT_DIR / f"{team}_4f.png", idx, has_alpha=True)
        decoded_cache[f"{team}_4f"] = idx
        total_bytes += sz
        print(f"{team}_4f.png: {fw*4}x{fh} -> {sz:,} B")

    wsrc = decode_gray(find_latest("ot_sheet_wagon_props"))
    wh, ww = wsrc.shape
    cw, ch = ww // 2, wh // 2
    wfw, wfh = 420, 260
    wstrip_g = np.full((wfh, wfw * 2), 255, dtype=np.uint8)
    wstrip_a = np.zeros((wfh, wfw * 2), dtype=bool)
    for i in range(2):
        cell = wsrc[0:ch, i * cw : (i + 1) * cw]
        g, a = extract_sprite_into_box(cell, wfw, wfh, bg_thresh=236, poke_lower_holes_frac=0.45, align_bottom=True)
        wstrip_g[:, i * wfw : (i + 1) * wfw] = g
        wstrip_a[:, i * wfw : (i + 1) * wfw] = a
    widx = quantize_carta_indices(wstrip_g, wstrip_a, dither_strength=9.0)
    sz = write_png_indexed_4bit(OUT_DIR / "wagon_2f.png", widx, has_alpha=True)
    decoded_cache["wagon_2f"] = widx
    total_bytes += sz
    print(f"wagon_2f.png: {wfw*2}x{wfh} -> {sz:,} B")

    rw_g, rw_a = extract_sprite_into_box(wsrc[ch:wh, cw:ww], 430, 260, bg_thresh=238, poke_lower_holes_frac=0.35, align_bottom=True)
    rw_idx = quantize_carta_indices(rw_g, rw_a, dither_strength=9.0)
    sz = write_png_indexed_4bit(OUT_DIR / "wagon_river.png", rw_idx, has_alpha=True)
    decoded_cache["wagon_river"] = rw_idx
    total_bytes += sz
    print(f"wagon_river.png: 430x260 -> {sz:,} B")

    bl = wsrc[ch:wh, 0:cw]
    bl_mid = bl.shape[1] // 2
    p_g, p_a = extract_sprite_into_box(
        bl[:, :bl_mid], 104, 176, bg_thresh=236, poke_lower_holes_frac=0.72, align_bottom=True
    )
    p_idx = quantize_carta_indices(p_g, p_a, dither_strength=8.0)
    sz = write_png_indexed_4bit(OUT_DIR / "pioneer_walk.png", p_idx, has_alpha=True)
    decoded_cache["pioneer_walk"] = p_idx
    total_bytes += sz
    print(f"pioneer_walk.png: 104x176 -> {sz:,} B")

    cf_raw = bl[:, bl_mid:]
    cf_g, cf_a = extract_sprite_into_box(
        cf_raw, 178, 168, bg_thresh=238, poke_lower_holes_frac=0.0, align_bottom=True
    )
    cf_idx = quantize_carta_indices(cf_g, cf_a, dither_strength=8.0)
    sz = write_png_indexed_4bit(OUT_DIR / "campfire.png", cf_idx, has_alpha=True)
    decoded_cache["campfire"] = cf_idx
    total_bytes += sz
    print(f"campfire.png: 178x168 -> {sz:,} B")

    wild = decode_gray(find_latest("ot_sheet_wildlife"))
    wih, wiw = wild.shape
    wcw, wch = wiw // 2, wih // 2
    wild_specs = [
        ("wild_bison", wild[0:wch, 0:wcw], 260, 172, 0.35, 0.0),
        ("wild_elk", wild[0:wch, wcw:wiw], 230, 196, 0.40, 0.45),
        ("wild_deer", wild[wch:wih, 0:wcw], 204, 160, 0.42, 0.40),
        ("wild_rabbit", wild[wch:wih, wcw : wcw + int(wcw * 0.42)], 104, 96, 0.30, 0.0),
        ("wild_wolf", wild[wch:wih, wcw + int(wcw * 0.42) : wiw], 196, 128, 0.35, 0.0),
    ]
    for wname, cell, dw, dh, holes_lo, holes_hi in wild_specs:
        g, a = extract_sprite_into_box(
            cell,
            dw,
            dh,
            bg_thresh=236,
            poke_lower_holes_frac=holes_lo,
            poke_upper_holes_frac=holes_hi,
            align_bottom=True,
        )
        idx = quantize_carta_indices(g, a, dither_strength=8.0)
        sz = write_png_indexed_4bit(OUT_DIR / f"{wname}.png", idx, has_alpha=True)
        decoded_cache[wname] = idx
        total_bytes += sz
        print(f"{wname}.png: {dw}x{dh} -> {sz:,} B")

    psrc = decode_gray(find_latest("ot_sheet_portraits"))
    ph, pw = psrc.shape
    pcw, pch = pw // 3, ph // 2
    pfw, pfh = 196, 232
    pstrip_g = np.full((pfh, pfw * 6), 255, dtype=np.uint8)
    pstrip_a = np.zeros((pfh, pfw * 6), dtype=bool)
    for i in range(6):
        r, c = divmod(i, 3)
        cell = psrc[r * pch : (r + 1) * pch, c * pcw : (c + 1) * pcw]
        g, a = extract_sprite_into_box(cell, pfw, pfh, bg_thresh=238, poke_lower_holes_frac=0.0, align_bottom=False, pad=2)
        pstrip_g[:, i * pfw : (i + 1) * pfw] = g
        pstrip_a[:, i * pfw : (i + 1) * pfw] = a
    pstrip_idx = quantize_carta_indices(pstrip_g, pstrip_a, dither_strength=8.0)
    sz = write_png_indexed_4bit(OUT_DIR / "portraits_6.png", pstrip_idx, has_alpha=True)
    decoded_cache["portraits_6"] = pstrip_idx
    total_bytes += sz
    print(f"portraits_6.png: {pfw*6}x{pfh} -> {sz:,} B")

    isrc = decode_gray(find_latest("ot_sheet_icons"))
    ih, iw = isrc.shape
    icw, ich = iw // 4, ih // 3
    ifw, ifh = 84, 84
    istrip_g = np.full((ifh, ifw * 12), 255, dtype=np.uint8)
    istrip_a = np.zeros((ifh, ifw * 12), dtype=bool)
    for i in range(12):
        r, c = divmod(i, 4)
        cell = isrc[r * ich : (r + 1) * ich, c * icw : (c + 1) * icw]
        g, a = extract_sprite_into_box(cell, ifw, ifh, bg_thresh=236, poke_lower_holes_frac=0.0, align_bottom=False, pad=3)
        istrip_g[:, i * ifw : (i + 1) * ifw] = g
        istrip_a[:, i * ifw : (i + 1) * ifw] = a
    istrip_idx = quantize_carta_indices(istrip_g, istrip_a, dither_strength=6.0)
    sz = write_png_indexed_4bit(OUT_DIR / "icons_12.png", istrip_idx, has_alpha=True)
    decoded_cache["icons_12"] = istrip_idx
    total_bytes += sz
    print(f"icons_12.png: {ifw*12}x{ifh} -> {sz:,} B")

    print(f"\nTOTAL ASSET PACK SIZE: {total_bytes:,} B ({total_bytes / 1024:.1f} KiB)")

    proof1 = decoded_cache["bg_plains"].copy()
    blit_indexed(proof1, decoded_cache["horses_4f"][:, 0:336], 230, 290)
    blit_indexed(proof1, decoded_cache["wagon_2f"][:, 0:420], 510, 212)
    blit_indexed(proof1, decoded_cache["pioneer_walk"], 925, 310)
    write_png_gray8(PROOF_DIR / "proof_plains_horses.png", proof1)

    proof2 = decoded_cache["bg_prairie"].copy()
    blit_indexed(proof2, decoded_cache["oxen_4f"][:, 336:672], 230, 292)
    blit_indexed(proof2, decoded_cache["wagon_2f"][:, 420:840], 510, 214)
    write_png_gray8(PROOF_DIR / "proof_prairie_oxen.png", proof2)

    proof3 = decoded_cache["bg_mountains"].copy()
    blit_indexed(proof3, decoded_cache["wild_bison"], 120, 315)
    blit_indexed(proof3, decoded_cache["wild_elk"], 460, 290)
    blit_indexed(proof3, decoded_cache["wild_deer"], 740, 325)
    blit_indexed(proof3, decoded_cache["wild_rabbit"], 970, 385)
    write_png_gray8(PROOF_DIR / "proof_mountains_hunt.png", proof3)

    proof4 = decoded_cache["bg_camp"].copy()
    blit_indexed(proof4, decoded_cache["wagon_2f"][:, 0:420], 115, 215)
    blit_indexed(proof4, decoded_cache["campfire"], 716, 326)
    write_png_gray8(PROOF_DIR / "proof_camp_night.png", proof4)

    proof5 = decoded_cache["bg_river"].copy()
    blit_indexed(proof5, decoded_cache["wagon_river"], 390, 200)
    write_png_gray8(PROOF_DIR / "proof_river_crossing.png", proof5)

    print("Wrote 5 composite proofs to", PROOF_DIR)


if __name__ == "__main__":
    build_all()
