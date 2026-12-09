# `sunrise-worldedit` vs. EngineHub WorldEdit

This compares the crate with **EngineHub WorldEdit 7.x** (the Bukkit/Spigot/Paper
plugin, also shipped as a Fabric/Forge mod), not FastAsyncWorldEdit. WorldEdit is
a mature ~170-command platform plugin; this crate is a deliberately focused
first-party engine for Sunrise.

Reference: Java WorldEdit 7.4 command set and clipboard model.

## Verdict

`sunrise-worldedit` now covers the **core builder workflow plus the high-value
parity work**:

- Cuboid, sphere and cylinder selections (`//sel`, shape-aware `iter`/`contains`/`volume`).
- Clipboard origin semantics: copy stores the player position, paste is relative
  to it, rotate/flip pivot around it, and `-o`/`-s`/`-n`/`-v` match WorldEdit.
- 3D rotation (`//rotate <y> [x] [z]`) and six-way flip, including up/down.
- Mask algebra: `!`, `&`, `^`, `|`/`,`, parentheses, `%N`, `#existing`, `#solid`,
  `#liquid`, `#opaque`, and registry-backed tags.
- Region analysis and operations: `//size`, `//count`, `//distr`, `//shift`,
  `//outset`, `//inset`, `//hollow`, `//faces`, `//overlay`, `//stack`, `//move`.
- Sponge v3 `.schem` import/export with `DataVersion`, plus the native compressed
  `SWEZ` module format.
- Volume limits (`//limit`), per-node config permissions, world-checked undo,
  a per-tick edit queue, `//fast`, and Brigadier tab completion.
- Server adapter keyed by UUID, configuration from `worldedit.toml`, and a
  registry-backed `MaskContext`.

What it still is not: a drop-in replacement for WorldEdit's **platform surface**
(entities, biomes, brushes, generation, snapshots, scripting) or a
chunk-loading/region-protection integration. Those are called out below.

## 1. Command surface

Legend: ✅ equivalent for the supported case, ⚠️ partial/different, ❌ absent.

| Area | WorldEdit | `sunrise-worldedit` |
|---|---|---|
| Wand | `//wand`, `/toggleeditwand`, `//hpos1`, `//hpos2` | `//wand` ✅; no toggle/hpos ❌ |
| Selection | `//pos1`, `//pos2`, `//hpos1/2`, `//sel <shape>`, `//desel` | `//pos1`, `//pos2`, `//sel cuboid\|sphere\|cylinder`, `//desel` ✅; no hpos/poly/convex ❌ |
| Selection maths | `//size`, `//count`, `//distr`, `//shift`, `//outset`, `//inset`, `//trim`, `//expand`, `//contract` | `//size`, `//count`, `//distr`, `//shift`, `//outset`, `//inset`, `//expand`, `//contract` ✅; no `//trim` ❌ |
| Region edit | `//set`, `//replace`, `//walls`, `//faces`, `//outline`, `//hollow`, `//overlay`, `//center`, `//move`, `//stack`, `//smooth`, `//naturalize`, `//green`, `//snow`, `//thaw`, `//regen` | `//set`, `//replace`, `//walls`, `//faces`, `//outline`, `//hollow`, `//overlay`, `//move`, `//stack` ✅; no center/smooth/naturalize/climate/regen ❌ |
| Clipboard | `//copy [-e -b -m]`, `//cut`, `//paste [-a -o -s -n -e -b -m -v]`, `//rotate`, `//flip`/`//mirror`, `//revolve`, `/clearclipboard` | `//copy`, `//cut`, `//paste` with `-a -o -s -n -v` ✅; rotate/flip ✅; no `-e/-b/-m`, revolve, clear ❌ |
| History | `//undo [n]`, `//redo [n]`, `/clearhistory`, configurable max | `//undo`, `//redo`, `//clearhistory`, configured depth ✅ |
| Schematics | `//schem save/load/list/delete`, `//schematic`, `//export`, `//import`, `.schem`/`.schematic` | `//schem` v3 ✅; `SWEM`/`SWEZ` native modules ✅; no legacy `.schematic`, `//export` ❌ |
| Generation | `//sphere`, `//hsphere`, `//cyl`, `//hcyl`, `//pyramid`, `//line`, `//curve`, `//forest`, `//flora` | none ❌ |
| Brushes/tools | `/brush ...`, `/tool ...`, super pickaxe | none ❌ |
| Biome/entity | `//biome`, `/biomelist`, `/biomeinfo`, `//stack -e`, copy `-e`, paste `-e` | flags parsed but ignored; no model ❌ |
| Chunks/world | `/chunkinfo`, `/listchunks`, `/delchunks`, `//world`, `//regen` | none ❌ |
| Snapshots | `/snapshot ...` | none ❌ |
| Scripting/utility | `//calc`, `//eval`, `//help`, `//searchitem`, `//perf` | none ❌ |
| Solo `.mca` import | not a WorldEdit feature | `/import mount/clip/unmount` ➕ |

