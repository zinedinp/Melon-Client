"""Per bench phase and thread group of melon.exe, from `xperf -a dumper` text of a kernel trace
(tools/bench-etw.ps1): time on a core, time waiting (by wait reason), time ready but not
running, context switches, hard faults, the hardware counters' IPC, LLC miss rate and misses
per 1000 instructions, and the functions the samples (LLC misses or timer) fall in. With page
fault and virtual allocation events (bench-etw.ps1 -Faults), where those come from, by stack.
With --addresses, the samples in the functions it matches by instruction address in melon.exe,
for tools/etw_lines.py to put source lines to.

python tools/etw_report.py dump.csv threads.txt [--out report.json]
"""

import argparse
import collections
import functools
import json
import re
import sys

MELON = "melon.exe"
# The counters bench-etw.ps1 asks for, by the names xperf gives them.
INSTRUCTIONS = "InstructionRetired"
CYCLES = "UnhaltedCoreCycles"
LLC_REFS = "LLCReference"
LLC_MISSES = "LLCMisses"
BRANCH_MISSES = "BranchMispredictions"
# Waits shorter than this in total per second are left out of the reasons.
MIN_REASON_MS_PER_S = 0.05
TOP_FUNCTIONS = 25
TOP_STACKS = 12
# Kernel and user frames of a wait's stack kept, after the scheduler's own.
KERNEL_FRAMES = 6
USER_FRAMES = 10
# The scheduler's and the tracer's frames on top of every wait, left out of the stacks.
SCHEDULER = re.compile(
    r"ntoskrnl\.exe!(Ki|KeWait|KeDelay|KeExpand|Etw|SwapContext|ExpWaitFor|ExfAcquirePushLock|ExpAcquire)"
)
# Addresses from here up are the kernel's.
KERNEL_SPACE = 0xFFFF800000000000
# Page fault and virtual memory events, by the dumper's names (DemandZeroFault, VirtualAlloc, ...).
FAULT_EVENT = re.compile(r".*fault$|copyonwrite$|virtual(alloc|free)$|virt(alloc|free)$")
# A fault's stack frames arrive soon after it; older pending faults are summed up then.
FAULT_FLUSH_US = 50_000
TOP_FAULT_STACKS = 15
# Instruction addresses kept for --addresses.
TOP_ADDRESSES = 400


def group_of(name):
    """A thread's group: its name without a trailing number, as thread_cpu.rs does."""
    name = name.strip()
    trimmed = name.rstrip("0123456789").rstrip("-_ #")
    return trimmed or name


def split_line(line):
    return [f.strip() for f in line.rstrip("\r\n").split(",")]


def pid_of(process):
    m = re.search(r"\((\s*\d+)\)\s*$", process)
    return int(m.group(1)) if m else None


class Columns:
    """Where an event's fields are, from the dump's header."""

    def __init__(self, names):
        self.names = names
        self.lower = [n.lower() for n in names]

    def find(self, *words, exclude=()):
        for i, n in enumerate(self.lower):
            if all(w in n for w in words) and not any(x in n for x in exclude):
                return i
        return None


class Stats:
    """One thread group's sums over one phase, in µs and counts."""

    def __init__(self):
        self.run = 0
        self.ready = 0
        self.wait = collections.Counter()
        self.switches = 0
        self.preempted = 0
        self.hard_faults = 0
        self.hard_fault_us = 0
        self.faults = collections.Counter()
        self.counters = collections.Counter()


