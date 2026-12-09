#!/usr/bin/env python3
"""Frame-pacing statistics for larp benchmark runs.

Reads frame logs written with LARP_FRAME_LOG=<file.csv> (crates/larp-gpu/src/framelog.rs)
or PresentMon CSVs (MsBetweenPresents / msBetweenPresents / FrameTime column), and prints
per run and, for several runs of one scene, the median and range of:

  avg FPS          frames / time
  1% low FPS       1000 / mean frame time of the slowest 1% of frames (as the F9 overlay)
  p99 ms           99th-percentile frame time
  >50ms            frames longer than 50 ms
  >budget          frames longer than --budget-ms (default 33.333, the 30 FPS cap) and their share
  longest miss run the longest run of consecutive frames past the budget
  max ms           the longest frame

With --trims, for larp logs with the trim columns (VRAM trimming, LARP_VRAM_TRIM / the
`vram_trimming` setting): the frames that had a budget-driven trim event, their frame times
against the other frames, and the frames in the half second after each; and the rendered FPS
against the displayed FPS (shown_per_frame, frame generation's pictures counted).

With --laps N each run is also cut into N equal-time slices and the first and last are
compared (frame times and, for larp logs, card/shared/committed memory), to show
degradation over a long driving loop.

Usage:
  python -I tools/benchstats.py run1.csv run2.csv run3.csv [--skip-s 5] [--budget-ms 33.333]
  python -I tools/benchstats.py --laps 4 loop20min.csv
  python -I tools/benchstats.py --trims trim-off.csv trim-on.csv
  python -I tools/benchstats.py --self-test
"""

from __future__ import annotations

import argparse
import csv
import math
import statistics
import sys
from dataclasses import dataclass, field

FRAME_COLUMNS = ("frame_ms", "MsBetweenPresents", "msBetweenPresents", "FrameTime")
MEM_COLUMNS = ("card_used_mb", "shared_used_mb", "committed_mb", "phys_free_mb", "pipelines")
EXTRA_COLUMNS = ("trim_events", "trimmed_mb", "vram_trimming", "shown_per_frame")


@dataclass
class Run:
    name: str
    frames: list[float]
    mem: dict[str, list[float]] = field(default_factory=dict)
    extra: dict[str, list[float]] = field(default_factory=dict)


def load(path: str, skip_s: float) -> Run:
    with open(path, newline="", encoding="utf-8-sig") as f:
        rows = list(csv.DictReader(f))
    if not rows:
        raise SystemExit(f"{path}: no rows")
    column = next((c for c in FRAME_COLUMNS if c in rows[0]), None)
    if column is None:
        raise SystemExit(f"{path}: none of the columns {FRAME_COLUMNS}")
    # PresentMon logs every process; keep the one with the most rows.
    if "Application" in rows[0]:
        counts: dict[str, int] = {}
        for r in rows:
            counts[r["Application"]] = counts.get(r["Application"], 0) + 1
        app = max(counts, key=counts.get)
        rows = [r for r in rows if r["Application"] == app]
    frames, mem = [], {c: [] for c in MEM_COLUMNS if c in rows[0]}
    extra = {c: [] for c in EXTRA_COLUMNS if c in rows[0]}
    elapsed = 0.0
    for r in rows:
        try:
            ms = float(r[column])
        except (TypeError, ValueError):
            continue
        elapsed += ms
        if elapsed < skip_s * 1000.0:
            continue
        frames.append(ms)
        for c in mem:
            try:
                mem[c].append(float(r[c]))
            except (TypeError, ValueError):
                mem[c].append(math.nan)
        for c in extra:
            try:
                extra[c].append(float(r[c]))
            except (TypeError, ValueError):
                extra[c].append(0.0)
    return Run(path, frames, mem, extra)


def trims(run: Run) -> str:
    """Trim events against frame times, and rendered against displayed FPS."""
    out = ["", f"{run.name}:"]
    ev = run.extra.get("trim_events")
    if ev is None:
        return chr(10) + run.name + ": no trim columns (a log from before the VRAM trimming setting)"
    on = run.extra.get("vram_trimming", [])
    out.append(f"  VRAM trimming: {'on' if any(on) else 'off'} ({sum(1 for v in on if v) } of {len(on)} frames on)")
    hit = [i for i, e in enumerate(ev) if e > 0]
    out.append(f"  frames with a trim event: {len(hit)} ({sum(ev):.0f} events, {sum(run.extra.get('trimmed_mb', [])):.0f} MB given back)")
    if hit:
        after = set()
        t = 0.0
        for i in hit:
            t = 0.0
            for j in range(i + 1, len(run.frames)):
                t += run.frames[j]
                if t > 500.0:
                    break
                after.add(j)
        after -= set(hit)
        rest = [run.frames[i] for i in range(len(run.frames)) if i not in after and i not in set(hit)]
        for name, sel in (("on a trim frame", [run.frames[i] for i in hit]), ("0.5 s after", [run.frames[i] for i in sorted(after)]), ("other frames", rest)):
            if sel:
                s = sorted(sel)
                out.append(f"  {name:16} n={len(sel):6}  mean {statistics.fmean(sel):6.2f} ms  p99 {percentile(s, 0.99):6.2f} ms  max {s[-1]:6.2f} ms")
    shown = run.extra.get("shown_per_frame")
    if shown and run.frames:
        secs = sum(run.frames) / 1000.0
        out.append(f"  rendered FPS {len(run.frames) / secs:.1f}, displayed FPS {sum(shown) / secs:.1f}")
    return chr(10).join(out)


