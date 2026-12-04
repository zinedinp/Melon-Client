"""Controller glyphs and pictures: the source art in art/controller/ cut
into one indexed PNG per button, and what the art lacks drawn in its style.

usage: python tools/make_glyphs.py [OUT_DIR] [--review REVIEW.json]

OUT_DIR is crates/melon-base/assets/controller/ unless given. art/ is not in
the repository (.gitignore); the output is.

Cutting: each manifest in tools/glyphs/ names a sheet and the sprites on it.
A sprite is a cell, a fixed rectangle on the sheet, cropped to what is
opaque in it. Frames of one animation (names ending in `#<i>`) share one
crop, so a button sinking while pressed keeps its offset, and are stacked
top to bottom into one file with a `.png.mcmeta`. tools/glyphs/sets.py
becomes each set's set.json.

Drawing: new buttons are cut ones with their label taken off and a new one
put on (in every press frame, in that frame's label colour); recoloured
ones keep every pixel's role; new shapes are shaded the way the sheets
shade a flat button: outline, a lit top row, a dark bottom row.

Every file is an indexed PNG holding only the colours it uses (1 to 8 bits
a pixel), each one of tools/glyphs/palette.txt, and is read back to check
that no pixel changed. --review writes what was made, for the review page.
"""
import json
import math
import os
import runpy
import sys
from collections import Counter

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFESTS = os.path.join(ROOT, "tools", "glyphs")
ART = os.path.join(ROOT, "art", "controller")
FRAME_TIME = 2  # ticks per frame of a press animation

# Set by `main` for the drawing below.
OUT = ""
INDEX = {}
ENTRIES = []


def load_palette():
    colors = []
    with open(os.path.join(MANIFESTS, "palette.txt")) as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                colors.append(tuple(int(line[i : i + 2], 16) for i in (0, 2, 4, 6)))
    return colors


def cells_of(group):
    """(name, x, y, w, h) for every named cell of a group."""
    if "grid" in group:
        xs, ys, w, h = group["grid"]
        if len(group["rows"]) != len(ys):
            raise SystemExit(f"{group['name']}: {len(group['rows'])} rows named, {len(ys)} in the grid")
        for y, names in zip(ys, group["rows"]):
            if len(names) != len(xs):
                raise SystemExit(f"{group['name']}: row at y={y} names {len(names)} of {len(xs)} cells")
            for x, name in zip(xs, names):
                if name != "-":
                    yield name, x, y, w, h
    for cell in group.get("cells", []):
        yield cell


def to_indexed(image, index):
    """`image` as a palette image of just the colours it uses, in the order
    of palette.txt, transparent first; fails on a colour not in palette.txt."""
    src = image.load()
    pixels = []
    for y in range(image.height):
        for x in range(image.width):
            px = src[x, y]
            px = px if px[3] else (0, 0, 0, 0)
            if px not in index:
                raise SystemExit(f"colour {px} is not in palette.txt")
            pixels.append(px)
    used = sorted(set(pixels) | {(0, 0, 0, 0)}, key=index.__getitem__)
    local = {p: i for i, p in enumerate(used)}
    out = Image.new("P", image.size)
    out.putdata([local[p] for p in pixels])
    out.putpalette([c for p in used for c in p[:3]])
    bits = next(b for b in (1, 2, 4, 8) if len(used) <= 1 << b)
    return out, bytes(p[3] for p in used), bits


def cleared(image):
    """RGBA bytes with every transparent pixel zeroed."""
    data = bytearray(image.convert("RGBA").tobytes())
    for i in range(0, len(data), 4):
        if data[i + 3] == 0:
            data[i : i + 4] = bytes(4)
    return bytes(data)


def save(image, path, index):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    png, alpha, bits = to_indexed(image, index)
    png.save(path, optimize=True, transparency=alpha, bits=bits)
    if cleared(Image.open(path)) != cleared(image):
        raise SystemExit(f"{path}: pixels changed on the way to PNG-8")


