# Snapshot Storage Foundation (Phase 1.7) — Handoff Report

## Task

Implement Phase 1.7 of `crates/sunrise-worldedit/MASTERPLAN.md`: the snapshot
storage foundation used by WorldEdit's `/snapshot` and `/restore` commands.
Scope assigned to this worker was only:

- `crates/sunrise-worldedit/src/model/snapshot.rs`
- new test file `crates/sunrise-worldedit/tests/snapshot_model.rs`

No existing tests or shared files were to be edited. No commit/checkout/stash.

## Status

**Done for the assigned files; partial at crate level only because `cargo clippy
-p sunrise-worldedit --all-targets -- -D warnings` is currently blocked by
unrelated, concurrently edited files owned by other workers.**

The snapshot module and its test file compile and all 10 snapshot tests pass in
the real worktree. The last clippy run failed only outside the files owned by
this task (see "Failing commands" below).

## Files changed

Added/implemented:

- `crates/sunrise-worldedit/src/model/snapshot.rs` — full snapshot model,
  storage, capture/restore/diff implementation.
- `crates/sunrise-worldedit/tests/snapshot_model.rs` — 10 integration tests.

Added by this handoff:

- `crates/sunrise-worldedit/docs/worldedit/reports/SNAPSHOT_STORE_REPORT.md`

Note: `cargo fmt -p sunrise-worldedit` was run as required. That command is
package-wide and may have reformatted unrelated in-progress files in the same
crate. No semantic edits were made to those files by this worker.

## Storage format

Root layout:

- `index.toml` — readable index, `version = 1`, list of `SnapshotMeta` entries
  sorted by ascending `SnapshotId`. The index is the source of truth for ids,
  names, slots, bounds and retention order.
- `<id>.snapshot` — one payload per snapshot, named only by numeric id.

Payload format (`<id>.snapshot`):

- 4-byte magic `SWES`
- `u32` little-endian format version (`SNAPSHOT_FORMAT_VERSION = 1`)
- gzip stream containing a postcard-encoded `SnapshotPayload`

`SnapshotPayload`:

- `world_id`
- inclusive `min` / `max` bounds
- selection shape
- deduplicated palette of canonical block-state strings (first-seen order)
- chunk-grouped payloads (`cx`, `cz`, region-relative `u32` offsets, `u16`
  palette indices, block-entity entries)
- block-entity NBT stored as standard Java NBT bytes via
  `sunrise_core::nbt::{write_named, read_named}`

Offsets are region-relative, so unaligned selection minima work correctly.
Payloads and the index are written through sibling `.tmp` files and renamed
atomically. Decompression is capped at 1 GiB. Loading checks magic, version,
file size against `compressed_size`, postcard trailing data, palette indices,
chunk/bounds consistency and `block_count`.

## APIs implemented

Types:

- `SnapshotId(pub u64)` with `Display`
- `SnapshotSlot::{Before, After, Explicit(SnapshotId)}` with `resolved()`
- `SnapshotMeta` (`id`, `name`, `world_id`, `created_tick`, `created_time`,
  `min`, `max`, `block_count`, `compressed_size`, `slot`)
- `SnapshotTime`, `SnapshotClock`, `SystemSnapshotClock`
- `Snapshot` (`meta`, `shape`, `palette`, `blocks`, `block_entities`) with
  `state_at` / `stored_block_at`
- `SnapshotPair { before, after }`

Store (`SnapshotStore`):

- `new(root)`, `with_clock(root, clock)`, `root`, `index_path`,
  `snapshot_path`
- `capture(world, selection, name)`
- `capture_slot(world, selection, name, slot)`
- `capture_with_limit(world, selection, name, slot, snapshot_limit)`
- `list()`
- `load(id)`
- `delete(id)`
- `rename(id, name)`
- `prune(snapshot_limit)` — `0` disables retention; oldest ids deleted first
- `latest(slot)`, `resolve_slot(slot)`
- `pair(name)` — newest `Before`/`After` images with one name and world
- `restore(world, id, selection)`
- `restore_as(world, id, selection, player)` — uses the protection hook
- `restore_slot(world, slot, selection)`
- `diff(before_id, after_id)` — returns history-compatible `Vec<BlockChange>`

Behavior:

- Capture validates the selection world against `WorldEditWorld::world_id()`.
- Capture/restore require every touched chunk; `ensure_chunks` failures become
  typed `WorldEditError::ChunkNotLoaded((x, z))`, never silent skips.