class Trace:
    def __init__(self, names):
        self.names = names
        self.columns = {}
        self.phases = []  # (name, start µs)
        self.stats = collections.defaultdict(lambda: collections.defaultdict(Stats))
        self.samples = collections.defaultdict(collections.Counter)
        self.melon_pids = set()
        self.melon_tids = set()
        self.run_since = {}
        self.wait_since = {}
        self.ready_since = {}
        self.pending_pmc = None
        self.counted_switches = 0
        self.end = 0
        # Waits whose stacks are kept, by wait reason.
        self.stack_reasons = set()
        # The kept wait each thread last finished, until it is switched in.
        self.ended_wait = {}
        # Kept waits by the switch-in their stack belongs to: key, time, kernel and user frames.
        self.pending_stacks = {}
        self.stacks = collections.defaultdict(collections.Counter)
        self.stack_counts = collections.defaultdict(collections.Counter)
        # Faults and allocations waiting for their stack: (time, thread) to key, bytes, frames.
        self.pending_faults = {}
        self.fault_stacks = collections.defaultdict(collections.Counter)
        self.fault_bytes = collections.defaultdict(collections.Counter)
        # Functions whose samples are kept by address, and melon.exe's load address.
        self.address_pattern = None
        self.melon_base = None
        self.addresses = collections.Counter()

    def phase_at(self, t):
        name = "before"
        for phase, start in self.phases:
            if start > t:
                break
            name = phase
        return name

    def group(self, tid):
        return group_of(self.names.get(tid, "unnamed"))

    def at(self, tid, t):
        return self.stats[self.phase_at(t)][self.group(tid)]

    def is_melon(self, process):
        if process.lower().startswith(MELON):
            pid = pid_of(process)
            if pid is not None:
                self.melon_pids.add(pid)
            return True
        return pid_of(process) in self.melon_pids

    # Events.

    def cswitch(self, c, f):
        t = int(f[c.find("timestamp")])
        new_tid = int(f[c.find("new tid")])
        old_tid = int(f[c.find("old tid")])
        new_melon = self.is_melon(f[c.find("new process")])
        old_melon = self.is_melon(f[c.find("old process")])
        state = f[c.find("oldstate")]
        reason = f[c.find("wait reason")]
        self.end = max(self.end, t)
        if old_melon:
            self.melon_tids.add(old_tid)
            s = self.at(old_tid, t)
            if old_tid in self.run_since:
                s.run += t - self.run_since.pop(old_tid)
            s.switches += 1
            # A yield gives the core away by choice: waiting, not a preemption.
            if state.lower().startswith("wait") or reason == "WrYieldExecution":
                self.wait_since[old_tid] = (t, reason)
            else:
                s.preempted += 1
                self.ready_since[old_tid] = t
        if new_melon:
            self.melon_tids.add(new_tid)
            s = self.at(new_tid, t)
            if new_tid in self.ready_since:
                s.ready += t - self.ready_since.pop(new_tid)
            elif new_tid in self.wait_since:
                since, why = self.wait_since.pop(new_tid)
                s.wait[why] += t - since
                self.waited(new_tid, why, since, t)
            self.run_since[new_tid] = t
            # The switch's stack walk is the incoming thread's: where it waited.
            ended = self.ended_wait.pop(new_tid, None)
            if ended is not None:
                self.pending_stacks[(t, new_tid)] = (ended[0], ended[1], [], [])
        # The Pmc reading just before a switch, at its time, holds what the outgoing thread
        # counted since it came on.
        if self.pending_pmc and self.pending_pmc[0] == t:
            if old_melon:
                self.at(old_tid, t).counters.update(self.pending_pmc[1])
            self.counted_switches += 1
        self.pending_pmc = None

    def ready_thread(self, c, f):
        t = int(f[c.find("timestamp")])
        i = c.find("rdy", "tid")
        if i is None:
            i = c.find("threadid")
        tid = int(f[i])
        if tid in self.wait_since:
            since, why = self.wait_since.pop(tid)
            self.at(tid, t).wait[why] += t - since
            self.waited(tid, why, since, t)
            self.ready_since[tid] = t

    def waited(self, tid, why, since, t):
        """A wait ended: kept until the thread is switched in, where its stack comes."""
        if why in self.stack_reasons:
            self.ended_wait[tid] = ((self.phase_at(t), self.group(tid), why), t - since)

    def stack(self, c, f):
        """A frame; the kernel's and the user's part of one walk come as separate runs."""
        t, tid = int(f[c.find("timestamp")]), int(f[c.find("threadid")])
        pending = self.pending_stacks.get((t, tid))
        if pending is None:
            pending = self.pending_faults.get((t, tid)) or self.pending_faults.get((t, None))
        if pending is None:
            return
        frame = ", ".join(f[c.find("image!function"):])
        kernel = int(f[c.find("address")], 16) >= KERNEL_SPACE
        pending[2 if kernel else 3].append(frame)

    def fault(self, event, c, f):
        """A page fault or a virtual allocation of melon's, kept until its stack has come."""
        process = c.find("process")
        if process is None or not self.is_melon(f[process]):
            return
        t = int(f[c.find("timestamp")])
        self.end = max(self.end, t)
        i = c.find("threadid")
        tid = int(f[i]) if i is not None and f[i].lstrip("-").isdigit() else None
        if tid is not None and tid >= 0:
            self.melon_tids.add(tid)
        else:
            tid = None
        group = self.group(tid) if tid is not None else "unknown"
        phase = self.phase_at(t)
        self.stats[phase][group].faults[event] += 1
        size = 0
        base, end = c.find("base"), c.find("end", exclude=("process",))
        if base is not None and end is not None:
            try:
                size = max(int(f[end], 16) - int(f[base], 16), 0)
            except ValueError:
                size = 0
        if t - self.fault_flushed_at > 2 * FAULT_FLUSH_US:
            self.flush_faults(t - FAULT_FLUSH_US)
        self.pending_faults[(t, tid)] = ((phase, group, event), size, [], [])

    fault_flushed_at = 0

    def flush_faults(self, before=None):
        """Sums up the pending faults older than `before` (all of them without), by stack."""
        done = [k for k in self.pending_faults if before is None or k[0] < before]
        for k in done:
            key, size, kernel, user = self.pending_faults.pop(k)
            stack = "\n".join(fault_frames(kernel, user)) or "(no stack)"
            self.fault_stacks[key][stack] += 1
            self.fault_bytes[key][stack] += size
        self.fault_flushed_at = before if before is not None else self.fault_flushed_at

    def finish_stacks(self):
        """Every kept wait's time goes to its stack, below the scheduler's frames."""
        for key, us, kernel, user in self.pending_stacks.values():
            i = 0
            while i < len(kernel) and SCHEDULER.match(kernel[i]):
                i += 1
            frames = kernel[i:i + KERNEL_FRAMES] + [readable(fr) for fr in user[:USER_FRAMES]]
            stack = "\n".join(frames) or "(no stack)"
            self.stacks[key][stack] += us
            self.stack_counts[key][stack] += 1
        self.pending_stacks.clear()

    def pmc(self, c, f):
        t = int(f[c.find("timestamp")])
        values = {}
        for i, name in enumerate(c.names):
            if i == 0 or "timestamp" in c.lower[i] or "thread" in c.lower[i] or i >= len(f):
                continue
            try:
                values[name] = int(f[i], 0)
            except ValueError:
                continue
        self.pending_pmc = (t, values)

    def thread_name(self, c, f):
        tid = int(f[c.find("threadid")])
        name = f[c.find("threadname")].strip('"')
        if name and tid not in self.names:
            self.names[tid] = name

    def hard_fault(self, c, f):
        if not self.is_melon(f[c.find("process")]):
            return
        t = int(f[c.find("timestamp")])
        tid = int(f[c.find("threadid")])
        s = self.at(tid, t)
        s.hard_faults += 1
        i = c.find("elapsed")
        if i is not None:
            try:
                s.hard_fault_us += int(f[i])
            except ValueError:
                pass

    def sampled(self, c, f):
        if not self.is_melon(f[c.find("process")]):
            return
        t = int(f[c.find("timestamp")])
        # Function names may hold commas: the image!function fields sit between the CPU
        # and the last two fields (count and sample type).
        start = c.find("cpu") + 1
        middle = ", ".join(f[start:-2])
        parts = re.split(r", (?=[\w.\-]+!|Unknown\b)", middle)
        function = parts[-1] if parts else "?"
        self.samples[self.phase_at(t)][function] += 1
        if self.address_pattern and self.melon_base is not None and self.address_pattern.search(function):
            pc = c.find("prgrm") or c.find("programcounter") or c.find("pc")
            if pc is not None:
                self.addresses[(function, int(f[pc], 16) - self.melon_base)] += 1

    def image(self, c, f):
        """melon.exe's load address, which sample addresses count from."""
        name = c.find("filename")
        base = c.find("imagebase") or c.find("base")
        if name is None or base is None or not self.is_melon(f[c.find("process")]):
            return
        if f[name].strip('"').lower().endswith(MELON):
            self.melon_base = int(f[base], 16)

    def mark(self, f):
        m = re.search(r"phase (\w+)", ",".join(f[2:]))
        if m:
            self.phases.append((m.group(1), int(f[1])))


