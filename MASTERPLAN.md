# Masterplan: WorldEdit 7.4 parity for `sunrise-worldedit`

Status: planning document, 2026-12-09.
Baseline: `PARITY_AUDIT.md` (58.5 % weighted, 18.6 % raw command coverage).
Target: **100 % of the documented WorldEdit 7.4 command surface**, with semantic
parity where the Sunrise platform has an equivalent concept.

The plan is designed for **maximum safe parallelism**: freeze a small number of
shared contracts and file boundaries first, then run independent work packages
in worktrees with one owner per file family. No command work starts before the
engine capability it needs exists.

---

## 1. What “100 %” means

“100 %” is defined against the documented WorldEdit 7.4 command set, not against
the Java implementation’s internal classes.

### Required

1. Every one of the **188 documented command topics** has a working entry point
   or alias, correct usage text and permission node.
2. Every documented flag, argument form, selection shape, pattern, mask, brush,
   tool, generation shape, biome/entity operation, snapshot operation, chunk
   operation, navigation command, utility command and scripting command works
   with equivalent final state and client-visible effects.
3. Errors, limits and permission failures are reported, never silently skipped.
4. Legacy formats and version migrations that WorldEdit supports are supported:
   `.schem` v1–v3, legacy `.schematic`, `DataVersion` datafixing.
5. The parity ledger (see §7) has **188/188 rows `done`** and every row has at
   least one automated test.

### Platform substitutions, declared explicitly

| WorldEdit dependency | Sunrise equivalent |
|---|---|
| Bukkit/Paper permission plugin | `PermissionCheck` + `worldedit.toml` grants; adapter can consult a future permission registry |
| WorldGuard / claim plugin | `ProtectionCheck` trait + a Sunrise claims adapter; if no claim system exists, the adapter is a no-op and this is documented |
| WorldEditCUI client mod | CUI protocol handshake/packets; the client mod itself is out of scope |
| Bukkit scheduler | Sunrise level tick + the existing per-tick edit queue |
| Java plugin API / CraftScript Java API | Native Rust extension API; scripting facade for common WorldEdit script calls |
| Java RNG stream | distribution-equivalent patterns; exact RNG sequence is not a requirement |
| Chat/localisation formatting | equivalent information, not byte-identical colour codes |

### Explicit non-goals

- Binary compatibility with the WorldEdit Java API, Bukkit events or plugins.
- Running arbitrary Java code or Java libraries inside Sunrise.
- Reimplementing the WorldEditCUI client.
- Exact packet ordering or floating-point identity where final block/biome/
  entity state is the same.
- Full WorldGuard feature set; only the protection hook WorldEdit uses.

### Definition of done

A command row is `done` only when all of the following exist:

- command handler and aliases;
- argument parser and all documented flags;
- permission node and usage/help text;
- tab completion;
- unit test for parsing/errors;
- integration test against an in-memory or fixture world;
- ledger row with `done`, semantic notes and test references;
- docs updated in `README.md`/`COMPARISON.md`;
- `cargo test`, `clippy -D warnings`, `fmt` green.

---

## 2. Operating principles

1. **Contract first, commands second.** The command framework, world boundary,
   clipboard model, selection model and capability model freeze before the
   parallel command waves.
2. **One work package, one worktree, one owner.** A worker may only edit its
   owned files, its tests and its ledger rows.
3. **The architect owns shared files.** `lib.rs`, `command/mod.rs`,
   `command/registry.rs`, `world.rs`, `types.rs`, root `Cargo.toml` and the
   ledger schema are single-owner.
4. **No silent degradation.** If a capability is absent, the command returns a
   typed error (`CapabilityUnavailable`), not “unsupported, ignored”.
5. **Parity fixtures are the source of truth.** A semantic claim needs a test
   that compares final state, not just “command returned Ok”.
6. **Small merges.** Target < 800 changed lines per PR excluding tests; merge at
   least daily from each active worktree.
7. **Feature families are independently shippable.** Each wave leaves the crate
   releasable; no long-lived half-refactor branch.
8. **No scope widening without the ledger.** New ideas go to `PARITY_LEDGER` as
   `todo`, not into an active worktree.

---

## 3. Target architecture and interface freeze

Phase 0 creates this shape. Workers never invent alternatives.

