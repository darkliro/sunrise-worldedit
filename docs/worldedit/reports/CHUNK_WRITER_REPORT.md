# WP 1.4 + 1.5 handoff — chunk-readiness job state and batched block writer

Status: **partial (engine + adapter landed; command-loop integration not wired because
`src/commands.rs` was out of scope for this worker).**

Date: 2026-12-09. Worktree: `/home/dark/sunrise-test`, crate
`crates/sunrise-worldedit` (the whole crate is untracked, and other agents were
editing it concurrently while this work ran).

---

## 1. Task

Phase 1.4 + 1.5 of `crates/sunrise-worldedit/MASTERPLAN.md`, using
`crates/sunrise-worldedit/docs/worldedit/SPIKE_CHUNKS.md`:

1. Replace the eager `ensure_chunks`/build pattern with a job state that can
   wait for chunks; `tick_world` must not call a builder that reads
   `stored_block` before the chunks are ready.
2. Add the `ChunkReadiness` polling path, a world-affinity guard, and stop
   `advance` from silently discarding `set_block` errors.
3. Live adapter: `ensure_chunks` / `release_chunks` / `capabilities` on
   `ServerGame` using the async chunk request APIs identified by the spike.
4. Batched writer through `edit_runs` + `publish_bulk` with a sparse per-block
   fallback that preserves block-entity/NBT semantics.
5. Tests: staged readiness, timeout, refusal, cross-world, batched vs per-block.

Ownership given to this worker: `src/editor.rs`, `src/world.rs` (small
additions), `src/error.rs` (needed for the typed errors),
`crates/sunrise-gameplay/src/game/worldedit_server.rs`, new tests under
`crates/sunrise-worldedit/tests/`. **Explicitly forbidden:** `src/commands.rs`,
`src/command/**`, `src/types.rs`, `src/pattern.rs`, `src/config.rs`,
`src/lib.rs`, `tools/prebuilt_game.py`.

---

## 2. Files changed by this worker

| File | Change |
|---|---|
| `crates/sunrise-worldedit/src/editor.rs` | `JobPhase` (`Ready` / `WaitingForChunks { requested, missing, waited, build }`), deferred `Arc<dyn Fn>` builder, `EditJob::phase` + `EditJob::error`, `EditEngine::chunk_timeout_ticks`, per-builder `build_*` split, `request_chunks`, `pending_job`, `preview_targets`, `FillShape`, `poll_chunks`, new `advance` (affinity + readiness + `write_batch`), new `run` (typed `ChunkPending` instead of spinning) |
| `crates/sunrise-worldedit/src/world.rs` | `WorldEditWorld::release_chunks` default; `write_batch` contract doc (writes all or errors, owns the client notification) |
| `crates/sunrise-worldedit/src/error.rs` | `ChunkPending`, `ChunkTimeout { chunks }`, `ChunkUnavailable(Vec<((i32,i32),String)>)` + `Display` + a capped chunk-list formatter |
| `crates/sunrise-gameplay/src/game/worldedit_server.rs` | `capabilities` (`chunk_loading`, `batched_writes`), `ensure_chunks` via `check_async_request`/`add_async_request`/`FullColumn`, `release_chunks` via `remove_async_request`, `write_batch` hybrid (`edit_runs` per dense chunk, per-block otherwise), `worldedit_level_mut`, `worldedit_runs`, `write_one`, removed the old `ensure_chunk_loaded` override |
| `crates/sunrise-worldedit/tests/chunk_queue.rs` | **new** — staged readiness, exactly-once apply, timeout, refusal, cross-world affinity, write-error recording |
| `crates/sunrise-worldedit/tests/batched_writer.rs` | **new** — one `write_batch` call per chunk, dense vs per-block block/NBT equality, paste NBT through either writer, sparse notifications |