def read(path, trace):
    in_header = False
    handlers = {
        "cswitch": trace.cswitch,
        "readythread": trace.ready_thread,
        "pmc": trace.pmc,
        "hardfault": trace.hard_fault,
        "sampledprofile": trace.sampled,
        "threadname": trace.thread_name,
        "i-dcstart": trace.image,
        "i-start": trace.image,
        "stack": trace.stack,
    }
    with open(path, encoding="utf-8", errors="replace") as file:
        for line in file:
            if line.startswith("BeginHeader"):
                in_header = True
                continue
            if line.startswith("EndHeader"):
                in_header = False
                continue
            f = split_line(line)
            if not f or not f[0]:
                continue
            event = f[0].lower()
            if in_header:
                trace.columns[event] = Columns(f)
                continue
            if event == "mark":
                trace.mark(f)
                continue
            handler = handlers.get(event)
            if handler is None and FAULT_EVENT.match(event):
                handler = functools.partial(trace.fault, f[0])
            if handler and event in trace.columns:
                try:
                    handler(trace.columns[event], f)
                except (TypeError, ValueError, IndexError):
                    continue


def fault_frames(kernel, user):
    """A fault's place: the user frame it hit in, then melon's frames below; kernel frames
    only for a fault the kernel took on melon's behalf."""
    if not user:
        frames = [fr for fr in kernel if not re.search(r"ntoskrnl\.exe!(Mi|Ki|Mm|Etw|KeExpand)", fr)]
        return frames[:KERNEL_FRAMES]
    first = next((i for i, fr in enumerate(user) if "melon.exe!" in fr), None)
    if first is None:
        return [readable(fr) for fr in user[:USER_FRAMES]]
    kept = user[first:first + USER_FRAMES]
    if first > 0:
        kept = [user[0]] + kept
    return [readable(fr) for fr in kept]


