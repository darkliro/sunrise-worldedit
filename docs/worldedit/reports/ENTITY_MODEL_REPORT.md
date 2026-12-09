# Phase 1.2 entity model — handoff report

Date: 2026-12-09
Scope: Phase 1.2 (model part) of `crates/sunrise-worldedit/MASTERPLAN.md`, following
`docs/worldedit/SPIKE_ENTITIES_BIOMES.md` §2.

## Task

Implement the entity clipboard/model foundation only, in the owned files:

- `src/model/entity.rs`
- `tests/entity_model.rs`

No clipboard/command/history/editor integration, no dependency changes, and no edits to
`types.rs`, `editor.rs`, `config.rs`, `Cargo.toml`, the gameplay adapter, or existing tests.

## Status

**partial — the model and its tests are done and green; the required crate-wide clippy gate
is red in files owned by other concurrent workers.**

The implementation is complete for the assigned scope. Only the final verification is
blocked: `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` currently fails on
unrelated in-flight files (see below). No diagnostic points at either owned file.

## Files changed

- `crates/sunrise-worldedit/src/model/entity.rs` — implemented from an empty stub.
- `crates/sunrise-worldedit/tests/entity_model.rs` — new integration test file (9 tests).

Both files are untracked because the whole `crates/sunrise-worldedit/` tree is untracked in
this checkout. Nothing was committed, stashed, checked out or reverted.

## Public API (`model::entity`)

Types:

- `EntityClipboardEntry { relative: IVec3, snapshot: EntitySnapshot }`
- `EntityClipboard { entries: Vec<EntityClipboardEntry>, origin: IVec3, min: IVec3, max: IVec3 }`
- `PastePlan { entities: Vec<EntitySnapshot>, skipped: usize }` with `len()` / `is_empty()`
- `FlipDirection { North, South, East, West, Up, Down }`

`EntityClipboard` methods:

- `capture<I: IntoIterator<Item = EntitySnapshot>>(entities, origin: IVec3, max_entities: Option<u32>) -> Result<Self>`
- `len()`, `is_empty()`, `size() -> IVec3`, `bounds() -> (IVec3, IVec3)`
- `target_position(target, entry) -> IVec3`
- `plan_paste(target: IVec3, max_entities: Option<u32>) -> Result<PastePlan>`
- `rotate(Rotation3)`, `rotate_y(Rotation)`
- `flip(FlipAxis)`, `flip_direction(FlipDirection)`

NBT helpers:

- `entity_kind(&Nbt) -> Option<String>`
- `entity_uuid(&Nbt) -> Option<[i32; 4]>`
- `strip_uuids(&mut Nbt) -> usize`
- `set_pos(&mut Nbt, Vec3)`
- `rotate_rotation(&mut Nbt, Rotation3)` (recursive over `Passengers`)
- `set_rotation(&mut Nbt, yaw, pitch)`
- `passenger_uuids(&Nbt) -> Vec<[i32; 4]>` (deterministic order)

## Semantics implemented

### Capture

- Entity world position is floored into block space: `relative = floor(snapshot.pos) - origin`,
  where `origin` is the selection minimum / placement anchor passed by the caller. Negative
  coordinates use real floor (`-1.2 -> -2`), tested.
- `snapshot.id` is always set to `None` in the clipboard. The source server id belongs to
  history, not the clipboard.
- Entries without an NBT `id` string are dropped as malformed.
- Player kinds (`minecraft:player`, `player`, any `*:player`) are dropped.
- Duplicate root UUIDs keep the first occurrence.
- Riders are dropped from the flat entry list; see below.
- `min`/`max` are relative bounds; `size() = max - min + 1`, or zero when empty.
- A limit violation returns `WorldEditError::LimitExceeded { volume: kept_count, limit }`.

### Riders (documented rule: nested passenger wins)

