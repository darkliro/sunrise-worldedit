# General/admin command family — Phase 2.15 handoff

## Task

Implement MASTERPLAN Phase 2.15 (General/admin family), host-independent parts
first, in `/home/dark/sunrise-test` (a dirty worktree).

Owned files: `crates/sunrise-worldedit/src/command/general.rs`,
`crates/sunrise-worldedit/src/command/limit.rs` (only if needed) and
`crates/sunrise-worldedit/tests/command_general_parity.rs`.
`//wand`, `//limit` and `//fast` behaviour had to be preserved.

## Status

**Partial / substantially done.** 17 of the 18 in-scope command topics are
implemented and tested; the ones that need a platform/service API that does
not exist return a typed `CapabilityUnavailable` and name the missing API.
`//watchdog` was not in the task list and was not attempted.

`cargo check -p sunrise-worldedit` is clean.
`cargo fmt -p sunrise-worldedit` was run.
`cargo test -p sunrise-worldedit --test command_general_parity`:
**18 passed, 0 failed**.

## Commands / flags added

Registered from `src/command/general.rs` `COMMANDS`:

| Command | Aliases | Flags / forms | Behaviour |
|---|---|---|---|
| `//help` | `/help` | `[page]`, `-p <page>`, `-s`, `[command]` | Paginated (10/page) from registry metadata; command detail shows usages, aliases, node. `-s worldedit` lists `/worldedit` subcommands. |
| `//worldedit` | `/worldedit`, `/we`, `//we` | `help`, `version`/`ver`, `trace`, `reload`, `cui`, `tz`, `report` | Dispatcher. No subcommand prints usage. |
| `//timeout` | `/timeout` | `[ticks]`, max 1200 | Stores per-player ticks; mirrors to `config.script_timeout_ms` (`ticks * 50`, max 60 s). `0` resets to default. No arg reports. |
| `//perf` | `/perf` | `[-h]` | Reports budget/pending/limit/history stats. Side-effect arguments return `CapabilityUnavailable`. |
| `//reorder` | `/reorder` | `[fast\|multi\|none]` | Validates and stores (default `fast`); no arg reports. |
| `//drawsel` | `/drawsel` | `[true\|false]` | Real toggle: removes/re-adds the selection from `service.visuals`; no arg toggles. |
| `//world` | `/world` | `[world]` | No arg reports `world_id()`; same world says "Already in"; anything else `CapabilityUnavailable`. |
| `//gmask` | `/gmask` | `[mask]` | Parses with `parse_mask`, stores per player; no arg clears (WorldEdit semantics). Reply states that `EditEngine` does not apply it yet. |
| `//toggleplace` | `/toggleplace` | — | Toggles placement between `player` and `pos1`. |
| `//placement` | `/placement` | `<player\|pos1\|min\|max\|world\|here> [multiplier] [offset]` | Validates and stores; offset accepts north/south/east/west/up/down (matches WorldEdit 7.3 placement types). |
| `//searchitem` | `/searchitem`, `//l`, `//search` | `-b`, `-i`, `-p <page>`, `<query...>` | Parses/validates all flags, then `CapabilityUnavailable` for the registry lookup. |
| `//registry` | `/registry` | `<registry>`, `-p <page>`, `[query...]` | Validates the registry name against `REGISTRY_NAMES` (`NotFound` for unknown) and page, then `CapabilityUnavailable` for listing. |

`/worldedit` subcommands:

* `help [-s] [-p <page>] [command...]` — same pager as `//help`.
* `version` / `ver` — `env!("CARGO_PKG_VERSION")`.
* `trace [on|off]` — toggles/stores.
* `reload` — `CapabilityUnavailable` (see gaps).
* `cui [on|off]` — reports config + `PlatformCapabilities::cui`; `off` is real, `on` against a host without CUI returns `CapabilityUnavailable`.
* `tz <timezone>` — validates UTC / `±HH:MM` / `Area/City` shape and stores.
* `report [-p]` — real report (version, world id + data version, capabilities, limits, state, command count); `-p` is `CapabilityUnavailable` (no paste service).

Completion added for: help command names + page numbers, `/worldedit` subcommands and `help` command names, reorder modes, drawsel booleans, world mounts, gmask keywords, placement types + directions, searchitem flags, registry names.

Deferred command: `//watchdog` (not in this task slice; platform-only hook).

## Files changed

* `crates/sunrise-worldedit/src/command/general.rs` — implemented everything above; `//wand` preserved verbatim in behaviour.
* `crates/sunrise-worldedit/tests/command_general_parity.rs` — new, 18 tests.
* This report.
* `limit.rs` was **not** changed. `//limit` and `//fast` are unchanged and covered by a regression test.

## Required service/config state/API gaps (exact)

The module doc comment in `general.rs` repeats these. Missing APIs:

1. **Session state** — `SessionStore` has no general-session field. State
   (drawsel, placement, gmask, reorder, trace, timezone, timeout ticks) lives in
   a process-wide `Mutex<HashMap<String, GeneralState>>` in `general.rs`, keyed
   by player name. Needed: `SessionStore::general: HashMap<String,
   GeneralSessionState>`. Because `commands.rs` is not owned, `on_disconnect`
   cannot clear it; a public `general::forget_player(player)` was added for
   hosts to call.
2. **Config reload** — `WorldEditService` keeps no config path. Needed:
   `config_path: Option<PathBuf>` on the service (then `WorldEditConfig::load`).
   Until then `/worldedit reload` is `CapabilityUnavailable`.
3. **World override** — `WorldEditWorld::world_id()` is fixed per call and
   `WorldEditService::last_world` is private. Needed:
   `WorldEditService::set_player_world(player, world_id)` or a per-player
   dimension handle. Until then `//world <other>` is `CapabilityUnavailable`.