def readable(frame):
    """A frame with a Rust v0 symbol cut down to its path's names."""
    image, _, symbol = frame.partition("!")
    if not symbol.startswith("_R"):
        return frame
    names, i = [], 2
    while i < len(symbol):
        if symbol[i].isdigit():
            j = i
            while j < len(symbol) and symbol[j].isdigit():
                j += 1
            n = int(symbol[i:j])
            name = symbol[j:j + n]
            if len(name) == n and n > 1 and (name[0].isalpha() or name[0] == "_") and name.replace("_", "a").isalnum():
                names.append(name)
                i = j + n
                continue
            i = j
        elif symbol[i] in "sB":
            # A disambiguator or a back reference: base-62 up to its '_'.
            end = symbol.find("_", i)
            i = len(symbol) if end < 0 else end + 1
        else:
            i += 1
    return f"{image}!{'::'.join(names)}" if names else frame


def summary(trace):
    trace.finish_stacks()
    trace.flush_faults()
    bounds = trace.phases + [("end", trace.end)]
    lengths = {}
    for (name, start), (_, end) in zip(bounds, bounds[1:]):
        lengths[name] = lengths.get(name, 0) + max(end - start, 1)
    out = {"phases": {}, "counted_switches": trace.counted_switches}
    for phase, groups in trace.stats.items():
        if phase not in lengths or phase in ("end", "done"):
            continue
        seconds = lengths[phase] / 1e6
        rows = {}
        total = collections.Counter()
        for group, s in groups.items():
            total.update(s.counters)
            rows[group] = row(s, seconds)
        top = trace.samples.get(phase, collections.Counter())
        sampled = sum(top.values())
        out["phases"][phase] = {
            "seconds": round(seconds, 2),
            "process": counters(total, seconds),
            "groups": dict(sorted(rows.items(), key=lambda kv: -kv[1]["cores"])),
            "sampled_functions": [
                {"function": fn, "share": round(n / sampled, 4), "samples": n}
                for fn, n in top.most_common(TOP_FUNCTIONS)
            ],
            "wait_stacks": wait_stacks(trace, phase, seconds),
            "fault_stacks": fault_stacks(trace, phase, seconds),
        }
    return out