No `git commit`/`checkout`/`stash` was run. Owned files were formatted with
`rustfmt --edition 2024` directly (not `cargo fmt -p`, which would have
reformatted other agents' in-progress files).

---

## 3. What is implemented and verified

### Engine (`editor.rs`, `world.rs`, `error.rs`)

* `EditEngine::set/replace/walls/outline/hollow/overlay/paste_with_selection/stack/move_selection`
  now ask `WorldEditWorld::ensure_chunks` first:
  * `Ready` → build immediately (unchanged behaviour for loaded worlds);
  * `Pending(missing)` → return an `EditJob` in `JobPhase::WaitingForChunks`
    with an owned deferred builder and **empty history** (nothing is read yet);
  * `Failed(list)` → typed `WorldEditError::ChunkUnavailable` (previously the
    positions were silently dropped).
* `count`/`distribution`/`copy_with_origin` cannot wait across ticks, so they
  return `ChunkPending(missing)` instead of counting/copying unloaded chunks as
  air.
* `advance`:
  * refuses to advance a job whose `history.world_id` differs from the world in
    place (updates the spike's world-affinity bug); no write, no poll, job stays
    queued;
  * polls `ensure_chunks` for a waiting job, releases the held requests on
    `Ready`/timeout/refusal, and builds only when ready;
  * writes through `world.write_batch(&changes)` (one call per chunk batch)
    instead of a per-block `set_block` loop + `notify_chunk`;
  * on timeout/refusal/write error sets `EditJob::error`, marks the job done and
    clears the history changes, so a failed edit is never recorded as undo.
* `run` no longer spins on a waiting job: it releases the requests and returns
  `ChunkPending`; it returns the recorded job error otherwise.
* `EditEngine::chunk_timeout_ticks` default 600 (no config field was added
  because `src/config.rs` is out of scope).

### Adapter (`worldedit_server.rs`)

* `capabilities` reports `chunk_loading: true` and `batched_writes: true`.
* `ensure_chunks` splits `(&mut common.world, &mut server.streaming)`, maps
  `FullColumn::{Ready,Pending,Refused,Failed}` to
  `ChunkReadiness::{Ready,Pending,Failed}` and holds a ticket per pending chunk;
  nothing blocks the server thread. The level's normal streaming pass finishes
  the columns (per the spike).
* `release_chunks` calls `remove_async_request`.
* `write_batch`:
  * resolves each target canonical state to a registry id;
  * keeps the per-block path for: NBT-carrying changes, changes where the old or
    new state is a block entity (`facts.block_entity`, stateful table,
    `BlockEntity::for_block`), a live block entity at the position, positions
    outside the border, and positions in an unloaded column;
  * groups the remaining (dense-safe) changes per chunk; a chunk with
    `>= BULK_MIN_CHANGES` (128) goes through `World::edit_runs`
    (`matches = true`, `tracked = false`), everything smaller is per-block;
  * if `edit_runs` reports fewer changes than requested, the whole group is
    rewritten through the per-block path so no change is skipped;
  * returns the true written count.
* `notify_chunk` remains a no-op (per-block `UPDATE_CLIENTS` broadcasts, bulk
  writes publish the column whole); the contract comment was updated.

### Tests

* `cargo test -p sunrise-worldedit --test chunk_queue` — 5/5 pass.
* `cargo test -p sunrise-worldedit --test batched_writer` — 4/4 pass.
* `cargo check -p sunrise-gameplay` — passed after the adapter change.

### Validation state

| Command | Result |
|---|---|
| `rustfmt --edition 2024` on the owned files | clean |
| `cargo test -p sunrise-worldedit --test chunk_queue --test batched_writer` | pass |
| `cargo check -p sunrise-gameplay` | pass |
| `cargo test -p sunrise-worldedit --no-fail-fast` | all targets pass **except** `tests/command_registry.rs` (1 target failed) |
| `cargo clippy -p sunrise-worldedit --all-targets -- -D warnings` | **not run** (see below) |

Exact current failure (not this worker's code):

```
cargo test -p sunrise-worldedit --no-fail-fast
  Running tests/command_registry.rs
  test every_expected_command_is_registered_exactly_once ... FAILED
  test completion_lists_commands_and_arguments_from_the_registry ... FAILED
  test result: FAILED. 4 passed; 2 failed
```

That file belongs to the concurrently running command-registry worker
(`src/command/**`, a forbidden area here); it exercises command registration and
completion, not the editor/adapter. An earlier run also saw one transient
`command_general_parity::searchitem_parses_flags_then_reports_the_missing_registry`
failure which passed on the next run — also another worker's area.

Clippy was **not** run: the tree was being edited concurrently (the crate
`model/**` and `command/**` files changed under this worker, causing transient
`cargo check` failures). Re-run clippy once the command-registry work is green.

---

## 4. Partial edits / known gaps (must be finished by the next agent)

### 4.1 Command-loop integration (the important gap)

`src/commands.rs` was explicitly out of scope, so `WorldEditService::tick_world`
and `queue_or_run` are unchanged. Consequences:

* `tick_world` is safe (it only calls `EditEngine::advance`, which never builds
  before readiness), and a job that was queued by `queue_or_run` for a large edit
  **will wait correctly** inside `tick_world` and apply once ready.
* **A small edit whose chunks are `Pending` is not queued by `queue_or_run`:**
  `total = job.history.len()` is `0` for a deferred job, so it takes the
  synchronous branch, `EditEngine::run` returns `ChunkPending`, and the command
  reports "chunk (x, z) is still loading; try again in a moment". Nothing is
  silently skipped, but the edit is not retried automatically.
* `tick_world` ignores `EditJob::error`; a failed/timed-out queued job is
  dropped without a player message and without releasing the held tickets (the
  `advance` path already releases on timeout/refusal; a job removed by
  `on_disconnect` is the remaining leak).
* `on_disconnect` removes `PendingEdit`s without releasing their chunk tickets.

Minimal follow-up (in `src/commands.rs`, command-layer owner):
1. In `queue_or_run`, queue when `job.phase.is_waiting()` regardless of
   `history.len()`.
2. In `tick_world`, if `job.error` is set after `advance` returns done, report it
   (needs a message path; the current signature only has `ParticleSink`) and do
   not record history.
3. In `on_disconnect`, call `world.release_chunks(...)` for removed jobs, or
   have the job expose its requested chunks (`JobPhase::WaitingForChunks` has
   them, but `on_disconnect` has no world handle today).

### 4.2 Undo path

`build_history_changes` still reads `stored_block` directly and skips missing
chunks; it does not go through readiness. That is pre-existing behaviour and was
left untouched (undo is synchronous).

### 4.3 `notify_chunk` / wire behaviour

The hybrid writer was not verified in a live level. Per the spike's open
question, whole-chunk bulk sends (`bulk_log`) skip the `ChunkResend` light gate;
the adapter still uses `publish_bulk` only through `edit_runs`, and no gameplay
integration test (real level, chunk border, packet count) exists yet. The spike's
§5.2 item 4 (gameplay integration, `#[ignore]` + ignored-tests row) is **not
done**; it needs a real level, which this crate's tests cannot provide.

### 4.4 Bulk threshold

`BULK_MIN_CHANGES = 128` per chunk is an untuned constant. The spike recommends
"whole section changed" or a per-chunk K; tune after the in-game measurement.

### 4.5 Timeout configuration

`chunk_timeout_ticks` lives on `EditEngine` (default 600) because
`src/config.rs` was off-limits. If the config owner adds
`WorldEditConfig::chunk_timeout_ticks`, wire it in `new_service()` in
`worldedit_server.rs` (the engine field already exists).

---

## 5. Integration points the next agent needs

* `crates/sunrise-worldedit/src/editor.rs` — `JobPhase`, `EditJob::phase`,
  `EditJob::error`, `EditEngine::chunk_timeout_ticks`, `advance`, `run`. The
  `pending_job` builder closures call the `build_*` helpers; adding a new
  edit-producing method means adding a `build_*` + a `request_chunks` branch.
* `crates/sunrise-worldedit/src/world.rs` — `release_chunks` (new default) and
  the `write_batch` contract (implementations notify; the engine no longer calls
  `notify_chunk` after `write_batch`).
* `crates/sunrise-gameplay/src/game/worldedit_server.rs` — adapter override,
  `worldedit_level_mut`, `write_batch` plan. `worldedit_tick()` is called from
  `crates/sunrise-gameplay/src/game/world/levels.rs:1622` (that one-line wiring
  was already an uncommitted change before this worker started; **do not remove
  it**). Affinity means a job for a non-active dimension waits for the tick where
  its level is in place.
* `crates/sunrise-gameplay/src/game/modding/native_world_edit.rs` —
  `resolve_chunk_level_mut` shows the borrow pattern for parked levels; the
  worldedit adapter currently only edits the active level (`common.world` +
  `server.streaming`), which is sufficient because of the affinity guard.

## 6. Core-crate API gaps

None blocking. Everything used is public today:
`ChunkStreamer::{check_async_request, add_async_request, remove_async_request}`,
`FullColumn`, `World::{edit_runs, loaded, block, block_entities}`,
`BlockFacts::get`, `BlockEntity::for_block`,
`ServerGame::set_block` (via the existing adapter `set_block`).

Nice-to-haves (from the spike, not required):
* a `World::set_blocks(&[(pos, id)])` bulk variant with per-position reporting
  (would remove the `outcome.changed == group.len()` fallback check);
* a public-in-crate "apply block entities for a bulk edit" helper
  (`replace_block_entities` in `game/blocks/block_edits.rs` is private), so the
  adapter's `write_batch` could take the `edit_runs` path for more changes;
* a message sink on `tick_world` so job errors can reach the player.

## 7. Do not overwrite

* These new test files: `tests/chunk_queue.rs`, `tests/batched_writer.rs`.
* The `JobPhase` / `EditJob::error` / `chunk_timeout_ticks` shapes in
  `editor.rs` — the command-loop follow-up (4.1) is written against them.
* The uncommitted `levels.rs` `worldedit_tick()` call and the other uncommitted
  gameplay changes shown by `git status` belong to other work in this worktree;
  this worker only edited `worldedit_server.rs` among the gameplay files.
* The whole `crates/sunrise-worldedit` tree is untracked and shared with several
  concurrent workers (`model/**`, `command/**`, `parity/**`); do not run
  `cargo fmt -p sunrise-worldedit` blindly — it reformats their in-progress
  files. The owned files above are already formatted.
