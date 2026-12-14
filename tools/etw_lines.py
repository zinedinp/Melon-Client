"""Source lines and instructions to the sample addresses etw_report.py --addresses kept: per
address its inlined functions and lines (llvm-symbolizer over melon.pdb), summed per source
line, and the instructions around the busiest ones (llvm-objdump).

The counters' samples land a few instructions late (skid): the load that missed is usually
just before the marked instruction.

python tools/etw_lines.py report.json melon.exe [--out lines.txt]
"""

import argparse
import collections
import json
import os
import re
import shutil
import struct
import subprocess
import sys

# Addresses whose instructions are shown, the busiest first.
TOP_DISASSEMBLY = 12
# Instructions shown before and after each of them.
BEFORE = 10
AFTER = 3
TOP_LINES = 40


def image_base(exe):
    """The PE file's preferred load address, which llvm-objdump's addresses count from."""
    with open(exe, "rb") as file:
        head = file.read(4096)
    pe = struct.unpack_from("<I", head, 0x3C)[0]
    magic = struct.unpack_from("<H", head, pe + 24)[0]
    if magic == 0x20B:
        return struct.unpack_from("<Q", head, pe + 24 + 24)[0]
    return struct.unpack_from("<I", head, pe + 24 + 28)[0]


def tool(name):
    found = shutil.which(name)
    if not found:
        sys.exit(f"{name} is missing: install LLVM (winget install LLVM.LLVM)")
    return found


def symbolize(exe, rvas):
    """Per address its frames, innermost first: (function, file:line)."""
    text = subprocess.run(
        [
            tool("llvm-symbolizer"),
            f"--obj={exe}",
            # The copy beside the exe: the path in the exe is the build's, which a rebuild overwrites.
            f"--pdb={os.path.splitext(exe)[0]}.pdb",
            "--inlining",
            "--relative-address",
            "--demangle",
        ],
        input="\n".join(rvas) + "\n",
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    out = []
    for block in text.strip().split("\n\n"):
        lines = block.strip().splitlines()
        frames = []
        for function, place in zip(lines[::2], lines[1::2]):
            frames.append((short_function(function), short_place(place)))
        out.append(frames)
    return out


def short_function(name):
    """Without generic arguments and hashes: `melon::game::level_meshes::cull_columns`."""
    depth, kept = 0, []
    for ch in name:
        if ch == "<":
            depth += 1
        elif ch == ">":
            depth -= 1
        elif depth == 0:
            kept.append(ch)
    return re.sub(r"::h[0-9a-f]{16}$", "", "".join(kept)).rstrip(":")


def short_place(place):
    """`src/game/level_meshes.rs:1234`, from the workspace or a crate's name on."""
    place = place.replace("\\", "/")
    m = re.search(r"/(src|crates|library)/.*", place)
    if m:
        place = m.group(0).lstrip("/")
    return re.sub(r":(\d+):\d+$", r":\1", place)


def foreign(place):
    """Whether a source place is std's or a dependency's."""
    return "rust/library/" in place or "/.cargo/" in place or place.startswith("??")


def disassemble(exe, base, start, stop):
    """(address, instruction) from `start` to `stop`, as image-relative addresses."""
    text = subprocess.run(
        [
            tool("llvm-objdump"),
            "-d",
            "--no-show-raw-insn",
            f"--start-address=0x{base + start:x}",
            f"--stop-address=0x{base + stop:x}",
            exe,
        ],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    out = []
    for line in text.splitlines():
        m = re.match(r"\s*([0-9a-f]+):\s+(.*)", line)
        if m:
            out.append((int(m.group(1), 16) - base, m.group(2).strip()))
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("report")
    parser.add_argument("exe", help="the melon.exe the trace ran, its melon.pdb beside it")
    parser.add_argument("--out")
    args = parser.parse_args()
    with open(args.report, encoding="utf-8") as file:
        addresses = json.load(file).get("addresses") or []
    if not addresses:
        sys.exit("no addresses in the report: run etw_report.py with --addresses")
    total = sum(a["samples"] for a in addresses)
    frames = symbolize(args.exe, [a["rva"] for a in addresses])
    lines = []

    by_line = collections.Counter()
    chain_of = {}
    for a, chain in zip(addresses, frames):
        if not chain:
            continue
        # The innermost frame of the workspace's own code, std's and crates' inlined into it.
        own = next((i for i, (_, place) in enumerate(chain) if not foreign(place)), 0)
        place = chain[own][1]
        by_line[place] += a["samples"]
        inner = " < ".join(f.rsplit("::", 1)[-1] for f, _ in chain[: own + 1])
        chain_of.setdefault(place, inner)
    lines.append(f"{total} samples in the matched functions, by the workspace's source line:")
    for place, n in by_line.most_common(TOP_LINES):
        lines.append(f"  {n / total * 100:5.1f} %  {place:<55} {chain_of[place]}")

    base = image_base(args.exe)
    counts = {int(a["rva"], 16): a["samples"] for a in addresses}
    lines.append("")
    lines.append(f"Busiest addresses, {BEFORE} instructions before (skid: the miss is usually just before):")
    for a, chain in list(zip(addresses, frames))[:TOP_DISASSEMBLY]:
        rva = int(a["rva"], 16)
        lines.append("")
        where = " < ".join(f"{f} ({p})" for f, p in chain[:3])
        lines.append(f"{a['rva']}  {a['samples']} samples ({a['share'] * 100:.1f} %)  {where}")
        # Wide enough that decoding from the middle of an instruction falls in step before `rva`.
        code = disassemble(args.exe, base, max(rva - BEFORE * 8 - 32, 0), rva + AFTER * 8)
        at = next((i for i, (addr, _) in enumerate(code) if addr >= rva), len(code))
        for addr, instruction in code[max(at - BEFORE, 0):at + AFTER]:
            n = counts.get(addr, 0)
            mark = ">>" if addr == rva else "  "
            hits = f"{n:5}" if n else "     "
            lines.append(f"  {mark} {hits}  0x{addr:x}  {instruction}")

    text = "\n".join(lines)
    print(text)
    if args.out:
        with open(args.out, "w", encoding="utf-8") as file:
            file.write(text + "\n")


if __name__ == "__main__":
    main()