def wait_stacks(trace, phase, seconds):
    """The phase's kept waits by stack, the costliest first."""
    out = []
    for (at, group, why), stacks in trace.stacks.items():
        if at != phase:
            continue
        counts = trace.stack_counts[(at, group, why)]
        for stack, us in stacks.items():
            out.append({
                "group": group,
                "reason": why,
                "ms_s": round(us / 1000 / seconds, 3),
                "waits_s": round(counts[stack] / seconds, 1),
                "stack": stack.split("\n"),
            })
    out.sort(key=lambda w: -w["ms_s"])
    return out[:TOP_STACKS]


def fault_stacks(trace, phase, seconds):
    """The phase's faults and allocations by stack, the most frequent first."""
    out = []
    for (at, group, event), stacks in trace.fault_stacks.items():
        if at != phase:
            continue
        sizes = trace.fault_bytes[(at, group, event)]
        for stack, n in stacks.items():
            out.append({
                "group": group,
                "event": event,
                "per_s": round(n / seconds, 1),
                "mib_s": round(sizes[stack] / seconds / (1 << 20), 2),
                "stack": stack.split("\n"),
            })
    out.sort(key=lambda w: -w["per_s"])
    return out[:TOP_FAULT_STACKS]


def counters(c, seconds):
    instr, cycles = c.get(INSTRUCTIONS, 0), c.get(CYCLES, 0)
    refs, misses = c.get(LLC_REFS, 0), c.get(LLC_MISSES, 0)
    return {
        "ipc": round(instr / cycles, 3) if cycles else None,
        "llc_miss_rate": round(misses / refs, 4) if refs else None,
        "llc_mpki": round(misses * 1000 / instr, 3) if instr else None,
        "branch_mpki": round(c.get(BRANCH_MISSES, 0) * 1000 / instr, 3) if instr else None,
        "llc_misses_per_s": round(misses / seconds) if seconds else None,
        "gcycles_per_s": round(cycles / seconds / 1e9, 3) if seconds else None,
    }


def row(s, seconds):
    us = seconds * 1e6
    reasons = {
        why: round(v / 1000 / seconds, 2)
        for why, v in s.wait.most_common()
        if v / 1000 / seconds >= MIN_REASON_MS_PER_S
    }
    return {
        "cores": round(s.run / us, 3),
        "ready_ms_s": round(s.ready / 1000 / seconds, 2),
        "wait_ms_s": round(sum(s.wait.values()) / 1000 / seconds, 1),
        "wait_reasons_ms_s": reasons,
        "switches_s": round(s.switches / seconds),
        "preempted_s": round(s.preempted / seconds, 1),
        "hard_faults_s": round(s.hard_faults / seconds, 2),
        "hard_fault_ms_s": round(s.hard_fault_us / 1000 / seconds, 2),
        "faults_s": {k: round(v / seconds, 1) for k, v in s.faults.most_common()},
        **counters(s.counters, seconds),
    }


def fmt(v, digits=2):
    return "-" if v is None else f"{v:.{digits}f}"


