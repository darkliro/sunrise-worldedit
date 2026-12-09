# Spike 0.8a — chunk readiness and batched client updates

Status: research note for MASTERPLAN Phase 0.8 / WP 1.4 + 1.5, 2026-12-09.
Scope: (a) reliable on-demand chunk readiness for edit jobs, (b) batched
section / multi-block client updates in the live server. No code changed.

Evidence is `file:line` in this checkout (`sunrise-test`). Where I could not
confirm behaviour by reading only, it is marked **unknown**.

---

## 1. Current behaviour, and why edits skip unloaded chunks

The Phase-0 v2 boundary already exists, but **the engine does not use it**.

### 1.1 The contract is declared and unused

`WorldEditWorld` has `ChunkReadiness`, `PlatformCapabilities`,
`ensure_chunks(&mut self, chunks)` and `write_batch(&mut self, changes)`:
`src/world.rs` — `ChunkReadiness` 67–83, `ensure_chunks` 154–176,
`write_batch` 178–196, `block_state` doc 113.

`EditEngine` ignores all of it. It has a private helper that asks for one chunk
at a time and discards the answer:

```rust
// src/editor.rs:74-79
fn ensure_chunks(&self, world: &mut dyn WorldEditWorld, selection: &CuboidSelection) {
    for chunk in chunks_of(selection) {
        world.ensure_chunk_loaded(chunk);   // -> bool, thrown away
    }
}
```

`ensure_chunk_loaded` is the deprecated single-chunk hook (`src/world.rs:136-142`),
not `ensure_chunks`. Every builder calls this helper and then reads:

- `replace` 102–108, `hollow` 185–199, `overlay` 239–249,
- `copy_with_origin` 298–306, `paste` 388, `stack` 494, `move_selection` 523/532,
- `count` 583, `distribution` 611, `fill_job` 638–647,
- `clipboard_changes` 843–845.

### 1.2 The read gate turns "unloaded" into "no change"

The live adapter returns `None` for an unloaded column:

```rust
// src/game/worldedit_server.rs:219-221
fn block_state(&self, pos: IVec3) -> Option<String> {
    if !self.common.world.loaded(pos.x >> 4, pos.z >> 4) { return None; }
```

`stored_block` (`src/world.rs:239-244`) is `block_state(pos)?`. Every builder
therefore hits

```rust
// src/editor.rs:106-108 (same shape in hollow/overlay/count/paste/...)
let Some(before) = world.stored_block(pos) else { continue; };
```

and silently drops the position. No `Err`, no count, no message: the command
reports "`N` blocks changed" where `N` excludes every unloaded chunk. This is
the exact failure MASTERPLAN §3.4 exists to remove.

### 1.3 Writes to unloaded chunks are silently accepted

Even after a read succeeds, the write path cannot report refusal:

- adapter `set_block` → `level_set_with_flags(.., UPDATE_CLIENTS)`
  (`worldedit_server.rs:264`).
- `level_set_with_flags` calls `set_block_live(..)` and **drops its `bool`**
  (`crates/sunrise-gameplay-common/src/game.rs:2707-2715`).
- `Behaviours::set_block` returns `false` when `set_raw` yields `None`
  (`crates/sunrise-world/src/level/mod.rs:1745-1762`);
  `set_raw` returns `None` for an unloaded/out-of-range cell
  (`crates/sunrise-gameplay-common/src/game/blocks/level_access.rs:1288-1295`).
- The adapter therefore returns `Ok(())` for a write that never happened.

`EditEngine::advance` also uses per-block `set_block` + `notify_chunk`
(`src/editor.rs:688-730`), i.e. the block log path, not `write_batch`.

### 1.4 The live adapter admits it

```rust
// worldedit_server.rs:287-302
/// WorldEdit can only edit what is already loaded: the gameplay chunk
/// streamer has no synchronous "load now" entry point, so an unavailable
/// chunk is reported as missing instead of being pretended loaded.
fn ensure_chunk_loaded(&mut self, chunk: (i32, i32)) -> bool {
    let loaded = self.common.world.loaded(chunk.0, chunk.1);
    if !loaded { log::debug!(... "skipping it"); }
    loaded
}
```

