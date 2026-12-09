# T3 handoff — sunrise-worldedit parity

Written 2026-12-09 by the WorldEdit integrator. Read this file, then
`crates/sunrise-worldedit/MASTERPLAN.md`, then run the verification commands in
§7 before editing anything.

> **Transport / fetch:** the work is pushed to GitHub in
> `darkliro/sunrise` branch **`worldedit/parity-phase0`**. This handoff file is
> also on branch **`worldedit/handoff`** under `T3_handoff/`. If you are on the
> laptop, pull either branch from `https://github.com/darkliro/sunrise`; the
> code branch also carries `crates/sunrise-worldedit/HANDOFF.md`.
> The laptop SSH endpoint was refusing connections when this was written, so
> the file was also placed in the local `T3_handoff` checkout.

## 0. TL;DR

We are building `sunrise-worldedit` into a WorldEdit 7.4-parity engine.

The audit, masterplan, parity ledger, command-registry refactor, Phase-0
contracts, config expansion, config/entity/biome models, expression foundation,
fixture harness and several command families are landed or in flight.

Your job: integrate the in-flight workers, fix the cross-worker compile/clippy
mismatches, finish the foundation→adapter→command wiring, then continue the
Phase-1/Phase-2 waves in `MASTERPLAN.md`. Do not restart the audit and do not
rewrite the plan.

## 1. Environment

- **Work repository:** `/home/dark/sunrise-test`
  - This is the tree with all WorldEdit work. It is **not**
    `/home/dark/projets/sunrise-main`.
- **Handoff folder:** `/home/dark/projets/sunrise-main/T3_handoff/`
- **Target crate:** `crates/sunrise-worldedit`
- **Live adapter:** `crates/sunrise-gameplay/src/game/worldedit_server.rs`
- **Reference docs:** WorldEdit 7.4 command docs, downloaded at
  `/tmp/opencode/we_commands.rst` (188 documented topics). Re-fetch from
  `https://raw.githubusercontent.com/EngineHub/WorldEditDocs/master/source/commands.rst`
  if missing.
- **Uncommitted work:** everything is uncommitted. Do not run
  `git checkout`/`git clean` on this tree. `tools/prebuilt_game.py` was already
  modified before this work; never touch it.
- **Concurrent agents:** up to 12 subagent workers were active at handoff. See
  §5 before editing `editor.rs`, `pattern.rs`, `schematic.rs`,
  `src/model/*`, or the command-family files.

## 2. What the user wants

1. Reach **100 % of the documented WorldEdit 7.4 command surface** (188 docs
   topics), with semantic parity on Sunrise.
2. Prepare for maximum safe parallelism: freeze contracts, split files by
   family, one worktree/owner per package.
3. Platform substitutions are allowed but must be explicit: Bukkit permissions
   → `PermissionCheck`/config, WorldGuard → `ProtectionCheck`/claims adapter,
   CUI client → protocol only, Java CraftScripts → native Rhai facade (planned),
   Java API/binary compatibility is a non-goal.
4. A command is not “done” until it has handler, aliases, flags, permission,
   usage/help, completion, unit test, fixture/integration test, ledger row and
   docs.

Full target, phases and file ownership: `crates/sunrise-worldedit/MASTERPLAN.md`.
Baseline percentages: `crates/sunrise-worldedit/PARITY_AUDIT.md`.

## 3. Current score and validation state

Paused checkpoint (all workers stopped, reports written):

- `cargo test -p sunrise-worldedit` → **369 passed, 0 failed**.
- `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` → clean.
- `cargo check -p sunrise-gameplay` → clean.
- `cargo fmt -p sunrise-worldedit -- --check` → clean.
- `python3 tools/worldedit/parity_check.py`:
  - 188 / 188 documented rows
  - runtime registry had 59 commands at pause; the checker's source scan
    currently sees 129 name occurrences, so treat the scanned count as an
    upper bound until the ledger/registry mapping is tightened
  - initial ledger score **13.3 %** (done=1, partial=0.5), raw presence 18.6 %
    before the new command families are marked.