- Restore checks world id and optional selection world id, checks the protection
  region through `WorldEditWorld::protection()`, writes through
  `WorldEditWorld::write_batch`, and returns the exact non-no-op
  `BlockChange`s it wrote.
- Recorded cells include air so restore can clear blocks.
- `SnapshotMeta.block_count` counts all recorded cells, including air.
- Deterministic ordering: captures in selection iteration order; chunks sorted
  by `(cx, cz)`; index sorted by id; diff sorted by `(x, y, z)`.

## What compiles / passes

Verified in the real worktree:

- `cargo test -p sunrise-worldedit --test snapshot_model`
  → **10 passed, 0 failed**
- `cargo check -p sunrise-worldedit` → passed at the last clean check.

Verified in an isolated copy containing only the snapshot module and its
dependencies:

- `cargo clippy --all-targets -- -D warnings` → passed for the snapshot source
  and test file (no snapshot warnings).

Test coverage:

1. Single-block round trip with block-entity NBT.
2. Multi-chunk region round trip (9 chunks).
3. List/delete/rename.
4. Retention (`capture_with_limit`, `prune`, `0` disables).
5. Truncated/corrupt payload rejection.
6. World mismatch on capture and restore.
7. Restore returns exact history-compatible changes and no-ops produce none.
8. Deterministic index ordering across writes/rename.
9. Before/after pairing and diff.
10. Typed `ChunkNotLoaded` for an unloaded chunk.

## Failing commands / tests

The required crate-wide command was run repeatedly:

```text
cargo clippy -p sunrise-worldedit --all-targets -- -D warnings
```

It does **not** report any `src/model/snapshot.rs` or
`tests/snapshot_model.rs` diagnostics. At the last check it failed in unrelated
files being edited concurrently:

```text
crates/sunrise-worldedit/tests/batched_writer.rs:47: unused variable `state`
crates/sunrise-worldedit/tests/batched_writer.rs:47: unused variable `nbt`
```

Earlier runs during this task also hit transient errors in other workers'
in-progress files: `src/editor.rs`, `src/model/region.rs`,
`src/model/entity.rs`, `src/model/biome.rs`, `src/command/navigation.rs`,
`src/command/selection.rs`, `src/pattern.rs`, and `src/schematic.rs`
(`unnecessary_cast`). Those must be resolved by their owners; this worker did
not edit them.

## Partial edits left in the tree

None by this worker in source files. The worktree contains many other agents'
untracked/in-progress edits across `crates/sunrise-worldedit`; do not treat them
as part of this task and do not overwrite them.

## Remaining work / deferred items

- Wire `src/command/snapshot.rs` to `SnapshotStore` once the command layer is
  ready: `before`, `after`, `use`, `sel`, `list`, `restore`, `delete`, `rename`.
- Connect `restore` output to `HistoryStore` / `HistoryEntry` for `/undo`
  after a restore.
- Add config plumbing for `snapshot_limit` and storage root.
- Adapter integration in `sunrise-gameplay/.../worldedit/snapshots.rs`,
  including the `snapshots` capability.
- Async/chunk-streamed capture was explicitly deferred; the current API is
  synchronous and returns `ChunkNotLoaded`/`Pending` rather than waiting.
- Optional quotas, storage budgets, and background pruning were not added.
- Protection currently uses an empty player for `restore`; use `restore_as`
  when a player name is available.
- Quota/DoS limits beyond the 1 GiB decompression cap are not implemented.

## Integration points

- `src/command/snapshot.rs` — command surface calling the store.
- `src/history.rs` / `HistoryStore` — wrap returned `BlockChange`s in a
  `HistoryEntry { label, world_id, changes }` for undo.
- `src/config.rs` — `snapshot_limit` and snapshot root.
- `sunrise-gameplay` WorldEdit adapter — implement chunk readiness/async
  capture and advertise `PlatformCapabilities::snapshots`.
- `SnapshotClock` — server host should inject the real game tick; otherwise
  `created_tick` stays `0`.

## Do not overwrite

- `crates/sunrise-worldedit/src/model/snapshot.rs`
- `crates/sunrise-worldedit/tests/snapshot_model.rs`
- `crates/sunrise-worldedit/docs/worldedit/reports/SNAPSHOT_STORE_REPORT.md`

Do not revert the `model/mod.rs` declaration of `pub mod snapshot;` if present.
Do not modify `src/world.rs`, `src/types.rs`, `src/error.rs`, or existing tests as
part of finishing this work; the module already uses their current contracts.