`notify_chunk` is a deliberate no-op because `level_set_with_flags(..,
UPDATE_CLIENTS)` already broadcasts each block (`worldedit_server.rs:304-307`).

### 1.5 No job-level state, and no world affinity

`EditJob` is `{ history, applied, batches, done }` (`src/editor.rs:25-31`).
Jobs are queued by `queue_or_run` when `total > budget_per_tick`
(`src/commands.rs:1357-1395`) and advanced in `tick_world`
(`src/commands.rs:872-907`). There is no `WaitingForChunks`, no deadline, and
**no check that the job's world is the level in place**:

- `worldedit_tick` is called in `tick_server_body` *before* the per-level loop
  (`crates/sunrise-gameplay/src/game/world/levels.rs:1622`).
- At the end of a tick the game re-enters `order.first()`
  (`levels.rs:1794-1797`), so the level in place during `worldedit_tick` is the
  previous tick's first level, not necessarily the edit's dimension.
- `tick_world` never compares `job.history.world_id` with `world.world_id()`;
  `history_matches_world` (`src/editor.rs:917-919`) is only used by undo
  (`src/commands.rs:661`).

So a queued edit made in the Nether can be advanced into the Overworld. This
is read-confirmed, **not runtime-reproduced**; it should be treated as a bug
regardless of how often it fires.

---

## 2. Proposed `ChunkReadiness` / job-state contract

### 2.1 Keep the declared type, add a release hook

`ChunkReadiness` (`src/world.rs:67-83`) already has the three outcomes we need
(`Ready`, `Pending(Vec<(cx,cz)>)`, `Failed(Vec<((cx,cz),String)>)`). Two gaps:

1. **No release.** An async request holds a ticket until removed. Add:

```rust
/// Release any load request held for `chunks` (job finished, cancelled or timed out).
fn release_chunks(&mut self, _chunks: &[(i32, i32)]) {}
```

2. **`ensure_chunks` must mean "make progress", not "is it loaded".** The
   default (`world.rs:157-176`) already reports `Pending` when
   `capabilities().chunk_loading`. The live adapter must override both.

### 2.2 Job state

```rust
pub enum JobPhase {
    /// Changes are not built yet: the selection's chunks are still coming in.
    WaitingForChunks { missing: Vec<(i32, i32)>, waited: u32 },
    Reading,                 // build BlockChange list; may still hit a lost chunk
    Writing { cursor: usize },
    Done,
}
```

With `EditJob { history, applied, batches, phase, waited, done }` and the
selection's chunk set stored beside it.

The important consequence, which MASTERPLAN §3.4 understates: **the change
build must be deferred, not just the write.** Today `set()`/`replace()`/
`paste()` read `before` states and return a ready `EditJob`
(`src/editor.rs:81-133`, `880-914`). If chunks are missing we cannot produce
that job at all. Two implementations:

- **(A) Plan closure (recommended).** Builders capture their owned inputs and
  return a `PendingEdit` holding
  `Box<dyn FnOnce(&mut dyn WorldEditWorld) -> Result<EditJob>>` (selection and
  pattern are already owned/clonable; `WorldEditService` is thread-local and
  need not be `Send`, `worldedit_server.rs:30-33`). `tick_world` runs the
  closure once `ensure_chunks` returns `Ready`.
- **(B) Plan IR.** A serialisable "edit intent" value. More work, only worth it
  for snapshots/scripting later.

Estimate (A) at L (3–4 worker-days): every builder returns a closure/plan
instead of a job, and `queue_or_run`/`tick_world`/history paths change.

### 2.3 Engine loop sketch

