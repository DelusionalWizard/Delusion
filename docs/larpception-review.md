# LarpCeption review (2026-12-09)

Fork: https://github.com/larpalpatin/LarpCeption (33 commits, 2026-12-06 to 12-08), cloned read-only
to `..\bench\research\larpception-src\repo`. Its base is larp v1.1.12 plus the "REA" branch,
then upstream v1.2.0 to v1.2.3 merged in; ours is a different line, so nothing applies as a
patch. Every change has to be ported by hand and A/B tested in the game.

## Mouse skipping and character flicking on fast swipes: `d2f1ae8`

Our `crates/larp-hle/src/mouselook.rs` is a port of the same Darner `mousehook.rs` the fork
fixed, and had the same three faults:

| Fault | Effect | Ported |
|---|---|---|
| Counts older than 100 ms dropped (`STALE_US`) | A frame or streaming hitch past 100 ms (at 30 fps, 3 frames) threw a whole swipe away: the camera "skips" | Yes: 350 ms |
| Second look camera shares the first's counts only within 1.5 ms by the wall clock | While the orbit and first-person cameras blend, a slow frame put the second past 1.5 ms: one camera turned, the other didn't, and the character flicked between them | Yes: same engine tick (engine ms clock) within 45 ms, else 2.5 ms |
| `WM_INPUT` drained by the title's message loop, once a frame | At 30-40 fps a 1-8 kHz mouse's messages arrive in bursts | Yes: own `THREAD_PRIORITY_HIGHEST` raw-input thread (`LARP_RAWINPUT_THREAD=0` reverts) |

Left out on purpose: the fork's anti-judder smoother (`LARP_MOUSE_SMOOTH`, emits 78% of slow
motion and carries the rest) and its 150 ms "look hold" fade. Both change how slow aiming
feels, and the request was that slow aiming stays the same. Counts and scaling are unchanged.

## CPU optimisations: what the fork has and we don't

Already in ours: denormal flush (`8d01271` = our E15 `console_float_mode`), cull-first
(`fb4b1e4`), the slotfree cursor (partly, `60a89e7`), BCPack decoding (ours is scalar).

Not in ours, by expected value for 1% lows on the test laptop (small and targeted first):

| Commit | What | Size | Why first |
|---|---|---|---|
| `28cdbec` | Mip/loaded textures created off `Host::submit` (`LARP_MIPS_PRECREATE`) | +50 | Fork measured 3.4-7.8 ms single-submit spikes while streaming: a 1%-low cause while driving |
| `dc1fbbe` (part) | RT counters in device-local VRAM; `LARP_CORES=spread` | +221 | Small; RT counters avoid PCIe atomics on full-screen RT |
| `009337a` | Normal-priority reaper, best-fit texheap packing | +53 | Small |
| `53abddc` + `f4064c7` | Faster `heap_buffers` pass (interval index, CoW held-set, inline watch slots) | +1,200 | The per-frame heap pass is a known CPU cost; larger port |
| `2a03005` (heapahead part) | Heap pass run ahead on its own worker at present | +400 | Moves that pass off the render thread |
| `10aa4f2` (state-cache part) | Redundant D3D12 setter cache in `draw.rs` | +500 | Cuts command-list CPU cost |
| `c884a22` / `5794626` | BindCache, async Opus, 3-way lighting split | +5,000 | Large; the lighting split changes how the title's render work is split up, highest risk |
| `9b9beb9` | libdeflate inflate, AVX2 BCPack | +15,500 | Load-time / streaming CPU; vendored C library |
| `556ef52` + `2a03005` | larp-recomp (title code recompiled) | +10,000 | Largest risk; the fork itself had to make the render part opt-in after a 0x887A0006 hang (`bbb4175`) |

None of these was ported in this pass: each needs its own in-game A/B on the driving route,
and several touch the same files. Suggested order: `28cdbec`, then the `dc1fbbe` RT counters,
then the heap-pass pair.