Rough command-surface estimate: **35 top-level commands** here vs. ~170 in
WorldEdit, but the share of the *common builder* surface is much higher than
that ratio because analysis, clipboard flags, masks and schematics are covered.

## 2. Selection model

| Concern | WorldEdit | This crate |
|---|---|---|
| Shapes | cuboid, extend, poly, convex, cylinder, sphere, ellipsoid, polygon, etc. | cuboid, sphere, cylinder ✅; others ❌ |
| Selection storage | region per player, per world, with a selected shape | one shape-aware selection per player key, plus pending `//sel` shape |
| Selection world | per-world session | `world_id` stored and checked for edits/history |
| `//expand` default | direction the player is facing | configured `default_expand`, still symmetric when no direction is given ⚠️ |
| `//expand vert` | world/dimension build limits | hard-coded `-64..=319` ⚠️ |
| `//contract` default | opposite the facing direction | symmetric when no direction is given ⚠️ |
| `//pos1` | player's block position | stored player pose ✅ |
| `//hpos1/2` | targeted block | absent ❌ |
| `//shift` | moves the region without moving blocks | ✅ |

Sphere and cylinder filter the bounding box by centre/radius, so `//set`,
`//replace`, `//copy` and `//cut` work on them. Commands whose geometry is
cuboid-specific (`//walls`, `//faces`, `//outline`, `//hollow`, `//overlay`,
`//stack`, `//move`) reject a non-cuboid selection rather than silently
misbehaving.

## 3. Patterns and masks

### Patterns

| Feature | WorldEdit | This crate |
|---|---|---|
| Single state | `stone`, `minecraft:stone` | ✅ |
| Properties | `oak_stairs[facing=north,half=bottom]` | ✅ |
| Weighted alternatives | `70%stone,30%cobblestone` | ✅ |
| Arbitrary weights | `%` weights | ✅ (integer weights) |
| Dynamic patterns | `#clipboard`, `#existing`, `#hand`, `#offhand`, `#pos1`, `#pos2`, `#origin`, `#mask`, `#surface`, `#roof`, `#side`, `#wall`, `#biome`, `#x/#y/#z`, `#world`, `#var`, … | ❌ |
| Pattern selection RNG | shared/random source, sequence-dependent | deterministic per-coordinate hash ⚠️ |
| Block-entity NBT in a pattern | supported by the platform state layer | not parsed; NBT only travels through copy/paste ❌ |
| Modded states | registry-driven | namespace preserved, resolved by the adapter ✅; no modded rotation/tag knowledge ⚠️ |

### Masks

| Feature | WorldEdit | This crate |
|---|---|---|
| Exact state | `stone` | ✅ (property subset) |
| Negation | `!air`, `!<mask>` | ✅ |
| AND / XOR / OR | `&`, `^`, `,`/`\|` | ✅ |
| Parentheses | `( )` | ✅ |
| Chance | `%50` | ✅ |
| `#existing` | all non-air variants | ✅ |
| `#solid`, `#liquid`, `#opaque` | registry/engine facts | ✅ via `MaskContext` |
| `#light`, `#sky` | engine facts | ❌ |
| `#surface`, `#roof`, `#side`, `#wall`, `#offset`, `#above`, `#below` | terrain-relative | ❌ |
| Tags | full data-pack/registry tags | ✅ `#namespace:path` through the item registry; small built-in fallbacks in the pure engine |
| Selection/region masks | `#region`, `#sel`, `#dregion`, `#clipboard`, `#world`, `#biome` | ❌ |