```rust
fn tick_world(&mut self, tick, world: &mut dyn WorldEditWorld, sink) -> usize {
    for mut edit in pending {
        match &mut edit.job.phase {
            Phase::WaitingForChunks { missing, waited } => {
                if edit.job.history.world_id != world.world_id() { keep; continue; } // affinity
                match world.ensure_chunks(missing) {
                    Ready => { let job = (edit.build)(world)?; edit.job = job; /* -> Reading */ }
                    Pending(still) => { *waited += 1;
                        if *waited >= self.chunk_timeout_ticks {
                            world.release_chunks(&still);
                            return Err(WorldEditError::ChunkTimeout { chunks: still });
                        }
                        *missing = still; }
                    Failed(list) => { world.release_chunks(&all);
                        return Err(WorldEditError::ChunkUnavailable(list)); }
                }
            }
            Phase::Writing { .. } => { /* world.write_batch(...) */ }
            ...
        }
    }
}
```

New error variants: `ChunkTimeout { chunks: Vec<(i32,i32)> }` and
`ChunkUnavailable(Vec<((i32,i32),String)>)` (or reuse
`ChunkNotLoaded((i32,i32))`, `src/error.rs:27-28`). Config:
`chunk_timeout_ticks` in `WorldEditConfig` (`src/config.rs:15-46`).

### 2.4 Adapter implementation using real functions

All of these are **public** already in `crates/sunrise-level/src/chunk_streamer.rs`:

| Need | Function |
|---|---|
| non-blocking readiness probe | `ChunkStreamer::check_async_request(&self, &World, (x,z)) -> FullColumn` (3227–3240) |
| hold a loading ticket | `ChunkStreamer::add_async_request((x,z))` (2157–2161, idempotent `HashSet` insert) |
| release it | `ChunkStreamer::remove_async_request` (2163–2167) / `clear_async_requests` (2169–2176) |
| "is it FULL" | `full_column_ready(&World, (x,z)) -> bool` (3555–3557) = resident **and lit** |
| outcome enum | `FullColumn::{Ready, Pending, Refused, Failed}` (3543–3554) |

```rust
impl WorldEditWorld for ServerGame<'_> {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities { chunk_loading: true, batched_writes: true, blocks: true, .. }
    }

    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness {
        let (world, streaming) = self.worldedit_level_mut(); // (&mut World, &mut ChunkStreamer)
        let (mut pending, mut failed) = (Vec::new(), Vec::new());
        for &chunk in chunks {
            match streaming.check_async_request(world, chunk) {
                FullColumn::Ready => {}
                FullColumn::Pending => { streaming.add_async_request(chunk); pending.push(chunk); }
                FullColumn::Failed  => failed.push((chunk, "chunk generation failed".to_owned())),
                FullColumn::Refused => failed.push((chunk, "level cannot stream this chunk".to_owned())),
            }
        }
        if !failed.is_empty() { ChunkReadiness::Failed(failed) }
        else if pending.is_empty() { ChunkReadiness::Ready }
        else { ChunkReadiness::Pending(pending) }
    }

    fn release_chunks(&mut self, chunks: &[(i32, i32)]) {
        let (_, streaming) = self.worldedit_level_mut();
        for &chunk in chunks { streaming.remove_async_request(chunk); }
    }
}
```

`worldedit_level_mut` is the same field split already used twice:
`full_load_level` (`levels.rs:2403-2415`) and `resolve_chunk_level_mut`
(`crates/sunrise-gameplay/src/game/modding/native_world_edit.rs:42-69`). Those
show the borrow is a plain `(&mut self.common.world, &mut self.server.streaming)`
(or the parked map), so it is legal inside a `&mut self` trait method.

**Who drives completion.** The async ticket feeds the level's ticket ranges
(`async_requests_range` 2044–2046, `in_async_requests` 1801), and the level's
normal streaming pass runs every tick (`server_update_world` →
`begin_plan_update`, `crates/sunrise-gameplay/src/game/world/world_update_server.rs:13-60`).
So no pumping is needed: the chunk simply becomes ready a few ticks later.
That is why the async request/poll design is cheap here.

**Precedent:** `native_chunk_requests.rs` already implements exactly this
contract for mods — `check_async_request` 152–162, `add_async_request` 171–174,
`remove_async_request` on completion/cancel 245/328, bulk `clear_async_requests`
355/366. WP 1.4 should follow it, not invent a parallel mechanism.