def table(out):
    lines = []
    if not out["counted_switches"]:
        lines.append("note: no counter readings matched a context switch; the counter columns are empty")
    for phase, p in out["phases"].items():
        pr = p["process"]
        lines.append("")
        lines.append(
            f"== {phase} ({p['seconds']} s): IPC {fmt(pr['ipc'])}, LLC miss rate {fmt(pr['llc_miss_rate'] and pr['llc_miss_rate'] * 100, 1)} %, "
            f"LLC MPKI {fmt(pr['llc_mpki'])}, branch MPKI {fmt(pr['branch_mpki'])}"
        )
        lines.append(
            f"  {'group':<22}{'cores':>6}{'ready':>8}{'wait':>8}{'sw/s':>7}{'pre/s':>7}{'IPC':>6}{'LLC%':>6}{'MPKI':>6}{'hf/s':>6}  top waits (ms/s)"
        )
        for group, r in p["groups"].items():
            if r["cores"] < 0.005 and r["ready_ms_s"] < 0.5 and not r["faults_s"]:
                continue
            waits = ", ".join(f"{k} {v}" for k, v in list(r["wait_reasons_ms_s"].items())[:3])
            rate = r["llc_miss_rate"]
            lines.append(
                f"  {group[:22]:<22}{r['cores']:>6.2f}{r['ready_ms_s']:>8.1f}{r['wait_ms_s']:>8.0f}{r['switches_s']:>7}{r['preempted_s']:>7.0f}"
                f"{fmt(r['ipc']):>6}{fmt(rate and rate * 100, 0):>6}{fmt(r['llc_mpki'], 1):>6}{r['hard_faults_s']:>6.1f}  {waits}"
            )
        if p["sampled_functions"]:
            lines.append(f"  samples by function ({out['sample_source']}):")
            for f in p["sampled_functions"][:12]:
                lines.append(f"    {f['share'] * 100:5.1f} %  {f['function'][:110]}")
        faults = {g: r["faults_s"] for g, r in p["groups"].items() if r["faults_s"]}
        if faults:
            lines.append("  faults and allocations per second:")
            for g, kinds in sorted(faults.items(), key=lambda kv: -sum(kv[1].values())):
                lines.append(f"    {g[:22]:<22}" + ", ".join(f"{k} {v}" for k, v in kinds.items()))
        for w in p.get("fault_stacks", [])[:10]:
            size = f", {w['mib_s']} MiB/s" if w["mib_s"] else ""
            lines.append(f"  {w['group']} {w['event']}: {w['per_s']}/s{size}")
            for frame in w["stack"]:
                lines.append(f"      {frame[:120]}")
        for w in p.get("wait_stacks", [])[:8]:
            lines.append(f"  {w['group']} {w['reason']}: {w['ms_s']} ms/s in {w['waits_s']} waits/s")
            for frame in w["stack"]:
                lines.append(f"      {frame[:120]}")
    return "\n".join(lines)


def thread_names(path):
    names = {}
    try:
        with open(path, encoding="utf-8", errors="replace") as file:
            for line in file:
                for pair in line.strip().split("|"):
                    tid, _, name = pair.partition("=")
                    if tid.strip().isdigit():
                        names[int(tid)] = name
    except FileNotFoundError:
        print(f"no thread list at {path}: threads stay unnamed", file=sys.stderr)
    return names


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("dump")
    parser.add_argument("threads")
    parser.add_argument("--out")
    parser.add_argument("--samples", default="LLC misses", help="what triggered the samples: LLC misses, or timer when that was refused")
    parser.add_argument("--stacks", default="", help="wait reasons whose stacks to sum up, comma-separated (WrPushLock)")
    parser.add_argument("--addresses", help="regex of melon.exe functions whose samples to keep by address (cull_columns)")
    args = parser.parse_args()
    trace = Trace(thread_names(args.threads))
    trace.stack_reasons = {r for r in args.stacks.split(",") if r}
    if args.addresses:
        trace.address_pattern = re.compile(args.addresses)
    read(args.dump, trace)
    if not trace.phases:
        print("no phase marks in the trace: everything counts as one phase", file=sys.stderr)
    out = summary(trace)
    unmatched = [n for n in trace.columns if re.search("fault|virt|alloc", n) and not FAULT_EVENT.match(n) and n != "hardfault"]
    if unmatched:
        print(f"note: fault or allocation events not read: {', '.join(unmatched)}", file=sys.stderr)
    out["sample_source"] = args.samples
    if trace.address_pattern:
        if trace.melon_base is None:
            print("note: melon.exe's load address is not in the trace: no addresses", file=sys.stderr)
        total = sum(trace.addresses.values())
        out["addresses"] = [
            {"function": fn, "rva": f"0x{rva:x}", "samples": n, "share": round(n / total, 4)}
            for (fn, rva), n in trace.addresses.most_common(TOP_ADDRESSES)
        ]
    print(table(out))
    if args.out:
        with open(args.out, "w", encoding="utf-8") as file:
            json.dump(out, file, indent=1)


if __name__ == "__main__":
    main()