4. **Registry/search** — `WorldEditWorld` exposes no block/item registry.
   Needed: `fn block_names(&self) -> &[String]`, `fn item_names(...)`, or a
   `RegistrySource` trait (ideally backed by `sunrise-world::BlockRegistry`).
   Until then `//searchitem` and `//registry <known>` are `CapabilityUnavailable`.
5. **Perf side effects** — `EditEngine` has no per-side-effect switches; extra
   `//perf <sideEffect> [newState]` arguments are `CapabilityUnavailable`.
6. **Report pastebin** — no paste service; `/worldedit report -p` is
   `CapabilityUnavailable`.
7. **Subcommand permissions** — `CommandContext` carries no `Permit`, so only
   the single `//worldedit` spec node is enforced (set to
   `sunrise.worldedit.help`). Individual subcommand nodes are listed in
   `general::REQUIRED_PERMISSIONS` but cannot be enforced yet. Needed: a permit
   on `CommandContext` or one registry entry per subcommand.
8. **Alias dispatch gap (pre-existing)** — `WorldEditService::execute` uses
   `canonical_command` + `find`, not `resolve`. Aliases that do not canonicalise
   to the command name (`//l`, `//search`) are listed in the registry and resolve
   via `registry::resolve`, but cannot be executed until `commands.rs` switches
   to `resolve`. `/searchitem` and `/worldedit` work.

## PERMISSIONS needed in `src/lib.rs`

`src/lib.rs` is not owned, so the nodes are used directly on the command specs
(registration does not require pre-listing). Add:

```
sunrise.worldedit.help
sunrise.worldedit.version
sunrise.worldedit.reload
sunrise.worldedit.trace
sunrise.worldedit.report
sunrise.worldedit.tz
sunrise.worldedit.cui
sunrise.worldedit.timeout
sunrise.worldedit.perf
sunrise.worldedit.reorder
sunrise.worldedit.drawsel
sunrise.worldedit.world
sunrise.worldedit.global-mask
sunrise.worldedit.toggleplace
sunrise.worldedit.placement
sunrise.worldedit.searchitem
sunrise.worldedit.registry
```

`REQUIRED_PERMISSIONS` in `general.rs` holds the same list.

## What compiles / passes

* `cargo fmt -p sunrise-worldedit` — run.
* `cargo check -p sunrise-worldedit` — passes.
* `cargo test -p sunrise-worldedit --test command_general_parity` — 18/18 pass:
  help pages/aliases, version, reload/cui capability errors, trace/tz/report,
  limit/fast regression, timeout, perf, reorder, drawsel, world, gmask,
  toggleplace/placement, searchitem, registry, completion.

## Failing / unverified tests

`cargo test -p sunrise-worldedit --test command_registry --test new_commands
--test commands` was re-read after the build lock cleared:

* `tests/command_registry.rs::every_expected_command_is_registered_exactly_once`
  FAILS: registry now has **59** commands, `EXPECTED` still has 35. The other
  families have also registered commands in this worktree, so the expected list
  must be updated for everyone, not just this family.
* `tests/command_registry.rs::completion_lists_commands_and_arguments_from_the_registry`
  FAILS: it asserts the exact old 35-name completion list; the actual list now
  contains the new general names plus other families' names (`//ascend`,
  `//chunk`, `//trim`, `//hpos1`, ...).
* The other four registry tests pass:
  `every_command_has_a_permission_and_a_usage`,
  `the_unknown_command_message_keeps_the_old_order`,
  `completion_filters_on_the_command_permission`,
  `canonical_names_and_aliases_resolve_to_the_same_command`.
* `new_commands` and `commands` were not reached (cargo stops after the
  registry test binary fails); **status unknown**.
* `cargo clippy -p sunrise-worldedit --all-targets` **passes** (no errors). It
  reports only pre-existing warnings in `tests/parity_fixtures.rs` (one
  `needless_borrow`) and `tests/batched_writer.rs` (two unused variables); none
  are from this family's files.

## Partial edits left in the tree

None outside the files listed above. `general.rs` is complete as described;
no TODO stubs were left in it. There are uncommitted changes from other
workers elsewhere in the repo (gameplay, Cargo files, `tools/prebuilt_game.py`)
that must be left alone.

## Remaining work

1. Re-run the full `sunrise-worldedit` test suite and clippy (see above).
2. Update `tests/command_registry.rs` `EXPECTED` and the exact completion list
   assertion (owner of that file) for **all** families that registered commands
   in this worktree (59 at the last run), not only the general family; consider
   updating `registry.rs::COMMAND_NAMES`.
3. Add the 17 nodes to `src/lib.rs::PERMISSIONS`.
4. Move the general session state into `SessionStore` and call
   `general::forget_player` (or its successor) from `on_disconnect`.
5. Decide whether `//gmask` should also be applied by the engine (needs an
   `EditEngine` global-mask hook); today it is stored only and the reply says so.
6. Wire placement/toggleplace into the tool/brush placement path when that
   exists.
7. Implement `//watchdog` (platform hook) in a later pass.
8. Switch `WorldEditService::execute` to `registry::resolve` so non-canonical
   aliases (`//l`, `//search`) dispatch.
9. Update the parity ledger rows (`general.*`) status/tests/notes once the
   registry test is settled; the ledger was not edited because it is shared.

## Do not overwrite

* `src/command/general.rs` — this family's implementation (contains the only
  state map; other families should not add state there).
* `tests/command_general_parity.rs` — this family's tests.
* `//wand`, `//limit`, `//fast` behaviour in `general.rs` / `limit.rs`.
* The uncommitted changes in `crates/sunrise-gameplay/**`, `Cargo.toml`,
  `Cargo.lock` and `tools/prebuilt_game.py` belonging to other workers.
