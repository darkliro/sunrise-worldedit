# Navigation Commands (Phase 2.13) — Handoff Report

Date: 2026-12-09
Worker: navigation family subagent

## Task

Implement Phase 2.13 of `crates/sunrise-worldedit/MASTERPLAN.md`: the
Navigation command family (`/unstuck`, `/ascend`, `/descend`, `/ceil`, `/thru`,
`/jumpto`, `/up`) in `crates/sunrise-worldedit/src/command/navigation.rs`,
with parity tests in `crates/sunrise-worldedit/tests/command_navigation_parity.rs`.
Do not edit the live adapter or shared files.

## Status

**Done for the owned scope.** The navigation family is implemented and its
dedicated parity test passes 16/16. Two shared tests outside the owned files
still fail because they hard-code the pre-navigation command list; see below.

## Commands added

| Command | Aliases | Permission | Usage |
|---|---|---|---|
| `/unstuck` | `/unstuck`, `/!` | `sunrise.worldedit.navigation.unstuck` | `/unstuck` |
| `/ascend` | `/ascend`, `/asc` | `sunrise.worldedit.navigation.ascend` | `/ascend [levels]` |
| `/descend` | `/descend`, `/desc` | `sunrise.worldedit.navigation.descend` | `/descend [levels]` |
| `/ceil` | `/ceil` | `sunrise.worldedit.navigation.ceiling` | `/ceil [-fg] [clearance]` |
| `/thru` | `/thru` | `sunrise.worldedit.navigation.thru` | `/thru` |
| `/jumpto` | `/jumpto`, `/j` | `sunrise.worldedit.navigation.jumpto` | `/jumpto` |
| `/up` | `/up` | `sunrise.worldedit.navigation.up` | `/up [-fg] <distance>` |

Canonical registry names use `//name` because `registry::canonical_command`
rewrites a single slash to `//`; the WorldEdit single-slash spellings are
registered as aliases. This keeps `/unstuck`, `/ascend`, `/j`, `/!`, etc.
resolving without editing the shared registry.

Behaviour implemented:

- `/unstuck`: scans upward up to 64 blocks for the first free two-block space.
- `/ascend [levels]`: finds the next ceiling, skips it, lands at the first free
  two-block space above; repeats per level.
- `/descend [levels]`: finds the next floor, skips its full thickness, lands at
  the first free two-block space below.
- `/ceil [-fg] [clearance]`: finds the first solid block above the head and
  moves below it with the requested (clamped) clearance.
- `/thru`: uses the pose yaw (`nearest_facing`) and scans up to 8 blocks of
  wall for a free landing space on the far side.
- `/jumpto`: engine-side bounded raycast (200 blocks, 0.1 step) from the eye
  along yaw/pitch; teleports onto the first hit block.
- `/up [-fg] <distance>`: moves up by `distance`, clamped to the feet height
  limit `318`.
- `-f` skips the glass support block (host must keep the player flying);
  default and `-g` place `minecraft:glass` below the destination when there is
  no solid support.
- Build height is hard-coded to vanilla `y = -64..=319` (feet `-64..=318`)
  because `WorldEditConfig` exposes no per-world height. This matches the
  `//expand vert` bounds in `command/region.rs` and is documented in the module.
- A block is passable only when its state is an air variant; `block_state`
  returning `None` is treated as blocked (no guessing in unloaded chunks).
- Missing pose returns `WorldEditError::CapabilityUnavailable("player pose")`;
  missing block support returns `CapabilityUnavailable("block access")`.
- Numeric completion is provided for levels, ceiling clearance and up distance,
  plus `-f`/`-g` flag completion.

## Files changed

- `crates/sunrise-worldedit/src/command/navigation.rs` (owned, implemented)
- `crates/sunrise-worldedit/tests/command_navigation_parity.rs` (owned, new,
  16 tests)

No other source file was intentionally edited. `cargo fmt -p sunrise-worldedit`
was run once; at the time of this report `cargo fmt -p sunrise-worldedit --
--check` is clean.

## What compiles / passes

- `cargo test -p sunrise-worldedit --test command_navigation_parity`
  — **16 passed, 0 failed**.
- `cargo fmt -p sunrise-worldedit -- --check` — clean (no output).
- `cargo clippy -p sunrise-worldedit --tests` — no diagnostics in
  `navigation.rs` or the new test. Pre-existing unrelated warnings remain in
  other test binaries (`parity_fixtures`, `batched_writer`).

Test coverage in the new file:

- unstuck free space and bounded failure
- ceil with default clearance, explicit clearance, and `-f`
- ascend one level, two levels, and missing ceiling
- descend through a floor
- thru through a wall and no-wall failure
- jumpto hit and nothing-in-sight failure
- up by distance, glass support, clamp at build height, dead-end at the top
- every command without a pose returns `CapabilityUnavailable`
- alias/permission/usage registration and completion candidates