### 3.1 Command layer

Replace the single `commands.rs` match with:

```
src/command/
  mod.rs              # single owner: modules, dispatch, aliases
  registry.rs         # single owner: Command trait, registry, metadata
  context.rs          # CommandContext, borrow-safe service access
  args.rs             # coordinates, directions, amounts, quoted strings
  flags.rs            # flag parser (-a, -o, combined flags, -m <mask>)
  completion.rs       # completions from registry + world data
  help.rs             # usage, aliases, pagination
  selection.rs        # family modules; one owner each
  region.rs
  clipboard.rs
  history.rs
  schematic.rs
  generation.rs
  brush.rs
  tool.rs
  superpickaxe.rs
  biome.rs
  entity.rs
  chunk.rs
  snapshot.rs
  navigation.rs
  utility.rs
  scripting.rs
  general.rs
```

Frozen concepts:

```rust
pub trait Command: Send + Sync {
    fn name(&self) -> &'static str;
    fn aliases(&self) -> &'static [&'static str] { &[] }
    fn usages(&self) -> &'static [&'static str];
    fn permission(&self) -> &'static str;
    fn execute(&self, ctx: &mut CommandContext<'_>) -> Result<CommandResponse>;
    fn complete(&self, ctx: &CompletionContext<'_>) -> Vec<String>;
}

pub struct CommandContext<'a> {
    pub player: &'a str,
    pub args: &'a [String],
    pub sessions: &'a mut SessionStore,
    pub world: &'a mut dyn WorldEditWorld,
    pub config: &'a WorldEditConfig,
    pub caps: &'a PlatformCapabilities,
    pub out: &'a mut dyn MessageSink,
    pub rng: &'a mut EditRng,
}
```

Borrow rules are solved once in `context.rs`; command modules only use the
accessors. This prevents every family from inventing its own service plumbing.

### 3.2 World boundary v2

Extend `WorldEditWorld` with **default methods** so `MemoryWorld` and existing
hosts keep compiling. Every default is capability-aware.

```rust
pub trait WorldEditWorld: MaskContext {
    // existing block methods ...

    fn capabilities(&self) -> PlatformCapabilities { PlatformCapabilities::BLOCKS_ONLY }

    // chunk readiness
    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness;

    // batched writes
    fn write_batch(&mut self, changes: &[BlockChange]) -> Result<usize>;

    // entities
    fn entities_in(&self, bounds: CuboidSelection) -> Result<Vec<EntitySnapshot>>;
    fn remove_entity(&mut self, id: EntityId) -> Result<()>;
    fn spawn_entity(&mut self, snapshot: &EntitySnapshot) -> Result<EntityId>;

    // biomes
    fn biome_at(&self, pos: IVec3) -> Option<BiomeId>;
    fn set_biome(&mut self, pos: IVec3, biome: BiomeId) -> Result<bool>;

    // player/navigation
    fn player_pose(&self, player: &str) -> Option<PlayerPose>;
    fn teleport_player(&mut self, player: &str, pose: PlayerPose) -> Result<()>;

    // snapshots/protection
    fn protection(&self) -> &dyn ProtectionCheck;
}
```

`PlatformCapabilities` has one flag per capability family and a `require_*`
helper. Commands fail with `WorldEditError::CapabilityUnavailable { .. }` when a
capability is missing.

### 3.3 Clipboard v2

`Clipboard` grows without breaking the current block path:

```rust
pub struct Clipboard {
    pub block: ModularBlock,
    pub origin: IVec3,
    pub source_min: IVec3,
    pub transform: StateTransform,
    pub entities: Vec<EntitySnapshot>,
    pub biomes: BiomeClipboard,
    pub world_id: WorldId,
}
```

Rotate/flip must transform entities and biomes with the same pivot already used
for blocks. `paste -e/-b` becomes real, not a warning.

### 3.4 Edit job v2

```rust
pub enum JobPhase {
    WaitingForChunks { remaining: Vec<(i32, i32)> },
    Reading,
    Writing { cursor: usize },
    Done,
}
```

`WaitingForChunks` is the fix for “unloaded chunks are skipped”: the adapter
requests chunks, the job stays queued, and `tick_world` polls readiness. A
timeout returns an explicit error and leaves the world unchanged for that chunk.

