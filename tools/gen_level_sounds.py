#!/usr/bin/env python3
"""Writes crates/melon-audio/src/level_sounds/data.rs: the sound each level event plays,
from the decompiled vanilla `LevelEventHandler.java`, `SoundEvents.java` and
`BlockSoundSets.java`.

    tools/gen_level_sounds.py [path/to/mc-decomp/src/26.4/client]

The `switch` of `levelEvent` and `globalLevelEvent` is split into its cases
by braces, `break`s and fall-throughs. A case whose one `playLocalSound` (or
`forLocalAmbience`) is not under an `if`, a loop or a ternary is taken as it
is; the rest (data-dependent ones such as composting, sculk charge, brushing,
jukeboxes and block breaking) are done by hand in `game/sounds.rs`, and the
script names the cases it left out.
"""
import os
import re
import sys

DEFAULT_ROOT = "/mnt/ssd/Minecraft/mc-decomp/src/26.4/client"
ROOT = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_ROOT
MC = os.path.join(ROOT, "net/minecraft")
OUT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                   "crates/melon-audio/src/level_sounds/data.rs")

# Cases done by hand in `game/sounds.rs`: their sound depends on the data or
# on the block there.
BY_HAND = {1500, 2001, 2006, 3006, 3007, 3008, 3015, 3020}

FLOAT = r"(\d+(?:\.\d+)?)F?"
R = r"random\.nextFloat\(\)"


def read(*parts):
    return open(os.path.join(MC, *parts), encoding="utf-8").read()


def num(text):
    """A float literal as Rust writes it, rounded off Python's binary noise."""
    value = float(text)
    return repr(float(f"{value:.6g}"))


def pitch(expr):
    e = re.sub(r"\s+", " ", expr.strip())
    if m := re.fullmatch(FLOAT, e):
        return f"Pitch::Fixed({num(m[1])})"
    if m := re.fullmatch(rf"\({R} - {R}\) \* {FLOAT} \+ {FLOAT}", e):
        return f"Pitch::Spread({num(m[2])}, {num(m[1])})"
    if m := re.fullmatch(rf"{FLOAT} \+ \({R} - {R}\) \* {FLOAT}", e):
        return f"Pitch::Spread({num(m[1])}, {num(m[2])})"
    # `(1 + (r - r) * spread) * scale`.
    if m := re.fullmatch(rf"\({FLOAT} \+ \({R} - {R}\) \* {FLOAT}\) \* {FLOAT}", e):
        scale = float(m[3])
        return f"Pitch::Spread({num(float(m[1]) * scale)}, {num(float(m[2]) * scale)})"
    if m := re.fullmatch(rf"{R} \* {FLOAT} \+ {FLOAT}", e):
        return f"Pitch::Up({num(m[2])}, {num(m[1])})"
    if m := re.fullmatch(rf"{FLOAT} \+ {R} \* {FLOAT}", e):
        return f"Pitch::Up({num(m[1])}, {num(m[2])})"
    if m := re.fullmatch(rf"{FLOAT} / \({R} \* {FLOAT} \+ {FLOAT}\)", e):
        return f"Pitch::Recip({num(m[1])}, {num(m[3])}, {num(m[2])})"
    if m := re.fullmatch(rf"{FLOAT} / \({FLOAT} \+ {R} \* {FLOAT}\)", e):
        return f"Pitch::Recip({num(m[1])}, {num(m[2])}, {num(m[3])})"
    return None


def closing(text, at, open_ch, close_ch):
    """The index just past the bracket closing the one at `at`."""
    depth = 0
    i = at
    while i < len(text):
        c = text[i]
        if c == '"':
            i = text.index('"', i + 1)
        elif c == open_ch:
            depth += 1
        elif c == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise ValueError("unbalanced")


def split_args(text):
    """Top-level comma-separated arguments."""
    args, depth, start = [], 0, 0
    for i, c in enumerate(text):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            args.append(text[start:i].strip())
            start = i + 1
    args.append(text[start:].strip())
    return args


def switch_body(text, method):
    start = text.index(method)
    switch = text.index("switch (", start)
    brace = text.index("{", switch)
    return text[brace + 1:closing(text, brace, "{", "}") - 1]


def cases(body):
    """`(labels, code, falls_through)` for each group of labels in a switch,
    `code` only the case's own statements."""
    labels = list(re.finditer(r"^\s*case (\d+):", body, re.M))
    out, pending = [], []
    for i, m in enumerate(labels):
        end = labels[i + 1].start() if i + 1 < len(labels) else len(body)
        code = body[m.end():end].strip()
        pending.append(int(m[1]))
        if not code:
            continue
        if code.startswith("{"):
            code = code[1:code.rindex("}")].strip() if code.endswith("}") else code[1:]
        last = i + 1 == len(labels)
        falls = not last and not re.search(r"\b(break|return);\s*$", code)
        out.append((pending, code, falls))
        pending = []
    return out


def depth_at(code, at):
    """Braces and parentheses open at `at`, and whether the statement there
    is the body of a braceless `if`, `else`, `for` or `while`."""
    braces = parens = 0
    for c in code[:at]:
        braces += (c == "{") - (c == "}")
        parens += (c == "(") - (c == ")")
    before = code[:at]
    head = before[max(before.rfind(";"), before.rfind("{"), before.rfind("}")) + 1:]
    braceless = re.search(r"\b(if|else|for|while)\b", head) is not None
    return braces, parens, braceless