The live adapter resolves tags with `Items::block_in_tag`, `is_solid` and
`fluid_kind`, so datapack tags behave like WorldEdit. The dependency-free
`BuiltinMaskContext` keeps a small name-based fallback for tests and headless
use.

## 4. Clipboard semantics

WorldEdit's clipboard stores an extent, an **origin = the player's block
position at copy time**, optional entities/biomes, and a transform applied
non-destructively by `//rotate`/`//flip`.

`sunrise-worldedit` stores a dense `ModularBlock` (palette + `Vec<u16>` + block
entities), `origin` (paste-time player position), `source_min` (copied region
minimum) and a `StateTransform`. A paste at `target` puts relative cell
`(x, y, z)` at:

```
target - origin + source_min + relative
```

Consequences:

- **Copy/paste offset is preserved.** Standing away from a wall keeps the wall
  away from you on paste.
- **`//paste -o`** pastes back at the original location; **`-s`** selects the
  pasted region; **`-n`** previews the selection; **`-v`** includes structure
  void (it is skipped by default); **`-a`** skips air.
- **`//rotate` pivots around the clipboard origin.** Y, X and Z quarter turns
  are accepted.
- **`//flip` mirrors across the origin** on north/south, east/west and up/down.
- **`-e` / `-b`** are parsed and warn; there is no entity or biome model yet.
- **Unloaded target chunks are skipped.** WorldEdit loads on demand; the crate
  reports loaded chunks and logs missing ones because the engine has no safe
  synchronous load hook.
- **Block-entity NBT is carried and re-coordinated.** The live adapter creates
  the vanilla block entity via `level_set_with_flags` and merges the copied tag;
  a target state whose factory creates nothing drops the NBT.

## 5. Block states, rotation and NBT

| Concern | WorldEdit | This crate |
|---|---|---|
| State identity | registry `BlockState` with properties, plus NBT | canonical text `name[prop=value]` + NBT |
| Directional rotation | per-block state properties, platform-aware | facing, axis, orientation, rail, stairs, door hinge, rotation 0–15, wall/fence cardinal keys |
| Multi-face blocks | full state model | cardinal keys handled; up/down is not a general model ⚠️ |
| Modded block rotation | platform state properties / block types | unknown properties preserved, so modded blocks often rotate only partially ⚠️ |
| Block entity NBT | copied and transformed | `x/y/z` rewritten in `transform_module`; other NBT untouched ✅ |
| Entity rotation | item frames, armor stands, paintings | no entities ❌ |
| Biomes | copy/paste with `-b` | absent ❌ |
| Structure void | `-v` support | skipped by default, `-v` includes ✅ |
| Data version | `.schem` `DataVersion` + datafixers | `DataVersion` stored, no datafixers ⚠️ |

The state rotation table covers the vanilla furniture builders hit most often
and is tested for stairs, doors, logs, rails, signs, jigsaws, fences and walls.
It is not the exhaustive per-block model WorldEdit has, and the crate has no
entity model.

## 6. History and undo

| Concern | WorldEdit | This crate |
|---|---|---|
| Scope | per-player, per-world session | per-player key; `world_id` checked on replay ✅ |
| Default depth | configurable | configured `history_limit` (64) ✅ |
| Contents | blocks + block entities, optionally entities/biomes | blocks + block-entity NBT ⚠️ |
| Persistence | in memory for the session; snapshots separate | in memory only |
| `//fast` | can skip history for speed | runs synchronously and skips queuing; history still recorded ⚠️ |
| `/clearhistory` | yes | `//clearhistory` ✅ |
| Undo after world change | per-world history | refused when the entry is from another world ✅ |
| Undo of unloaded chunks | loads/replays | skips unloaded targets ⚠️ |

The in-memory before/after snapshot model is close for blocks. Entities and
biomes are absent, and unloaded undo targets are still skipped.

## 7. Schematics, modules and `.mca`