### 3.5 Selection v2

Replace the `SelectionShape` enum special-casing with a trait:

```rust
pub trait Region: Send + Sync {
    fn bounds(&self) -> (IVec3, IVec3);
    fn contains(&self, pos: IVec3) -> bool;
    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_>;
    fn volume(&self) -> u64;
    fn expand(&mut self, amount: i32, direction: Option<Direction>);
    fn contract(&mut self, amount: i32, direction: Option<Direction>);
}
```

Implementations: cuboid, sphere, ellipsoid, cylinder, convex polyhedron,
2D polygon, extend (multi-point), and a `MultiRegion` wrapper. Existing
`CuboidSelection` remains a compatibility constructor.

### 3.6 Shared models

New modules with one owner each:

```
src/model/expression.rs   # expression AST/interpreter
src/model/entity.rs       # EntitySnapshot, EntityId, NBT codec
src/model/biome.rs        # BiomeId, BiomeClipboard
src/model/snapshot.rs     # SnapshotStore, before/use/after
src/model/rotation.rs     # data-driven state rotation rules
src/editor/writer.rs      # batched block writer
src/editor/clipboard.rs   # block+entity+biome transforms
src/editor/generation.rs  # shape geometry
src/schematic/            # formats + datafix bridge
```

### 3.7 Adapter split

Split `worldedit_server.rs` into:

```
crates/sunrise-gameplay/src/game/worldedit/
  mod.rs
  commands.rs
  permissions.rs
  world_blocks.rs
  world_chunks.rs
  world_entities.rs
  world_biomes.rs
  world_players.rs
  cui.rs
  snapshots.rs
  particles.rs
```

The engine must not depend on `sunrise-gameplay`; the adapter depends on the
engine.

---

## 4. Work breakdown structure

Each WP is an independent worktree. “Owner” is a role, not a person. Sizes are
relative: S = one worker-day, M = 2–3, L = 4–6, XL = 7+.

### Phase 0 — Instrumentation and contracts (critical path)

| WP | Scope | Owner | Size | Depends |
|---|---|---|---|---|
| 0.1 | Generate `PARITY_LEDGER.toml` from the 188 docs topics; write `tools/worldedit/parity_check.py`; add CI coverage report | Architect | M | — |
| 0.2 | Command registry/module refactor; pre-create all family stubs; move existing commands; aliases/help/completion metadata | Architect | L | 0.1 |
| 0.3 | World/session/Clipboard/EditJob/Region contracts v2 with defaults; capability model; no behavior change | Architect | L | 0.1 |
| 0.4 | Fixture harness: `parity/fixtures/*.toml`, in-memory worlds for blocks/entities/biomes, assertion engine | Parity | L | 0.3 |
| 0.5 | Optional reference oracle: pinned WorldEdit 7.4 Docker/Paper server + RCON diff runner, nightly only | Parity | XL | 0.4 |
| 0.6 | CI/merge automation: per-WP test command, ledger diff check, benchmark baseline, worktree helper | Infra | M | 0.1 |
| 0.7 | Characterization tests for all current behavior so the refactor cannot silently change semantics | QA | M | — |
| 0.8 | Phase-0 spikes: chunk readiness, section batching, entity spawn/remove, biome write, snapshot storage, expression engine choice | Spikes | L | — |

**Exit gate:** command behavior unchanged, 128 existing tests still pass, ledger
covers 188 rows, every family module exists (even if empty), capability errors
are wired, fixtures run in CI.

### Phase 1 — Domain foundations (parallel wave 1)

| WP | Scope | Owner | Size | Depends |
|---|---|---|---|---|
| 1.1 | Expression engine: arithmetic, variables, functions, ternary, vector/string functions, bounded evaluation | Expr | XL | 0.3 |
| 1.2 | Entity model + clipboard + history + NBT codec | Entity | XL | 0.3 |
| 1.3 | Biome model + clipboard + history | Biome | L | 0.3 |
| 1.4 | Chunk readiness queue and `WaitingForChunks` job state | Chunks | L | 0.3 |
| 1.5 | Batched block writer and section update path | Perf | L | 0.8 |
| 1.6 | Region trait + cuboid/sphere/ellipsoid/cylinder/convex/polygon/extend | Regions | XL | 0.3 |
| 1.7 | Snapshot store: chunks/regions, before/use/after, compression, retention | Snapshot | L | 0.3 |
| 1.8 | Schematic formats: v1–v3 read/write, legacy `.schematic`, datafix bridge | Schematic | XL | 0.3 |
| 1.9 | Config/capabilities/protection/permission interfaces; typed capability errors | Platform | M | 0.3 |
| 1.10 | Data-driven rotation rules + modded state property handling | States | L | 0.3 |