- `tests/command_registry.rs` was updated at this checkpoint to validate the
  legacy 35 commands as a subset and the registry/completion as a whole, so new
  command families do not break it.

The tree is green at the pause point. Worker reports are under
`crates/sunrise-worldedit/docs/worldedit/reports/`; read them before editing the
files they own.

## 4. What is already implemented (do not redo)

### 4.1 Documents (landed)

- `crates/sunrise-worldedit/PARITY_AUDIT.md` — dated percentage audit against
  WorldEdit 7.4.
- `crates/sunrise-worldedit/MASTERPLAN.md` — phases, work packages, ownership,
  parallelization, risks.
- `crates/sunrise-worldedit/COMPARISON.md` — feature-by-feature comparison.
- `crates/sunrise-worldedit/PARITY_LEDGER.toml` — 188 rows, one per docs topic.
- `crates/sunrise-worldedit/parity/categories.toml`, `parity/README.md`,
  `tools/worldedit/parity_check.py` — ledger validator/dashboard.
- `crates/sunrise-worldedit/docs/worldedit/SPIKE_CHUNKS.md` — GO; use
  `SunriseLevel` async chunk requests + `edit_runs`/`publish_bulk`.
- `crates/sunrise-worldedit/docs/worldedit/SPIKE_ENTITIES_BIOMES.md` — GO;
  exact entity NBT/spawn/remove and biome APIs.
- `crates/sunrise-worldedit/docs/worldedit/SPIKE_EXPRESSION.md` — use an
  in-tree Pratt parser/interpreter; Rhai for `//cs`/`.s` later; no new
  expression dependency.

### 4.2 Phase-0 contracts (landed, stable unless coordinated)

`crates/sunrise-worldedit/src/types.rs`:

- `EntityId`, `EntitySnapshot`, `BiomeId`, `BiomeClipboard`, `PlayerPose`.

`crates/sunrise-worldedit/src/world.rs`:

- `PlatformCapabilities` (`BLOCKS_ONLY`, `FULL`, `require`).
- `ChunkReadiness` (`Ready/Pending/Failed`).
- `ProtectionCheck` + `AllowAllProtection`.
- `WorldEditWorld` v2 default methods: `capabilities`, `ensure_chunks`,
  `write_batch`, `entities_in` (**takes `&mut self`**), `remove_entity`,
  `spawn_entity`, `biome_at`, `set_biome`, `player_pose`, `teleport_player`,
  `protection`.
- `MemoryWorld` now supports entities, biomes and player poses.

`crates/sunrise-worldedit/src/error.rs`:

- `WorldEditError::CapabilityUnavailable(String)`.

`crates/sunrise-worldedit/src/lib.rs`:

- Re-exports `EntityId`, `EntitySnapshot`, `BiomeId`, `BiomeClipboard`,
  `PlayerPose`, `ChunkReadiness`, `PlatformCapabilities`, `ProtectionCheck`,
  `AllowAllProtection`.
- `pub mod model;` and `pub mod command;`.

### 4.3 Command registry refactor (landed)

`crates/sunrise-worldedit/src/command/` now contains one module per family:

```
mod.rs          # module declarations + specs() registration
registry.rs     # Command trait, CommandSpec, OnceLock registry, metadata
context.rs      # CommandContext, CompletionContext
args.rs flags.rs completion.rs help.rs
general.rs selection.rs region.rs clipboard.rs history.rs schematic.rs
module.rs import.rs limit.rs
biome.rs brush.rs chunk.rs entity.rs generation.rs navigation.rs
scripting.rs snapshot.rs superpickaxe.rs tool.rs utility.rs
```

- `src/commands.rs` is now a thin compatibility layer with the service state,
  `execute`, session accessors, wand/clipper/tick and re-exports.
- Existing 35 commands keep their exact behavior/messages.
- `tests/command_registry.rs` verifies exact-once registration, metadata,
  aliases, completion and legacy command order.
