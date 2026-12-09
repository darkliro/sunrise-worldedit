# WorldEdit parity audit — 2026-12-09

Scope: **EngineHub WorldEdit 7.4** (Java plugin/Fabric mod), its documented
command set and semantics. Reference command inventory:
`EngineHub/WorldEditDocs` `source/commands.rst`, which lists **188 command
topics** across 14 categories (aliases and subcommands included).

Audit target: `crates/sunrise-worldedit` plus the live adapter in
`crates/sunrise-gameplay/src/game/worldedit_server.rs`.

Percentages are estimates, not mechanical pass rates. A command counts only when
its sunrise equivalent exists; a functional score additionally discounts
semantic differences (flags, direction defaults, entity/biome data, chunk
loading, datafixers). Confidence is roughly ±5 points per area.

## Headline

| Measure | Result |
|---|---|
| Raw documented command-topic coverage | **35 / 188 = 18.6 %** |
| Unweighted average of functional area scores | **49.5 %** |
| Weighted parity across all areas | **58.5 %** |
| Weighted parity across the core builder path | **69.2 %** |

The gap between 19 % and 59 % is deliberate breadth: WorldEdit's 188 topics are
dominated by brushes, tools, navigation, climate/utility, snapshots and
scripting, of which this crate implements almost none. The core editing path —
selection, region ops, clipboard, patterns/masks, schematics, history, states,
config, performance and server integration — is much closer.

## 1. Command-surface coverage

Counts are WorldEdit documentation topics per category. Sunrise equivalents are
matched by behaviour, not by name.

| WorldEdit category | WE topics | Sunrise equivalents | Coverage |
|---|---:|---:|---:|
| General | 24 | 5 (`undo`, `redo`, `clearhistory`, `limit`, `fast`) | 20.8 % |
| Navigation | 7 | 0 | 0 % |
| Selection | 19 | 13 | 68.4 % |
| Region | 19 | 8 | 42.1 % |
| Generation | 13 | 0 | 0 % |
| Schematic & clipboard | 14 | 9 | 64.3 % |
| Tools | 30 | 0 | 0 % |
| Super pickaxe | 4 | 0 | 0 % |
| Brushes | 25 | 0 | 0 % |
| Biome | 4 | 0 | 0 % |
| Chunk | 3 | 0 | 0 % |
| Snapshot | 7 | 0 | 0 % |
| Scripting | 2 | 0 | 0 % |
| Utility | 17 | 0 | 0 % |
| **Total** | **188** | **35** | **18.6 %** |

Selection equivalents: `//pos1`, `//pos2`, `//sel`, `//wand`, `//contract`,
`//shift`, `//outset`, `//inset`, `//size`, `//count`, `//distr`, `//expand`,
`//expand vert`.

Region equivalents: `//set`, `//replace`, `//walls`, `//faces`, `//outline`,
`//hollow`, `//overlay`, `//stack`/`//move`.

Clipboard/schematic equivalents: `//schem save|load|list|delete`, `//copy`,
`//cut`, `//paste`, `//rotate`, `//flip`.

Not counted: `//desel`, `//clearhistory` also exists in General, `/module` and
`/import` are Sunrise extras with no WorldEdit counterpart.

## 2. Functional parity by area

Weight = importance to the common builder workflow, not command count. Scores
are semantic: a present command with missing flags or different geometry loses
points.

| # | Area | Weight | Score | Weighted |
|---:|---|---:|---:|---:|
| 1 | Selection, wand and analysis | 12 | 75 % | 9.00 |
| 2 | Region editing | 13 | 60 % | 7.80 |
| 3 | Clipboard and transforms | 12 | 78 % | 9.36 |
| 4 | Patterns | 7 | 55 % | 3.85 |
| 5 | Masks | 7 | 72 % | 5.04 |
| 6 | Schematics and module storage | 6 | 65 % | 3.90 |
| 7 | History and undo | 5 | 80 % | 4.00 |
| 8 | Block states, rotation and NBT | 7 | 70 % | 4.90 |
| 9 | Entities and biomes | 5 | 5 % | 0.25 |
| 10 | Config, permissions and limits | 5 | 75 % | 3.75 |
| 11 | Protection and audit | 3 | 25 % | 0.75 |
| 12 | Performance and chunk safety | 5 | 60 % | 3.00 |
| 13 | Server integration and UX | 4 | 70 % | 2.80 |
| 14 | Brushes, tools and super pickaxe | 4 | 2 % | 0.08 |
| 15 | Generation | 2 | 0 % | 0.00 |
| 16 | Navigation, utility, chunks, snapshots, scripting | 3 | 0 % | 0.00 |
| | **Total** | **100** | | **58.48 %** |