def sound_calls(code):
    """Each `playLocalSound(...)` / `forLocalAmbience(...)`: `(kind, args, guarded)`."""
    found = []
    for m in re.finditer(r"\.(playLocalSound|forLocalAmbience)\s*\(", code):
        paren = m.end() - 1
        args = split_args(code[paren + 1:closing(code, paren, "(", ")") - 1])
        braces, _, braceless = depth_at(code, m.start())
        guarded = braces > 0 or braceless
        found.append((m[1], args, guarded))
    return found


class Events:
    def __init__(self):
        text = read("sounds", "SoundEvents.java")
        self.plain = dict(re.findall(r'(\w+) = register\w*\("([^"]+)"\)', text))
        sets = dict(re.findall(r'ResourceKey<BlockSoundSet> (\w+) = key\("([^"]+)"\)',
                               read("world", "level", "block", "sounds", "BlockSoundSets.java")))
        self.sets = {}
        for const, key in re.findall(
                r"BlockSoundCollection<[^=]+> (\w+) = registerForBlockSoundSet\w*\(\s*BlockSoundSets\.(\w+)",
                text):
            self.sets[const] = sets[key]

    def resolve(self, arg):
        arg = re.sub(r"\s+", "", arg)
        if m := re.fullmatch(r"SoundEvents\.(\w+)(?:\.value\(\))?", arg):
            return self.plain.get(m[1])
        # `SoundEvents.COBWEB.placeSound().orElseThrow()`.
        if m := re.fullmatch(r"SoundEvents\.(\w+)\.(break|step|place|hit|fall)Sound\(\)\.orElseThrow\(\)", arg):
            name = self.sets.get(m[1])
            return name and f"block.{name}.{m[2]}"
        return None


def row(kind, args, events):
    """`(sound, source, volume, pitch, local, delayed)` of one call, or why
    it isn't."""
    if kind == "forLocalAmbience":
        if len(args) != 3:
            return "arguments"
        sound, p, volume = args
        source = "AMBIENT"
        delayed = False
    elif len(args) in (6, 8):
        sound, source, volume, p = args[-5:-1]
        source = source.removeprefix("SoundSource.")
        if args[-1] not in ("true", "false"):
            return "distance delay"
        delayed = args[-1] == "true"
    else:
        return "arguments"
    name = events.resolve(sound)
    if name is None:
        return f"sound {sound!r}"
    v = re.fullmatch(FLOAT, volume.strip())
    p = pitch(p)
    if v is None or p is None:
        return "volume or pitch"
    return name, source, num(v[1]), p, kind == "forLocalAmbience", delayed


def global_rows(body, events):
    """`globalLevelEvent`'s `if (type == N) ... else ...` chain, each branch
    one sound."""
    rows = {}
    for labels, code, _ in cases(body):
        rest = set(labels)
        for m in re.finditer(r"(?:if \(type == (\d+)\)|else)\s*\{", code):
            brace = code.index("{", m.start())
            branch = code[brace + 1:closing(code, brace, "{", "}") - 1]
            calls = sound_calls(branch)
            if len(calls) != 1:
                continue
            n = int(m[1]) if m[1] else (rest.pop() if len(rest) == 1 else None)
            if n is None:
                continue
            rest.discard(n)
            got = row(calls[0][0], calls[0][1], events)
            if isinstance(got, tuple):
                rows[n] = got
    return rows


def main():
    events = Events()
    text = read("client", "renderer", "LevelEventHandler.java")
    rows, skipped = {}, []
    for labels, code, falls in cases(switch_body(text, "public void levelEvent")):
        if any(n in BY_HAND for n in labels):
            continue
        calls = sound_calls(code)
        if not calls:
            continue
        if falls:
            skipped.append((labels, "falls through"))
            continue
        if len(calls) != 1 or calls[0][2]:
            skipped.append((labels, f"{len(calls)} sounds" if len(calls) != 1 else "conditional"))
            continue
        got = row(*calls[0][:2], events)
        if not isinstance(got, tuple):
            skipped.append((labels, got))
            continue
        for n in labels:
            rows[n] = got
    globals_ = global_rows(switch_body(text, "public void globalLevelEvent"), events)
    rows.update(globals_)
    out = ["//! Generated by `tools/gen_level_sounds.py` from the decompiled vanilla `LevelEvent` sounds.",
           "", "use super::{LevelSound, Pitch};",
           "use crate::source::SoundSource;", "",
           "#[rustfmt::skip]", "pub(super) static LEVEL_SOUNDS: &[LevelSound] = &["]
    for n in sorted(rows):
        ev, src, vol, p, local, delayed = rows[n]
        out.append(f'    LevelSound {{ event: {n}, sound: "{ev}", source: SoundSource::{src.capitalize()}, '
                   f'volume: {vol}, pitch: {p}, local: {str(local).lower()}, delayed: {str(delayed).lower()} }},')
    out.append("];")
    open(OUT, "w").write("\n".join(out) + "\n")
    print(len(rows), "events; global:", sorted(globals_), "; by hand:", sorted(BY_HAND),
          "; left out:", skipped)


main()
