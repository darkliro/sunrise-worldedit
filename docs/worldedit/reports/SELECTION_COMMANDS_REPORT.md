# Selection command family — Phase 2.1 report

Date: 2026-12-09
Work package: MASTERPLAN Phase 2.1, `crates/sunrise-worldedit/src/command/selection.rs`
Owner of this report: selection work package (subagent)

## Task

Complete the Selection command family without touching shared/architect files:
`//pos`, `//hpos1`/`//hpos2`, `//chunk`, `//trim`, `//sel` shapes/default flags,
`//size -c`, `//distr` flags, and tab completion, while preserving the exact
existing behaviour of `//pos1`, `//pos2`, `//sel`, `//size`, `//count`,
`//distr`, `//desel`.

Owned files were `src/command/selection.rs` and new
`tests/command_selection_parity.rs`. No helper files were added.

## Status

**Done for the engine-level command surface; partial against full WorldEdit
parity** because two commands depend on host hooks that this crate boundary
does not expose (`//hpos1/2` raycast, world height) and because the shared
registry/completion test still expects the pre-wave command list (integration
item 2.18).

- `cargo check -p sunrise-worldedit`: passes.
- `cargo fmt -p sunrise-worldedit -- --check`: clean at the time it was run.
- `cargo test -p sunrise-worldedit --test command_selection_parity`: **10/10 pass**.
- `cargo test -p sunrise-worldedit --test characterization_selection --test shapes`:
  **25/25 pass** (17 + 8), so existing selection feedback/geometry is preserved.
- `cargo clippy -p sunrise-worldedit --lib --tests`: the selection file is
  warning-free. Remaining warnings belong to other files/owners:
  `src/schematic.rs` (unnecessary casts) and `tests/batched_writer.rs`,
  `tests/parity_fixtures.rs` (unused vars / needless borrow).

## Commands and flags added/completed

| Command | Behaviour |
|---|---|
| `//pos [pos1] [pos2...] [-s <selector>]` | One coordinate group sets `pos1`; two set both; none sets both to the known player pose. `-s <selector>` and `-s<selector>` retag the selection; with no coordinates it only changes the shape. Comma and space coordinate forms both work. |
| `//hpos1`, `//hpos2` | Registered with usage/permission/completion metadata, but return `WorldEditError::CapabilityUnavailable` naming the missing host hook (see Deferred). |
| `//chunk [-c] [-s] [x z]` | Selects the full column `y=-64..319` of the player's chunk (block coords), or the chunk coordinates given with `-c`. Accepts `x z`, `x,z` and a full `x y z` triple (y ignored). `-s` expands the existing selection to every chunk it touches; negative coordinates are treated as coordinates, not flags. Without a pose or coordinates: usage error. |
| `//trim [mask]` | Shrinks the selection to the bounding box of blocks matching `mask`; no mask means non-air. Refuses to read unloaded chunks (`ChunkPending`/`ChunkUnavailable`) instead of treating them as air. No matches leaves the selection unchanged and reports it. |
| `//sel [shape] [-d]` | Keeps the exact old messages and the old `//sel pyramid` usage text. `-d` restores the cuboid default selector. `extend`, `ellipsoid`, `convex`, `poly` are recognised via `model::region::RegionShape` and rejected with a specific "not supported by this engine yet (supported: cuboid, sphere, cylinder)" error. |
| `//size [-c]` | Default selection size is unchanged. `-c` reports `Clipboard size: WxHxL (N blocks)` and returns `NoClipboard` without one. |
| `//distr [-c] [-d] [-p <page>] [-m <mask>]` | Default selection distribution is unchanged (engine path). `-c` counts the clipboard palette; `-m` filters either source by mask; `-d` is accepted (states already carry full canonical properties); `-p` is a stub that prints "Pagination is not available; showing every entry on one page" and lists everything. Combined boolean flags `-cd` work. Unknown flags are usage errors. |
| `//count [mask]` | Behaviour unchanged; mask completion added. |

Completion added:

- `//pos`: player pose as `x,y,z`; `-s` flag; shapes after `-s`.
- `//pos1`, `//pos2`: player pose as `x,y,z`.
- `//chunk`: pose as `x,z`; `-c`, `-s` flags.
- `//sel`: unchanged shapes for an empty argument; `-d` for a `-` prefix; shapes after `-d`.
- `//trim`, `//count`: mask keywords (`#existing`, `#solid`, `#liquid`, `#opaque`, `air`, `!air`, `*`).
- `//distr`: `-c`, `-d`, `-m`, `-p`; masks after `-m`.

## Files changed (this work package only)

- `crates/sunrise-worldedit/src/command/selection.rs` — rewritten/extended;
  existing handler logic for `//pos1/2`, `//sel`, `//size`, `//count`,
  `//distr`, `//desel` kept byte-for-byte in its reply text.
