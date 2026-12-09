#!/usr/bin/env python3
"""Report on one bench run, or compare several, from their run folders (tools/run-bench.ps1).

Each run folder holds frames.csv (LARP_FRAME_LOG), larp.log and ended.txt. The report:
  - finds where the world starts: the `render phases are built` line (the menu's pipeline
    hold ends) minus the `frame log:` line, plus 13 s of loading, as in AI_HANDOFF E8;
  - scores the in-world frames with benchstats.metrics, plus freezes (frames over 500 ms),
    the seconds they cost, the median of the other frames, and pipelines created in world;
  - compares several runs over the same in-world length (the shortest run's), so the
    numbers are like for like;
  - warns when a run spent under 3 minutes in the world (too short to count);
  - says why a run ended badly, from its exit code and the end of its log.

Usage:
  python -I tools/runreport.py <run folder or label> [more ...] [--window-s N] [--root DIR]
A bare label is looked for under --root (default %LOCALAPPDATA%\\larp\\bench).
"""

from __future__ import annotations

import argparse
import csv
import datetime as dt
import importlib.util
import os
import re
import statistics
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOADING_S = 13.0
MIN_WORLD_S = 180.0
FREEZE_MS = 500.0
BUDGET_MS = 1000.0 / 30


def benchstats():
    spec = importlib.util.spec_from_file_location("benchstats", HERE / "benchstats.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules["benchstats"] = mod
    spec.loader.exec_module(mod)
    return mod


ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\S+?)Z?\s+(\w+)\s+(.*)$")


def log_lines(path: Path) -> list[tuple[dt.datetime | None, str, str]]:
    out = []
    if not path.exists():
        return out
    for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = ANSI.sub("", raw)
        m = STAMP.match(line)
        if m:
            try:
                t = dt.datetime.fromisoformat(m.group(1))
            except ValueError:
                t = None
            out.append((t, m.group(2), m.group(3)))
        else:
            out.append((None, "", line))
    return out


def first_time(lines, needle: str):
    for t, _, text in lines:
        if t is not None and needle in text:
            return t
    return None


def diagnose(exit_code: int | None, lines) -> str | None:
    """One line on why a run ended badly (after delusion-launcher's tasks.rs diagnose)."""
    tail = "\n".join(text for _, _, text in lines[-300:]).lower()
    if exit_code == 0 and "panicked" not in tail:
        return None
    code = "unknown" if exit_code is None else (f"0x{exit_code & 0xFFFFFFFF:08X}" if exit_code < 0 or exit_code > 0xFFFF else str(exit_code))
    if "device_removed" in tail or "device removed" in tail or "device_hung" in tail or "887a0005" in tail or "887a0006" in tail:
        why = "the graphics driver stopped responding (device removed). Update the driver; if it repeats, lower the card budget"
    elif "out of memory" in tail or "e_outofmemory" in tail or "commit limit" in tail or "paging file" in tail:
        why = "Windows ran out of memory. Close other apps, and let Windows manage the page file"
    elif "no replacement shaders" in tail:
        why = "the replacement shaders were not found (LARP_SHADER_REPLACE)"
    elif "d3d12core" in tail and "not found" in tail or "sdl3.dll" in tail:
        why = "a runtime file is missing beside larp.exe (D3D12\\, SDL3.dll)"
    elif "panicked" in tail:
        m = re.search(r"panicked at ([^\n]+)", tail)
        why = "larp panicked" + (f" at {m.group(1)[:160]}" if m else "")
    elif exit_code == -1073741819 or exit_code == 3221225477:
        why = "an access violation (0xC0000005): see the end of larp.log"
    elif exit_code == 1 and "ctrl" in tail:
        why = "closed from the console"
    else:
        why = "see the end of larp.log"
    return f"exit {code}: {why}"