Save data nests a rider inside its vehicle's `Passengers` list, so one spawn recreates the
whole stack. Capture collects every UUID found recursively under any snapshot's `Passengers`,
then drops any top-level snapshot whose own `UUID` is in that set. The vehicle's
`Passengers` tree is preserved verbatim. `plan_paste` re-applies the same dedup defensively
(callers may build a clipboard by hand) and counts dropped entries in `PastePlan::skipped`.

### UUID remapping

`plan_paste` clones each snapshot, sets `id = None`, translates `pos` to
`target.as_vec3() + relative.as_vec3()`, rewrites NBT `Pos` as three doubles, then calls
`strip_uuids`, which recursively removes `UUID`, `UUIDMost` and `UUIDLeast` from the root and
every descendant (including `Passengers`). An empty root with a malformed tag still yields a
spawn snapshot; the adapter is responsible for refusing it if needed.

### Transforms

- Positions use the same right-handed quarter-turn convention as `pattern.rs`:
  - Y 90: `(x, y, z) -> (-z, y, x)`
  - X 90: `(x, y, z) -> (x, -z, y)`
  - Z 90: `(x, y, z) -> (-y, x, z)`
  - applied Y, then X, then Z, around the clipboard origin (`relative` offsets).
- Flips match `pattern.rs`:
  - `NorthSouth` mirrors X
  - `EastWest` mirrors Z
  - `UpDown` mirrors Y
  - `FlipDirection::{North,South}` map to `NorthSouth`, `{East,West}` to `EastWest`,
    `{Up,Down}` to `UpDown`.
- `Rotation` list (yaw/pitch):
  - pure Y rotation adds `90 * steps` to yaw, keeps pitch exactly;
  - X/Z rotations rotate the look vector and recompute yaw/pitch (float math, expected to be
    approximate at sub-quadrant precision);
  - recursively applied through `Passengers`.
- `Facing`:
  - string directions (`north`, `south`, `east`, `west`, `up`, `down`) are rotated/flipped;
  - item-frame byte codes are rotated/flipped: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east;
  - recursively applied through `Passengers`.
- All other tags, including unknown modded keys, are copied unchanged. Armor-stand poses,
  display transforms and `BodyRotation` are deliberately out of scope (Phase 3.7).

### Paste target

`target` means the world block where the clipboard origin lands. `plan_paste` writes
`target + relative`. This keeps entity offsets consistent with the block clipboard if the
caller passes `clipboard.placement_offset(destination)` as the entity target:
`placement_offset = destination - origin + source_min`.

## What compiles / passes

- `cargo fmt -p sunrise-worldedit` — ran successfully.
- `cargo test -p sunrise-worldedit --test entity_model` — **9 passed, 0 failed** at the last
  successful run. Tests cover:
  - relative conversion and negative coordinates
  - recursive UUID strip preserving unknown NBT
  - rider dedup keeping the nested tree
  - rotate/flip/six-direction positions and bounds
  - Rotation/Facing string transform
  - item-frame Facing byte transform
  - max entity limit for capture and paste planning
  - entity without NBT `id`
  - paste translation, identity strip and clipboard immutability

## Exact failing command / current blocker

`cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` — **FAILS**, but not in the
owned files. At the last run the diagnostics were in concurrent work:

- `tests/batched_writer.rs`: unused `nbt` parameter in `set_block`.
- `tests/parity_fixtures.rs`: compile/deny-warning failure at the same time.
- Earlier in the same session: `src/schematic.rs` had three `unnecessary_cast` errors.

Running the command with a grep for `model/entity.rs|tests/entity_model.rs` produced no
hits after the clippy fixes below were applied. Because other workers are actively editing
the crate, this list can change; re-run once their files are green. Do not change those
files to unblock this gate unless you own them.

## Partial edits left in the tree

None in the owned files. Both are complete as written. No edits were made outside the two
owned files. The surrounding crate contains unrelated in-flight work by other workers
(`editor.rs`, `model/biome.rs`, `model/rotation.rs`, `schematic.rs`, command modules, new
tests); leave it alone.

## Remaining work

1. Re-run `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` once the other
   workstreams stop editing; confirm zero diagnostics for the owned files.
