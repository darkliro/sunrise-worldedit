# Phase 0.8b spike — entity and biome copy/paste, history and commands

Status: research report, 2026-12-09. Read-only spike: no source was changed.
Snapshot: `crates/sunrise-worldedit/` is untracked in-flight work (Phase 0.2/0.3
are landing while this was written), so line numbers below are as of
2026-12-09 04:57 UTC. Where the file is mid-refactor both the old monolith
(`src/commands.rs`, `src/editor.rs`) and the new contract files
(`src/world.rs`, `src/types.rs`) are cited.

Decision: **GO**, but not as a copy of the current contract. The engine-side
`EntitySnapshot`/`BiomeId` types and the `WorldEditWorld` hooks already exist,
yet every one of them is unreachable from the real server: the live adapter
(`impl WorldEditWorld for ServerGame`) overrides none of them, the clipboard and
history have no entity/biome fields, and `ServerGame` cannot satisfy the new
`&self` entity read without a signature change. Fix the contract (below), then
build 1.2/1.3 on top of the gameplay APIs that already exist.

---

## 1. What exists today: entity storage, iteration, spawn, remove, NBT

### 1.1 Storage

Entities are stored in twelve typed lists plus several off-list families. The
list is generated once from `entity_lists!`:

- `crates/sunrise-gameplay-common/src/game/entities/entity_types.rs:458` —
  `Mob`, `Item`, `Boat`, `Cart`, `ArmorStand`, `Tnt`, `Falling`, `Orb`,
  `Projectile`, `Rocket`, `Trident`, `General` (a `GeneralRow` per unsimulated
  type), each with its `common.entities.*` field.
- Kinds outside the walk are enumerated by hand in
  `crates/sunrise-gameplay/src/game/entities/entity.rs:2037`
  (`entity_ids_off_walk`): item frames, paintings, cushions, `server.others`
  (`OtherEntity`), fangs, crystals, the dragon and its parts, ominous spawners,
  knots, fishing hooks.
- Every resident entity has a `u32` runtime id and a `[i32; 4]` UUID in
  `persist.uuids`; ids are allocated through `candidate_entity_id` /
  `commit_next_entity_id` (`crates/sunrise-gameplay/src/game/entities/entity.rs:30`).

### 1.2 Iterating entities in a selection

- `ServerGame::level_candidates(alive_only)` walks every list and returns a
  `Vec<Target>` (`crates/sunrise-gameplay/src/game/administration/commands/mod_server.rs:1655`).
  This is the complete, ordered candidate set and is what a `-e` copy should
  start from.
- `ServerGame::target_position(t) -> Option<[f64; 3]>`
  (`crates/sunrise-gameplay/src/game/administration/commands/targets_server.rs:44`)
  is the live position; `target_rotation`, `target_type`, `target_level`,
  `target_id` are in
  `crates/sunrise-gameplay-common/src/game/administration/commands_common.rs:72,761,955`.
- AABB filtering already exists for selectors and is reusable:
  `selector_box` (`.../commands/selector_bounds.rs:16`) plus
  `selector_target_bounds` (`:26`). WorldEdit's rule is
  `region.contains(floor(entity.pos))`, not AABB overlap; the adapter should
  floor the position into the selection rather than reuse the selector box.
- `Target` (`crates/sunrise-gameplay-common/src/game/administration/commands_common.rs:19`)
  is the only handle that spans all families; it is `Copy`, not `Send`.
- `ServerGame::server_resident_entity(id: u32) -> EntityLookup<Target>`
  (`crates/sunrise-gameplay/src/game/world/levels.rs:537`) resolves a runtime id
  to a target and the level that holds it — the right primitive for
  `remove_entity(EntityId)`.

### 1.3 Serialization (the important one)

`ServerGame::entity_tag_in_level(Target, include_id) -> Option<Tag>`
(`crates/sunrise-gameplay/src/game/administration/commands/data_server.rs:830`)
is the single "save this entity as vanilla NBT" entry point. It covers:

| Target | NBT path | Notes |
|---|---|---|
| `Mob` | `mob_tree_nbt` (`:861`) | full tree, `Passengers` included |
| `Item` | `entity_nbt::item_entity_to_nbt` (`:890`) | |
| `Stand` / `Frame` / `Painting` | `entity_nbt::armor_stand_tag` / `item_frame_to_nbt` / `painting_to_nbt` (`:902`-`:928`) | attached entities |
| `Boat` / `Cart` | `to_nbt` + `put_passengers` (`:930`-`:952`) | live passenger tree |
| `Orb`, `Projectile`, `Crystal`, `Tnt`, `Cushion`, `Falling`, `Rocket`, `Trident`, `Spawner`, `Bolt` | `:954`-`:1146` | per-kind writers |
| `Other` | `other_tag` (`:979`) | `persist.raw` preserved, marker/interaction special-cased |
| `General` | **returns `None`** (`:842`) | unsimulated rows are saved by the general save walk, not this accessor |
| `Hook`, `DragonPart` | **returns `None`** (`:840`) | `shouldBeSaved == false` |
| `Player`/`Guest` | player NBT, not a world entity (`:843`) | must be excluded from copy |

