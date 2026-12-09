# Schematic Formats — Phase 1.8 handoff

## Task

Phase 1.8 of `crates/sunrise-worldedit/MASTERPLAN.md`: expand schematic format
support toward WorldEdit parity while keeping the existing Sponge v3 API
working.

## Status

**Done for the owned scope; partial at crate level because concurrent work by
other agents was still landing in the same untracked crate when the final broad
checks ran.**

The schematic implementation and its focused tests are complete and passed.
The final `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` was
blocked by unrelated, concurrently edited test files, not by `schematic.rs`.

## Files changed by this task

- `crates/sunrise-worldedit/src/schematic.rs` — implemented format support.
- `crates/sunrise-worldedit/tests/schematic_formats.rs` — new test file (11 tests).
- `crates/sunrise-worldedit/docs/worldedit/reports/SCHEMATIC_FORMATS_REPORT.md`
  — this report.

No commit, checkout or stash was made. No forbidden file was edited by this
task (`tools/prebuilt_game.py`, `src/commands.rs`, `src/command/**`,
`src/world.rs`, `src/types.rs`, `src/editor.rs`, `src/pattern.rs`, `src/lib.rs`,
root `Cargo.toml`, `tests/schematics.rs`).

## Formats implemented

### Read

- **Sponge v1** (`.schem`): `Version` 1, `Width`/`Height`/`Length` as any
  numeric tag, `Palette`, optional `PaletteMax`, `BlockData` as the Sponge
  varint byte array or an int array, `BlockEntities` (or `TileEntities`) in
  `id`/`x`/`y`/`z` form, `Offset`, `DataVersion`.
- **Sponge v2** (`.schem`): `Version` 2, same dimensions/palette handling,
  `BlockData` varint byte array or int array, `BlockEntities` in
  `Id`/`Pos` form, `Offset`, `DataVersion`.
- **Sponge v3** (`.schem`): existing format retained; reader now shares the
  v1/v2 path and still accepts raw or gzipped NBT.
- **Legacy MCEdit/WorldEdit `.schematic`**: `Width`/`Height`/`Length`,
  `Blocks`, `AddBlocks` nibble array, `Data` (both one-byte-per-block and
  nibble-packed forms are accepted), `TileEntities`, `Offset`, and
  `WEOffsetX`/`Y`/`Z`. Numeric ids are mapped only through a supplied
  `LegacyBlockMapper`; without one the reader returns a clear
  `WorldEditError::Parse` and never guesses.

### Write

- Sponge **v3** via the existing `save_schematic` name (unchanged default).
- Sponge **v1** and **v2** via `write_schematic(module, format, data_version)`.
- Legacy `.schematic` writing is deliberately unsupported and returns
  `WorldEditError::UnsupportedFormat(0)` because it needs the same 1.12 numeric
  id table as reading.

### Detection and API

`SchematicFormat` has `SpongeV1`, `SpongeV2`, `SpongeV3`,
`LegacySchematic`, plus `version()`, `extension()` and
`from_extension(path)`.

- `detect_schematic_format(bytes)` — content-based (`Version`, or legacy
  `Blocks` when `Version` is absent).
- `detect_schematic_format_for_path(path, bytes)` — content wins, extension is
  a hint for otherwise unidentifiable files.
- `load_schematic(bytes)` — preserved name; detects Sponge v1/v2/v3 and returns
  the clear legacy-without-mapper error.
- `load_schematic_with_mapper(bytes, mapper)` — legacy read entry point.
- `read_schematic_with_format(bytes, format)` and
  `read_schematic_with_format_and_mapper(...)` — explicit-format reads;
  a Sponge `Version` that contradicts the requested format is rejected.
- `write_schematic(module, format, data_version)` — explicit writer.
- `save_schematic(module, data_version)` — unchanged v3 writer.

Offsets from either format are preserved on
`ModularBlock::tags["worldedit.offset"]` as `x,y,z`.

Block entities are normalized to the engine's lowercase `id` convention when
the source uses Sponge's `Id`. Out-of-bounds entities are skipped as before.

## Datafix decision

**Stub, not a real bridge.** `sunrise-world/src/datafix` already exposes
`upgrade_compound(kind, data_version, tag)`, but its `kind` parameter is
`sunrise_mod_vocab::NbtDataType` and its error type is
`NbtUpgradeError`. `sunrise-world` does not re-export either type, and this
task could not add `sunrise-mod-vocab` as a direct dependency because
`Cargo.toml` was forbidden. Constructing `NbtDataType` without naming that
crate is not possible.

`migrate_schematic_block_entity(data_version, nbt)` therefore:

- returns the input unchanged when `data_version == CURRENT_DATA_VERSION`;
- returns `WorldEditError::Parse` for a future version;
- returns `WorldEditError::UnsupportedFormat(old_version)` for an older
  version.

It never invents a datafixer. A `TODO(datafix)` in the function names the
intended call.

### Core-crate gap / next integration

To make the bridge real, `sunrise-world` should re-export
`NbtDataType`/`NbtUpgradeError` (or add a version-taking helper such as
`upgrade_block_entity(data_version, compound)`). Then
`migrate_schematic_block_entity` can call it directly and the stub tests can be
upgraded to assert an actual migrated block entity. Whole-schematic datafixing
would also need a way to fix the palette's block-state names, which are strings
in the schematic rather than the NBT block-state root `upgrade_compound`
expects; that is a separate design question.

## Tests

New file `tests/schematic_formats.rs`, 11 tests:

1. `v3_round_trip_detects_format_and_keeps_offset`
2. `v2_fixture_reads_palette_varints_and_pos_block_entities`
3. `v2_fixture_accepts_an_int_block_array`
4. `v1_fixture_reads_id_xyz_block_entities`
5. `sponge_v1_and_v2_writers_round_trip_through_the_reader`
6. `legacy_fixture_requires_a_mapper_and_then_reads_ids_nibbles_and_tile_entities`
7. `legacy_unknown_ids_and_writes_are_reported`
8. `corrupt_and_truncated_schematics_are_rejected`
9. `explicit_format_read_rejects_an_unsupported_sponge_version`
10. `datafix_bridge_passes_current_versions_and_reports_mismatches`
11. `palette_edge_cases_keep_holes_and_missing_indices_fill_with_air`

All fixtures are built with the crate's NBT types; no prepared resources, new
dependencies, files or network.

### What passed

- `cargo test -p sunrise-worldedit --test schematic_formats` — **11 passed**
  after the fixture fix. The only change after that run was removing three
  redundant `u8 -> u8` casts flagged by clippy; no logic changed.
- `cargo test -p sunrise-worldedit --test schematics` — **7 passed** (existing
  v3/module/config coverage still works).
- `cargo test -p sunrise-worldedit` — a full run at one point completed with
  every suite green, including the new 11 tests. The tree was then edited by
  other agents (see below), so that full-run result is not a statement about
  the current instant of the shared worktree.
- `cargo fmt -p sunrise-worldedit` — ran successfully. Note: this formats the
  whole untracked crate, so it may also have formatted files owned by other
  concurrent agents.

### Exact failing commands at handoff

```sh
cargo clippy -p sunrise-worldedit --all-targets -- -D warnings
```

fails, after compiling the library successfully, on **another agent's** new
test:

```text
error: unused variable: `state`
  --> crates/sunrise-worldedit/tests/batched_writer.rs:47:41
error: unused variable: `nbt`
  --> crates/sunrise-worldedit/tests/batched_writer.rs:47:54
error: could not compile `sunrise-worldedit` (test "batched_writer")
```

Earlier clippy runs on the same command also hit transient concurrent errors in
`src/command/navigation.rs` and `src/model/*`; those files were being rewritten
while this task ran. None of those diagnostics point at `schematic.rs` after
the redundant-cast cleanup.

No broad cargo command was run after the pause instruction; the clippy failure
above is the last broad check and it is unrelated to this task.

## Partial edits left in the tree

This task left no incomplete edits in `src/schematic.rs` or
`tests/schematic_formats.rs`.

The shared worktree contains large concurrent WIP from other agents,
including (not exhaustive):

- `src/model/{biome,entity,expression,region,rotation,snapshot}.rs`
  and their tests;
- `src/command/navigation.rs`, `src/command/selection.rs`,
  `src/command/general.rs`, related parity tests;
- `src/pattern.rs`, `src/editor.rs`, `src/error.rs`, `src/lib.rs`;
- `tests/batched_writer.rs`, `tests/chunk_queue.rs`,
  `tests/command_*_parity.rs`, `tests/rotation_parity.rs`.

Do not revert or overwrite those files just to make a check green. They were
changing while Phase 1.8 was being implemented.

## Remaining work

1. Re-run `cargo test -p sunrise-worldedit` and
   `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` once the
   concurrent agents have stopped editing the crate. Fix only diagnostics in
   the two files owned by this task.
2. Implement the real datafix call after `sunrise-world` re-exports
   `NbtDataType`/`NbtUpgradeError` or provides a version-taking block-entity
   helper; then strengthen
   `datafix_bridge_passes_current_versions_and_reports_mismatches`.
3. Wire a real `LegacyBlockMapper` in the server adapter from the prepared
   1.12 block-id table, and expose a legacy file path in the schematic command
   if desired. Without a mapper the reader intentionally refuses legacy files.
4. Decide whether `ModuleFormat`/`ModuleLibrary::save_with_format` should
   expose `SpongeV1` and `SpongeV2`; the low-level writer already supports
   them. `ModuleLibrary::load_schematic` already benefits from the new reader.
5. Update `COMPARISON.md`/`PARITY_AUDIT.md`/ledger rows and add test references
   when the crate-level work is merged. This task did not edit those shared
   docs because they were outside its owned files.
6. Note for the next agent: NBT in this workspace has no `ShortArray` tag.
   Sponge `BlockData` is handled as a varint `ByteArray` or an `IntArray`;
   legacy `Blocks`/`Data`/`AddBlocks` are `ByteArray`s. Do not add a
   `ShortArray` arm without first extending `sunrise_core::nbt::Tag`.

## Integration points

- `src/modules.rs` — `ModuleLibrary::load_path` and `load_schematic` call
  `crate::schematic::load_schematic`, so v1/v2 and legacy-aware loading flows
  through module loads unchanged. `save_schematic` still writes v3.
- `src/command/schematic.rs` — `//schem save/load/list/delete` call
  `ModuleLibrary`; no command change was needed for read support.
- Public API lives at `sunrise_worldedit::schematic::*`. `src/lib.rs` was not
  edited (forbidden), so the new items are not re-exported at crate root.
- `ModularBlock::tags["worldedit.offset"]` is the only new metadata convention.

## Must not overwrite

- `src/schematic.rs` and `tests/schematic_formats.rs` are the Phase 1.8
  deliverables; preserve the public names `save_schematic` and
  `load_schematic`.
- Do not remove the legacy no-mapper error: silently mapping numeric ids would
  corrupt builds.
- Do not “fix” the datafix stub by pretending old versions are current; the
  function must keep reporting mismatches until the core re-export exists.
- Do not replace the concurrently edited `src/model/**`, `src/command/**`,
  `src/pattern.rs`, `src/editor.rs`, `src/error.rs`, `src/lib.rs` or their new
  tests with older copies.