2. Optional hardening for integration: decide whether `EntitySnapshot` should gain `kind`
   and `uuid` fields in `types.rs` (spike §2.1). The model currently reads both from NBT, so
   it works without that contract change.
3. Phase 1.2 integration is not started (intentionally out of scope): clipboard fields,
   history entity changes, editor copy/paste/cut/stack/move, config limit, adapter hooks.

## Integration points for the next agent

### `types.rs` (architect-owned; do not edit as part of this task)

- Add entity storage to `Clipboard`, e.g. `pub entities: EntityClipboard` (preferred, since
  `EntityClipboard` already keeps relative offsets and bounds) or
  `pub entities: Vec<EntitySnapshot>` if the architect prefers the spike shape.
- ~If `EntitySnapshot` gains `kind`/`uuid`, keep NBT authoritative for transforms/identity
  unless the fields are kept in sync on every mutation.~ The current model deliberately uses
  NBT only.
- `PasteOptions` / `CopyOptions` need `entities: bool`. Keep the flag on options, not on the
  clipboard, so `//paste` without `-e` ignores stored entities.
- `HistoryEntry` needs an entity change list (spike §2.5) and `len`/`is_empty` must count it.

### `config.rs`

- Add `max_entities: Option<u32>` (spike default `Some(10_000)`) and pass it to
  `EntityClipboard::capture` and `EntityClipboard::plan_paste`. For `//stack -e`, check
  `count * len` before planning.

### `editor.rs`

- `copy_with_origin`: when `-e`, call `world.entities_in(&selection)` (signature must become
  `&mut self` per the spike), then
  `EntityClipboard::capture(snapshots, selection.min(), config.max_entities)` and store it on
  the clipboard.
- `paste_with_selection`: write blocks first. Then call
  `plan_paste(clipboard.placement_offset(destination), max_entities)` and
  `world.spawn_entity(&snapshot)` for each snapshot; record returned `EntityId`s in history.
  Preview (`-n`) must count entities without spawning.
- `cut`: snapshot entities synchronously before the block job, remove snapshot roots after
  the block job (`world.remove_entity`); riders disappear with their root.
- `move`: capture source entities, plan once for the destination; do not remove destination
  entities.
- `stack`: capture once, then plan per iteration with the step translation; enforce
  `count * len` against the limit.
- `rotate_clipboard3` / `rotate_clipboard` / `flip_clipboard`: call the model's
  `rotate` / `rotate_y` / `flip` with the same `Rotation3` / `FlipAxis`. Positions are
  origin-relative, so no pivot translation is needed in the model; keep the block
  `source_min` update independent.
- `apply_history_entry`: undo paste = remove spawned entities first, then replay blocks;
  undo cut = replay blocks first, then respawn removed entities. Record UUIDs separately
  because `plan_paste` strips them from spawn snapshots.

### Gameplay adapter (`crates/sunrise-gameplay`, adapter owner)

- `entities_in` must exclude players and riders, floor positions into the selection, and
  return full saved NBT (`entity_tag_in_level`); add the `Target::General`
  (`general_own_nbt`) arm later per the spike.
- `spawn_entity` can rely on `plan_paste` having stripped `UUID` recursively; it must still
  write `Pos` from `snapshot.pos` (already done by `plan_paste`) and preserve all other tags.
- Item frames/paintings: spawn only after the destination blocks are written.
- Do not re-enter `SERVICE` from a `WorldEditWorld` method (see spike §4).

## Do not overwrite

- `src/model/entity.rs` and `tests/entity_model.rs` are this task's deliverables and are
  complete; another agent should extend them only deliberately.
- Do not replace the nested-passenger dedup rule with “strip `Passengers`”: the chosen rule
  is documented in the module header and tested.
- Do not edit or revert unrelated in-flight files (`editor.rs`, `model/biome.rs`,
  `model/rotation.rs`, `schematic.rs`, command modules, `tests/batched_writer.rs`,
  `tests/parity_fixtures.rs`) just to make the crate-wide clippy gate green.