def cut(out, index, entries):
    """The sheets' sprites, and every set's set.json, into `out`."""
    for set_name, definition in runpy.run_path(os.path.join(MANIFESTS, "sets.py"))["SETS"].items():
        os.makedirs(os.path.join(out, set_name), exist_ok=True)
        with open(os.path.join(out, set_name, "set.json"), "w", newline="\n") as f:
            json.dump(definition, f, indent=2)
            f.write("\n")
    for file in sorted(os.listdir(MANIFESTS)):
        if not file.endswith(".py") or file == "sets.py":
            continue
        manifest = runpy.run_path(os.path.join(MANIFESTS, file))
        sheet = Image.open(os.path.join(ART, manifest["SHEET"])).convert("RGBA")
        frames = {}
        stills = {}
        for group in manifest["GROUPS"]:
            for name, x, y, w, h in cells_of(group):
                if x + w > sheet.width or y + h > sheet.height:
                    raise SystemExit(f"{name}: cell outside the sheet")
                cell = sheet.crop((x, y, x + w, y + h))
                box = cell.getbbox()
                if box is None:
                    raise SystemExit(f"{name}: empty cell at {x},{y}")
                for edge, at in (("left", box[0] == 0), ("top", box[1] == 0), ("right", box[2] == w), ("bottom", box[3] == h)):
                    if at and not group.get("tight"):
                        raise SystemExit(f"{name}: sprite touches the {edge} edge of its cell at {x},{y} {w}x{h}")
                if "#" in name:
                    base, i = name.rsplit("#", 1)
                    frames.setdefault(base, {})[int(i)] = cell
                elif name in stills:
                    raise SystemExit(f"{name}: named twice")
                else:
                    stills[name] = cell.crop(box)
        for base, by_index in frames.items():
            count = len(by_index)
            if sorted(by_index) != list(range(count)):
                raise SystemExit(f"{base}: frames {sorted(by_index)}")
            sizes = {f.size for f in by_index.values()}
            if len(sizes) != 1:
                raise SystemExit(f"{base}: frames differ in cell size {sizes}")
            box = None
            for f in by_index.values():
                b = f.getbbox()
                box = b if box is None else (min(box[0], b[0]), min(box[1], b[1]), max(box[2], b[2]), max(box[3], b[3]))
            w, h = box[2] - box[0], box[3] - box[1]
            strip = Image.new("RGBA", (w, h * count))
            for i in range(count):
                strip.alpha_composite(by_index[i].crop(box), (0, h * i))
            if base in stills:
                raise SystemExit(f"{base}: both a still and an animation")
            stills[base] = strip
            os.makedirs(os.path.dirname(os.path.join(out, base)), exist_ok=True)
            with open(os.path.join(out, base + ".png.mcmeta"), "w", newline="\n") as f:
                json.dump({"animation": {"frametime": FRAME_TIME, "height": h}}, f)
                f.write("\n")
        for name, image in sorted(stills.items()):
            save(image, os.path.join(out, name + ".png"), index)
            frame_count = len(frames.get(name, {})) or 1
            entries.append(
                {
                    "file": name + ".png",
                    "sheet": manifest["SHEET"],
                    "size": [image.width, image.height // frame_count],
                    "frames": frame_count,
                    "means": manifest["MEANS"].get(name.split("/")[-1].removesuffix("_press"), ""),
                }
            )


# --- drawing what the art lacks --------------------------------------------


def rgb(hexcode):
    return tuple(int(hexcode[i : i + 2], 16) for i in (0, 2, 4)) + (255,)


OUTLINE, RIM, BODY, SHADE = rgb("14182e"), rgb("686f99"), rgb("404973"), rgb("2c354d")
CREAM, PALE, GREY = rgb("f5ffe8"), rgb("dfe0e8"), rgb("a3a7c2")
SHELL = {OUTLINE, RIM, BODY, SHADE}
CLEAR = (0, 0, 0, 0)

# Labels: '#' is ink. Six rows for a face button, four for a shoulder.
FONT = {
    "C6": [".####", "##...", "##...", "##...", "##...", ".####"],
    "S6": [".####", "##...", ".###.", "...##", "...##", "####."],
    "C": [".###", "##..", "##..", ".###"],
    "L": ["##..", "##..", "##..", "####"],
    "R": ["###.", "##.#", "###.", "##.#"],
    "P": ["###.", "##.#", "###.", "##.."],
    "S": [".###", "##..", "..##", "###."],
    "X": ["#..#", ".##.", ".##.", "#..#"],
    "Y": ["#..#", "#..#", ".##.", ".##."],
    "Z": ["####", "..#.", ".#..", "####"],
    "1": [".##", "###", ".##", ".##"],
    "2": ["###.", "..##", ".##.", "####"],
    "3": ["###.", ".###", "..##", "###."],
    "4": ["##.#", "##.#", "####", "...#"],
    "5": ["####", "##..", "..##", "###."],
}
ICONS = {
    "share": ["..#..", ".###.", "#.#.#", "..#..", "#...#", "#####"],
    "home": ["..#..", ".###.", "#####", ".#.#.", ".###."],
    "steam": [".###.", "#...#", "#.#.#", "#...#", ".###."],
    "dots": ["#.#.#", "#.#.#"],
    "menu3": ["####", "....", "####", "....", "####"],
    "create": ["#.#.#", ".###.", "..#.."],
    "gyro": [".###.#", "#...##", "#..###", "#.....", "#....#", ".####."],
    "swipe": [".#.....#.", "#########", ".#.....#."],
}


def word(text):
    """A label for `text` in the 4-row font, letters one pixel apart."""
    rows = ["", "", "", ""]
    for i, ch in enumerate(text):
        glyph = FONT[ch]
        for r in range(4):
            rows[r] += ("." if i else "") + glyph[r]
    return rows


# --- files ---------------------------------------------------------------


def load(name):
    """A sprite's frames (one for a still)."""
    path = os.path.join(OUT, name + ".png")
    image = Image.open(path).convert("RGBA")
    h = image.height
    if os.path.exists(path + ".mcmeta"):
        h = json.load(open(path + ".mcmeta"))["animation"]["height"]
    return [image.crop((0, i * h, image.width, (i + 1) * h)) for i in range(image.height // h)]


def exists(name):
    return os.path.exists(os.path.join(OUT, name + ".png"))


def write(name, frames, means):
    """Save `frames` as `name` (a strip with .mcmeta when more than one)."""
    w, h = frames[0].size
    strip = Image.new("RGBA", (w, h * len(frames)))
    for i, f in enumerate(frames):
        strip.alpha_composite(f, (0, i * h))
    path = os.path.join(OUT, name + ".png")
    save(strip, path, INDEX)
    if len(frames) > 1:
        with open(path + ".mcmeta", "w", newline="\n") as f:
            json.dump({"animation": {"frametime": FRAME_TIME, "height": h}}, f)
            f.write("\n")
    ENTRIES.append({"file": name + ".png", "size": [w, h], "frames": len(frames), "means": means, "generated": True})


def both(name):
    """`name` and its press animation, where there is one."""
    return [n for n in (name, name + "_press") if exists(n)]


# --- operations ------------------------------------------------------------


def blank(frame):
    """`frame` without its label, and where the label sat and in what colour."""
    f = frame.copy()
    px = f.load()
    w, h = f.size
    label = {(x, y) for y in range(h) for x in range(w) if px[x, y][3] and px[x, y] not in SHELL}
    if not label:
        return f, None, None
    colour = Counter(px[x, y] for x, y in label).most_common(1)[0][0]
    xs = [x for x, _ in label]
    ys = [y for _, y in label]
    centre = ((min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2)
    while label:
        filled = {}
        for x, y in label:
            near = Counter(
                px[nx, ny]
                for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1))
                if 0 <= nx < w and 0 <= ny < h and (nx, ny) not in label and px[nx, ny] in SHELL - {OUTLINE}
            )
            if near:
                filled[(x, y)] = near.most_common(1)[0][0]
        if not filled:
            for p in label:
                px[p] = BODY
            break
        for p, c in filled.items():
            px[p] = c
        label -= set(filled)
    return f, centre, colour


def stamp(frame, mask, centre, colour):
    """Put `mask` on `frame`, centred on `centre`."""
    px = frame.load()
    mh, mw = len(mask), len(mask[0])
    # Halves round up, always: `round` rounds them to even, which would
    # keep a label still while its button sinks by one pixel.
    x0 = math.floor(centre[0] - (mw - 1) / 2 + 0.5)
    y0 = math.floor(centre[1] - (mh - 1) / 2 + 0.5)
    for dy, row in enumerate(mask):
        for dx, ch in enumerate(row):
            if ch == "#":
                px[x0 + dx, y0 + dy] = colour
    return frame


def relabel(src, dst, mask, means, colour=None):
    """`src` (and its press animation) with `mask` as its label."""
    for suffix in ("", "_press"):
        if not exists(src + suffix):
            continue
        frames = []
        for f in load(src + suffix):
            f, centre, old = blank(f)
            frames.append(stamp(f, mask, centre, colour(old) if colour else old))
        write(dst + suffix, frames, means)


def recolour(src, dst, mapping, means):
    """`src` (and its press animation) with colours swapped by `mapping`."""
    for suffix in ("", "_press"):
        if not exists(src + suffix):
            continue
        frames = []
        for f in load(src + suffix):
            f = f.copy()
            px = f.load()
            for y in range(f.height):
                for x in range(f.width):
                    px[x, y] = mapping.get(px[x, y], px[x, y])
            frames.append(f)
        write(dst + suffix, frames, means)


def copy(src, dst, means):
    for suffix in ("", "_press"):
        if exists(src + suffix):
            write(dst + suffix, load(src + suffix), means)


def shaded(mask, fill=BODY, rim=RIM, shade=SHADE):
    """A flat button of shape `mask`: outline, lit top, dark bottom."""
    h, w = len(mask), len(mask[0])
    inside = {(x, y) for y in range(h) for x in range(w) if mask[y][x] == "#"}
    image = Image.new("RGBA", (w, h))
    px = image.load()
    for x, y in inside:
        edge = any((nx, ny) not in inside for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)))
        if edge:
            px[x, y] = OUTLINE
        elif (x, y - 2) not in inside or (x, y - 1) not in inside:
            px[x, y] = rim
        elif (x, y + 2) not in inside or (x, y + 1) not in inside:
            px[x, y] = shade
        else:
            px[x, y] = fill
    return image