| Feature | WorldEdit | This crate |
|---|---|---|
| Save/load | `.schem` (Sponge v3), legacy `.schematic` | `.schem` v3 ✅, `SWEM`/`SWEZ` native ✅ |
| Compression | gzip-compressed NBT | gzip `.schem` ✅, `SWEZ` compressed modules ✅ |
| Data version | `DataVersion` + datafixers | `DataVersion` stored, no datafixers ⚠️ |
| Palette | block states, max 65536 | canonical strings, `u16` indices |
| Entities | optional | none ❌ |
| Biomes | optional | none ❌ |
| Hot reload | load on demand | `RwLock` cache with mtime/length invalidation ✅ |
| Direct API | `Clipboard`/`Extent` API | `inject_module_into_chunk`, `paste_module`, `ModuleLibrary` ✅ |
| `.mca` solo mount | not provided | read-only mount, modern + 1.13–1.17 sections, clipper, auto-trim ➕ |
| Pre-1.13 numeric IDs | legacy mapper/datafixers | rejected ❌ |
| Height | per-dimension build limits | hard-coded `-64..319` ⚠️ |

Modules are registry-ID-independent, which is a portability advantage over
numeric formats. `.schem` interop now works one way for the current data
version; older/newer files are not migrated.

## 8. Permissions, config and protection

| Concern | WorldEdit | This crate |
|---|---|---|
| Nodes | fine-grained `worldedit.region.set`, `worldedit.clipboard.copy`, `worldedit.selection.*`, `worldedit.brush.*`, … | 29 `sunrise.worldedit.*` nodes |
| Per-node grants | via LuckPerms etc. | `[permissions]` in `worldedit.toml`, with `*` wildcard ✅ |
| Default grant | permission plugin | vanilla operator level ≥ 2 when no config entry ✅ |
| Region protection | WorldGuard integration | world border only; no claims/RegionGuard crate exists ⚠️ |
| Config | `config.yml`: limits, wand item, history size, schematics dir, allowed blocks, … | `worldedit.toml`: modules dir, wand, history, max volume, budget, particles, default expand, fast, permissions ✅ |
| Limits | `//limit`, max blocks, radius checks | `//limit` and configured `max_volume` ✅ |
| Audit | block logging via plugins/WorldGuard | `log::info!` target `sunrise_worldedit` + in-memory history ⚠️ |
| Multi-world | `//world`, per-world sessions | current world only; `world_id` guards edits/history ❌ |

`ConfigPermit` maps the stable session key back to the configured player name,
then grants exactly the listed nodes (or falls back to operator level). There is
still no permission-plugin or claim integration because those crates do not
exist in this workspace.

## 9. Performance and safety

| Concern | WorldEdit | This crate |
|---|---|---|
| Execution model | synchronous base WorldEdit; FAWE adds async | `EditJob` + per-tick queue drained from the level tick ✅ |
| Budget | configurable via FAWE/paper | `budget_per_tick`, `//fast` bypasses queuing ✅ |
| Block updates | `EditSession` batches changes, sends section/multi-block updates | per-block `level_set_with_flags`; `notify_chunk` is a no-op ⚠️ |
| Memory | change sets and clipboards; limits available | full `Vec<BlockChange>` built before applying; volume limit guards size ✅/⚠️ |
| Unloaded chunks | loaded on demand | skipped ⚠️ |
| Large selection risk | `//limit` and config guards | `//limit`/`max_volume` guard; queue keeps ticks responsive ✅ |
| Threading | platform scheduler / FAWE | single server thread; module cache uses `RwLock` |
| Determinism | random patterns | deterministic per-coordinate hash ⚠️ |

The queue closes the "runs to completion synchronously" gap: commands larger
than `budget_per_tick` are split across ticks and their history is recorded when
the job finishes. Section-level batching is the remaining performance gap.

## 10. Visualization and tools

| Feature | WorldEdit | This crate |
|---|---|---|
| Selection rendering | WorldEditCUI/Litematica client mods; configurable | server-side end-rod particles every `particle_interval` ticks, no client mod |
| Particle cost | depends on CUI/config | one particle per edge sample; configurable interval |
| Wand | wooden axe, configurable, toggleable | configurable item, `//wand` gives it ✅ |
| Clipper | not a WorldEdit tool | extra stick-based clipper with shift-chunk selection ➕ |
| Brushes | extensive | none ❌ |