All ten can run concurrently after 0.3, except 1.5 (needs 0.8 output) and 1.9
(needs 0.3 review). Merge order: 1.9, 1.4, 1.6, 1.1, 1.2, 1.3, then the rest.

**Exit gate:** foundations have integration tests; command layer compiles against
them; no command family is blocked on a missing engine primitive.

### Phase 2 — Command families (two sub-waves, maximum parallelism)

Counts are docs topics closed.

#### Wave 2A — core builder completion

| WP | Scope | Topics | Depends |
|---|---|---:|---|
| 2.1 | Selection completion: `//pos`, `//hpos1/2`, `//chunk`, `//trim`, selector list/default, flags, all shapes | 6 | 1.6 |
| 2.2 | Region core: `//center`, `//smooth`, `//naturalize`, `//update`, stack/move full flags, hollow parity | 8 | 1.4, 1.5 |
| 2.3 | Region expression/geometry: `//line`, `//curve`, `//deform`, `//regen`, `//forest`, `//flora` | 6 | 1.1, 1.6 |
| 2.4 | Clipboard completion: copy/cut `-m`, real `-e/-b`, `//revolve`, `/clearclipboard`, stack/move flags | 6 | 1.2, 1.3, 1.5 |
| 2.5 | Schematic commands: formats, share, save overwrite, legacy, aliases | 5 | 1.8 |
| 2.6 | Generation shapes: sphere/hsphere/cyl/hcyl/cone/pyramid/hpyramid/generate/genbiome | 13 | 1.1, 1.4 |
| 2.10 | Biome commands: `//biome`, `/biomelist`, `/biomeinfo`, `//setbiome`, `//replacebiome` | 4 | 1.3 |

#### Wave 2B — platform breadth

| WP | Scope | Topics | Depends |
|---|---|---:|---|
| 2.7 | Brush core: sphere, cylinder, set, clipboard, smooth, gravity, raise/lower, apply, splatter | 10 | 1.1, 1.2, 1.4 |
| 2.8 | Brush advanced: heightmap, forest, feature, biome, paint, butcher, snowsmooth, extinguish, erode/dilate, morph | 15 | 2.7, 1.2, 1.3 |
| 2.9 | Tools + super pickaxe: all `/tool` variants, `/brush` binding, `/sp` modes | 34 | 2.7 |
| 2.11 | Entity commands and flags: copy/paste/stack/move `-e`, butcher, entity removal | 4+ | 1.2 |
| 2.12 | Chunk/world: `//world`, `/chunkinfo`, `/listchunks`, `/delchunks`, `//regen` integration | 7 | 1.4 |
| 2.13 | Navigation: unstuck, ascend, descend, ceil, thru, jumpto, up | 7 | 1.9 |
| 2.14 | Utility/climate: fill/fillr/drain/fixwater/fixlava/removeabove/below/near/replacenear/snow/thaw/green/extinguish/butcher/remove | 17 | 1.4, 1.5 |
| 2.15 | General/admin: help/version/trace/reload/cui/tz/report/timeout/perf/reorder/drawsel/watchdog/gmask/toggleplace/placement/searchitem/registry | 24 | 1.9 |
| 2.16 | Snapshot/history commands: restore, snapshot before/use/sel/after/list, per-player undo/redo | 10 | 1.7 |
| 2.17 | Scripting: `//cs`, `/.s`, script API facade, sandbox and limits | 2 | 1.1 + scripting decision |
| 2.18 | Cross-cutting help/aliases/completion/pagination/error messages | — | 0.2 |

**Exit gate:** every non-brush category is 100 % ledger-complete; brushes/tools
are at least 80 % and the remaining rows have named blockers.

### Phase 3 — Integration and platform fidelity