def lit_arm(frame, arm, lit):
    """`frame`, a whole d-pad, with `arm` recoloured by `lit`."""
    f = frame.copy()
    px = f.load()
    w, h = f.size
    lo, hi = w // 3, w - w // 3
    for y in range(h):
        for x in range(w):
            if lo <= x < hi and lo <= y < hi:
                continue
            side = {
                "up": y < x and y < w - 1 - x,
                "down": y > x and y > w - 1 - x,
                "left": x < y and x < w - 1 - y,
                "right": x > y and x > w - 1 - y,
            }[arm]
            if side and px[x, y] in lit:
                px[x, y] = lit[px[x, y]]
    return f


def highlight_arm(src, dst, arm, means):
    """A whole d-pad with one arm lit."""
    write(dst, [lit_arm(load(src)[0], arm, {BODY: RIM, RIM: GREY, SHADE: BODY})], means)


# --- the sets --------------------------------------------------------------


def common():
    for d in ("up", "down", "left", "right"):
        for s in ("xbox_one", "ps4", "switch_pro"):
            highlight_arm(f"{s}/large/dpad", f"{s}/large/dpad_{d}", d, f"D-pad {d}")
    for i, side in ((1, "Right paddle 1"), (2, "Right paddle 2"), (3, "Left paddle 1"), (4, "Left paddle 2")):
        relabel("xbox_one/large/lb", f"common/large/p{i}", word(f"P{i}"), f"{side} (P{i})")
    relabel("xbox_one/large/view", "common/large/gyro", ICONS["gyro"], "Gyro (tilt the pad)")
    relabel("xbox_one/large/view", "common/large/home", ICONS["home"], "Guide (home)")
    pad = ["..###########..", ".#############.", "###############"] + ["###############"] * 8 + [
        ".#############.",
        "..###########..",
    ]
    trackpad = shaded(pad)
    tp = trackpad.load()
    for y in range(3, 11, 2):
        for x in range(3 + (y // 2) % 2, 12, 2):
            tp[x, y] = RIM
    write("common/large/touchpad", [trackpad], "Touchpad click")
    swipe = load("ps4/large/touchpad")[0].copy()
    sp = swipe.load()
    for y in range(swipe.height):
        for x in range(swipe.width):
            if sp[x, y] == RIM:
                sp[x, y] = BODY
    write("common/large/touchpad_swipe", [stamp(swipe, ICONS["swipe"], ((swipe.width - 1) / 2, 5), CREAM)], "Touchpad swipe")


def generic():
    for size in ("large", "small"):
        for target, (dx, dy) in {"north": (0, -3), "south": (0, 3), "west": (-3, 0), "east": (3, 0)}.items():
            for suffix in ("", "_press"):
                src = f"xbox_one/{size}/a{suffix}"
                frames = []
                loaded = load(src)
                for i, f in enumerate(loaded):
                    f, (cx, cy), _ = blank(f)
                    ink = GREY if len(loaded) > 1 and i in (1, 2) else CREAM
                    for name, (ox, oy) in {"north": (0, -3), "south": (0, 3), "west": (-3, 0), "east": (3, 0)}.items():
                        stamp(f, ["##", "##"], (cx + ox, cy + oy), ink if name == target else OUTLINE)
                    frames.append(f)
                write(f"generic/{size}/{target}{suffix}", frames, f"{target.title()} face button (unknown pad)")


def xbox():
    relabel("xbox_one/large/view", "xbox_one/large/share", ICONS["share"], "Misc (Share)")


def relabelled(src, mask):
    """`src`'s frames with `mask` as their label."""
    frames = []
    for f in load(src):
        f, centre, old = blank(f)
        frames.append(stamp(f, mask, centre, old))
    return frames


def dualsense(frame):
    """A dark PlayStation sprite as the DualSense's see-through white: the
    outline stays, the body lets the background through, and the labels
    and symbols turn dark grey (the dimmed ones of a press darker still)."""
    see_through = rgb("dfe0e8")[:3] + (0xC0,)
    shell = {RIM: CREAM, BODY: see_through, SHADE: GREY, CREAM: BODY, PALE: RIM}
    f = frame.copy()
    px = f.load()
    for y in range(f.height):
        for x in range(f.width):
            c = px[x, y]
            if not c[3] or c == OUTLINE:
                continue
            if c in shell:
                px[x, y] = shell[c]
            else:
                bright = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2] > 110
                px[x, y] = RIM if bright else BODY
    return f


def playstation():
    """The DualSense: every PS4 sprite in its white, Create and Mute new,
    Options with three lines, the touchpad smooth."""
    means = runpy.run_path(os.path.join(MANIFESTS, "playstation.py"))["MEANS"]
    special = {"share", "share_press", "options", "options_press", "touchpad", "touchpad_press"}
    special |= {f"dpad_{d}" for d in ("up", "down", "left", "right")}
    for size in ("large", "small"):
        for file in sorted(os.listdir(os.path.join(OUT, "ps4", size))):
            name = file[:-4]
            if not file.endswith(".png") or name in special:
                continue
            frames = [dualsense(f) for f in load(f"ps4/{size}/{name}")]
            write(f"ps5/{size}/{name}", frames, means.get(name.removesuffix("_press"), ""))
    for suffix in ("", "_press"):
        create = relabelled(f"ps4/large/share{suffix}", ICONS["create"])
        write(f"ps5/large/create{suffix}", [dualsense(f) for f in create], "Back (Create)")
        options = relabelled(f"ps4/large/options{suffix}", ICONS["menu3"])
        write(f"ps5/large/options{suffix}", [dualsense(f) for f in options], "Start (Options)")
    mute = shaded([".##########.", "############", "############", "############", ".##########."])
    stamp(mute, ["####"], (5.5, 2), rgb("ff8933"))
    write("ps5/large/mute", [dualsense(mute)], "Misc (Mute)")
    # The DualSense's touchpad is smooth: no dots.
    for suffix in ("", "_press"):
        frames = []
        for tp in load(f"ps4/large/touchpad{suffix}"):
            tp = tp.copy()
            px = tp.load()
            body = Counter(px[x, tp.height // 2] for x in range(tp.width)).most_common(1)[0][0]
            for y in range(2, tp.height - 2):
                for x in range(1, tp.width - 1):
                    if px[x, y][3] and px[x, y] != OUTLINE:
                        px[x, y] = body
            frames.append(dualsense(tp))
        write(f"ps5/large/touchpad{suffix}", frames, "Touchpad click (DualSense)")
    # A pressed arm in white: darker, as the dark sets' lit arm is lighter.
    see_through = rgb("dfe0e8")[:3] + (0xC0,)
    white_pad = dualsense(load("ps4/large/dpad")[0])
    for d in ("up", "down", "left", "right"):
        arm = lit_arm(white_pad, d, {CREAM: GREY, see_through: GREY, GREY: RIM})
        write(f"ps5/large/dpad_{d}", [arm], f"D-pad {d}")


def nintendo():
    for size in ("large", "small"):
        if exists(f"switch_pro/{size}/a"):
            for dst in ("switch2_pro", "joycon2_pair"):
                relabel(f"switch_pro/{size}/a", f"{dst}/{size}/c", FONT["C6"], "Misc 2 (C, GameChat)")


def gamecube():
    copy("xbox360/large/a", "gamecube/large/a", "South (A)")
    copy("xbox360/small/a", "gamecube/small/a", "South (A)")
    copy("xbox360/small/b", "gamecube/large/b", "West (B)")
    copy("xbox360/small/b", "gamecube/small/b", "West (B)")
    bean = [
        "...########...",
        ".############.",
        "##############",
        "##############",
        "##############",
        "##############",
        "##############",
        ".####....####.",
        "..##......##..",
    ]
    for b in ("X", "Y"):
        img = shaded(bean, fill=GREY, rim=PALE, shade=RIM)
        write(f"gamecube/large/{b.lower()}", [stamp(img, FONT[b], (6.5, 3.5), OUTLINE)], {"X": "East (X)", "Y": "North (Y)"}[b])
    purple = {RIM: rgb("781d4f"), BODY: rgb("692464"), SHADE: rgb("4b1d52")}
    for suffix in ("", "_press"):
        frames = []
        for f in load(f"xbox_one/large/rb{suffix}"):
            f, centre, ink = blank(f)
            px = f.load()
            for y in range(f.height):
                for x in range(f.width):
                    px[x, y] = purple.get(px[x, y], px[x, y])
            frames.append(stamp(f, FONT["Z"], centre, ink))
        write(f"gamecube/large/z{suffix}", frames, "Right shoulder (Z)")
    relabel("xbox_one/large/lt", "gamecube/large/l", FONT["L"], "Left trigger (L)")
    relabel("xbox_one/large/rt", "gamecube/large/r", FONT["R"], "Right trigger (R)")
    relabel("xbox_one/small/menu", "gamecube/large/start", FONT["S"], "Start")
    yellow = {RIM: rgb("ffee83"), BODY: rgb("f0b541"), SHADE: rgb("cf752b"), GREY: rgb("ffee83"), rgb("686f99"): rgb("ffee83")}
    for name in [n for n in os.listdir(os.path.join(OUT, "switch_pro", "large")) if n.startswith("stick_r") and n.endswith(".png")]:
        base = name[:-4]
        f = load(f"switch_pro/large/{base}")[0]
        f, centre, ink = blank(f)
        px = f.load()
        for y in range(f.height):
            for x in range(f.width):
                px[x, y] = yellow.get(px[x, y], px[x, y])
        ink = CREAM if base.endswith("click") else OUTLINE
        write(f"gamecube/large/{base}", [stamp(f, FONT["C6"], centre, ink)], "C-stick " + base[8:].replace("_", "-") if base != "stick_r" else "C-stick")


def steam():
    for name, side, n in (("l4", "lb", "L4"), ("l5", "lb", "L5"), ("r4", "rb", "R4"), ("r5", "rb", "R5")):
        relabel(f"xbox_one/large/{side}", f"steam_deck/large/{name}", word(n), f"Back grip {n}")
    relabel("xbox_one/large/view", "steam_deck/large/steam", ICONS["steam"], "Guide (Steam)")
    relabel("xbox_one/large/view", "steam_deck/large/quick_access", ICONS["dots"], "Misc (Quick Access)")


def keyboard():
    idle = load("keyboard/large/mouse")[0]
    down = load("keyboard/large/mouse_pressed")[0]
    w, h = idle.size
    for side in ("left", "right"):
        img = idle.copy()
        box = (0, 0, w // 2, h) if side == "left" else (w // 2, 0, w, h)
        img.paste(down.crop(box), box[:2])
        write(f"keyboard/large/mouse_{side}", [img], f"{side.title()} mouse button")


# --- previews ----------------------------------------------------------------

# The preview sheet's colours by letter, as the sketches below use them.
PV = {
    k: rgb(v)
    for k, v in {
        "0": "000000", "e": "0e071b", "b": "1a1932", "1": "2a2f4e", "2": "424c6e",
        "3": "657392", "4": "92a1b9", "6": "c7cfdd", "5": "ffffff", "7": "ffc825",
        "8": "0cf1ff", "9": "f5555d", "a": "99e65f", "c": "00cdf9", "d": "0098dc",
        "f": "0069aa", "g": "c42430", "h": "ea323c", "i": "891e2b",
        "P": "4b3a8c", "Q": "6a5bb8", "p": "2e2357",
    }.items()
}
# A white pad in black: body, shading and details each a step darker.
BLACK = {"5": "1", "6": "b", "4": "2", "3": "4", "2": "3", "1": "2"}


def swap(image, letters):
    """`image` with colours swapped by letter."""
    mapping = {PV[a]: PV[b] for a, b in letters.items()}
    f = image.copy()
    px = f.load()
    for y in range(f.height):
        for x in range(f.width):
            px[x, y] = mapping.get(px[x, y], px[x, y])
    return f


def where(image, letters):
    """The pixels of `image` in these colours."""
    want = {PV[l] for l in letters}
    px = image.load()
    return [(x, y) for y in range(image.height) for x in range(image.width) if px[x, y] in want]


def paint(image, pixels, letter):
    px = image.load()
    for p in pixels:
        px[p] = PV[letter]
    return image


def repaint(base, body, light, dark):
    """`base`'s outline with its inside one colour, lit along the top and
    shaded along the bottom, as the sheet shades a pad."""
    f = base.copy()
    px = f.load()
    inside = {
        (x, y) for y in range(f.height) for x in range(f.width) if px[x, y][3] and px[x, y] != PV["0"]
    }
    for x, y in inside:
        if (x, y - 1) not in inside:
            px[x, y] = PV[light]
        elif (x, y + 1) not in inside:
            px[x, y] = PV[dark]
        else:
            px[x, y] = PV[body]
    return f


def disc(image, cx, cy, r, fill, rim):
    """A round pad or stick, `rim` around `fill`."""
    px = image.load()
    for y in range(image.height):
        for x in range(image.width):
            d = math.hypot(x - cx, y - cy)
            if d <= r:
                px[x, y] = PV[rim if d > r - 1 else fill]
    return image


def previews():
    xbox = load("previews/xbox_series_white")[0]
    abxy = where(xbox, "789a")
    logo = [(x, y) for x in range(12, 15) for y in (3, 4)]
    black = swap(xbox, BLACK)

    def pad(base, face, middle):
        return paint(paint(base.copy(), abxy, face), logo, middle)

    switch_pro = pad(black, "4", "3")
    # Its grips are smoked, see-through plastic.
    paint(switch_pro, [p for p in where(switch_pro, "1") if p[1] >= 13], "2")
    write("previews/switch_pro", [switch_pro], "Switch Pro Controller")
    switch2 = switch_pro.copy()
    paint(switch2, [p for p in where(switch2, "2") if p[1] >= 16], "4")
    write("previews/switch2_pro", [switch2], "Switch 2 Pro Controller")
    write("previews/wiiu_pro", [pad(black, "6", "5")], "Wii U Pro Controller")
    write("previews/xbox_elite", [paint(black.copy(), logo, "4")], "Xbox Elite, black")
    write("previews/stadia", [pad(xbox, "3", "9")], "Stadia")
    write("previews/luna", [pad(black, "4", "c")], "Amazon Luna")
    write("previews/shield", [pad(black, "4", "a")], "Nvidia Shield")

    # Joy-Con 2: black, with blue and red along the rails.
    grip = load("previews/joycon_grip_neon")[0]
    blue, red = set(where(grip, "cdf8")), set(where(grip, "ghi9"))
    joycon2 = swap(grip, {"c": "2", "d": "1", "f": "b", "8": "3", "h": "2", "g": "1", "i": "b", "9": "3"})
    for y in range(grip.height):
        row_blue = [x for x, yy in blue if yy == y]
        row_red = [x for x, yy in red if yy == y]
        if row_blue:
            paint(joycon2, [(max(row_blue), y)], "c")
        if row_red:
            paint(joycon2, [(min(row_red), y)], "h")
    write("previews/joycon2_pair", [joycon2], "Joy-Con 2 pair in the grip")

    # Steam Deck: the handheld in black, a trackpad under each stick.
    handheld = load("previews/switch_handheld_grey")[0]
    deck = handheld.copy()
    side = {PV[a]: PV[b] for a, b in {"4": "1", "2": "b", "3": "2", "1": "e"}.items()}
    px = deck.load()
    for y in range(deck.height):
        for x in list(range(1, 7)) + list(range(deck.width - 7, deck.width - 1)):
            px[x, y] = side.get(px[x, y], px[x, y])
    for x0 in (1, deck.width - 6):
        for y in range(9, 13):
            for x in range(x0, x0 + 5):
                px[x, y] = PV["3" if y == 9 else "2"]
    write("previews/steam_deck", [deck], "Steam Deck")

    shape = load("previews/dualshock4_black")[0]
    steam_pad = repaint(shape, "1", "2", "b")
    disc(steam_pad, 6, 5, 3.6, "3", "4")
    disc(steam_pad, 18, 5, 3.6, "3", "4")
    paint(steam_pad, [(6, 10), (7, 10), (6, 11), (7, 11)], "4")
    for (x, y), c in {(19, 7): "7", (18, 8): "8", (20, 8): "9", (19, 9): "a"}.items():
        paint(steam_pad, [(x, y)], c)
    paint(steam_pad, [(12, 3)], "5")
    write("previews/steam_controller", [steam_pad], "Steam Controller")

    cube = repaint(shape, "P", "Q", "p")
    paint(cube, [p for p in where(cube, "Q") if p[1] <= 2 and (p[0] < 9 or p[0] > 15)], "4")
    disc(cube, 6, 5, 2, "4", "3")
    disc(cube, 18, 6, 1.6, "a", "a")
    paint(cube, [(15, 9), (16, 9), (15, 10), (16, 10)], "h")
    paint(cube, [(21, 5), (21, 6), (22, 6), (21, 7)], "6")
    paint(cube, [(16, 3), (17, 3), (18, 3), (19, 4)], "6")
    paint(cube, [(19, 10), (20, 10), (19, 11), (20, 11)], "7")
    paint(cube, [(8, 9), (7, 10), (8, 10), (9, 10), (8, 11)], "2")
    paint(cube, [(12, 6)], "6")
    write("previews/gamecube", [cube], "GameCube controller")


def generate():
    """The glyphs and pictures the sheets lack, into `OUT`."""
    common()
    generic()
    xbox()
    playstation()
    nintendo()
    gamecube()
    steam()
    keyboard()
    previews()


def main():
    global OUT, INDEX
    args = list(sys.argv[1:])
    review = None
    if "--review" in args:
        i = args.index("--review")
        review = args[i + 1]
        del args[i : i + 2]
    OUT = args[0] if args else os.path.join(ROOT, "crates", "melon-base", "assets", "controller")
    INDEX = {p: i for i, p in enumerate(load_palette())}
    cut(OUT, INDEX, ENTRIES)
    made = len(ENTRIES)
    generate()
    print(f"{made} cut, {len(ENTRIES) - made} drawn")
    if review:
        with open(review, "w") as f:
            json.dump(ENTRIES, f, indent=1)


if __name__ == "__main__":
    main()