- **New commands go into the family module's `COMMANDS` array.** Do not edit
  `command/mod.rs` for a normal addition; `specs()` already includes every
  family. Add the permission node to `PERMISSIONS` in `lib.rs` or switch
  `ConfigPermit` to registry lookup (see known issues).

### 4.4 Config expansion (landed)

`crates/sunrise-worldedit/src/config.rs` now has serde-defaulted fields:

- `max_entities: Option<u64>`
- `snapshot_dir`, `snapshot_limit`
- `chunk_load_timeout_ticks`
- `section_batching`, `cui`
- `scripting`, `script_timeout_ms`
- `allowed_blocks`, `disallowed_blocks`
- `default_selector`, `protection`
- `capabilities()` and `block_allowed()`

Tests: `tests/config_parity.rs` (6 tests; old TOML compatibility, wildcards,
allow/deny precedence, clamping, capability derivation).

README config snippet updated.

### 4.5 Models and fixtures (landed or nearly)

- `src/model/biome.rs`: dense `BiomeGrid` capture/paste, typed missing-biome
  error, preview, rotate/flip six ways. Tests `tests/biome_model.rs` (8 pass).
- `tests/parity_fixtures.rs` + 27 TOML fixtures under `parity/fixtures/`:
  origin paste, rotate/flip, hollow, masks, stack/move, limits, queue, history
  guard, schematics, selection shapes. Runner asserts final blocks, selection,
  clipboard, history, messages and errors.
- `tests/world_contract_v2.rs`: capabilities, MemoryWorld entities/biomes,
  `ChunkReadiness` failure.

### 4.6 Known in-flight work at handoff

The following were launched and had not reported a final result when this file
was written. **Check their files before editing; do not assume they are stable.**

| Workstream | Owned files | Expected outcome |
|---|---|---|
| Characterization suite | new `tests/characterization_*.rs` | 30–50 tests pinning current behavior |
| Chunk readiness + writer | `src/editor.rs`, small `src/world.rs`, live adapter, new chunk tests | deferred build on `ChunkReadiness`, typed write errors, hybrid `edit_runs` writer |
| Schematic formats | `src/schematic.rs`, new `tests/schematic_formats.rs` | v1/v2 read, legacy `.schematic`, datafix decision |
| Rotation parity | `src/pattern.rs`, new `tests/rotation_parity.rs` | data-driven rule registry, missing vanilla properties |
| Region model | `src/model/region.rs`, new `tests/region_model.rs` | cuboid/sphere/ellipsoid/cylinder/convex/poly/extend |
| Snapshot store | `src/model/snapshot.rs`, new `tests/snapshot_model.rs` | capture/list/restore/retention/compression |
| Expression engine | `src/model/expression.rs`, new `tests/expression_model.rs` | Pratt parser, functions, limits |
| Entity clipboard | `src/model/entity.rs`, new `tests/entity_model.rs` | relative capture, UUID strip, rider dedup, rotate/flip |
| Selection commands | `src/command/selection.rs`, new selection test | `//pos`, `//chunk`, `//trim`, `-c`/`-d` flags |
| General/admin commands | `src/command/general.rs`, possibly `limit.rs` | help/worldedit/timeout/perf/gmask/placement/etc. |
| Navigation commands | `src/command/navigation.rs`, new nav test | unstuck/ascend/descend/ceil/thru/jumpto/up |

If a worker has not finished, do not edit its owned file; either wait for the
result or create a worktree/owner handoff. The active subagent session IDs are
listed in §9.

### 4.7 Paused worker reports

Every paused worker wrote a report under
`crates/sunrise-worldedit/docs/worldedit/reports/`:

| Report | Result |
|---|---|
| `CHARACTERIZATION_REPORT.md` | 75 characterization tests pass; pins 8 behavior anomalies |
| `CHUNK_WRITER_REPORT.md` | engine job state + adapter chunk readiness + hybrid writer landed; command-loop follow-up remains |
| `SCHEMATIC_FORMATS_REPORT.md` | v1/v2/v3 read+write, legacy read, datafix stub, 11 tests |
| `SNAPSHOT_STORE_REPORT.md` | SnapshotStore, chunked compressed format, capture/restore/diff, 10 tests |
| `REGION_MODEL_REPORT.md` | Region trait + 7 selectors, 19 tests |
| `ENTITY_MODEL_REPORT.md` | EntityClipboard, UUID/rider/NBT/transform logic, 9 tests |
| `BIOME_MODEL_REPORT.md` | dense BiomeGrid, capture/paste/rotate/flip, 8 tests |
| `EXPRESSION_ENGINE_REPORT.md` | in-tree Pratt interpreter, 18 tests, command wiring pending |
| `ROTATION_PARITY_REPORT.md` | data-driven rule registry, 16 tests |
| `CONFIG_PERMISSIONS_REPORT.md` | config fields/capabilities/block allow-deny, 6 tests |
| `PARITY_LEDGER_REPORT.md` | 188-row ledger + checker, 13.3% initial score |
| `COMMAND_REGISTRY_REPORT.md` | command family split, 6 tests |
| `FIXTURE_HARNESS_REPORT.md` | 27 TOML fixtures, runner |
| `SELECTION_COMMANDS_REPORT.md` | //pos, //hpos1/2, //chunk, //trim, flags, 10 tests; hpos/height hooks deferred |
| `GENERAL_COMMANDS_REPORT.md` | 17 general/admin topics, 18 tests; //watchdog and several platform commands deferred |
| `NAVIGATION_COMMANDS_REPORT.md` | 7 navigation commands, 16 tests; pose/teleport hooks needed |

Known report warnings to carry forward:

- `queue_or_run` still sends a pending small edit down the synchronous path; it
  should queue `JobPhase::WaitingForChunks` jobs and surface `EditJob::error`.
- The live adapter still needs entity/biome/player/protection hooks; chunk hooks
  are landed.
- New command permission nodes are not yet in `PERMISSIONS`/registry-driven
  config lookup.
- Ledger rows for the new commands still need status/flags/tests updates.
- Characterization pinned: `history_limit` not wired, cross-world undo pops the
  entry, `//faces`/`//outline` share behavior, X/Z rotate message, move leave
  pattern fills air, `//distr` includes air, `//undo 0` clamps.

## 5. Integration map and ownership

### 5.1 Target layout

```
src/command/<family>.rs          # command handlers + COMMANDS static
src/editor.rs                    # engine operations (being split later)
src/model/expression.rs          # expression parser/evaluator
src/model/entity.rs              # entity clipboard model
src/model/biome.rs               # biome grid model
src/model/region.rs              # selector regions
src/model/snapshot.rs            # snapshot store
src/model/rotation.rs            # future data-driven rotation
src/schematic.rs                 # schematic formats
src/world.rs                     # host boundary v2
src/types.rs                     # shared data types
crates/sunrise-gameplay/src/game/worldedit_server.rs
```

### 5.2 Clipboard v2 — the next critical integration

`types.rs::Clipboard` still has blocks only. The entity/biome spikes require:

```rust
pub struct Clipboard {
    pub block: ModularBlock,
    pub origin: IVec3,
    pub source_min: IVec3,
    pub transform: StateTransform,
    pub entities: Vec<EntitySnapshot>,
    pub biomes: BiomeGrid,          // or a full lattice from model/biome.rs
    pub world_id: WorldId,
}
```

Do not keep the sparse `BiomeClipboard { BTreeMap<IVec3, BiomeId> }` as the
active representation: `glam::IVec3` does not implement `Ord`, so it cannot be
used as a `BTreeMap` key. Replace it with the dense `BiomeGrid` or an ordered
key newtype.

Integration order:

1. Entity model result (`model/entity.rs`) → add `entities` to `Clipboard`,
   real `-e` on copy/cut/paste/stack/move, history fields.
