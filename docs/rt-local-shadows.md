# Ray-traced local shadows on 32-lane GPUs

The changes to eight replacement shaders are **affluentlizard's** ray-traced local-shadow fix for
CNF larp. The analysis and the shader changes are theirs. This build takes them from the
DelusionFix v1.7.2 port, written back to this tree's descriptor bound (`999999u` where
DelusionFix has `NULL_SLOT`).

Aimed at: lit and unlit squares and patches in local lights' light on floors and walls, with
ray-traced local shadows above Low, on GPUs with 32-lane waves (NVIDIA).

| Part | Programs | From |
|---|---|---|
| Whole-wave rules for deferred lighting (no cleanup passes) and the 64-lane trace pass | `f0c91b4d2578f5bf`, `eb9a057a81d18c42` | affluentlizard, via larp-dilih 1.2.3 and DelusionFix 1.6.0 |
| Atlas format, history reads, frozen tiles and tile word | traces `002e93a6cc2aa355`, `07c93bfb77fecebb`, `0e64f14fae060d04`, `96ccb14ef981fd85`, `dbdbf36298727135`; checkerboard trace `559d9f0184e15fe3`; filters `b1eb5db361c10621`, `c07823591d4c66c0` | affluentlizard |
| Whole-wave rule for the tile classification | `2620618869072a85` | DelusionFix (not affluentlizard's) |

- **Atlas.** The trace passes store each tile twice. The filter's input (`+576`) keeps the
  console's packed code; the copy the light draws read (`+608`) is plain visibility,
  `round(255 v)`, and history readers read it that way. The filters write plain visibility: a
  byte for 8-wide tiles, the same nibble twice for 4-wide tiles (bit 0 of the constants at `+0x88`).
- **Frozen tiles** take the history path where it is valid, instead of the console's
  neighbour-only fill. A fast occluder may leave a slight trail that fades.
- **Tile word.** One lane writes it to group memory; the others now take it from that lane
  (`WaveActiveBallot` + `WaveReadLaneAt`) with one tile per group, or after a group barrier
  with several.
- **Tile classification.** One lane is one 16 x 16-pixel tile. Without the rule each 32-lane half
  of a console wave used its own wave-wide values, and local lights showed lit and unlit squares.

Not taken: affluentlizard's lane-pair rules for the tiled shadow family (`CS_ShadowRenderTiled*`).

All of it changes shader translation, so the shader cache rebuilds these programs once.