- `crates/sunrise-worldedit/tests/command_selection_parity.rs` — new; 10 tests
  covering pos/pos1/pos2, hpos errors, chunk coords/`-s`, trim with and without
  mask, sel list/default/unsupported, size `-c`, distr `-c`/`-m`/`-d`, errors
  and completion.
- `crates/sunrise-worldedit/docs/worldedit/reports/SELECTION_COMMANDS_REPORT.md`
  — this report (the only later addition).

No other source or test file was edited by this work package. No commits,
checkouts or stashes were made.

## Exact failing tests (pre-existing/shared, not selection behaviour)

`cargo test -p sunrise-worldedit --test command_registry` → 4 pass / 2 fail:

1. `every_expected_command_is_registered_exactly_once`
   - `left: 59`, `right: 35`.
   - The `EXPECTED`/`COMMAND_NAMES` constant still lists the pre-wave 35-command
     set. The 59 includes selection commands plus navigation/general commands
     added by other concurrent work packages, so this is a cross-family
     integration item (Phase 2.18 / architect-owned registry), not a selection
     bug.
2. `completion_lists_commands_and_arguments_from_the_registry`
   - Full command completion no longer equals the old `EXPECTED` list for the
     same reason. The shape assertions inside it (`//sel ` →
     `["cuboid", "cylinder", "sphere"]`) still pass in isolation.

These tests must be updated by the registry/architect owner; the selection
package was instructed not to edit existing tests.

## Partial edits left in the tree

None from this work package. The whole `crates/sunrise-worldedit` directory is
untracked in this checkout, and other agents were concurrently editing
`navigation.rs`, `schematic.rs`, gameplay files and other command families.
Do not assume git can distinguish ownership here; use this report and the file
list above.

## Remaining work

1. Registry/completion integration (Phase 2.18): update `COMMAND_NAMES`,
   `tests/command_registry.rs`'s `EXPECTED`, and decide whether `//sel` gets
   its documented legacy aliases (`/;`, `//deselect`) — currently `//desel` is
   a separate command and no `/;` alias exists.
2. Full selector parity needs `SelectionShape` (types.rs, architect-owned) to
   grow ellipsoid/convex/poly/extend, or session storage to keep a
   `RegionKind`; `model::region` already implements the geometry.
3. `//sel` list/`-d` semantics are minimal (default selector switch only); no
   multi-point selector accumulation.
4. `//chunk` uses vanilla overworld build limits. Replace `WORLD_MIN_Y`/
   `WORLD_MAX_Y` with a world-height capability when the host boundary has one.
5. `//distr -p` needs a real pager/formatter; `-d` needs a data-value model if
   legacy numeric metadata is ever required (canonical states are used today).
6. Update the parity ledger rows for `selection.pos`, `selection.chunk`,
   `selection.trim`, `selection.hpos1/2`, `selection.distr`, `selection.size`,
   `selection.sel` — the ledger was not in this package's owned files.

## Deferred `//hpos1`/`//hpos2` semantics and adapter hooks

WorldEdit's `//hpos1/2` set a corner to the first block under the player's
crosshair ray (default reach 300 blocks for WorldEdit). The crate boundary has
no targeting query; `WorldEditWorld::player_pose` is only a position/orientation
snapshot and must not be used to fake a hit. The handlers therefore return:

```text
WorldEditError::CapabilityUnavailable(
  "block targeting for //hpos1 and //hpos2; add
   WorldEditWorld::target_block(player, max_distance) -> Option<IVec3>
   to the host adapter"
)
```

Needed hook (world.rs is architect-owned; do not add it from this package):

```rust
fn target_block(&self, player: &str, max_distance: f64) -> Option<IVec3>;
```

Implement it in the Sunrise server adapter with the vanilla block raycast
(including fluid handling and reach), then `hpos()` can call `store_corner` and
report `Position 1/2 set to (...)` exactly like `//pos1/2`. Keep the typed
error when the hook returns `None`? No — `None` should be a normal "no block in
range" usage/report, not `CapabilityUnavailable`; reserve the error for hosts
that do not implement targeting at all.

Related world-height hook desired by `//chunk` (and `//expand vert`):
`WorldEditWorld` should expose the dimension build min/max Y instead of the
hard-coded `-64..319` constants in this module.

## Do not overwrite

- `crates/sunrise-worldedit/src/command/selection.rs`
- `crates/sunrise-worldedit/tests/command_selection_parity.rs`
- This report

Other families' files (`navigation.rs`, `schematic.rs`, `command/registry.rs`,
`command/mod.rs`, `types.rs`, `world.rs`, `editor.rs`, etc.) are owned by
others/architect; do not revert or reformat them while finishing the selection
rows. In particular, the two `command_registry` failures are expected to be
fixed centrally, not by weakening the selection commands.
