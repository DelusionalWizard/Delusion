# CNF (larp) — priority list from the forks and research packs (2026-12-09)

Sources read (unpacked under `..\bench\research\`, read only, nothing run from them):
- **DropItLikeItsHot (larp-dilih) 1.2.4.2**: a CNF fork with community ports. Its CHANGELOG cites
  measured wins (RTX 5080, 1440p, usually 1-2 runs each, so treat as leads, not proof).
- **LARP-no-rtx-fix 1.2**: the software ray-tracing patch. **Ported** (commit 2404183, see the end).
- **larp-research-2026-12-08 v2/v3** (v3 supersedes v2) and **research-pack-2026-12-07**: another
  team's measured notes on their own tree. Includes 24 upstream larpcity PR patches with a triage.

Ranked against **our own measured losses** (AI_HANDOFF §Results, RTX 5060 Laptop 8 GB):
(1) the title thread held while pipelines are made: ~20 % of in-world time on a cold cache,
freezes up to 10.8 s; (2) a ~40 ms CPU-side typical frame with the GPU idle; (3) VRAM over
budget (7.0-7.2 GB of 6.9) and 20 GB committed on 16 GB of RAM.

Our tree has **none** of the dilih switches below (grep of `crates/`, `apps/`: zero hits each).

| # | Change | Where from | Their evidence | Hits our loss | Size / risk |
|---|---|---|---|---|---|
| 1 | **Skip a draw whose pipeline isn't made yet** instead of holding the title thread (`LARP_COMPILE_ASYNC`, on by default; cull, compute/bake and full-screen passes still wait) + **`LARP_FIRST_DRAW`** (pipelines created in play jump the queue) | dilih `pipeline/make.rs` `skips_while_made` | "a 7.7 s frame and 108 frames over 50 ms in the first 5 min" removed (the same 7.7 s worst frame as our new-cold-r1) | **(1) directly** | Medium (make.rs, draw path). Fidelity: an object may be missing for a few frames the first time it appears. Gated, so it can be turned off |
| 2 | **Prepare shaders before play** (`larp precompile --used-only --if-needed`: makes recorded pipelines with the game closed, on every core) + `LARP_WARM_ROOT_SKIP` (faster warm start) | dilih `apps/larp/src/precompile.rs`, `pipeline/blobs.rs`; research pack §2.5 (cold blob load 596 s vs 42.6 s warm) | Removes the in-play compiles after the first session | (1) cold starts | Small-medium (101-line command + blob skip) |
| 3 | **Title render/record threads at job-thread priority, priority boost kept, denormals flushed** (`LARP_RECORD_SIDE` priority part, `LARP_PRIORITY_BOOST=keep`, `LARP_DENORMALS=flush`, all on by default) | dilih `placement.rs` (+ `recordside.rs` 1,182 lines, from the GIMZZY fork) | Frames >50 ms 20.6 and 15.5/min → 0.4 and 2.6/min, worst 222/131 → 51/56 ms (two 5-min pans) | (2) stutter, audio crackle late in a session | Denormals + boost: ~60 lines, low risk. The full record side is large, so do it second |
| 4 | **Texture cache cap on 8-12 GB cards** (`LARP_KEPT_AUTO_CAP`, 1/24 of target, 128-512 MB), empty texture blocks returned past 85 % of budget, a memory watch that trims only past budget | dilih `mips.rs`, `settings.rs` (1.2.4, 1.2.4.1) | 24 GB card: no more 14→20 GB growth and device-removed crash; 8-12 GB: kept detail stops crowding streaming | **(3) directly** | Small-medium. Check our 20-min VRAM loop before and after |
| 5 | **Copy/buffer path made ahead**: `LARP_COPY_SLABS` + `LARP_ONE_MAKER`, `LARP_BUFFER_AHEAD`, `LARP_HEAP_AHEAD`, `LARP_WC_KEEP` + `LARP_MEMORY_SAVER` (all on by default in dilih) | dilih `copyslab.rs` (1,647), `bufahead.rs` (529), `heaps.rs`, `wcdemand.rs` (437) | 34.7 vs 32.7 fps, long frames 7.4 vs 13.8/min; buffer ahead 6.0 vs 13.8/min; heap ahead 33.3 vs 31.7 fps (heap ahead grew memory 100-120 MB/min at first, so watch RAM) | (2) | Large. Port one at a time and A/B each |
| 6 | Small upstream perf fixes: **#1230** skip untouched empty command lists, **#1557** dedup fixed-function state (OMSetBlendFactor/DepthBounds), **#1065** partial root-constant updates, `LARP_HEAPFEED_SHARDS` (~10 ms/frame of lock wait in dilih's sample), `LARP_INFLATE=fast` (~7 ms/frame on the dstorage threads) | research `community-delta/patches`, dilih | Upstream-merged. #1065 priced small by the research pack | (2) | Small each. #1230 needs care with fences |
| 7 | **Bind-walk CPU** (descriptor tables + root views = 93 % of the per-draw bind walk in the research pack's flight; their "item-8 gate") | research v3 §3.1-3.2, `docs/ITEM8-DESIGN.md` | Design only, not yet flown even there | (2) | Large. First measure whether our 40 ms has the same shape (Tracy/`-CardTimes`) |
| 8 | Picture/stability fixes worth carrying: #1858 static sampler order (NVIDIA square shadows), NVIDIA shader heap size (0x887A0005 removals), `LARP_NV_USER_ZERO` (black/grey objects on NVIDIA), XMA overlap fix (#722, audio crackle), #3033 / #1735 / #2537 races | dilih 1.2.3-1.2.4, research cherry-pick plan | Bug fixes | Fidelity, crashes | Small-medium. #1858 invalidates the pipeline cache once |
| 9 | mimalloc global allocator (#2100) | upstream | 1.25x on translation | — | **Last**: re-baselines every other number |

Not applicable / checked: #1419 (raise `read_record` spin budget): our `read_record` has no budget
(it spins until clean), so nothing to raise. Research packs' copy-queue batching: their own
measurement found no effect. hdr-larp: no HDR provider here, so it does nothing on this tree.

**Suggested order:** 1 → 3 (denormals + boost only) → 4 → 2 → 5 (one at a time) → 6 → 8. Each one
gets an A/B with `tools/run-bench.ps1` before the next. Items 1 and 3 attack the two losses we
measured.

## Done in this pass: software ray tracing (LARP-no-rtx-fix)

- `LARP_SOFT_RT=1` (`run-bench.ps1 -SoftRT`): `sites::plan` lists no program, so every BVH walk
  stays in the translated shader and runs on the emulated node test (`emit/intersect.rs`).
- Improvements over the package: the switch is in `larp_shader::SWITCHES`, so the shader cache
  keeps soft and hardware translations apart (the package said "delete `cache\shaders`"). Only
  the replacement shaders that trace with hardware ray queries (`.views`) are left out, not the
  whole folder. `rt.rs` names the switch when the card has no ray tracing.
- Off by default: on the RTX 5060 hardware RT is faster. **Unverified:** not yet run on any
  card. A smoke test on the RTX 5060 with `-SoftRT` would show whether it renders, and how slow it is.
- Not ported: the package's `LARP_ALLOW_NO_RT` gate (from DelusionFix; our tree never exits on a
  no-RT card, it warns), and its launcher, options and FSR packaging.

## bandaid 1.0.4: CPU fixes (read 2026-12-09)

bandaid is a CPU-focused fork (README "What bounds the frame"). Its finding matches ours: frames
are CPU-bound. At the start of a heavy frame the title's frame threads waited for a free core
34-44 % of the time. **Moving work between threads or changing priorities did not shorten
frames; only doing less work did.** Its README gives no FPS before/after numbers. The research
pack also found no in-tree evidence for bandaid's "30 % CPU" claim. So port what cuts work, and
A/B each change. None of its ~35 switches are in our tree.

| Rank | Change (bandaid switch) | Why it matters here | Size |
|---|---|---|---|
| B1 | **Pipeline pack**: `LARP_COMPILE_ASYNC`/`LARP_PIPE_SKIP=wide` (skip a draw until its pipeline is made), `LARP_MESH_WARM` (a mesh pipeline's first draw done on the worker, so the driver's late compile is not in a frame), `LARP_PIPE_PRELOAD` (pipelines first made in play are made at the next start's menu) | Same target as #1 above. bandaid and dilih both ship it on by default. MESH_WARM adds the driver-side part (research: mesh pipelines 216 ms each) | Medium; take bandaid's `pipeline/make.rs` + `created.rs` as the reference |
| B2 | `LARP_D3D12_BACKGROUND=0` (the D3D12 runtime's background shader optimisation off) | The driver's background compiler threads compete for the same cores; the research pack saw ten of them at 91-94 % for 67-93 s | Tiny |
| B3 | Patch console-only instructions in place: `LARP_PATCH_CLZERO` (bandaid) and `LARP_PATCH_WAITS` (`monitorx`/`mwaitx`, dilih) | AMD-only instructions **fault on Intel**. Our tree handles each fault in software (one exception per `clzero` loop, per wait). Patching does it once. Our next run logs the fault count at info (`console instructions emulated=`), so we can price it before porting | Medium (code patching; bandaid's `console_insn.rs` 1,498 lines vs ours) |
| B4 | Cut copy work: `LARP_INPLACE` (write-backs copied from title memory where it lies, no CPU copy), `LARP_COPY_FAST` (sort and merge adjacent copies), `LARP_FEED_COPY=unlocked`, `LARP_EXEC_BATCH` (adjacent executes as one submission), `LARP_TRIM` | Less total CPU work per frame, which is bandaid's own conclusion | Medium-large each |
| B5 | `LARP_HOST_DEDUPE` (state a host list already has is not sent again), `LARP_PIECES=fast` | Per-draw CPU, our ~40 ms frame | Medium |
| B6 | Audio off the title's threads: `LARP_APU_AHEAD`, `LARP_DSP_AHEAD`, `LARP_OPUS=lib`; streaming: `LARP_INFLATE=libdeflate` (also in dilih, ~7 ms/frame on its dstorage threads) | Frees title-thread time | Medium (libopus/libdeflate are C deps) |
| B7 | `LARP_QOS=high` (Windows does not park the process on E-cores) | Hybrid Intel CPU like the i7-14650HX | Tiny |
| B8 | `LARP_DEFER` (recording on worker threads), `LARP_EXEC_HELP` | Biggest change in bandaid, but by its own finding moving work only helps if cores are free. Ours may differ (24 threads). Measure core saturation first | Large (1,601 lines) |

bandaid measured these as **no gain** (don't port): `LARP_HEAPFEED_SHARDS`, `LARP_HELD_LATELY`,
`LARP_REGIONS_FAST`, `LARP_SPIN_YIELD`, `LARP_HOT_COUNTERS`, `LARP_DSTORAGE_SCRATCH`,
`LARP_BCPACK_AVX2`. That contradicts dilih's ~10 ms/frame lock-wait figure for shards, so
item 6's shards entry is demoted.

## QOL for the DelusionFix redo (the package players get)

DelusionFix's package (`C:\Games\DelusionFix-phase3`): `configure.cmd` (game folder, resolution,
licences into `options.ini`), `series-x.cmd`/`series-s.cmd` → `bin\launch.ps1`, `options.ini`
(frame rate, resolution, stream budget, licences, `warm = all|used|off`), `logs\`, `cache\`,
`data\`, `bindings.ini`. Our tree already has keyboard and mouse (`gameinput/mnk.rs`,
`mouselook.rs`), `larp nvprofile` and DRED.

**Package and launch (first):**
1. Same layout as DelusionFix (`options.ini`, `configure.cmd`, `series-x/s.cmd`, `bin\launch.ps1`),
   so existing users' folders, saves and caches carry over.
2. **delusion-launcher** (the source you sent): it targets exactly this layout. It needs a
   `larp hardware` command (GPU, VRAM, RAM, threads, display, battery, storage) that we don't
   have; that's small. Its recommender already has a test for the RTX 5060 Laptop (Series S,
   1080p, DLSS Quality = 1280x720 internal). Its self-updater must point at our releases.
3. **Prepare shaders before play** (dilih "Preparing shaders" window with a progress bar, runs
   only when something changed) and `warm = used` by default (bandaid). Fixes the first-start
   experience, our biggest loss.
4. Crash diagnosis in plain English (delusion-launcher `tasks.rs`; the bench version is now in
   `tools/runreport.py`), plus `larp zip-logs` (dilih, from larp-frontier): one zip of the logs,
   settings and crash log with the Windows user name removed, for bug reports.
5. **Safe settings** (dilih): known-bad values (blocky shadow tiles, AMD glass crash, sky blocks)
   are held to safe ones with one log line; the game never refuses to start over a setting.
6. Carry over from an older version (dilih launcher): settings, saves, caches and `controls.ini`
   moved or copied from the previous folder.
7. NVIDIA profile at first Play (`larp nvprofile`, one admin prompt; the 2048/1024 MiB shader
   heap fix against 0x887A0005), and DRED breadcrumbs for one start after a device-removed crash.

**In game:**
8. F10 menu and F9/F1 performance panel with CPU time, GPU time and card idle split
   (bandaid's panel tells you which side bounds the frame), drawn on its own thread.
9. Intro skip, Exit Game in the pause menu, photo-mode saving to Pictures, stuck-mouse-button
   and cursor-clip fixes, pad-only cursor hiding (dilih 1.2.4 QOL, all small upstream PRs).
10. Controls: dilih's per-situation key prompts and `controls.ini` defaults (E for vehicles, Q
    to refuel), DualSense triggers and light bar with hot-plug, per-situation mouse
    sensitivity.
11. Picture options: exposure, LumaSharpen, vibrance, no vignette, HDR10, ultrawide output with
    HUD placement, first-person mode and FOV.
12. 8 GB cards: dilih's texture cache cap and memory watch ("memory running low, save and
    restart" warning after 3 looks), and `vram_limit` (keep larp under a share of VRAM for OBS
    or a browser).

**Skip or defer:** dilih's MFG Unlocker downloader (a third-party DLL), weather fix (check its
picture first), mimalloc.

## Memory leaks (checked 2026-12-09)

| Leak | Status in our tree | Fix |
|---|---|---|
| **Placed-view padding** (dilih 1.2; larp-homie a3e5531/d569e10): the title leaves stack garbage in description padding, so every view is a "new shape". The shape table fills at about 11 min; after that every placed view is a table entry that is never freed (13.9 M entries in 30 min; RAM runs out, Windows pages, and frames **and audio** stall at 30-40 min) | **Present** (ours cleared only resource words 1/13 for resource keys, not for view shapes) | **Ported** (`canonical_placed`, `LARP_PLACED_PADDING=0` turns it off). Likely part of our 20-22 GB committed. Unverified until a 20-min run |
| Views without a resource kept for the run (larp-homie 97bf394, bandaid `LARP_VIEW_LEAKS`): 16.7 GB after 70 min | Same path; with padding fixed the table should stop filling | Add the 1 M ownerless cap as a safety net. Small |
| Kept-texture cache with no cap (dilih 1.2.4.1 `LARP_KEPT_AUTO_CAP`): VRAM 14 → 20 GB on 24 GB cards, then device removed | No cap in ours | Port: cap at 1/24 of the target (128 MB-1 GB). Also our over-budget VRAM on 8 GB |
| Empty texture heaps held until 94 % of budget (dilih 1.2.4.1) | Not checked yet | Port with the cap: return them past 85 % |
| Stale buffer slots keep their buffers (larpcity #905, dilih `LARP_KEPT_SWEEP`): VRAM creeps 6-11 MB/min | Not in ours | Port, off by default first, A/B in the 20-min loop |
| NVIDIA driver shader cache in our process (dilih 1.2, bandaid `LARP_DRIVER_CACHE_TRIM`) | Not in ours | Port the trim, but not dilih's once-a-minute address-space walk (it caused a hang every minute in 1.2.1) |
| Per-frame allocations (larpcity #2226 copyback, #2338 bufobj) | Not checked | Small; check against ours |
| Memory watch (dilih 1.2.4): once-a-minute slope log, "memory running low, save and restart" notice | Not in ours | Port. It's a diagnosis tool for players' bug reports |

## Audio crackle (checked 2026-12-09)

| Cause / fix | Status in our tree | Action |
|---|---|---|
| Memory leak above → paging stalls audio at 30-40 min | Present | **Ported** (padding) |
| Opus: a fresh 46 KB buffer per packet on the title's audio thread (heap lock stalls the mixer; dilih 1.2.3) | Present (`apu.rs`) | **Ported**: one kept buffer per thread |
| Denormal floats: reverb tails decay into denormals, which run 10-100x slower; the mixer misses its 5 ms blocks after 20-30 min (dilih 1.2.3 `LARP_DENORMALS=flush`) | Not in ours | Port (~40 lines). Also item 3 above |
| XMA decoder starves when every core is busy (15-30 fps): Pro Audio thread class, 60 ms decoded ahead, hold/refill of dry voices (dilih `LARP_AUDIO_PRIORITY`, `_BUFFER_MS`, `LARP_XMA_HOLD_MS`, `_REFILL`) | Not in ours. **Our 18 fps is exactly that case** | Port; medium |
| Clicks at XMA buffer seams: ours decodes each context from a cold state and ignores the overlap buffer (`audio.rs`: "keep decoder state there if a title's seams turn out audible") | Ours has the cold-seam clicks (not dilih 1.2.2's 1 KiB overflow, which came with their carry code) | Port `LARP_XMA_CARRY` **with** larpcity 29ba7abf8's 16-byte marker (PR #722), never the 1.2.2 version |
| Opus decoders per voice, not reused | Ours keeps one per stream (OK) | — |
| Convolution reverb CPU (scalar convolver; larpcity #1824 real FFT) | Ours already uses an FFT convolver | — |
| Audio work on the title's threads (bandaid `LARP_APU_AHEAD`, `LARP_DSP_AHEAD`, `LARP_AUDIO_MIX_UNLOCK`) | Not in ours | Later; bandaid has no numbers |
| XMA tables built once per frame length (bandaid, ~14 % less decoder time, bit-identical) | Not checked | Small |

## DelusionFix (original repo, read 2026-12-09)

Cloned read-only to `..\bench\research\DelusionFix` (69 commits, v1.0 → v1.7.2). Its first commit
is **our `src.zip` plus 14 files changed**, so its own fixes apply directly. Most later releases
are ports from dilih, CNF extras, larp-homie and upstream, already covered above.

**Applied in this pass (from its first release, `d0d091e`; unverified in game):**
- **8 GB card mode** (`cardmem::low_vram()`, on under 10 GiB of budget; `LARP_LOW_VRAM=0` off,
  `=1` forces it): copies placed only under half the budget (4/5 elsewhere), shadow card copies
  capped at 384 MB and mapped windows at 768 MB, idle copies let go sooner under pressure, 1 MiB
  shadow window grid, 32 MB texture heap blocks (less fragmentation), sparse tiles freed after
  250 ms idle under pressure, bind-pool buffers only placed when the card has room. Aimed straight
  at our 7.0-7.2 GB used of a 6.9 GB budget.
- **Descriptor caches freed after 16 idle command-list resets** (`draw.rs`): they used to
  accumulate across hundreds of lists.
- **Audio: reverb streams no longer go silent.** Ours silenced any DSP stream that wasn't 1024-frame
  mono convolution; now 512-frame blocks convolve too and everything else passes through dry
  with its gain ramp.
- Pipeline builds catch a panic (the pipeline is skipped and its waiters released, not a process
  abort); AMD cards use fewer compile workers (AMD compiler crashes); `LARP_PIPELINE_WORKERS=n`.
- Shadow windows stop at adjacent card-owned ranges (`regions::clamp_window_around_taken`).
- DLSS frame generation: no back-to-back present after a late frame.
- Input: the F10 menu closing no longer swallows input forever (400 ms), and resting sticks no
  longer count as "a button held".

**Not applied:** its first 1440p back-buffer change (a regression it fixed in `4d8883a`; ours
already has the fixed formula) and `quad_pipeline` → `ready_async` (goes with the pipeline-freeze
port, #1).

**Still worth taking from later releases:**

| Fix | Commit | Why |
|---|---|---|
| Memory-watch lesson: never trim an 8 GB card that is simply full; trim only past the budget, notice after 3 looks | `e7fcdcc` (v1.7.2 hotfix) | Their v1.7.0 crawled within minutes on 8 GB cards. Use this version when we port the memory watch |
| Ownerless placed views capped (`SHAPE_NUMBERS_KEPT`) + `HostHeap::remake` (black squares on shape reuse) | v1.4.0 | Safety net behind the padding fix |
| Shadow snapshot pool capped at 64 MiB, freed outside the lock; idle staging trimmed after 5 s; `LARP_HOST_RAM_FLOOR_MB` (2 GB) pressure trim | v1.4.0 | Unbounded RAM growth; our 16 GB machine dropped to 279 MB free |
| Pipeline blob write queue capped (128 MiB / 1,024 jobs) | v1.5.2-exp.1 | RAM spike while a cold cache fills |
| PR #763: `LARP_PIPELINE_DROP_GRACE_MS`, pooled XApu/XMA buffers | v1.3.2 | Driving hitches, long-session crackle |
| WDDM residency priorities (targets HIGH, streamed textures NORMAL) | `50d4185` | 8 GB: the driver evicts cold textures before frame targets |
| 8 GB switches: `LARP_STREAM_AUTO`, `LARP_TEX_BLOCK_MB`, `LARP_ALIAS_RESIDENCY` | `65c7a8a` | Off by default; A/B on our card |
| D3D12 guards (self-copies, empty depth clears, query resolve bounds), stale `.tmp` cache names, top-level `WM_CLOSE`, checked Agility RVAs | `1dfce89`, `f3767d3`, `3cd77ee`, `2baafa9` | Small crash fixes |
| Readback seqlock race (#1774) | `e67d988` | Correctness |
| AMD 64-lane wave sum of 16-bit floats | `753a8aa` (v1.7.1) | AMD picture fix |
| `LarpGpuFixer.exe` (unblock files, force the high-performance GPU, check runtimes) | `larp-gpu-fixer/` | Package QOL for the redo |

**Not needed here:** the `host::sweep` GPU drain (v1.4.0, "5-second stalls"): our tree settles
in the submission path, not in a sweep. `precise_sleep` frame pacing: ours already runs a 1 ms
timer period.

## Done in E12 (2026-12-09, unverified in game)

From the DelusionFix table above: residency priorities, the RAM caps (snapshot pool, idle
staging, view images, descriptor slots, blob queue), the D3D12 guards, the `.tmp` and `WM_CLOSE`
fixes, the readback seqlock, and the RT local-shadow fix (affluentlizard, via DelusionFix 1.7.2).
`LarpGpuFixer` is now part of the launcher (`launcher/src/gpufix.rs`).

**VRAM trimming, redone:** `cardmem::governor` gives memory back paced across frames
(smoothed figures, hysteresis, a per-frame allowance, recently kept textures protected) in place
of one-loop drops and budget pressing. `LARP_VRAM_GOVERNOR=0` restores the old way for A/B.

**Still to take:** `LARP_STREAM_AUTO` / `LARP_TEX_BLOCK_MB` / `LARP_ALIAS_RESIDENCY` (off by
default there, conflict here), the AMD 16-bit wave sum (`753a8aa`), v1.3.2's audio pooling and
denormals (hand port with the audio pass),. The launcher now drives our build (E13: `larp hardware`,
`package/`, `tools/make-package.ps1`); `larp vulkan-check` is not needed until a Vulkan backend.