| WP | Scope | Owner | Depends |
|---|---|---|---|
| 3.1 | Register commands in Brigadier/help so `/help` and permission pruning see them | Integration | 2.18 |
| 3.2 | CUI protocol handshake, selection packets, config toggle | Integration | 2.1 |
| 3.3 | Protection/claims adapter and test double; region-denied errors | Integration | 1.9 |
| 3.4 | Snapshot lifecycle: async capture, restore, retention, admin commands | Snapshot | 2.16 |
| 3.5 | Permission adapter: config + future registry, per-node tests | Integration | 1.9 |
| 3.6 | Large-edit stress: section batching, chunk queue, memory ceilings, benchmark gates | Perf | 1.4, 1.5, 2.2 |
| 3.7 | Modded/NBT fidelity: modded rotation data, block-entity merge, item/entity NBT | States | 1.10, 1.2 |
| 3.8 | Multi-world/regen integration and world-scoped sessions/history | Integration | 2.12 |

**Exit gate:** platform-level features work end to end in `sunrise-gameplay`, not
just in `MemoryWorld`; no command silently skips a chunk, entity, biome or
snapshot.

### Phase 4 — Parity closure

| WP | Scope | Owner |
|---|---|---|
| 4.1 | Ledger burn-down: every `partial`/`todo` row, flag by flag | All |
| 4.2 | Oracle comparison for high-risk semantics; fix divergences | Parity |
| 4.3 | Fuzz/property tests: masks, patterns, rotations, schematics, expressions | QA |
| 4.4 | Failure injection: unloaded chunks, denied regions, corrupt schematics, OOM limits | QA |
| 4.5 | Docs, migration guide, release notes, final percentage audit | Architect |

**Exit gate:** 188/188 ledger rows done, no open semantic deviation without a
declared platform note, benchmarks inside budget, final audit ≥ 100 % command
coverage.

---

## 5. Dependency graph and schedule

```
Phase 0: 0.1 -> 0.2 -> 0.3 -> 0.4/0.5/0.6/0.7/0.8
                               |
Phase 1: 1.9 ---> 1.4 ---> 1.6 ---> 1.1 ---> 1.2 ---> 1.3 ---> 1.5/1.7/1.8/1.10
                               |
Phase 2A: 2.1 2.2 2.3 2.4 2.5 2.6 2.10
                               |
Phase 2B: 2.7 -> 2.8 -> 2.9; 2.11..2.18 in parallel
                               |
Phase 3: 3.1..3.8
                               |
Phase 4: 4.1..4.5
```

Indicative calendar with 8–10 parallel workers:

| Phase | Duration | Active workers | Target weighted | Target commands |
|---|---:|---:|---:|---:|
| Baseline | — | — | 58.5 % | 35 / 188 |
| 0 — contracts | 1.5–2 weeks | 3–4 | 58.5 % | 35 / 188 |
| 1 — foundations | 2–3 weeks | 8–10 | 62 % | 35 / 188 |
| 2A — core commands | 2–3 weeks | 8–10 | 75 % | ~80 / 188 |
| 2B — breadth | 3–4 weeks | 8–10 | 88 % | ~160 / 188 |
| 3 — integration | 2 weeks | 5–6 | 95 % | 180 / 188 |
| 4 — closure | 2–3 weeks | 5–8 | **100 %** | **188 / 188** |

Total: roughly **11–15 calendar weeks** and **70–90 agent-weeks**. The estimate
is contingent on Phase 0 proving that chunk loading, section batching, entity
spawning and biome writes can be exposed by the core crates without unsafe
changes. If they cannot, Phase 1 gains a platform-RFC gate and the schedule
moves; no command workaround is allowed to fake those capabilities.

---

## 6. Parallelization model

### 6.1 Roles

- **Architect (1):** owns shared contracts, ledger schema, merge queue, final
  parity decisions, and conflict resolution.
- **Integration (1):** keeps the integration branch green, rebases worktrees,
  runs the full matrix, rejects PRs that touch foreign files.
- **Parity/QA (1–2):** owns fixtures, oracle, ledger verification, failure
  injection.
- **Implementers (up to 10):** one WP each; no shared-file edits.
- **Reviewer (rotating):** every PR reviewed by one implementer from another
  family plus the architect for shared contracts.

### 6.2 Worktree and branch policy