The particle outline is an intentional extra for vanilla clients. It has no
per-player toggle or distance culling yet.

## 11. Server integration differences

- Commands are intercepted in `ServerGame::run_command` before Brigadier, and
  the service's `complete()` is wired into the suggestion packet. They work from
  chat, command blocks and functions, and now complete in the client.
- The session key is `uuid:<uuid>` once the server knows the player, so a rename
  keeps selection/clipboard/history.
- History is keyed by that stable key and checks `HistoryEntry.world_id`.
- The live `WorldEditWorld` adapter uses the world border as a guard and logs
  edits, but does not integrate with claims because no such crate exists.
- `/module new` creates a `Studio` session and `StudioHost` trait; the gameplay
  adapter still does not open a real `RuntimeLevel` Void dimension or place the
  3×3 platform. The studio is a contract/session model, not a complete in-game
  workshop.
- `/import mount` reads solo saves read-only and never invalidates its cache;
  acceptable for offline import, not for a live world.

## 12. What is genuinely equivalent or better

- Core cuboid `//set`, `//replace` (default non-air), `//walls`, `//faces`,
  `//outline`, `//copy`, `//cut`, `//paste`, `//rotate`, `//flip`, `//undo`,
  `//redo` are behaviorally close for the common case.
- Clipboard origin, paste flags and pivot-aware rotate/flip now match WorldEdit.
- Mask algebra, builtins and registry tags cover the masks builders use most.
- `.schem` v3 interchange works for current data versions.
- Volume limits, per-node permissions, world-checked undo, a per-tick queue and
  tab completion close the operational gaps.
- Weighted patterns and property parsing are close; canonical state strings are
  registry-ID-independent.
- Native Rust, `#![forbid(unsafe_code)]`, 128 tests, deterministic patterns,
  and an explicit `WorldEditWorld` boundary are good foundations.
- The solo `.mca` mount/clipper and server-side particle outline are extras.
- `ModuleLibrary` has a hot-reloading concurrent cache and direct injection APIs.

## 13. Remaining prioritised gaps

**P0 — correctness / data safety: closed.**

1. ✅ Clipboard origin, relative paste, `-o`, `-s`, `-n`, `-v`.
2. ✅ Origin-pivoted rotate/flip, 3D rotation.
3. ⚠️ History world guard done; unloaded chunks still skipped (no safe load hook).
4. ✅ Volume limit and per-node permissions.
5. ✅ Brigadier completion.

**P1 — feature parity most builders expect: closed except entities/biomes.**

7. ✅ Mask algebra, builtins, registry tags.
8. ❌ Entity and biome copy/paste; there is no entity/biome model in the engine.
9. ⚠️ `.schem` v3 with `DataVersion`; no datafixers.
10. ✅ `//size`, `//count`, `//distr`, `//shift`, `//outset`, `//inset`,
    `//hollow`, `//faces`, `//overlay`, `//stack`, `//move`.
11. ✅ Selection shapes and `//sel`.

**P2 — performance and operations: mostly closed.**

12. ✅ Per-tick job queue using `advance()`.
13. ⚠️ Chunk-grouped jobs exist, but live writes are still per block.
14. ✅ Compressed modules and `//fast` (fast skips queuing, still records).
15. ✅ Config for wand, modules, history, limits, budget, particles, permissions.

**P3 — larger WorldEdit surface: open.**

16. ❌ Brushes/tools, super pickaxe, generation commands, snapshots, scripting,
    biome commands, chunk commands.
17. ❌ Runtime registration of patterns/masks/commands/schematic formats.

## Bottom line

The crate is now recognisably WorldEdit for the workflow that matters to
builders: selection and analysis, cuboid/sphere/cylinder edits, masks, a
WorldEdit-style clipboard with origin-relative paste and rotate/flip, `.schem`
interchange, limits, history guards, a tick-safe queue, permissions and tab
completion. The remaining distance is **platform breadth** — entities, biomes,
brushes, generation, snapshots, scripting, chunk loading and claim protection —
not the core editing semantics.