2. Biome model result (`model/biome.rs`) → add `biomes`, real `-b`, biome
   history changes.
3. Wire `editor.rs` transform/paste/cut/stack/move through both, with the same
   pivot used for blocks.
4. Add `HistoryEntry.entities` / `HistoryEntry.biomes` and make `len`/`is_empty`
   count them; undo ordering: paste removes entities before blocks; cut restores
   blocks then spawns entities.
5. Capability checks: return `CapabilityUnavailable` for `-e`/`-b` on hosts
   that do not implement them.

### 5.3 Live adapter — next

`crates/sunrise-gameplay/src/game/worldedit_server.rs` still overrides only
block methods. Once engine integration is stable, implement:

- `capabilities()` — entities/biomes/chunks/batching/snapshots per config.
- `ensure_chunks` — async `add_async_request`/`check_async_request`; do not
  block the server thread. Map refusal/failure to `ChunkReadiness::Failed`.
- `entities_in` — use `entity_tag_in_level` + AABB candidate enumeration;
  strip UUIDs recursively, do not copy riders separately.
- `remove_entity` — `entity_discard`.
- `spawn_entity` — `spawn_entity_from_nbt`/`summon_from_compound` with fresh
  IDs.
- `biome_at`/`set_biome` — `Chunk::biome` and `set_biome_cell`; batch writes to
  quart cells and journal correctly.
- `player_pose`/`teleport_player` for navigation.
- `protection()` — return a claim/border adapter; default world-border behavior
  is already in `set_block`.

### 5.4 Permissions

`ConfigPermit` currently rejects a node not listed in
`lib.rs::PERMISSIONS`. New command families add nodes (selection, navigation,
general, brushes, etc.). Either:

- add every new node to `PERMISSIONS`, or
- change `ConfigPermit` to validate through the command registry (preferred:
  `command::permission_for`/registry lookup).

Do this before testing per-node config grants against new commands.

### 5.5 Command-family queue

After foundations/integration, run these in parallel (one owner each):

- **Region**: `//center`, `//smooth`, `//naturalize`, `//line`, `//curve`,
  `//deform`, `//regen`, `//forest`, `//flora`, `//update`, full stack/move
  flags.
- **Clipboard**: real `-e/-b/-m`, `//revolve`, `/clearclipboard`,
  stack/move flags.
- **Generation**: sphere/hsphere/cyl/hcyl/cone/pyramid, `//generate`,
  `//generatebiome`.
- **Utility/climate**: fill/fillr/drain/fixwater/fixlava/removeabove/below/near,
  replacenear, snow, thaw, green, extinguish, butcher, remove.
- **Brushes**: sphere/cyl/set/clipboard/smooth/gravity/raise/lower/apply/
  splatter, then heightmap/forest/feature/biome/paint/butcher/snowsmooth.
- **Tools/super pickaxe**: all `/tool` variants and `/sp` modes.
- **Biome/entity commands**: `//biome`, `/biomelist`, `/biomeinfo`, setbiome,
  replacebiome.
- **Chunk/world**: `//world`, `/chunkinfo`, `/listchunks`, `/delchunks`.
- **Snapshot/history**: `/snapshot`, `/restore`, cross-player undo.
- **Scripting**: `//cs`, `/.s`, Rhai facade (feature-gated; no dependency yet).
- **Help/aliases/completion/pagination**: finish cross-cutting UX.

## 6. Known issues / traps

1. **Concurrent tree may not compile.** Do not “fix” foreign files while a
   worker owns them. Wait for the result, then run the integration gate.
2. **`BiomeClipboard` is unusable as declared.** `BTreeMap<IVec3, ...>` needs
   `Ord`; use `BiomeGrid` from `model/biome.rs`.
3. **`entities_in` signature is `&mut self`.** It may mutate to serialize NBT.
   Update new impls/tests accordingly.
4. **Chunk loading is still not wired.** The v2 contract exists; the old engine
   calls `ensure_chunk_loaded` and drops the result. The chunk worker is fixing
   this. Do not claim chunk parity until `tests/chunk_queue.rs` passes.