Unweighted average of the 16 scores: **49.5 %**.

Core builder path (areas 1–8, 10, 12, 13; total weight 83): **69.2 %**.

## 3. Why each score

### Selection, wand and analysis — 75 %

Covered: `//wand`, `//pos1/2`, `//sel cuboid|sphere|cylinder`, `//desel`,
`//size`, `//count`, `//distr`, `//expand` (amount/direction/`vert`),
`//contract`, `//shift`, `//outset`, `//inset`, facing-based defaults,
particle outline, shape-aware edits.

Lost points: no `//hpos1/2`, `//chunk`, `//trim`, `//pos`, polygon/convex/
ellipsoid selectors or multi-point selections; `//size` has no `-c`;
`//distr` has no `-c/-d/-m` or pagination; `//expand vert` uses hard-coded
`-64..319` rather than dimension build limits; no per-world session object.

### Region editing — 60 %

Covered: `//set`, `//replace` with masks, `//walls`, `//faces`, `//outline`,
`//hollow` with thickness/pattern, `//overlay`, `//stack`, `//move`.
Selection updates after stack/move.

Lost points: no `//center`, `//smooth`, `//snowsmooth`, `//naturalize`,
`//regen`, `//deform`, `//line`, `//curve`, `//forest`, `//flora`, `//update`.
`//stack`/`//move` only accept `-a` and six cardinal directions, not WorldEdit's
full offset/`-e`/`-b`/`-m`/`-r`/`-s` argument set. `//hollow` uses an axis-based
interior test; WorldEdit documents Manhattan-distance thickness, which is not
exactly matched (needs a parity fixture before claiming equivalence).

### Clipboard and transforms — 78 %

Covered: copy-time origin, relative paste, `-a`, `-o`, `-s`, `-n`, `-v`,
`-m <sourceMask>`; Y/X/Z rotation; six-way flip including up/down; block-entity
NBT carries through the engine; copy/paste across worlds is guarded by
`world_id`.

Lost points: `//copy` and `//cut` do not accept `-m`; `//paste -e/-b` is parsed
but unsupported; no entities, biomes, `//revolve`, `/clearclipboard`, clipboard
footprint/clear, or interpolation; unloaded chunks are skipped.

### Patterns — 55 %

Covered: exact states, properties, weighted `%` patterns, deterministic
per-coordinate picking, canonical namespace-preserving states, block-entity NBT
through clipboard.

Lost points: no dynamic patterns (`#clipboard`, `#existing`, `#hand`, `#pos1`,
`#origin`, `#surface`, `#roof`, `#side`, `#wall`, `#biome`, `#x/#y/#z`,
`#world`, `#var`); no NBT-in-pattern; RNG sequence differs; modded rotation is
partial.

### Masks — 72 %

Covered: exact/property masks, `!`, `&`, `^`, `|`/`,`, parentheses, `%N`,
`#existing`, `#solid`, `#liquid`, `#opaque`, registry-backed block tags through
`MaskContext`, source masks in paste and copy/cut where wired.

Lost points: no terrain-relative masks (`#surface`, `#roof`, `#side`, `#wall`,
`#offset`, `#above`, `#below`), `#light`, `#sky`, region/selection masks
(`#region`, `#sel`, `#dregion`, `#clipboard`, `#world`, `#biome`), global masks,
or `/gmask`.

### Schematics and module storage — 65 %

Covered: Sponge v3 `.schem` save/load/list/delete, gzip, palette, block
entities, `DataVersion` field; native `SWEM`/`SWEZ` compressed modules with
hot-reload cache and injection API; registry-ID-independent storage.

Lost points: no datafixers (older/newer `DataVersion` is not migrated), no
entity or biome data, no legacy `.schematic`, no `//schem formats/share`, no
`//export`; per-dimension height limits are hard-coded.

### History and undo — 80 %

Covered: `//undo [n]`, `//redo [n]`, `//clearhistory`, configurable depth,
before/after block + block-entity snapshots, world guard on replay, history
recorded when queued jobs finish.

Lost points: no cross-player undo (`/undo <player>`), no per-world history
store, no entity/biome history, no snapshot persistence, unloaded targets are
skipped, `//fast` still records history rather than optionally dropping it.

### Block states, rotation and NBT — 70 %