- Integration branch: `worldedit/parity`.
- One worktree per WP: `worldedit/wp-<id>`.
- Branch: `worldedit/wp-<id>-<slug>`.
- Rebase on `worldedit/parity` at least daily.
- Merge order is dependency order, not completion order.
- No branch lives longer than 5 working days; split the WP if it does.
- A PR may change only: owned source files, owned tests, owned ledger rows,
  owned docs section. Shared-file edits require architect commit.

### 6.3 File ownership map

| Files | Single owner |
|---|---|
| `src/lib.rs`, `src/command/mod.rs`, `src/command/registry.rs`, `src/command/context.rs` | Architect |
| `src/world.rs`, `src/types.rs`, root `Cargo.toml`, ledger schema | Architect |
| `src/command/<family>.rs`, `src/editor/<family>.rs` | Family owner |
| `src/model/<domain>.rs` | Domain owner |
| `src/schematic/**` | Schematic owner |
| `tests/<family>_*.rs` | Family owner |
| `crates/sunrise-gameplay/src/game/worldedit/<part>.rs` | Adapter owner |
| `parity/fixtures/<family>/**` | Parity owner + family owner review |
| `PARITY_LEDGER.toml` rows | Family owner; schema by architect |

### 6.4 Merge cadence

- Daily 09:00: integration rebuild and ledger report.
- Daily 15:00: merge queue cut; only green PRs.
- Twice weekly: full workspace check plus gameplay adapter tests.
- Weekly: oracle run (if available) and benchmark comparison.
- A red integration branch blocks new merges until fixed; the fix owner is the
  last merger or the architect.

### 6.5 Conflict avoidance rules

1. No implementer edits `command/mod.rs`; all modules are pre-declared.
2. No implementer edits `lib.rs`; the architect pre-exports every planned type.
3. Family modules use their own submodules and tests; shared helpers go to
   `command/args.rs` or `editor/writer.rs`, owned by the architect until frozen.
4. Two WPs never share a file. If they need the same helper, the architect
   creates it in Phase 0 or as a dedicated small WP.
5. Ledger rows are appended per family in a stable order; the checker merges by
   command id, not line number.

---

## 7. Parity measurement

Replace hand percentages with a machine-readable ledger.

### 7.1 Ledger schema

`PARITY_LEDGER.toml`:

```toml
[[command]]
id = "selection.hpos1"
category = "selection"
worldedit = "//hpos1"
aliases = []
status = "todo"          # todo | partial | done | platform
weight = 1
semantics = ["targeted-block", "permission", "completion"]
tests = []
notes = ""
flags = []
```

`tools/worldedit/parity_check.py`:

- verifies every docs topic has exactly one row;
- verifies every registry command has a row;
- computes per-category and weighted coverage;
- fails CI if a `done` row has no test reference;
- fails CI if a `todo` row has a command in the registry (no untracked work);
- prints the dashboard used in the weekly review.

### 7.2 Semantic score

Each ledger row has sub-scores, not just presence:

| Dimension | Weight |
|---|---:|
| Handler/alias present | 20 |
| Argument/flag surface complete | 20 |
| Final-state semantics | 30 |
| Error/permission behavior | 10 |
| Completion/help | 10 |
| Automated test coverage | 10 |

A row is `done` only at 100/100. The audit percentage becomes the weighted mean
of rows, removing disagreement about “looks implemented”.

### 7.3 Test layers

1. **Unit**: parsers, flags, expression functions, state rotation.
2. **Fixture**: command sequence against in-memory blocks/entities/biomes,
   assert final state and history.
3. **Adapter integration**: `sunrise-gameplay` tests for chunk loading, entity
   spawn/remove, biome writes, permissions, CUI.
4. **Oracle** (nightly, optional): execute the same fixture on a pinned
   WorldEdit 7.4 Paper server and diff block/entity/biome state.
5. **Stress**: 1M-block edit, 10k-chunk queue, snapshot restore, memory cap.

### 7.4 Targets

- ≥ 600 automated tests by closure (from 128).
- Every high-risk semantic family has at least one oracle fixture: rotate,
  flip, hollow, masks, `.schem`, snapshots, brushes, entity/biome copy.
- No tick overrun above the configured budget in stress tests.
- Zero silently skipped chunks/entities/biomes in integration tests.