The saved tag includes `id`, `Pos`, `Rotation`, `UUID` and whatever
`persist.raw` held, so unknown/most modded fields survive
(`crates/sunrise-sim/src/entity_nbt.rs:1`, `EntityTagWriter` at `:55`).
Helpers to read it: `entity_nbt::kind` / `position` / `motion` / `rotation` /
`entity_uuid` (`crates/sunrise-sim/src/entity_nbt/common.rs:17-28`).

`Passengers` are serialized as a nested tree by
`put_passengers`/`put_passengers_for`
(`crates/sunrise-gameplay/src/game/world/persist.rs:1137,1144`), and
`riding_root`/`vehicle_of` (`:1376-1382`) tell whether an entity is a rider.
So a copy MUST exclude riders (`vehicle_of(id).is_some()`) or every rider is
stored twice (once nested, once flat), and paste would spawn duplicates.

### 1.4 Spawn

- `ServerGame::spawn_entity_from_nbt(tag) -> Option<Target>`
  (`crates/sunrise-gameplay/src/game/administration/commands/data_server.rs:1391`)
  is `EntityType.loadEntityRecursive`: chunk key from `Pos`, fresh-entity mark,
  full load walk, returns the root target.
- `summon_from_compound(kind, pos, compound)`
  (`crates/sunrise-gameplay/src/game/administration/commands/data.rs:963`) is the
  `/summon` path: it strips finalize markers, sets `id`, snaps `Pos` (see
  `place_summoned`, `:42`, which snaps every passenger to the root!), prunes
  hostile passengers in Peaceful, checks duplicate UUIDs via
  `summon_tree_uuids` (`crates/sunrise-gameplay/src/game/world/persist.rs:1103`)
  and then calls `spawn_staged_entity_from_nbt`.
- `spawn_staged_entity_from_nbt` (`.../data_server.rs:1395`) derives the new id
  from `server.next_entity` and returns a `Target`.
- Load-time filtering: `stage_entity_tree` →
  `retain_feature_eligible_entity_tree`
  (`crates/sunrise-gameplay/src/game/world/persist/loaded_pass.rs:14`,
  `crates/sunrise-gameplay/src/game/entities/general_server.rs:317`) drops
  entity kinds whose mod feature flags are off and prunes the passengers of
  dropped roots. This is unavoidable on the load path and must be reported as a
  documented deviation ("paste skips a mob whose feature is disabled").
- The spawned UUID comes from `with_constructor_uuid`
  (`crates/sunrise-gameplay/src/game/world/persist.rs:62`): a saved UUID is kept,
  otherwise a random one is made. This is the lever for ID remapping: strip
  `UUID` and the game makes a fresh one.

### 1.5 Remove

- `ServerGame::entity_discard(EntityRef)` / `entity_remove(EntityRef, reason)`
  (`crates/sunrise-gameplay/src/game/modding/native_entity_remove.rs:25,33`)
  is `Entity.discard` — no death, no loot. It refuses players and stale
  handles. `EntityRef::new(epoch, id)` is `#[doc(hidden)] pub` in
  `crates/sunrise-mod-vocab/src/entity/types.rs:218`, so the adapter can build a
  handle from `Target::id`.
- `kill_target(Target)` (`crates/sunrise-gameplay/src/game/administration/commands/mod.rs:1058`)
  is `/kill`: mobs drop loot and play death. **Do not use it for cut/butcher.**
- `entity_ids_off_walk` + `discard_entity(handle)`
  (`crates/sunrise-gameplay/src/game/entities/entity.rs:1545`) is the manual
  list-removal fallback for kinds not reachable through `EntityRef`.

### 1.6 Limitations to write into the contract

1. `Target::General` has no NBT accessor; a marker/display/interaction entity
   copied with `-e` would be silently skipped. Use `general_own_nbt(id, false)`
   (`crates/sunrise-gameplay/src/game/entities/general_server.rs:81`) or a new
   `entity_tag_in_level` arm.
2. Hooks and dragon parts are not copyable (correct: not saved entities).
3. Players/guests must be excluded from copy, cut and paste.
4. `pos` and NBT `Pos` are duplicated. Fractional positions are real
   (`Vec3`); a paste that rounds to block coordinates will visibly move
   entities by up to a block.
5. A copied NBT contains the source `UUID`. Pasted as-is, `/summon`-style
   duplicate checks reject the whole tree (`summon_tree_uuids`), and the load
   path can drop it.
6. Item frames and paintings are *block-attached*: paste must write blocks
   first, then spawn, or the attachment resolves against the old block.
7. `MemoryWorld`'s `entities_in` filter
   (`crates/sunrise-worldedit/src/world.rs:430`) uses `pos <= max+1`, while
   WorldEdit floors the position into the inclusive block selection. Align both
   on `selection.contains(floor(pos))` so engine tests pin the real rule.

---

## 2. Proposed entity clipboard contract

### 2.1 `EntitySnapshot`

The existing type (`crates/sunrise-worldedit/src/types.rs:915`) is close:

```rust
pub struct EntitySnapshot {
    pub id: Option<EntityId>,   // server id; None in a clipboard, Some in history
    pub pos: Vec3,              // world position at capture (fractional)
    pub nbt: Nbt,               // full entity tag: id, Pos, Rotation, UUID, Passengers, raw
}
```

Two fields are needed to make it usable without re-parsing:

```rust
pub struct EntitySnapshot {
    pub id: Option<EntityId>,
    pub kind: String,           // NBT `id`, registry-resolved (already normalized)
    pub uuid: Option<[i32; 4]>, // NBT `UUID`, kept for history identity checks
    pub pos: Vec3,
    pub nbt: Nbt,
}
```

- `id: None` means "clipboard entry" (`MemoryWorld::put_entity` already
  assigns an id when absent, `world.rs:348`).
- `pos` is the authoritative world position at copy time. NBT `Pos` is a copy
  of it; the engine rewrites both on paste so a caller cannot get them out of
  sync.
- `uuid` lets undo verify it removes the entity it created (see 2.7).

### 2.2 `Clipboard` and copy options

`Clipboard` (`types.rs:769`) currently contains only `ModularBlock`, `origin`,
`source_min`, `world_id`, `selection`, `transform`. Add:

```rust
pub struct Clipboard {
    // existing fields ...
    pub entities: Vec<EntitySnapshot>, // relative offsets are applied at paste
    pub biomes: BiomeClipboard,
}

pub struct CopyOptions {
    pub entities: bool, // -e
    pub biomes: bool,   // -b
    pub source_mask: Option<BlockMask>, // -m
}
```

`PasteOptions` (`types.rs:831`) gains `entities: bool` and `biomes: bool`
(or `CopyOptions` is reused). Keeping the flags on the options struct rather
than on `Clipboard` is important: `//paste` without `-e` must ignore entities
that happen to be in the clipboard, and vice versa.

`//copy -e` algorithm (`EditEngine::copy_with_origin`,
`crates/sunrise-worldedit/src/editor.rs:291`):

1. `ensure_world` + `ensure_chunks` as today.
2. Build `ModularBlock` exactly as today.
3. If `-e`:
   - `world.capabilities().require("entities", caps.entities)?`.
   - `let caps = world.entities_in(&selection)?`; refuse when
     `caps.len() > max_entities` (`LimitExceeded`).
   - Drop entries whose `kind` is a player and entries that carry no `id`
     (malformed); drop riders only if `world.entities_in` returns riders
     (the adapter should exclude them, but the engine should be defensive:
     an entity with `Passengers` nested is a root).
4. If `-b`: sample biomes (section 3.6).
5. Store `entities` with `id: None` and `pos` unchanged (absolute source
   position). `//paste` uses `destination - origin` as the exact translation,
   so fractional positions survive without a second offset field.
6. On `//cut -e`, the same snapshot list is also put into the history entry
   (2.7).

### 2.3 `//paste -e`

`EditEngine::paste_with_selection` (`editor.rs:367`):

1. Transform the block module as today.
2. Compute `offset = clipboard.placement_offset(destination)`
   (`types.rs:812`); `delta = (destination - clipboard.origin).as_vec3()`.
3. Build block changes as today.
4. If `-e`, for each snapshot:
   - `let mut snap = snapshot.clone();`
   - `snap.pos += delta;`
   - rewrite `NBT.Pos` to `snap.pos` (doubles), rewrite `NBT.Rotation` yaw from
     `clipboard.transform` (2.6), clear `id`/`uuid` (paste always creates a new
     identity).
   - call `world.spawn_entity(&snap)?` and record the returned `EntityId` in the
     history's `spawned` list.
5. `-n` (preview) must not spawn: count entities and include them in the
   preview message.
6. Spawn errors: a refused entity (feature disabled) is a *warning* returned in
   `CommandResponse.messages`, not a silent skip; WorldEdit reports
   "N entities pasted" with the successfully spawned count. A capability error
   (`CapabilityUnavailable`) aborts before any block is written.

Ordering: blocks first, entities last. An item frame referencing a block that
is written later must see the final block at spawn time. For a queued job, the
entity pass runs when `EditJob::advance` drains the last batch
(`editor.rs:688`).

### 2.4 `//cut -e`

`cut` (`editor.rs:349`) is copy + air fill. Add the entity half:

- Snapshot before the block job (must be, or the entities are gone from
  `entities_in` after a *previous* queued job; capture synchronously now).