5. **Live writes are still per-block by default.** The hybrid writer is in
   flight; validate `write_batch`/`edit_runs` before benchmarking.
6. **Config `capabilities()` entities flag is tied to `max_entities`.** Wire the
   adapter’s actual capabilities; do not let a `None` limit hide entity support.
7. **`PERMISSIONS` is incomplete for new commands.** See §5.4.
8. **Command registration is static.** Add to the family `COMMANDS` array, not
   to `command/mod.rs`.
9. **Ledger score uses partial=0.5.** Running `parity_check.py` after new work
   is the source of truth; update the row status, flags, semantics and tests.
10. **Workspace checks fail outside this work.** `sunrise-optifine` currently
    fails on a stale `sunrise-connected::Rule` API; `sunrise-modding-examples`
    and `cargo-sunrise-mod` also fail for pre-existing reasons. Do not treat
    those as WorldEdit regressions.
11. **`tools/prebuilt_game.py` was already modified** before this work; leave it.
12. **Expression/scripting:** the spike chose an in-tree expression parser.
    Rhai for `//cs`/`.s` is a recommendation, not yet a dependency. Adding it
    requires a workspace dependency and licence review.

## 7. Integration gate — run this first

```bash
cd /home/dark/sunrise-test

# 1. See what is in flight / dirty
git status --short --untracked-files=all | head -80

# 2. Ledger and registry
python3 tools/worldedit/parity_check.py

# 3. Crate build/tests (after workers settle)
cargo fmt --check -p sunrise-worldedit
cargo test -p sunrise-worldedit
cargo clippy -p sunrise-worldedit --all-targets -- -D warnings
cargo check -p sunrise-gameplay

# 4. If a failure is in a file owned by an in-flight worker, wait; otherwise fix.
```

Useful focused commands:

```bash
cargo test -p sunrise-worldedit --test command_registry
cargo test -p sunrise-worldedit --test parity_fixtures
cargo test -p sunrise-worldedit --test world_contract_v2
cargo test -p sunrise-worldedit --test config_parity
cargo test -p sunrise-worldedit --test biome_model
cargo test -p sunrise-worldedit --test command_selection_parity   # when landed
cargo test -p sunrise-worldedit --test command_general_parity      # when landed
cargo test -p sunrise-worldedit --test command_navigation_parity   # when landed
```

## 8. Ordered next actions

1. **Read the paused reports.** They are the authoritative state of each worker;
   this file only summarizes them.
2. **Integration gate is currently green.** Re-run it after any change:
   `cargo test -p sunrise-worldedit`, clippy, `cargo check -p sunrise-gameplay`.
3. **Finish the chunk command-loop follow-up** from
   `CHUNK_WRITER_REPORT.md` §4.1: queue deferred small jobs, surface
   `EditJob::error` in `tick_world`, release chunk tickets on disconnect.
4. **Finish Clipboard v2.** Entities + biomes in `Clipboard`, history and
   editor transforms; replace sparse `BiomeClipboard` with dense `BiomeGrid`.
5. **Wire the live adapter.** Entities, biomes, player pose/teleport,
   protection, config capabilities, and the remaining chunk release paths.
6. **Permission registry.** Make `ConfigPermit` consult the command registry
   or add all new nodes to `PERMISSIONS`.
7. **Land the next command wave** (region, clipboard, generation, utility,
   brushes/tools, biome/entity, chunk/snapshot, scripting) as parallel
   worktrees.
8. **Finish ledgers and fixtures for every landed command.** A command is not
   done without a ledger row and a final-state test.
9. **Run the closure audit** and update `PARITY_AUDIT.md`; target 188/188.

## 9. Subagent sessions at handoff

These are OpenCode session IDs. They may be resumable or may have completed by
the time you read this. Always inspect the files first.