## Exact failing checks outside the owned scope

`cargo test -p sunrise-worldedit --test command_registry` fails two tests
because they hard-code the old registry contents. The registry now has 59
commands (other families added commands too; navigation added 7):

1. `every_expected_command_is_registered_exactly_once`
   - `assertion left == right failed: registry has a different number of
     commands than the old COMMANDS list`
   - left 59, right 35.
   - Fix: add `//unstuck`, `//ascend`, `//descend`, `//ceil`, `//thru`,
     `//jumpto`, `//up` to the `EXPECTED` list in
     `crates/sunrise-worldedit/tests/command_registry.rs`, and include commands
     from any other concurrently landed families.
2. `completion_lists_commands_and_arguments_from_the_registry`
   - the expected completion list is the old 35-command list; actual output
     includes the navigation commands and other new families.
   - Fix: update that expected list in the same shared test.

Also still needed by the architect/shared owners (not touched here):

- `crates/sunrise-worldedit/src/lib.rs`: `PERMISSIONS` does not yet contain the
  seven `sunrise.worldedit.navigation.*` nodes.
- `crates/sunrise-worldedit/src/command/registry.rs`: `COMMAND_NAMES` (used by
  the unknown-command message) does not list the new commands. Resolution does
  not depend on it.
- `crates/sunrise-worldedit/PARITY_LEDGER.toml`: the seven
  `navigation.*` rows remain `status = "todo"` with empty `tests`.
- `README.md`/`COMPARISON.md` command lists are not updated.

## Partial edits left in the tree

None by this worker inside the owned files. The shared worktree contains other
families' in-flight/untracked work; do not treat it as this report's output.
For validation only, a patched copy of the crate was built under
`/tmp/we-validate`; it is outside the repository and can be deleted.

## Remaining work

1. Update the shared `tests/command_registry.rs` expectations (both failing
   tests above) in the same PR/merge as the registry additions.
2. Add the seven permission nodes to `src/lib.rs` `PERMISSIONS` and the command
   names to `COMMAND_NAMES`.
3. Flip the seven `navigation.*` ledger rows to `done`, record test references
   (`tests/command_navigation_parity.rs`) and semantic notes (build-height
   clamp, air-only passability, glass support fallback, engine raycast).
4. Update README/COMPARISON command surface.
5. Optional follow-ups: per-world build height via config/platform; a
   host-provided target/raycast hook; a richer teleport options type so `-f`
   can explicitly request flight instead of only skipping the glass block.

## Required adapter hooks (live host)

Implemented against the existing `WorldEditWorld` contract; no live adapter
file was edited. The live adapter must provide:

1. **Pose**
   `fn player_pose(&self, player: &str) -> Option<PlayerPose>`
   - Return feet position (`Vec3`) and yaw/pitch in degrees.
   - Yaw convention: `0 = south (+z)`, `90 = west (-x)`, `180 = north (-z)`,
     `270 = east (+x)`. Pitch positive looks down.
   - Currently the trait default returns `None`, which makes every navigation
     command fail with `CapabilityUnavailable("player pose")`.
2. **Teleport**
   `fn teleport_player(&mut self, player: &str, pose: PlayerPose) -> Result<()>`
   - Move the player to `pose.pos` and apply yaw/pitch.
   - Preserve/allow flight when the command used `-f` (the command only omits
     the glass support; the adapter is responsible for keeping the player
     airborne).
   - The trait default returns `CapabilityUnavailable("player teleport")`.
3. **Block support and capability**
   - `capabilities().blocks` must be `true`.
   - `block_state` must return `Some` (including air) for loaded chunks; `None`
     is treated as blocked by navigation.
   - `set_block` must accept `minecraft:glass` for support placement;
     `notify_block` should emit the update.
4. **Target / raycast**
   - No target API is required. `/jumpto` performs a bounded engine-side
     raycast from the pose, so the adapter only needs pose and blocks. If a
     host later exposes a real crosshair target, it can replace the raycast;
     nothing in this implementation depends on such a hook.

## Do not overwrite

The next agent must keep:
- `crates/sunrise-worldedit/src/command/navigation.rs` — the full navigation
  implementation above.
- `crates/sunrise-worldedit/tests/command_navigation_parity.rs` — the 16
  regression tests.
- The `navigation::COMMANDS` registration is already wired through
  `command/mod.rs`; do not remove or reorder it.
- Do not revert the `parse_nav_args` named lifetime or the pose-preserving
  x/z teleport fractional offset; both fix concrete issues.