class RunData:
    def __init__(self, folder: Path, bs):
        self.folder = folder
        self.name = folder.name
        self.lines = log_lines(folder / "larp.log")
        ended = folder / "ended.txt"
        self.exit = None
        if ended.exists():
            m = re.search(r"exit code (-?\d+)", ended.read_text(errors="replace"))
            self.exit = int(m.group(1)) if m else None
        self.problem = diagnose(self.exit, self.lines) if ended.exists() else "no ended.txt: still running, or the script was stopped"
        start = first_time(self.lines, "frame log:")
        built = first_time(self.lines, "render phases are built")
        self.world_s = (built - start).total_seconds() + LOADING_S if start and built else None
        self.rows = []
        frames = folder / "frames.csv"
        if frames.exists():
            with frames.open(newline="") as f:
                self.rows = list(csv.DictReader(f))
        if self.world_s is None and self.rows:
            self.world_s = 0.0
        self.world = [r for r in self.rows if self.world_s is not None and float(r["t_ms"]) / 1000 >= self.world_s]
        self.in_world_s = (float(self.world[-1]["t_ms"]) - float(self.world[0]["t_ms"])) / 1000 if len(self.world) > 1 else 0.0
        emulated = [text for _, _, text in self.lines if "console instructions" in text and "emulated=" in text]
        self.emulated = emulated[-1] if emulated else None

    def window(self, seconds: float | None):
        if seconds is None or not self.world:
            return self.world
        t0 = float(self.world[0]["t_ms"]) / 1000
        return [r for r in self.world if float(r["t_ms"]) / 1000 < t0 + seconds]


def score(rows, bs) -> dict[str, float]:
    ms = [float(r["frame_ms"]) for r in rows]
    if not ms:
        return {}
    m = bs.metrics(ms, BUDGET_MS)
    freezes = [x for x in ms if x > FREEZE_MS]
    m["freezes>500ms"] = len(freezes)
    m["s lost to freezes"] = sum(freezes) / 1000
    rest = [x for x in ms if x <= FREEZE_MS]
    m["median ms (no freezes)"] = statistics.median(rest) if rest else 0.0
    if "pipelines" in rows[0]:
        m["pipelines made"] = float(rows[-1]["pipelines"]) - float(rows[0]["pipelines"])
    if "pipeline_held_ms" in rows[0]:
        m["held for pipelines s"] = (float(rows[-1]["pipeline_held_ms"]) - float(rows[0]["pipeline_held_ms"])) / 1000
    return m


def memory(rows) -> str:
    def col(c):
        return [float(r[c]) for r in rows if r.get(c) not in (None, "")]
    try:
        used, budget = col("card_used_mb"), col("card_budget_mb")
        return (f"VRAM {min(used):.0f}-{max(used):.0f} MB of {budget[-1]:.0f}; shared max {max(col('shared_used_mb')):.0f}; "
                f"committed max {max(col('committed_mb')):.0f}; free RAM min {min(col('phys_free_mb')):.0f}")
    except (KeyError, ValueError):
        return "no memory columns"


def table(names, scores, bs) -> str:
    keys = []
    for s in scores:
        for k in s:
            if k not in keys:
                keys.append(k)
    width = max(len(k) for k in keys) + 2
    cols = [max(len(n), 10) + 2 for n in names]
    out = ["".ljust(width) + "".join(n.rjust(c) for n, c in zip(names, cols))]
    for k in keys:
        out.append(k.ljust(width) + "".join((bs.fmt(s[k]) if k in s else "-").rjust(c) for s, c in zip(scores, cols)))
    return "\n".join(out)


def resolve(arg: str, root: Path) -> Path:
    p = Path(arg)
    if p.is_dir():
        return p
    if (root / arg).is_dir():
        return root / arg
    sys.exit(f"no run folder {arg} (looked in {root})")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("runs", nargs="+")
    ap.add_argument("--window-s", type=float, default=None, help="in-world seconds to compare (default: the shortest run's)")
    ap.add_argument("--root", default=os.path.join(os.environ.get("LOCALAPPDATA", ""), "larp", "bench"))
    a = ap.parse_args()
    bs = benchstats()
    runs = [RunData(resolve(r, Path(a.root)), bs) for r in a.runs]
    for r in runs:
        start = f"{r.world_s:.0f} s into the frame log" if r.world_s is not None else "not found"
        print(f"{r.name}: world starts {start}; {r.in_world_s / 60:.1f} min in world; {len(r.world)} frames")
        if r.in_world_s < MIN_WORLD_S:
            print(f"  WARNING: under {MIN_WORLD_S / 60:.0f} minutes in the world; too short to count as a result")
        if r.problem:
            print(f"  ENDED BADLY: {r.problem}")
        print(f"  {memory(r.world)}")
        if r.emulated:
            print(f"  console instructions (last report): {r.emulated[-160:]}")
    usable = [r for r in runs if r.world]
    if not usable:
        return
    if len(usable) == 1:
        r = usable[0]
        print("\nWHOLE IN-WORLD PART")
        print(table([r.name], [score(r.world, bs)], bs))
        return
    window = a.window_s or min(r.in_world_s for r in usable)
    print(f"\nFIRST {window:.0f} s IN WORLD (like for like)")
    print(table([r.name for r in usable], [score(r.window(window), bs) for r in usable], bs))


if __name__ == "__main__":
    main()