| Session ID | Workstream |
|---|---|
| `ses_da6da5decffeSrTdGnwhk5ARJ3` | parity ledger + checker (completed) |
| `ses_da6da5de6ffdNr5uaNBplcYZSm` | chunk/batching spike (completed) |
| `ses_da6da5de4ffdxJTQvwni3Q1jOf` | entity/biome spike (completed) |
| `ses_da6da5de2ffex6lyOmtV2c8JZU` | expression/scripting spike (completed) |
| `ses_da6da5de0ffeD1XpenNaRqQph4` | parity fixture harness (27 fixtures, completed) |
| `ses_da6da5de1ffellpt3MecI3KsyL` | command registry refactor (completed) |
| `ses_da6d4d941ffe1SaTNAUDFkgu3x` | config/permissions expansion (completed) |
| `ses_da6d24759ffeg4tP9qX4LXEk9v` | biome clipboard model (completed) |
| `ses_da6da5debffefNOBSv7nVCt9Uo` | characterization tests (status: in flight) |
| `ses_da6d59396ffeW5P4U4oIgpfFSN` | chunk readiness + batched writer (in flight) |
| `ses_da6d54679ffeQ9o3X4UqsE7D3v` | schematic formats (in flight) |
| `ses_da6d54679ffdj7GLCmecOr3Rpo` | rotation parity (in flight) |
| `ses_da6d46ba0ffetBrnbO7opSR0lI` | region model (in flight) |
| `ses_da6d46ba0ffdPmudqlX4whIHIl` | snapshot store (in flight) |
| `ses_da6d24776ffe4H0MvzEym0Bt9h` | expression engine (in flight) |
| `ses_da6d2475affemg3pEU2Vt9VwwU` | entity clipboard model (in flight) |
| `ses_da6cd8433ffeOZ9L8qK11KirsC` | selection commands (in flight) |
| `ses_da6cd83edffeoleD0wmmrETmgw` | general/admin commands (in flight) |
| `ses_da6cd83ecffeOCRZ6sQLDJtX3n` | navigation commands (in flight) |

## 10. Quick file inventory

New or heavily changed (all uncommitted):

```
crates/sunrise-worldedit/COMPARISON.md
crates/sunrise-worldedit/MASTERPLAN.md
crates/sunrise-worldedit/PARITY_AUDIT.md
crates/sunrise-worldedit/PARITY_LEDGER.toml
crates/sunrise-worldedit/parity/**
crates/sunrise-worldedit/docs/worldedit/**
crates/sunrise-worldedit/src/command/**
crates/sunrise-worldedit/src/model/**
crates/sunrise-worldedit/src/commands.rs
crates/sunrise-worldedit/src/world.rs
crates/sunrise-worldedit/src/types.rs
crates/sunrise-worldedit/src/error.rs
crates/sunrise-worldedit/src/config.rs
crates/sunrise-worldedit/src/schematic.rs          # in flight
crates/sunrise-worldedit/src/pattern.rs           # in flight
crates/sunrise-worldedit/src/editor.rs            # in flight
crates/sunrise-worldedit/tests/command_registry.rs
crates/sunrise-worldedit/tests/parity_fixtures.rs
crates/sunrise-worldedit/tests/world_contract_v2.rs
crates/sunrise-worldedit/tests/config_parity.rs
crates/sunrise-worldedit/tests/biome_model.rs
crates/sunrise-worldedit/tests/characterization_*.rs  # in flight
crates/sunrise-worldedit/tests/{region,snapshot,expression,entity}_model.rs # in flight
crates/sunrise-gameplay/src/game/worldedit_server.rs # in flight (chunk worker)
tools/worldedit/parity_check.py
```

The rest of the repo has unrelated user changes. Do not revert or reformat them.

## 11. Final note

The work is deliberately uncommitted. If you need to checkpoint it, create a
commit/branch first, but preserve the in-flight files. The highest-value
immediate outcome is a green tree with the command registry, contracts, config,
biome model and fixture harness integrated, then Clipboard v2 and the live
adapter. Everything after that is parallel command-family work against
`MASTERPLAN.md`.