Covered: canonical textual states, property subset matching, Y rotation for
facing/axis/orientation/rail/stairs/doors/rotation 0–15/wall/fence keys, X/Z
best-effort 3D rotation, block-entity `x/y/z` rewriting, structure-void skip.

Lost points: not the exhaustive per-block state model; up/down and multi-face
semantics are partial; modded properties often rotate partially; signs/banners
keep own rotation under X/Z; no entity rotation; no datafixer layer.

### Entities and biomes — 5 %

`-e`/`-b` are parsed and warn; the engine has no entity or biome model, no
entity clipboard, no biome copy/paste, no entity history, no butcher/entity
commands.

### Config, permissions and limits — 75 %

Covered: `worldedit.toml` via env/local file, modules dir, wand item, history
depth, `max_volume`, `budget_per_tick`, particle interval, default expand,
`fast`, per-player node grants with `*`, operator-level fallback, `//limit`.

Lost points: no permission-plugin hook (none exists in the workspace), no block
allow/deny lists, no `/worldedit reload`, timeout, placement or global-mask
config, no per-world limits.

### Protection and audit — 25 %

Covered: world-border guard, `log::info!(target: "sunrise_worldedit", …)`,
in-memory history as an undo audit trail.

Lost points: no WorldGuard/claim/RegionGuard integration (no such crate here),
no region-level permissions, no persistent block log, no rollback tool.

### Performance and chunk safety — 60 %

Covered: `EditJob` chunk grouping, `budget_per_tick`, per-tick queue drained
from the level tick, `//fast`, volume limit, deterministic jobs, single-thread
server model.

Lost points: live writes still call `level_set_with_flags` per block;
`notify_chunk` is a no-op, so no section/multi-block batching; unloaded chunks
are skipped rather than loaded; full `Vec<BlockChange>` is built before
applying; no async/parallel edit engine.

### Server integration and UX — 70 %

Covered: command interception before Brigadier, tab completion wired into
suggestions, UUID session keys, wand and clipper clicks, per-tick selection
particles, config loading, audit logging, disconnect cleanup.

Lost points: commands are not registered in the Brigadier dispatcher, so no
`/help` entry or permission pruning; no `//world`, CUI handshake, `//drawsel`
toggle, navigation commands, or snapshot commands; no claim/permission plugin.

### Brushes, tools and super pickaxe — 2 %

Only the selection wand and the Sunrise-specific clipper exist. No `/brush`,
`/tool`, super pickaxe, far wand, flood fill, tree, cycler, replacer, gravity,
smooth, heightmap or mask/range/material brush options.

### Generation — 0 %

No `//sphere`, `//hsphere`, `//cyl`, `//hcyl`, `//cone`, `//pyramid`,
`//hpyramid`, `//generate`, `//genbiome`, `//feature`, `//structure`,
`/forestgen` or `/pumpkins`.

### Navigation, utility, chunks, snapshots, scripting — 0 %

No `/unstuck`, `/ascend`, `/descend`, `/ceil`, `/thru`, `/jumpto`, `/up`;
no `//fill`, `//drain`, `//fixwater`, `//fixlava`, `//removeabove/below/near`,
`//replacenear`, `//snow`, `//thaw`, `//green`, `//extinguish`, `/butcher`,
`/remove`, `//calc`; no `/chunkinfo`, `/listchunks`, `/delchunks`; no
`/snapshot`; no CraftScripts.

## 4. What the percentages mean in practice

- A builder who uses **selection + set/replace/walls/faces/hollow/overlay +
  copy/paste/rotate/flip + masks + undo + `.schem`** gets a recognisably
  WorldEdit experience: roughly **70 %** of that path.
- A server owner who expects **permission plugins, WorldGuard, brushes,
  snapshots, generation and navigation** gets roughly **half** the product, with
  the operational core present but the platform breadth absent.
- A plugin/mod developer expecting WorldEdit's **API/extent/session model** or
  runtime registration will not find it; the crate is a compile-time Rust
  library with a fixed command tree.

## 5. Largest remaining points, in order

1. **Entities and biomes (5 % area, 5 weight)** — the only P1 semantic hole.
2. **Region command breadth (60 %)** — center/smooth/climate/regen/line/curve.
3. **Brushes and tools (2 %)** — the biggest single command-surface block.
4. **Chunk loading and batching (60 %)** — correctness/performance under large
   edits.
5. **Permission/claim integration and snapshots** — operational parity.
6. **Generation and navigation/utility** — breadth, not core semantics.

Closing items 1–2 would move the weighted score into the mid-60s; closing
brushes/tools and generation as well would move raw command coverage from ~19 %
to roughly 50 %.