def percentile(sorted_values: list[float], p: float) -> float:
    if not sorted_values:
        return math.nan
    k = (len(sorted_values) - 1) * p
    lo, hi = math.floor(k), math.ceil(k)
    return sorted_values[lo] + (sorted_values[hi] - sorted_values[lo]) * (k - lo)


def metrics(frames: list[float], budget_ms: float) -> dict[str, float]:
    if not frames:
        return {}
    total = sum(frames)
    s = sorted(frames)
    k = max(1, math.ceil(len(s) * 0.01))
    slowest = s[-k:]
    over = [ms > budget_ms for ms in frames]
    run = longest = 0
    for o in over:
        run = run + 1 if o else 0
        longest = max(longest, run)
    return {
        "frames": len(frames),
        "seconds": total / 1000.0,
        "avg_fps": len(frames) * 1000.0 / total,
        "low1_fps": 1000.0 / (sum(slowest) / k),
        "p99_ms": percentile(s, 0.99),
        "over50": sum(ms > 50.0 for ms in frames),
        "over_budget": sum(over),
        "over_budget_pct": 100.0 * sum(over) / len(frames),
        "longest_miss_run": longest,
        "max_ms": s[-1],
    }


ORDER = ["frames", "seconds", "avg_fps", "low1_fps", "p99_ms", "over50",
         "over_budget", "over_budget_pct", "longest_miss_run", "max_ms"]


def fmt(v: float) -> str:
    return f"{v:.0f}" if float(v).is_integer() else f"{v:.2f}"


def table(rows: list[tuple[str, dict[str, float]]]) -> str:
    head = ["run"] + ORDER
    lines = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    for name, m in rows:
        lines.append("| " + " | ".join([name] + [fmt(m[c]) for c in ORDER]) + " |")
    return "\n".join(lines)


def summary(all_m: list[dict[str, float]]) -> dict[str, str]:
    out = {}
    for c in ORDER:
        vals = [m[c] for m in all_m]
        out[c] = f"{fmt(statistics.median(vals))} ({fmt(min(vals))}-{fmt(max(vals))})"
    return out


def laps(run: Run, n: int, budget_ms: float) -> str:
    total = sum(run.frames)
    edges, acc, cut = [0], 0.0, 1
    for i, ms in enumerate(run.frames):
        acc += ms
        if cut < n and acc >= total * cut / n:
            edges.append(i + 1)
            cut += 1
    edges.append(len(run.frames))
    out = [f"\n{run.name}: {n} equal-time slices"]
    for li in range(len(edges) - 1):
        a, b = edges[li], edges[li + 1]
        m = metrics(run.frames[a:b], budget_ms)
        if not m:
            continue
        line = (f"  slice {li + 1}: avg {m['avg_fps']:.2f} fps, 1% low {m['low1_fps']:.2f}, "
                f"p99 {m['p99_ms']:.2f} ms, >50ms {m['over50']}, max {m['max_ms']:.1f} ms")
        for c, vals in run.mem.items():
            seg = [v for v in vals[a:b] if not math.isnan(v)]
            if seg:
                line += f", {c} {seg[0]:.0f}->{seg[-1]:.0f} (max {max(seg):.0f})"
        out.append(line)
    return "\n".join(out)


def self_test() -> None:
    frames = [33.3] * 990 + [60.0] * 5 + [40.0] * 5
    m = metrics(frames, 33.333)
    assert m["frames"] == 1000
    assert m["over50"] == 5
    assert m["over_budget"] == 10
    assert m["longest_miss_run"] == 10, m
    assert abs(m["low1_fps"] - 1000.0 / 50.0) < 1e-9, m
    assert abs(m["max_ms"] - 60.0) < 1e-9
    assert metrics([], 33.3) == {}
    assert abs(percentile([1.0, 2.0, 3.0, 4.0], 0.5) - 2.5) < 1e-9
    r = Run("t", [10.0] * 100, {"card_used_mb": list(range(100))})
    text = laps(r, 4, 33.3)
    assert text.count("  slice ") == 4, text
    print("self-test passed")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="*")
    ap.add_argument("--skip-s", type=float, default=0.0, help="seconds dropped from each run's start")
    ap.add_argument("--budget-ms", type=float, default=1000.0 / 30.0)
    ap.add_argument("--laps", type=int, default=0)
    ap.add_argument("--trims", action="store_true", help="trim events against frame times; rendered vs displayed FPS")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        self_test()
        return
    if not a.files:
        ap.error("no files")
    runs = [load(p, a.skip_s) for p in a.files]
    rows = [(r.name, metrics(r.frames, a.budget_ms)) for r in runs]
    rows = [(n, m) for n, m in rows if m]
    print(table(rows))
    if len(rows) > 1:
        s = summary([m for _, m in rows])
        print("\nmedian (range) over", len(rows), "runs:")
        print("| " + " | ".join(ORDER) + " |\n|" + "---|" * len(ORDER))
        print("| " + " | ".join(s[c] for c in ORDER) + " |")
    if a.laps > 1:
        for r in runs:
            print(laps(r, a.laps, a.budget_ms))
    if a.trims:
        for r in runs:
            print(trims(r))


if __name__ == "__main__":
    sys.exit(main())
