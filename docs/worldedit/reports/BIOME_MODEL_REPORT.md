# Biome model — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/src/model/biome.rs`
- `crates/sunrise-worldedit/tests/biome_model.rs` (8 tests; 5 in-module tests exist)

Implemented: dense `BiomeGrid` (x-fastest, then z, then y), capture with typed
`ChunkNotLoaded` on missing cells, explicit fallback capture, paste with
`BiomeChange { pos, before, after }`, preview, rotation Y/X/Z and six flips.

Tests: `cargo test -p sunrise-worldedit --test biome_model` → 8 passed.

Integration points:
- `types.rs` should use `BiomeGrid`; the current sparse `BiomeClipboard`
  (`BTreeMap<IVec3, BiomeId>`) is unusable because `glam::IVec3` has no `Ord`.
- Add `-b` to copy/cut/paste and biome history.
- Live adapter: override `biome_at`/`set_biome`; batch/dedupe quart-cell writes.