**Caveat:** `prune_disabled_async_chunk_requests` only prunes mod requests
(`native_chunk_requests.rs:23`). Our tickets must be released on job
completion, timeout, `/worldedit` session disconnect and level unload, or the
columns stay generated/held (**memory risk, not correctness**).

---

## 3. Is a synchronous load possible?

**Yes — two public-in-module entry points exist.** Both block the server thread.

1. `ChunkStreamer::set_forced_loaded(&mut World, x, z, true) -> bool`
   (`chunk_streamer.rs:2421-2441`): sets a forced ticket, then
   `wait_for_column(world, |w| w.chunks.is_ticking_ready((x,z)))`. That is
   `lit` **plus** the 3×3 resident (`chunk_map.rs:615-618`), i.e. stronger than
   `full_column_ready`.
2. `ServerGame::load_full_chunk(parked, chunk) -> Result<(), ChunkLoadError>`
   (`levels.rs:2352-2402`): vanilla `Level.getChunk(x,z,FULL,true)` —
   `begin_full_column` (3412) → loop `pump_column` (2405) →
   `announce_synchronous_loads` (2418) → `wait(Duration::from_millis(5))`
   (3470) → `end_full_column` (2093). Visible from the adapter:
   `pub(in crate::game::server_side)`, and `worldedit_server` is
   `crate::game::server_side::worldedit_server` (`server_side.rs:383`).

Obstacles and why sync is still not the default:

- `wait_for_column` loops on `wait(5 ms)` with **no timeout**
  (`2391-2401`); `load_full_chunk` has no deadline either. A hang is a hang.
- A selection spanning thousands of chunks would generate them inside one
  tick; this is not bounded by `budget_per_tick`.
- Must run on the server thread only — true for the adapter (thread-local
  service, `worldedit_server.rs:30-33`), but it means a future worker thread
  cannot call it.
- `begin_full_column`'s `Pending` path leaves an `UNKNOWN` ticket and a ranked
  `extra` area; it must always be followed by `end_full_column` or the wait
  square leaks (`3412-3445`, `2093-2108`).
- It fires the mod `chunk_load` hook and queues dynamic light
  (`announce_synchronous_loads`), which the async path also does via the normal
  load flow — so no parity problem, just reentrancy the caller must expect.
- Borrowing itself is **not** an obstacle: `ensure_chunk_loaded(&mut self)` may
  call `self.load_full_chunk(None, chunk)`, because the engine's
  `&mut dyn WorldEditWorld` is `&mut ServerGame` and no field borrow is held
  across the call.

**Recommendation:** async request/poll for jobs; synchronous only as an
explicit opt-in (config `fast`/`chunk_sync_limit`) for small selections, and
never inside the write phase.

---

## 4. Batched update options

### 4.1 What exists on the wire

`SectionBlocksUpdate` is already a protocol packet
(`crates/sunrise-protocol/src/packets/play.rs:537`, `975`), and the LAN hub
already batches it: it drains `World::block_log`, sorts/dedups, groups by
section and sends one packet per section with N encoded changes
(`crates/sunrise-sim/src/lan/hub/block_changes.rs:402-445`;
`block_packet` 83–103: single position → `BlockUpdate`, else
`SectionBlocksUpdate`). So "one packet per block" is **already not** what
happens for `//set`; `notify_chunk` is unnecessary for that reason
(`worldedit_server.rs:304-307`).

There is also a whole-column path: `World::bulk_log`
(`crates/sunrise-level/src/world.rs:207-209`), filled by bulk edits, drained
at `block_changes.rs:304-378` and sent as one full `LevelChunkWithLight`
(`encoder.body_in`) per column, plus connection groups.

### 4.2 The bulk writer

`World::edit_runs(&[Run], matches, tracked) -> Outcome`
(`crates/sunrise-level/src/block_edit.rs:73-81`) writes **runs of one column**
(`Run { x, z, y0, y1, state, only }`, 14–22) straight into resident sections:

- section unpacked **once per chunk per section** (151–155), repacked once
  (209–214);
- `bulk_log.insert(key)` per changed chunk (238–244) → whole-chunk send;
- whole-chunk relight (`dirty_light`) and one remesh per changed section plus
  neighbours (245–263);
