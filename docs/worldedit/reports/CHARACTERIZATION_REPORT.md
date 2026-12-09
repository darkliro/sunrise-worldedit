# Phase 0.7 — Characterization tests handoff

Date: 2026-12-09
Workspace: `/home/dark/sunrise-test`
Crate: `crates/sunrise-worldedit`

## Task

Phase 0.7 of `crates/sunrise-worldedit/MASTERPLAN.md`: lock the existing WorldEdit command and engine behavior with characterization tests before/alongside the command-registry refactor. Add only new files under `crates/sunrise-worldedit/tests/`, do not modify `src/`, `Cargo.toml` or `tools/prebuilt_game.py`, and pin exact current messages, block states, selections, clipboard fields and history effects.

## Status

**Done for the characterization test files; full-crate verification is partial** because the shared worktree changed concurrently while this task ran. The five new test files are complete and pass 75/75 in a targeted run against the refactored command layer. A full `cargo test -p sunrise-worldedit` run currently stops on two unrelated `tests/command_registry.rs` assertions owned by the concurrent command-registry work.

No `src/` file was edited as part of this task.

## Files added (this task)

- `crates/sunrise-worldedit/tests/characterization_selection.rs` — 17 tests
- `crates/sunrise-worldedit/tests/characterization_region.rs` — 16 tests
- `crates/sunrise-worldedit/tests/characterization_clipboard.rs` — 23 tests
- `crates/sunrise-worldedit/tests/characterization_history.rs` — 9 tests
- `crates/sunrise-worldedit/tests/characterization_config.rs` — 10 tests
- `crates/sunrise-worldedit/docs/worldedit/reports/CHARACTERIZATION_REPORT.md` — this report

All tests use the existing `mod common;` helpers and only the public API from `sunrise_worldedit::*`.

## What compiles / passes

Exact commands and results observed:

- `cargo check -p sunrise-worldedit` — **passed** after the concurrent refactor reached a compilable state (around 05:15 UTC).
- Targeted characterization run:

  ```sh
  cargo test -p sunrise-worldedit \
    --test characterization_selection \
    --test characterization_region \
    --test characterization_clipboard \
    --test characterization_history \
    --test characterization_config
  ```

  Result: **75 passed, 0 failed** (23 + 16 + 17 + 9 + 10).

- Earlier full run (`cargo test -p sunrise-worldedit`) against the pre-refactor implementation: **220 passed, 0 failed**. The same 75 characterization tests were part of that green run.

## Exact current full-suite failure

Current command:

```sh
cargo test -p sunrise-worldedit
```

The run compiles and then stops at `tests/command_registry.rs` (not a file added by this task):

```text
Running tests/command_registry.rs
test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured
```

Failing tests and assertions:

1. `every_expected_command_is_registered_exactly_once`
   - `assertion left == right failed: registry has a different number of commands than the old COMMANDS list`
   - left (registry): `59`
   - right (expected old list): `35`

2. `completion_lists_commands_and_arguments_from_the_registry`
   - left (registry completion) contains the new command families, including:
     `//ascend`, `//ceil`, `//chunk`, `//descend`, `//drawsel`, `//gmask`, `//help`,
     `//hpos1`, `//hpos2`, `//jumpto`, `//perf`, `//placement`, `//pos`, `//registry`,
     `//reorder`, `//searchitem`, `//thru`, `//timeout`, `//toggleplace`, `//trim`,
     `//unstuck`, `//up`, `//world`, `//worldedit`
   - right: the old 35-command list.

Up to the abort, the full run reported **154 passed, 2 failed**, and suites after `command_registry` did not execute in that invocation. The five characterization suites all passed within that same run.

## Partial edits left in the shared tree

- This task left **only the five new test files** above (plus this report).
- The worktree also contains a large, concurrent, uncommitted refactor by another worker under `crates/sunrise-worldedit/src/`: `src/command/` family modules, `src/model/` modules, and changes to `editor.rs`, `pattern.rs`, `schematic.rs`, `types.rs`, `world.rs`, `config.rs`, `lib.rs` and `commands.rs`. These are **not part of this task** and must not be overwritten or reverted by the next agent without checking ownership.
- The worktree also has pre-existing modifications outside the crate (`Cargo.lock`, root `Cargo.toml`, `crates/sunrise-gameplay/*`, `tools/prebuilt_game.py`).

## Remaining work

1. Update `crates/sunrise-worldedit/tests/command_registry.rs` (owned by the registry work) to expect the new 59-command registry and the expanded completion list, or deliberately reduce the registry if those extra commands are out of scope.
2. Re-run `cargo test -p sunrise-worldedit` once the tree is quiet to get a clean full-suite count. The five characterization suites do not need changes.
3. Decide whether the refactor will intentionally wire `WorldEditConfig::history_limit` into `SessionStore` (see anomaly below). If yes, update `characterization_config.rs::config_history_limit_is_not_applied_to_session_stores` as part of that deliberate behavior change.

## Integration points

The new tests pin these public contracts:

- `WorldEditService::execute` replies in `CommandResponse::messages` and `blocks_changed`, with `AllowAll`/`PermissionCheck` as permits.
- Exact reply strings for `//sel`, `//size`, `//count`, `//distr`, `//shift`, `//expand`/`//contract`, `//outset`/`//inset`, `//set`, `//replace`, `//walls`, `//faces`, `//outline`, `//hollow`, `//overlay`, `//stack`, `//move`, `//copy`, `//cut`, `//paste`, `//rotate`, `//flip`, `//undo`, `//redo`, `//clearhistory`, `//limit`, `//fast`, `//schem`.
- `CuboidSelection` size/volume/iter behavior and facing-derived directions.
- `Clipboard` fields `origin`, `source_min`, `world_id`, `selection`, `block.size`, `block.name`, `block.tags` (`worldedit.origin`, `worldedit.source_min`, `worldedit.world`).
- History stack effects, labels, per-player limits, queued edits via `tick_world`, and cross-world guards.
- `WorldEditConfig` defaults, TOML parse/save/load, validation clamps, permissions map, and service wiring of `max_volume`, `default_expand`, `fast`, `wand_item`, `budget_per_tick`, `particle_interval`.
- SWEZ compressed module round-trip via `modules::encode_module_compressed` / `decode_module`.

## Anomalies found and pinned (do not silently “fix” in the characterization tests)

- `WorldEditConfig::history_limit` is validated but not applied to `SessionStore`; new sessions still get `EditHistory::default()` with limit 64. Pinned with a comment in `characterization_config.rs`.
- `//undo` / `//redo` pop the history entry before the cross-world guard rejects it, so the entry is lost on a foreign-world attempt. Pinned with comments in `characterization_history.rs`.
- `//faces` and `//outline` currently both call the same full-shell engine operation.
- `//rotate` always reports the Y degrees (`Clipboard rotated by <y> degrees`) even when X/Z are supplied.
- `//move` with a leave pattern fills every source cell with the leave pattern, including cells that were air.
- `//distr` includes air states in the distribution.
- `//undo 0` clamps to one undo step rather than doing nothing.