---

## 8. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Core crate has no synchronous chunk load | Blocks every large edit | Phase 0 spike; `WaitingForChunks` job state; adapter requests streamer load; explicit timeout error |
| Core has no batch section update API | Performance target missed | Phase 0 spike; extend `WorldEditWorld::write_batch`; adapter batches per section; fallback per-block with warning |
| Entity model is large and varied | Clipboard/brush/butcher scope explodes | NBT-based `EntitySnapshot`; spawn/remove hooks; start with common entities, then all registered types; oracle fixtures |
| Biome storage APIs are internal | `-b` unsupported | Phase 0 uses `set_biome_cell`/`biome`; add public level methods if needed |
| No permission/claim crate | Protection parity impossible | `ProtectionCheck` trait + config; platform decision gate; document no-claim behavior |
| Expression/scripting language | `//generate`, `//deform`, `//calc`, `//cs` blocked | Spike `boa_engine` vs `rhai`; bounded interpreter; facade for WorldEdit script calls |
| Snapshot storage cost | Disk/IO blow-up | Chunk-dedup, compression, retention, async capture, quotas |
| CUI protocol drift | Client incompatibility | Versioned protocol fixtures; config toggle; optional client test mod |
| Merge conflicts | Parallelism collapses | File ownership, pre-created stubs, small PRs, daily integration |
| Semantic drift | “Done” but wrong | Ledger sub-scores + oracle + final-state fixtures |
| Scope creep into core crates | Schedule slips | Phase 0 RFC gate; only contract changes needed by a named WP |

---

## 9. Immediate actions (first 48 hours)

1. Approve the definition of done and the platform substitutions in §1.
2. Create `PARITY_LEDGER.toml` with all 188 rows from the docs extractor.
3. Land WP 0.2 (command registry/module skeleton) and WP 0.3 (contracts) as the
   only shared-file changes; freeze them.
4. Create the ten Phase-1 module stubs and assign owners.
5. Stand up the fixture harness with 20 high-risk fixtures:
   origin paste, rotate/flip, hollow thickness, mask precedence, `.schem`
   round-trip, entity copy, biome copy, chunk wait, history world guard,
   queued edit, snapshot before/after, brush sphere, generation sphere,
   `//calc`, `//deform`, `//line`, `//curve`, CUI handshake, claim denial,
   section batch.
6. Run the Phase-0 spikes and publish a go/no-go note for chunk loading,
   batching, entities, biomes, snapshots and scripting.
7. Only after the go/no-go, launch Phase 1 with 8–10 worktrees.

---

## Appendix A — command-family backlog

| Family | Docs topics | WP |
|---|---:|---|
| General/admin | 24 | 2.15 |
| Navigation | 7 | 2.13 |
| Selection | 19 | 2.1 |
| Region | 19 | 2.2, 2.3 |
| Generation | 13 | 2.6 |
| Schematic/clipboard | 14 | 2.4, 2.5 |
| Tools | 30 | 2.9 |
| Super pickaxe | 4 | 2.9 |
| Brushes | 25 | 2.7, 2.8 |
| Biome | 4 | 2.10 |
| Chunk | 3 | 2.12 |
| Snapshot | 7 | 2.16 |
| Scripting | 2 | 2.17 |
| Utility | 17 | 2.14 |
| **Total** | **188** | |

Aliases and subcommands are ledger rows; one handler can close several rows, but
each row still needs flags, completion and a test.

## Appendix B — WP completion checklist

- [ ] Handler + aliases registered, no shared-file edit.
- [ ] All documented usage forms and flags parsed.
- [ ] Permission node added to `PERMISSIONS` and config docs.
- [ ] Usage/help text matches docs.
- [ ] Tab completion for arguments from the registry/world data.
- [ ] Capability check returns a typed error when unsupported.
- [ ] Unit tests for parsing, errors and edge amounts.
- [ ] Fixture test for final block/entity/biome/history state.
- [ ] Adapter integration test if the WP touches live state.
- [ ] Ledger row updated: status, semantics, tests, notes.
- [ ] `cargo fmt`, `cargo test -p sunrise-worldedit`, `clippy -D warnings`.
- [ ] `cargo check -p sunrise-gameplay` if the adapter changed.
- [ ] No unrelated files in the PR.