- **nothing per block**: no `block_log`, no `path_writes`, no `light_edits`,
  no block-entity work; `Outcome::tracked` lists transitions for the caller
  (66–72, 193–197).

`stage_edit_runs` (86–94) + `publish_bulk` (232–236) is the transactional
variant. A working consumer already exists:
`crates/sunrise-gameplay/src/game/blocks/block_edits.rs:30-167`
(runs from a palette, `tracked` from `block_entities`/`watched`, then
`replace_block_entities`, 254).

### 4.3 Mapping WorldEdit changes onto runs

The engine already filters by mask while reading (`before` is available), so
the adapter can flatten `Vec<BlockChange>` into runs with `only: None`:

- group by `(x, z)` and state id, merge adjacent `y`;
- worst case (random pattern) one run per position — still one section
  unpack/repack, which is the win;
- resolve each distinct canonical state string to a registry id once
  (`registry.resolve`, as `worldedit_server.rs:198-207` already does) and build
  a `name(state)` map for `tracked`.

### 4.4 Tradeoffs

| | A. current `write_batch` default | B. adapter `write_batch` via `edit_runs` |
|---|---|---|
| CPU | one `Level.setBlock` per block; per-write `mark_remesh_at` bookkeeping, `Arc::make_mut(chunk)` per write | one unpack/repack per section, one remesh, one relight pass per chunk |
| Wire (dense edit) | `SectionBlocksUpdate` per section, small | full chunk per touched chunk (larger) |
| Wire (1-block edit) | 1 `BlockUpdate` | full chunk (bad) |
| Block entities / NBT | full `set_block` path incl. `load_block_entity_tag` merge | none; must be layered on (`tracked` + `load_block_entity_tag`, `data_server.rs:1243`) |
| Neighbour updates | none (`UPDATE_CLIENTS` only) | none |
| Undo/history | engine's own `BlockChange` before/after, unaffected | same |
| Light | incremental `light_edits` per block | whole chunk/neighbour relight |

Recommendation: **hybrid**, chosen per chunk in the adapter's `write_batch`:

- few changed blocks per section → per-block `set_block` (block log path;
  `SectionBlocksUpdate` already batches the wire);
- dense edit → `edit_runs` (+ `stage_edit_runs` under a transaction), then
  apply NBT for the changes that carry it, then `replace_block_entities` for
  `Outcome::tracked`, and (optionally) `ChunkStreamer::queue_chunk_resend`
  (`chunk_streamer.rs:1567`) for the light-completion gate.

Threshold is a tuning constant; a reasonable start is "whole section changed"
or "changed blocks ≥ K per chunk".

### 4.5 Risks / unknowns

- **Wire size:** whole-chunk sends for sparse selections are worse than the
  current per-section packets. Mitigated by the hybrid.
- **Light gate:** `bulk_log` sends do **not** go through
  `ChunkResend::{WaitingEdits,WaitingLight}` (`world.rs:210-215`,
  `block_changes.rs:308-327`), unlike explicit resends. Whether a client can
  visibly glitch on a bulk chunk that arrives before its relight is
  **unknown**; verify in game (`sunrise-ctl` + screenshot/digest) before
  switching the default.
- **`Arc::make_mut` cloning:** per-block `set_stored` does
  `Arc::make_mut(chunk)` on every write (`world.rs:590-604`). If another holder
  keeps the column shared, each write could clone. **Unknown** at runtime;
  `edit_runs` avoids it by taking one `make_mut` per chunk
  (`block_edit.rs:207-208`).
- `edit_runs` skips unloaded columns silently too (`block_edit.rs:127-129`), so
  the bulk path does **not** remove the need for readiness.
- Filters: `Run.only` is one filter id per run; per-position masks are *not*
  expressible, which is fine because the engine already evaluated them.

---

## 5. Recommendation

**GO**, with no blocking core-crate API gap, but a real engine-side refactor.

### 5.1 Required changes

