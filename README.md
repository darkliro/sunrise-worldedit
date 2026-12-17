# sunrise-worldedit

A first-party, protocol-independent WorldEdit 7.4-compatible engine for
[Sunrise](https://github.com/sunrise-org/sunrise) servers, packaged as a
[`sunrise-plugin-sdk`](https://github.com/darkliro/sunrise-plugin-sdk) 8.1.2
plugin. The implementation is clean-room and contains zero upstream Java code.

The crate is split into a pure editing engine ([`types`](src/types.rs),
[`pattern`](src/pattern.rs), [`editor`](src/editor.rs),
[`history`](src/history.rs)) that speaks canonical block-state strings and NBT,
and a host boundary ([`world`](src/world.rs)) that a server implements.
[`commands`](src/commands.rs), [`visuals`](src/visuals.rs) and
[`wand`](src/wand.rs) drive the engine from player input; structured builds live
in [`modules`](src/modules.rs) and [`studio`](src/studio.rs).

## WorldEdit 7.4 compatibility

The compatibility target is the 188 command topics documented in
EngineHub/WorldEditDocs `source/commands.rst`, spread over 14 categories. Every
topic has a row in [`PARITY_LEDGER.toml`](PARITY_LEDGER.toml), and
[`tools/parity_check.py`](tools/parity_check.py) validates the inventory, the
category counts, and that every implemented registry command has a ledger row.

| Metric | Value |
| --- | --- |
| Documented topics | 188 / 188 |
| Implemented (`done`) | 187 |
| Platform-only (`platform`) | 1 (`//generatebiome`) |
| Command compatibility | 99.5% (weighted 99.5%) |
| Categories at 100% | 13 / 14 |
| Registered command spellings | 281 (279 WorldEdit + 2 Sunrise extras) |

Thirteen categories — general, navigation, selection, region, schematic, tools,
super-pickaxe, brushes, biome, chunk, snapshot, scripting and utility — are at
100%. Generation sits at 92.3% because `//generatebiome` has no biome edit job
in the engine and returns a capability error instead of silently dropping
writes.

Known behavioural gaps are tracked per topic in the ledger's `notes` field; the
ledger is the source of truth, not this summary.

## `sunrise-plugin-sdk` 8.1.2 integration

[`src/sdk_plugin.rs`](src/sdk_plugin.rs) is the host binding:

- **`WorldEditPlugin`** implements `sunrise_plugin_sdk::manager::Plugin` and
  declares `PluginMeta::new("sunrise-worldedit", …)` with
  `ApiVersion::new(8, 0)`, so the server negotiates the 8.x ABI used by SDK
  8.1.2.
- **`WorldEditSdkService`** is a thread-safe facade over the engine
  (`Mutex<WorldEditService>`) that the plugin registers with
  `PluginContext::register_service`, so other plugins and host code can reach
  `selection`, `wand_click`, `has_selection`, `session_count`, `on_quit`,
  `storage_root`, `relocate_storage` and `shutdown`.
- **`BatchHost`** is adopted on enable when the server exposes the batch
  capability. Block edits are staged into a per-world batch and committed with
  `open_batch`/`flush_batch`; hosts without a `BatchHost` fall back to direct
  world writes. `on_disable` revokes the stored batch owner so no staged batch
  survives teardown.
- **`WorldUuid` safety** tracks each world's resolved UUID (from
  `ChunkWorldHost::world_uuid`, falling back to the deterministic
  `WorldUuid::for_world_id`) on enable and for worlds first touched by an edit.
  Edits, undo and redo are rejected when a world's current UUID no longer
  matches the recorded UUID, preventing writes into a renamed or reloaded
  world; the tracked UUIDs are cleared in `on_disable`.
- **`PlayerInteractEvent`** is subscribed at `EventPriority::High` as a
  cancellable handler. A left click on a block with the wand item in the main
  hand sets position 1, a right click sets position 2; the handler reports the
  corner to the player and calls `set_cancelled(true)` so the axe does not also
  break or place a block. Non-wand items, off-hand interactions and other
  actions pass through untouched.
- **`PlayerQuitEvent`** is subscribed at `EventPriority::Normal` and drops the
  disconnecting player's selections, clipboards, history, brushes and wand
  state.
- **`on_enable`** creates and relocates storage to `ctx.data_dir()` and tracks
  the loaded worlds' UUIDs; **`on_disable`** revokes batch ownership, clears
  world UUID tracking and shuts the service down with its per-player state.

## Command surface

The server registers a small stable surface and forwards everything else to the
engine's command tree:

| Command | Description |
| --- | --- |
| `/worldedit <command> [args...]` (alias `/we`) | Umbrella entry point. Accepts `//set stone`, `/set stone` or `set stone` and runs the matching WorldEdit command; empty input prints `//help`. |
| `/pos1 [args...]` | Shortcut for `//pos1`. |
| `/pos2 [args...]` | Shortcut for `//pos2`. |
| `/wand` | Shortcut for `//wand`, the selection wand (`minecraft:wooden_axe` by default). |
| `/undo [args...]` | Shortcut for `//undo`. |

All 281 command spellings (including aliases such as `//schem`, `/module` and
`/import`) are reachable through `/worldedit`, and each checks its
`sunrise.worldedit.*` permission node through the host's permission resolver.
Denied commands return a denied result; usage errors return usage text.

## Persistent storage

On enable, the plugin points its module library at `ctx.data_dir()`. The host
supplies a per-plugin directory (in the reference host,
`<server data dir>/sunrise-worldedit`), which holds:

- `<name>.bin` — native modular builds, either plain postcard or the gzipped
  `SWEZ` container selected with `//schem save <name> compressed`.
- `<name>.schem` — Sponge v3 schematic exports.

The engine never falls back to a temp directory after enable; if the data
directory cannot be created the plugin fails to enable with a `PluginError`.
`WorldEditSdkService::storage_root()` exposes the resolved path, and
`relocate_storage` can move it again for hosts with their own layout.

## Embedding

Add the SDK and the engine, then register the plugin with a host:

```toml
[dependencies]
sunrise-worldedit = { path = "../sunrise-worldedit" }
sunrise-plugin-sdk = { git = "https://github.com/darkliro/sunrise-plugin-sdk", tag = "v8.1.2" }
```

```rust
use sunrise_plugin_sdk::manager::PluginManager;
use sunrise_worldedit::sdk_plugin::{WorldEditPlugin, WorldEditSdkService};

let mut manager = PluginManager::new();
manager.register(Box::new(WorldEditPlugin::new()))?;
manager.enable_all(&mut host)?; // host: PluginHost, e.g. LiveServerHost

let worldedit = host.services().require::<WorldEditSdkService>()?;
let selection = worldedit.selection(player);
```

`WorldEditPlugin::new()` starts with a temporary modules directory so the plugin
is usable in tests; `on_enable` immediately relocates it to the host data
directory. Use `WorldEditPlugin::with_service` when the host wants to construct
and retain the `Arc<WorldEditSdkService>` itself.

## Building and testing

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python3 tools/parity_check.py
```

The crate uses edition 2024 and requires Rust 1.95 or newer. `Cargo.toml` pins
`sunrise-core` and `sunrise-world` to the upstream Sunrise commit the engine was
developed against.

## Documentation

- [`MASTERPLAN.md`](MASTERPLAN.md) — phases, work packages and parallelization.
- [`PARITY_AUDIT.md`](PARITY_AUDIT.md) — dated percentage audit against
  WorldEdit 7.4.
- [`PARITY_LEDGER.toml`](PARITY_LEDGER.toml) — one row per documented topic.
- [`COMPARISON.md`](COMPARISON.md) — feature comparison with WorldEdit.
- [`HANDOFF.md`](HANDOFF.md) — checkpoint, worker reports and next actions.
- [`docs/worldedit/reports/`](docs/worldedit/reports/) — per-worker reports.

## License

Licensed under the [PolyForm Shield License 1.0.0](https://polyformproject.org/licenses/shield/1.0.0/),
as declared in [`Cargo.toml`](Cargo.toml). This is a source-available license,
not an OSI-approved open-source license.
