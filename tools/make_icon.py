#!/usr/bin/env python3
"""Draws the program's icon: the melon block with one face cut open, isometric,
as pixel art (the website's logo.svg is the same drawing). Writes
crates/melon-base/src/icon.png (the window's icon, embedded in the binary) and
packaging/melon*.png (the desktop entry's). Needs nothing but Python.
Run from the repository root."""
import math
import struct
import zlib

OUTLINE = (0x0A, 0x4A, 0x1C)
SEED = (0x3A, 0x0A, 0x18)
STEM = (0x6B, 0x44, 0x23)
RIND_DARK, RIND, RIND_LIGHT, RIND_PATCH = (0x1E, 0x9D, 0x4A), (0x27, 0xB3, 0x58), (0x5F, 0xD1, 0x3A), (0x8F, 0xE3, 0x5A)
PALE = (0xE9, 0xFF, 0xD0)
FLESH = ((0xFF, 0x7A, 0x90), (0xFF, 0x3D, 0x5A), (0xE3, 0x20, 0x3F))  # light to deep
SEEDS = [(0.3, 0.31), (0.6, 0.28), (0.45, 0.5), (0.7, 0.56), (0.28, 0.67), (0.55, 0.74)]


def shade(color, factor):
    return tuple(max(0, min(255, round(v * factor))) for v in color)


def mix(a, b, t):
    return tuple(round(p + (q - p) * t) for p, q in zip(a, b))


def noise(i, j):
    return ((i * 73856093) ^ (j * 19349663) ^ 0x5BD1E995) % 97 / 97


def frac(v):
    return v - math.floor(v)


def draw(n):
    """The block on an n by n grid: rows of RGB tuples, None where clear."""
    half = n // 2 - 2  # a face's width; its top edge falls half as far (2:1 lines)
    drop, top, mid = half // 2, 2, n // 2
    t, ur, ul = (mid, top), (mid + half, top + drop), (mid - half, top + drop)
    centre, bottom, ll = (mid, top + 2 * drop), (mid, top + 2 * drop + half), (mid - half, top + drop + half)
    stripes = 4 if half >= 14 else 3
    patches = min(7, max(3, half // 3))
    bands = 6 if n >= 64 else 4

    def uv(p, o, a, b):
        ax, ay, bx, by = a[0] - o[0], a[1] - o[1], b[0] - o[0], b[1] - o[1]
        px, py, det = p[0] - o[0], p[1] - o[1], ax * by - ay * bx
        return (px * by - py * bx) / det, (ax * py - ay * px) / det

    def side(u, v):
        wobble = 0.16 * (noise(int(u * stripes + 0.5), int(v * 8)) - 0.5)
        return shade(RIND_DARK, 0.82) if frac(u * stripes + wobble + 0.1) < 0.36 else RIND

    def lid(u, v):
        stem = max(0.07, 0.6 / half)
        if abs(u - 0.5) < stem and abs(v - 0.5) < stem:
            return STEM
        return RIND_LIGHT if noise(int(u * patches), int(v * patches)) < 0.72 else RIND_PATCH

    def cut(u, v):
        edge = min(u, 1 - u, v, 1 - v)
        rind = max(0.1, 1 / half)
        ring = rind + max(0.08, 1 / half)
        seed = max(0.055, 0.5 / half)
        if edge < rind:
            return RIND
        if edge < ring:
            return PALE
        if any(abs(u - su) < seed and abs(v - sv) < seed for su, sv in SEEDS):
            return SEED
        depth = min(bands - 1, max(0, int((v - ring) / (1 - 2 * ring) * bands))) / (bands - 1)
        return mix(FLESH[0], FLESH[1], depth * 2) if depth < 0.5 else mix(FLESH[1], FLESH[2], depth * 2 - 1)

    faces = ((lid, t, ur, ul), (cut, ul, centre, ll), (lambda u, v: shade(side(u, v), 0.74), centre, ur, bottom))

    def pixel(x, y):
        for paint, o, a, b in faces:
            u, v = uv((x + 0.5, y + 0.5), o, a, b)
            if -1e-6 <= u <= 1 + 1e-6 and -1e-6 <= v <= 1 + 1e-6:
                return paint(u, v)
        return None

    grid = [[pixel(x, y) for x in range(n)] for y in range(n)]
    for _ in range(2 if n >= 64 else 1):  # the outline: the clear pixels beside a painted one
        grown = [row[:] for row in grid]
        for y in range(n):
            for x in range(n):
                near = ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1))
                if grid[y][x] is None and any(0 <= i < n and 0 <= j < n and grid[j][i] for i, j in near):
                    grown[y][x] = OUTLINE
        grid = grown
    return grid


def save(path, grid, scale):
    """`grid` as a PNG, each of its pixels `scale` wide."""
    size = len(grid) * scale
    raw = b"".join(
        b"\0" + b"".join((bytes(c) + b"\xff" if c else b"\0\0\0\0") * scale for c in row)
        for row in grid
        for _ in range(scale)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


block = draw(64)
save("crates/melon-base/src/icon.png", block, 4)
save("packaging/melon.png", block, 4)
save("packaging/melon-128.png", block, 2)  # the sizes a taskbar or dock asks for
save("packaging/melon-48.png", draw(48), 1)
print("crates/melon-base/src/icon.png, packaging/melon*.png")