| Where | Change | Size |
|---|---|---|
| `sunrise-worldedit` | `EditJob::phase` + deferred build closure; `tick_world` readiness loop, timeout, world-affinity guard; `release_chunks` default; `advance` uses `write_batch`; errors `ChunkTimeout`/`ChunkUnavailable`; config `chunk_timeout_ticks` | L (3–4 d) |
| `sunrise-gameplay` adapter (`worldedit_server.rs` → `game/worldedit/world_chunks.rs`, per MASTERPLAN §3.7) | override `capabilities`, `ensure_chunks`, `release_chunks`; split helper `worldedit_level_mut`; release on disconnect/timeout/level change | M (1–2 d) |
| `sunrise-gameplay` adapter (`world_blocks.rs`) | `write_batch` hybrid: per-block `set_block` vs `edit_runs`+NBT+block entities; return the true written count (use `server_set_block_live`'s bool, `world_ops_server.rs:43-56`, instead of `level_set_with_flags`) | M–L (3–5 d) |
| `sunrise-gameplay` | advance jobs with the job's level in place (per-level tick or `with_level_in_place`), not at `levels.rs:1622` | S |
| `sunrise-level` (optional) | a `set_blocks(&[(BlockPos, BlockStateId)])` bulk variant with per-position reporting and no run grouping; `edit_runs` reuse | S (1 d) |

No change is **strictly required** in `sunrise-level` for readiness or
batching: `check_async_request`, `add_async_request`,
`remove_async_request`, `full_column_ready`, `edit_runs`, `stage_edit_runs`,
`publish_bulk` are all public today. The optional `set_blocks` is ergonomics,
not a gate.

Keep `sunrise-worldedit` free of a `sunrise-level` dependency: the trait stays
abstract and only the adapter knows about `World`/`ChunkStreamer` (matches the
current dependency set, `Cargo.toml`).

### 5.2 Test plan

1. **Engine unit (new `tests/chunk_readiness.rs`)**, reusing the `UnloadedWorld`
   double pattern at `tests/world_contract_v2.rs:49-87`:
   - `ensure_chunks` returns `Pending` N times then `Ready`: assert no
     `set_block`/`write_batch` happens before `Ready`.
   - timeout: after `chunk_timeout_ticks`, returns `ChunkTimeout`, world
     unchanged, `release_chunks` received every requested chunk.
   - `Failed` maps to `ChunkUnavailable` and also releases.
   - a job whose `history.world_id` differs is not advanced.
2. **Engine unit (writer):** a counting `WorldEditWorld` double proves
   `advance` goes through `write_batch` once per section batch, not
   `set_block` per block.
3. **`sunrise-level`:** extend `block_edit.rs` tests for the new
   `set_blocks` (if added) — dense write marks `bulk_log` and leaves
   `block_log` empty; unloaded column counted as skipped.
4. **Gameplay integration** (needs a real level, so `#[ignore]` with a row in
   `tools/ci/ignored-tests/`): `//set` across a chunk border with one column
   unloaded — assert the command returns "queued/waiting", the chunk loads via
   `add_async_request`, and the edit lands in both chunks within the timeout;
   assert exactly one whole-chunk or one `SectionBlocksUpdate` per section is
   sent (use the existing LAN hub test style).
5. **Gameplay failure injection:** a position outside
   `chunk_pos_is_valid` (`chunk_streamer.rs:3588`) yields `Refused` → typed
   error, nothing written.
6. **In-game check (unknowns from §4.5):** bulk whole-chunk send before light
   completion on a dense `//set`, driven with `sunrise-ctl` + screenshot/state
   digest; and a memory/perf comparison of per-block vs bulk on a large fill.

### 5.3 Bottom line

Both gaps are closed with existing public APIs. The blocker is not the engine
core; it is that the Phase-0 contract is declared but unused (readiness) and
that the write path cannot report a refused or skipped write. WP 1.4 should
land the deferred-build job state first (it changes every builder's return
shape), then WP 1.5 the hybrid writer. Estimated total: **3–5 calendar days
across two worktrees** for a correct, tested first version; the whole-chunk
light-ordering behaviour is the only item that may need a follow-up.