- After the block job completes, `world.remove_entity(id)` for every snapshot
  root (not riders: their root's discard removes them).
- History entry stores `removed: Vec<EntitySnapshot>` (with their real ids and
  UUIDs) and `spawned: []`.

`//move -e`: the current `move_selection` (`editor.rs:509`) copies then pastes
in one job. Do the same with entities: snapshot the source, clear the source
blocks, write the destination blocks, spawn the entity list translated by
`offset`, record `removed` = source snapshots and `spawned` = new ids. Do not
remove destination entities; WorldEdit overwrites by spawning on top, and the
game's duplicate rule is per UUID, which we regenerate.

`//stack -e`: `stack` (`editor.rs:458`) already copies the selection per
iteration. Snapshot entities once, then for each copy translate by
`step * i` and spawn. This is the one operation that can multiply entity count
by `count`; enforce `max_entities` against `count * len`.

### 2.5 History and undo

`HistoryEntry` (`types.rs:539`) is blocks only. Extend without breaking block
replay:

```rust
pub struct EntityChange {
    pub removed: Option<EntitySnapshot>, // forward operation removed it
    pub spawned: Option<EntitySnapshot>, // forward operation created it (id = new id)
}

pub struct HistoryEntry {
    pub label: String,
    pub world_id: WorldId,
    pub changes: Vec<BlockChange>,
    pub entities: Vec<EntityChange>,
    pub biomes: Vec<BiomeChange>,
}
```

`HistoryEntry::len/is_empty` (`types.rs:546`) must count all three, or an
entity-only `//cut -e` is recorded as empty and lost.

Replay rules (`apply_history_entry`, `editor.rs:953`; `build_history_changes`,
`editor.rs:926`):

- **Undo a paste**: remove `spawned` first (verify `uuid` if present — if the
  entity was already removed or replaced, skip it), then replay block `before`.
- **Undo a cut**: replay block `before` first (so attached blocks exist), then
  spawn `removed` at their stored positions.
- **Redo**: mirror the forward operation, including fresh spawning.
- **Biomes**: replay `before`/`after` through `world.set_biome` (section 3.8);
  biome replay has no ordering constraint relative to blocks.
- A history entry recorded in another world is already rejected
  (`history_matches_world`, `editor.rs:917`).

`EditHistory` (`types.rs:564`) caps by entry count, not bytes. A 64-entry
history of entity trees can hold many MB of NBT. Add a byte budget
(`history_max_bytes`, default 16 MiB) and evict oldest entries until it fits,
or refuse the edit with a typed error.

### 2.6 Rotate and flip

`rotate_clipboard3` / `flip_clipboard` (`editor.rs:666,680`) transform the
block module only. With `-e`, entity snapshots must be transformed too:

- position: rotate/flip `snap.pos` about `clipboard.source_min` (the same
  pivot `rotate_module_about` uses, `pattern.rs` `rotate_module_about`);
- yaw: `Rotation` adds 90/180/270 to `NBT.Rotation[0]` (and to `BodyRotation`
  if present), held-item / display / armor-stand pose rotations are
  type-specific and out of scope for 1.2;
- `NBT.Pos` is rewritten together with `snap.pos`.

Document the deviation: WorldEdit also transforms `ArmorStand` pose and
`display` transformations; Sunrise 1.2 transforms position and yaw only.
Phase 3.7 ("Modded/NBT fidelity") owns the rest.

### 2.7 ID remapping

- Copy: store the source `id` and `uuid` only in history, never in the
  clipboard (`Clipboard.entities[*].id = None`).
- Paste: `EntitySnapshot.id = None`, `uuid = None`, and the adapter removes
  the `UUID` key from the NBT root *and every `Passengers` descendant* before
  spawning. `with_constructor_uuid`
  (`crates/sunrise-gameplay/src/game/world/persist.rs:62`) then generates a
  fresh one; the runtime id is the next `server.next_entity`.
- `EntityId` returned by `spawn_entity` is the *server's* id, not the network
  id; the adapter maps it with `target_id(Target)` or the
  `candidate_entity_id(before)` trick used by `spawn_staged_entity_from_nbt`
  (`data_server.rs:1405`).
- Dismount/remount: a copied vehicle keeps its `Passengers` tree, so one
  `spawn_entity` creates the whole stack. Riders must not be pasted
  separately (2.1 rule).

### 2.8 Limits

`WorldEditConfig` (`crates/sunrise-worldedit/src/config.rs:15`) has no entity
limit. Add:

```rust
pub max_entities: Option<u32>, // default Some(10_000)
```

Checked at copy (count in selection), paste (clipboard count), and stack
(`count * len`). Error: `WorldEditError::LimitExceeded { volume, limit }`
(reuse) or a new `EntityLimitExceeded`. The `//limit` command already exists
and sets the block volume; keep entity limit separate so an operator can allow
a large block edit without allowing a million markers.

---

## 3. Biome storage and the biome clipboard

### 3.1 Get at a block / quart

`sunrise-level` has both views:

- `Chunk::biome(x, y, z) -> u16`
  (`crates/sunrise-level/src/chunk.rs:1320`): raw cell containing the block,
  `[x>>2, y>>2, z>>2]`, Y clamped to the column.
- `Chunk::biome_quart([qx,qy,qz]) -> u16` (`:1325`): `qy` is absolute quart Y,
  then clamped against `min_y >> 2`; the index is `((qy & 3) << 4 |
  (qz & 3) << 2 | (qx & 3))`.
- `Chunk::set_biome_cell(qx_local, qy_from_bottom, qz_local, id)` (`:1332`):
  `qx/qz` are chunk-local quart coordinates (only `& 3` is used), `qy` is
  relative to the column bottom.
- `Level::noise_biome(x,y,z)` (`crates/sunrise-level/src/world.rs:552`):
  clamps Y to the level shape and reads `Chunk::biome`.
- `Level::biome_at(BiomeZoom, x, y, z)`
  (`crates/sunrise-level/src/world.rs:568`): vanilla `LevelReader.getBiome`;
  picks one of the eight jittered quart corners with `BiomeZoom::quart_at_block`
  (`crates/sunrise-core/src/biome.rs:32`) and reads that cell. This is the
  block-visible biome, not the cell containing the block; it may be a
  neighbour. That is vanilla behaviour and matches WorldEdit's
  `world.getBiome(pos)`.

The registry table is `sunrise-level/src/biome.rs:179` (`Biomes`), with
`id(name)`, `try_id`, `name(id)`, `saved_id(name)`, `saved_name(id)`
(`:598-705`). **Clipboard storage must use names, not `u16`,** for the same
reason blocks use canonical strings: ids reshuffle when data packs/mods change
and unknown saved names get placeholder slots (`saved_id`, `:650`).

### 3.2 Live write path

`ServerGame::set_biome_at(pos, biome) -> bool`
(`crates/sunrise-gameplay/src/game/administration/commands/terrain_cmds.rs:300`)
is the only live setter. It:

1. resolves the name to `world_biomes!(self).list` index (`:301`);
2. refuses an unloaded chunk or out-of-height `y` (`:310-312`);
3. returns `false` when the cell already holds it (`:313`);
4. reads `old = chunk.biome(...)` and calls `journal_biome(pos, old)` (`:317-318`);
5. `set_biome_cell((x & 15) >> 2, qy, (z & 15) >> 2, id)` (`:323`);
6. `after_commit(After::Biome(key))` (`:325`) → `commit_biome_columns`
   (`:278`) marks `world.modified`, marks every section dirty, and
   `resend_biomes` for visible players.

Batch `//setbiome` must not call this per cell: it re-resolves the name,
re-journals and re-commits (save + remesh + resend) for every 4³ cell. Add a
`set_biome_cells(&mut self, cells: &[(pos, name)])` that resolves once, writes
all cells, collects the column set, and calls `commit_biome_columns` once —
exactly the shape `/fillbiome` already has
(`terrain_cmds.rs:168`: resolve once, loop `set_biome_cell`, one
`commit_biome_columns`).

### 3.3 Journaling (abort, not undo)

`journal_biome` (`crates/sunrise-gameplay-common/src/game/runtime/transactions.rs:2049`)
stores the old cell keyed by `(dim, block_pos >> 2)` **only when a transaction
frame is open for that level** (`entities::open_in` returns `None` otherwise).
Restore on abort is at
`crates/sunrise-gameplay/src/game/runtime/transactions_server.rs:1580`:
`qy - (bottom_y >> 2)` → `set_biome_cell(qx & 3, ..., qz & 3)`, without a save
or resend.

Consequences:

- Outside a transaction nothing records the old biome. WorldEdit's undo cannot
  reuse the transaction journal; the adapter must read `chunk.biome(...)`
  before every write and hand the old value to the engine history.
- Inside a transaction the journal gives rollback *and* WorldEdit history
  would duplicate it; keep them separate (the journal is transport for
  mod transactions, not user undo).

### 3.4 Save and load

- Save: `crates/sunrise-sim/src/save/column.rs:388-407` writes each section's
  `biomes` paletted container, names via `biomes.saved_name(id)`; a modified
  column is persisted through the normal chunk save (`world.modified`,
  `crates/sunrise-level/src/world.rs:159`).
- Load: `column.rs:762-785` rebuilds the container, mapping names through
  `biomes.saved_id(&s)`. A name the table lacks becomes a placeholder that
  plays as plains but is saved back unchanged (`biome.rs:650-679`) — this is
  what makes a clipboard of names safe across registry reloads.
- `ensure_saveable()` (`biome.rs:680`) can become sticky-false if a saved name
  cannot be represented; a paste that introduces a name not in the table
  would create a placeholder on the next chunk load, which is the desired
  vanilla behaviour, not an error.

### 3.5 `BiomeId` / `BiomeClipboard`

Already declared (`crates/sunrise-worldedit/src/types.rs:923,938`):

```rust
pub struct BiomeId(pub String);
pub struct BiomeClipboard { pub cells: BTreeMap<IVec3, BiomeId> }
```

The sparse comment ("only cells that differ from the source") is wrong for a
clipboard: `//paste -b` must reproduce the source region even when a cell's
value equals its neighbour. Make it a full sampling lattice:

```rust
pub struct BiomeClipboard {
    /// Inclusive block-space bounds of the sampled region (source_min..=source_max).
    pub bounds: (IVec3, IVec3),
    /// One entry per 4×4×4 quart cell, keyed by the cell's floor-divided block
    /// position relative to `bounds.0` (multiples of 4).
    pub cells: BTreeMap<IVec3, BiomeId>,
}
```

Options: dense palette (`Vec<u16>` + `Vec<BiomeId>`) is smaller for large
regions; sparse is smaller for the common `//setbiome` case. Choose sparse
(BTreeMap) for 1.3, measure in 3.6 stress; the interface is the same.

### 3.6 `//copy -b` / `//paste -b` semantics

- Sample on the quart lattice: for each `(qx, qy, qz)` in
  `min>>2 ..= max>>2` (floor division, `>>` on signed ints is arithmetic),
  take the biome the *block* at the cell anchor shows:
  `world.biome_at(IVec3::new(qx*4, qy*4, qz*4))` (the adapter uses
  `server.streaming.biome_zoom`, as `finalize_spawn` does at
  `crates/sunrise-gameplay/src/game/mobs/finalize_spawn.rs:36`).
  Do **not** use `Chunk::biome` for the sample: it returns the raw cell, while
  WorldEdit copies what the player sees (`getBiome`), which is the fuzzed
  neighbour. Pin the exact anchor (cell min vs. `quart_at_block` of each
  block) against the optional 0.5 oracle; both produce the same value for
  ~7/8 of blocks and differ at cell edges.
- Paste: for each cell, translate by `destination - origin` in block space,
  then `world.set_biome(target, &biome)`. Multiple source cells cannot map to
  one target cell (translation is exact), so no conflict resolution is needed.
- `-a` (ignore air) and `-m` (source mask) do **not** filter biomes in
  WorldEdit; biome paste is independent of block filtering.
- Out-of-height or unloaded chunks: `set_biome` returns a typed error /
  `false`; count skipped cells and report them (WorldEdit logs them). Do not
  abort the whole paste for one unloaded chunk unless the selection's chunks
  were declared required by the chunk-readiness queue (1.4).

### 3.7 History

```rust
pub struct BiomeChange {
    pub pos: IVec3,              // block position whose cell was written
    pub before: Option<BiomeId>, // None when the chunk was unloaded at capture
    pub after: Option<BiomeId>,
}
```

- Capture `before` with `world.biome_at(pos)` *before* `set_biome`; a `None`
  before means "cannot undo this cell" — refuse the write or record it as
  non-undoable and say so.
- Deduplicate by quart cell: one `BiomeChange` per written cell, not per block
  in the selection, or a 16³ selection records 4096 entries for 64 cells.
- Undo/redo calls `world.set_biome(pos, value)` in the same order. No save or
  resend is needed in the engine; the adapter's `set_biome` handles that.

### 3.8 Command surface

Phase 2.10 owns `/biomeinfo`, `/biomelist`, `//setbiome`, `//replacebiome`,
`//genbiome`/`//generatebiome`; Phase 2.4 owns the `-b` flags on
copy/cut/paste/stack/move. The engine primitives above unblock all of them:

- `//setbiome <target>`: one batched write over the selection
  (`ctx.world.set_biome`), record `BiomeChange` per cell, reply with the
  changed count.
- `//replacebiome <from> <to>`: read each cell, compare `BiomeId`, write the
  matching ones.
- `/biomeinfo`: `ctx.world.biome_at` over the selection, aggregate by
  `BiomeId`.
- `/biomelist`: there is no registry listing hook in `WorldEditWorld`; add
  `fn biome_ids(&self) -> Vec<BiomeId>` (default empty) or accept a host
  callback. The `Biomes` table already has `registry_order()`
  (`crates/sunrise-level/src/biome.rs:593`).

---

## 4. Live adapter hooks and borrow/lifetime issues

The adapter is `impl WorldEditWorld for ServerGame<'_>`
(`crates/sunrise-gameplay/src/game/worldedit_server.rs:210`). It currently
overrides `world_id`, `data_version`, `block_state`, `block_nbt`, `set_block`,
`is_chunk_loaded`, `ensure_chunk_loaded`, `notify_chunk`. It does **not**
override `capabilities`, `entities_in`, `spawn_entity`, `remove_entity`,
`biome_at` or `set_biome`, so the real server advertises
`PlatformCapabilities::BLOCKS_ONLY` (`world.rs:150`) and every `-e`/`-b`
command gets `CapabilityUnavailable`. That is the exact gap 1.2/1.3 fills.

Hook mapping (adapter file split is planned in MASTERPLAN §3.7 as
`world_entities.rs` / `world_biomes.rs`):

| Trait method | ServerGame implementation |
|---|---|
| `capabilities` | set `entities/biomes/chunk_loading/snapshots` true |
| `entities_in(bounds)` | `level_candidates(true)` → filter `selection.contains(floor(target_position))` → `entity_tag_in_level`; exclude players, riders, `None` tags; add `general_own_nbt` for `Target::General` |
| `spawn_entity(snapshot)` | strip UUID tree, write `Pos`/`Rotation`, `spawn_entity_from_nbt` → `target_id` → `EntityId(id as u64)` |
| `remove_entity(id)` | `server_resident_entity(id as u32)` → `entity_discard(EntityRef::new(epoch, id))` |
| `biome_at(pos)` | `world_biome_at(self.server.streaming.biome_zoom, ...)`; name via `world_biomes!(self).name(id)` |
| `set_biome(pos, biome)` | pre-check loaded/bounds, capture old, `set_biome_at`, map `false` to `Ok(false)` vs. typed error |

### Borrow rules that force contract changes

1. **`entities_in` must take `&mut self`, not `&self`.**
   `entity_tag_in_level` is `&mut self` because it may open a trade session
   (`data_server.rs:870`), sync the level and read `persist.raw`. The trait's
   current `&self` (`world.rs:199`) cannot call it. Change the signature to
   `fn entities_in(&mut self, ...)`; `CommandContext.world` is already
   `&mut dyn WorldEditWorld` (`command/context.rs:24`), and `EditEngine`
   methods already take `&mut dyn WorldEditWorld`, so no caller churn beyond
   `MemoryWorld`.
2. **`WorldEditService` is thread-local; `ServerGame` is not `Send`.**
   `SERVICE: RefCell<Option<WorldEditService>>`
   (`worldedit_server.rs:32`) is re-entered from `worldedit_command`
   (`.../commands/mod_server.rs:1847`) and `worldedit_tick`
   (`.../world/levels.rs:1622`). Nothing entity/biome may be stored on the
   server side of the boundary; `EntitySnapshot`/`BiomeId` are plain data, so
   the clipboard can stay in `SessionStore`.
3. **`service` and `self` are disjoint.** `service(|s| s.execute(..., self, ...))`
   passes `&mut ServerGame` as the world while the service is borrowed from
   the thread-local, not from `self`. Safe. The trap is calling
   `self.worldedit_*` (which re-enters `SERVICE`) from inside a
   `WorldEditWorld` method: that borrows `RefCell` twice. Do not; keep the
   adapter methods pure and let `worldedit_command` do the feedback.
4. **`worldedit_tick` borrows `self` mutably twice?** No: `service.tick_world(tick, self, &mut batch)`
   passes `self` once as `&mut dyn WorldEditWorld` and `batch` separately
   (`worldedit_server.rs:533`). Entity spawning inside `advance` is therefore
   legal. But `ParticleBatch` must not hold `&ServerGame` references; it
   already only stores positions.
5. **Feedback and rename.** The session key is `uuid:…`/name
   (`worldedit_key`, `:134`); history entries are per key, so an entity change
   recorded under one key cannot be undone by another player. Keep that.
6. **`ServerGame::notify_chunk` is deliberately a no-op** (`:304`) because
   `level_set_with_flags(.., UPDATE_CLIENTS)` already broadcasts. Entity
   spawn/remove must use the same tracker path (`native_joins_flush` /
   `native_entity_left`) that `entity_discard` and `spawn_entity_from_nbt`
   already run; do not send a second packet from the engine.
7. **`CommandContext` disjointness.** The new family modules get
   `&mut service` and `&mut world` as separate fields, so a `-e` copy can call
   `ctx.world.entities_in(...)` and then
   `ctx.service.sessions.clipboards.insert(...)`; never borrow both at once
   through `&mut self`.

### Adapter detail: entity snapshot must not mutate world state

`entity_tag_in_level` may open a merchant session as a side effect
(`data_server.rs:870`). For a pure snapshot this is acceptable (the session is
idempotent) but it means `entities_in` is not `&self`; alternatively add a
read-only `entity_tag` that skips trade-session enrichment and use it for copy.
Prefer the latter for 1.2: `fn entity_snapshot(&mut self, id) -> Option<Nbt>`
that delegates to `entity_tag_in_level` for now and can be optimised later.

---

## 5. Go/no-go, changes, effort, tests

### 5.1 Recommendation: GO

- Entities: the save (`entity_tag_in_level`) and spawn
  (`spawn_entity_from_nbt`) primitives already cover every simulated family,
  passengers, item frames, paintings and armor stands. The work is glue plus
  identity hygiene, not new simulation.
- Biomes: the storage, setter, journal, save and load all exist; the work is a
  batch setter and clipboard/history semantics. No level-crate format change.
- The only contract corrections are small and local to the untracked engine
  crate (before 1.2 starts): `entities_in(&mut self)`, clipboard/history
  fields, `BiomeClipboard` shape.

### 5.2 Blocking contract changes (engine, before 1.2/1.3)

1. `WorldEditWorld::entities_in` → `&mut self`; add
   `entity_snapshot(&mut self, EntityId)` if the read-only path is split.
2. `EntitySnapshot` gains `kind` and `uuid`; `Clipboard` gains
   `entities`/`biomes`; `PasteOptions` gains `entities`/`biomes`.
3. `HistoryEntry` gains `entities`/`biomes`; `len/is_empty` count them.
4. `BiomeClipboard` becomes a full lattice with `bounds` (not only diffs).
5. `WorldEditConfig` gains `max_entities` and `history_max_bytes`.

### 5.3 Core-crate changes

`crates/sunrise-worldedit` (engine, Phase 1.2/1.3):

- `types.rs`: the fields above; `EntityChange`, `BiomeChange`, `CopyOptions`.
- `editor.rs`: `copy_with_flags`, entity/biome parts of
  `paste_with_selection`, `stack`, `move_selection`; entity pass at the end of
  `advance`; `apply_history_entry` ordering; `rotate_clipboard3`/`flip` entity
  transform.
- `world.rs`: the signature fix; no new gameplay dependency.
- `config.rs`: limits.
- `schematic.rs`: `Entities` list read/write (Phase 1.8; the current writer
  emits only `BlockEntities`, `schematic.rs:46-77`).
- `command/clipboard.rs`, `command/region.rs`, `command/entity.rs`,
  `command/biome.rs`, `command/history.rs`: real handlers and flag parsing
  (`command/flags.rs` currently parses only `-a`/`-h`/`-v` shapes).

`crates/sunrise-gameplay` (adapter, Phase 1.2/1.3):

- `impl WorldEditWorld for ServerGame` overrides in the list above.
- `entity_tag_in_level`: add `Target::General` (`general_own_nbt`) and keep
  `Hook`/`DragonPart` off.
- `spawn_entity`: recursive UUID strip + `Pos` rewrite + `spawn_entity_from_nbt`.
- `remove_entity`: `server_resident_entity` + `entity_discard`.
- `set_biome_cells`: batch setter in `terrain_cmds.rs`; `set_biome_at` keeps
  its single-cell contract.
- Optional: `Chunk::set_biome(x,y,z,id)` convenience in `sunrise-level` so
  callers stop doing the local-quart math; not required.

No change is needed in `sunrise-level`'s chunk format, save format or
`BiomeZoom`.

### 5.4 Effort

| Package | Scope | Size | Depends |
|---|---|---|---|
| 1.2 | entity snapshot/clipboard/history, adapter hooks, rotate/flip, limits | XL (5–8 d) | 0.3 + contract fixes |
| 1.3 | biome clipboard, batch setter, history, commands primitives | L (3–4 d) | 0.3 + contract fixes |
| 2.4 | `-e`/`-b` flags on copy/cut/paste/stack/move | M (2 d) | 1.2, 1.3 |
| 2.10 | `/biomeinfo`, `/biomelist`, `//setbiome`, `//replacebiome` | M (2–3 d) | 1.3 |
| 2.11 | entity commands and flags, butcher | M (2 d) | 1.2 |
| 1.8 (part) | `.schem` `Entities` list | S (1 d) | 1.2 |
| 3.7 | pose/display NBT fidelity, armor-stand rotation | M | 1.2, 1.10 |

The two engine packages are parallel after the contract fixes: entities touch
`editor.rs::copy/paste/stack/move/advance`, biomes touch
`copy/paste/setbiome`; the merge points are `Clipboard`, `HistoryEntry` and
`PasteOptions`, which the architect must freeze first (MASTERPLAN §2.3).

### 5.5 Test plan

Engine (`sunrise-worldedit`, `MemoryWorld`, Phase 0.4 harness):

1. `copy -e` stores one root per entity, ignores riders, keeps fractional
   `pos`, stores `id = None`.
2. `paste -e` translates by `destination - origin`, rewrites NBT `Pos`,
   assigns fresh ids, spawns blocks before entities (assert call order in
   `MemoryWorld` with a call log).
3. `cut -e` removes roots, history undo respawns them at the original
   positions; redo removes them again.
4. `stack -e count` multiplies positions and enforces `max_entities`.
5. `move -e` clears source, writes destination, moves entities once.
6. rotate/flip transform entity position and yaw; passengers move with the
   root (nested NBT is not spawned separately).
7. `//paste` without `-e` leaves the clipboard's entities unused.
8. `//copy -b` samples one biome per quart cell; paste writes the same names;
   `-a`/`-m` do not filter biomes.
9. `//setbiome` records one `BiomeChange` per cell, undo restores, redo
   reapplies.
10. Capability test: a `BLOCKS_ONLY` world returns `CapabilityUnavailable`
    for `-e`/`-b` and changes nothing.

Adapter (`sunrise-gameplay`, fixture world):

11. Save → paste → save round trip for a pig, a chest boat with a passenger,
    an item frame on a block, an armor stand, and a marker (`Target::General`).
12. Pasted entity has a different UUID and id; source survives a `//copy`
    (copy does not remove) and disappears after `//cut`.
13. Pasted item frame attaches to the newly written block.
14. Biome paste marks the column modified, resends biomes, and survives a save
    + reload with name identity preserved.
15. `//paste -b` into an unloaded chunk returns a typed error/report and does
    not partially write.

Parity (Phase 0.4/0.5):

16. A `parity/fixtures/*.toml` case for `//copy -e` + `//paste -e` comparing
    final entity NBT (normalised UUID/id/Pos) and one for `//copy -b` +
    `//paste -b` comparing quart biome names. Cross-check the biome sampling
    anchor and the entity yaw transform against the pinned WorldEdit 7.4
    oracle; those are the two semantics most likely to diverge.

### 5.6 Known deviations to declare in the ledger

- Entity rotation transforms position + yaw only; armor-stand poses and
  display transformations are not rotated (3.7).
- Entities whose mod feature flags are off are skipped by the load path, so a
  paste can create fewer entities than the clipboard holds; report the count.
- `Target::General` NBT round-trips through `general_own_nbt`, not the
  `/data`-facing `entity_tag_in_level`; its payload version must be preserved
  exactly (general save policy may be `NoSave` for some slots — a paste of such
  a row is refused, matching vanilla).
- Biome sampling is on the quart lattice; WorldEdit's exact sampling anchor at
  cell edges is to be confirmed by the oracle.
